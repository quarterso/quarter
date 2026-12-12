# SPDX-License-Identifier: Apache-2.0
"""Lane F gate tests: the Python `quarter-money mcp --root FOLDER` server over stdio JSON-RPC (spec f-mcp-real-server).

Black-box: the real server process is spawned and driven over stdin/stdout with JSON-RPC, exactly as Claude Desktop,
Cursor or VS Code would. Expectations come from the Lane F spec and the `quarter-money proofs payouts` CLI contract, not from
reading python/quarter/mcp.py. The server proxies file reading to the real quarter-ingest binary (QUARTER_INGEST_BIN),
so the whole module is skipped unless that binary is named, like RealBinary in test_files.py.

All ids, amounts and the planted name/email below are synthetic.
"""

import contextlib
import csv
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

QUARTER = Path(__file__).resolve().parent.parent / "bin" / "quarter-money"
# The server runs only the pinned, attested ingest release (it refuses any other binary), so these tests use that one,
# fetched by scripts/fetch-engines.py, for the server and for the CLI it is compared with.
_PINNED_INGEST = (
    Path(os.environ.get("QUARTER_ENGINES", Path(__file__).resolve().parents[2] / "engines")) / "ingest/quarter-ingest"
)
INGEST = str(_PINNED_INGEST) if _PINNED_INGEST.exists() else None

# Synthetic exports (the Flows example's shape). One payout landed, one late, one not yet proved.
PAYOUTS_CSV = (
    "payout_id,effective_at_utc,currency,gross,fee,net,reporting_category,payout_expected_arrival_date,payout_status\n"
    "po_1ExampleLanded,2026-11-02 00:00:00,usd,-1748.60,0.00,-1748.60,payout,2026-11-02,paid\n"
    "po_1ExampleLate,2026-11-03 00:00:00,usd,-920.15,0.00,-920.15,payout,2026-11-03,paid\n"
    "po_1ExampleMissing,2026-11-04 00:00:00,usd,-310.40,0.00,-310.40,payout,2026-11-04,paid\n"
)
BANK_CSV = (
    "Date,Description,Amount,Transaction ID\n"
    "2026-11-02,PAYMENT PROCESSOR TRANSFER,1748.60,EX-1001\n"
    "2026-11-05,PAYMENT PROCESSOR TRANSFER,920.15,EX-1002\n"
)
# A customer name and email planted in a bank description. The money answer and the folder listing never carry
# either; read_file masks the email but shows the name, because names are never masked.
PLANTED_NAME = "Jo Secretname"
PLANTED_EMAIL = "jo.secret@example.com"
BANK_WITH_NAME = (
    "Date,Description,Amount,Transaction ID\n"
    f"2026-11-02,PROCESSOR TRANSFER {PLANTED_NAME} {PLANTED_EMAIL},1748.60,EX-1001\n"
)
# A 12-digit account-like run in the reference and another in the description, to prove masking.
ACCT_RUN = "123456789012"
REF_RUN = "999887766554"
BANK_WITH_DIGITS = f"Date,Description,Amount,Transaction ID\n2026-11-02,ACCT {ACCT_RUN} transfer,1748.60,REF{REF_RUN}\n"
ONE_PAYOUT_CSV = (
    "payout_id,effective_at_utc,currency,gross,fee,net,reporting_category,payout_expected_arrival_date,payout_status\n"
    "po_1ExampleLanded,2026-11-02 00:00:00,usd,-1748.60,0.00,-1748.60,payout,2026-11-02,paid\n"
)


def answers_of(reply) -> list:
    """The proofs tool's answers: one JSON record per payout, amounts as numbers."""
    return json.loads(tool_text(reply))["answers"]


class MCPServer:
    """Spawns `quarter-money mcp --root ROOT`, does the initialize handshake, and speaks JSON-RPC over stdio."""

    def __init__(self, root):
        env = dict(os.environ)
        env["QUARTER_INGEST_BIN"] = INGEST
        env["PYTHONUNBUFFERED"] = "1"
        self.proc = subprocess.Popen(
            [sys.executable, "-I", str(QUARTER), "mcp", "--root", str(root)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
        )
        self._id = 0

    def _send(self, obj):
        self.proc.stdin.write(json.dumps(obj) + "\n")
        self.proc.stdin.flush()

    def _read_reply(self, want_id):
        # Read lines until the response with the matching id arrives (skip any notifications the server emits).
        while True:
            line = self.proc.stdout.readline()
            if line == "":
                raise AssertionError("server closed stdout before replying; stderr:\n" + self.proc.stderr.read())
            line = line.strip()
            if not line:
                continue
            msg = json.loads(line)
            if msg.get("id") == want_id:
                return msg

    def request(self, method, params=None):
        self._id += 1
        rid = self._id
        self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}})
        return self._read_reply(rid)

    def notify(self, method, params=None):
        self._send({"jsonrpc": "2.0", "method": method, "params": params or {}})

    def initialize(self):
        reply = self.request(
            "initialize",
            {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "gate", "version": "0"}},
        )
        self.notify("notifications/initialized")
        return reply

    def call_tool(self, name, arguments=None):
        return self.request("tools/call", {"name": name, "arguments": arguments or {}})

    def close(self):
        with contextlib.suppress(OSError, ValueError):
            self.proc.stdin.close()
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=5)
        for stream in (self.proc.stdout, self.proc.stderr):
            if stream is not None:
                stream.close()

    def __enter__(self):
        # Guard against a hang: kill the process if a test wedges.
        self._timer = threading.Timer(60.0, self.proc.kill)
        self._timer.start()
        self.initialize()
        return self

    def __exit__(self, *exc):
        self._timer.cancel()
        self.close()
        return False


def make_root(payouts=PAYOUTS_CSV, bank=BANK_CSV):
    tmp = tempfile.TemporaryDirectory()
    root = Path(tmp.name).resolve()
    (root / "payouts.csv").write_text(payouts, encoding="utf-8")
    (root / "bank.csv").write_text(bank, encoding="utf-8")
    return tmp, root


def tool_text(reply):
    """The text of a tools/call reply's first content block."""
    return reply["result"]["content"][0]["text"]


def run_cli_proofs(root, out):
    env = dict(os.environ)
    env["QUARTER_INGEST_BIN"] = INGEST
    return subprocess.run(
        [
            sys.executable,
            "-I",
            str(QUARTER),
            "proofs",
            "payouts",
            str(root / "payouts.csv"),
            str(root / "bank.csv"),
            "--out",
            str(out),
        ],
        check=False,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(
    INGEST, "run scripts/fetch-engines.py first (CI does): the server runs only the pinned ingest release"
)
class Protocol(unittest.TestCase):
    def test_initialize_returns_a_protocol_version_and_names_the_server(self):
        tmp, root = make_root()
        self.addCleanup(tmp.cleanup)
        srv = MCPServer(root)
        try:
            init = srv.initialize()
        finally:
            srv.close()
        result = init["result"]
        self.assertIsInstance(result.get("protocolVersion"), str)
        self.assertTrue(result["protocolVersion"])
        self.assertIn("tools", result.get("capabilities", {}))
        self.assertEqual(result.get("serverInfo", {}).get("name"), "quarter")

    def test_tools_list_shows_every_read_only_tool(self):
        tmp, root = make_root()
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            reply = s.request("tools/list")
        tools = reply["result"]["tools"]
        names = {t["name"] for t in tools}
        self.assertEqual(
            names,
            {
                "list_files",
                "check_file",
                "read_file",
                "proofs_payouts",
                "proofs_gross_to_net",
                "proofs_webhooks",
                "proofs_recurring",
                "proofs_spend",
                "proofs_books_bank",
                "proofs_ap",
                "proofs_journal",
                "proofs_flux",
                "proofs_feed",
                "proofs_tie_out",
                "proofs_anomalies",
                "proofs_close",
                "proofs_1099",
                "proofs_schedule",
                "proofs_payroll",
                "proofs_aging",
                "proofs_ap_aging",
                "proofs_review",
                "proofs_after_close",
                "proofs_cash",
                "proofs_verify_pack",
                "guard_check",
                "receipts_verify",
                "watch_alerts",
            },
        )
        for t in tools:
            self.assertTrue(
                t.get("annotations", {}).get("readOnlyHint") is True,
                f"{t['name']} is missing readOnlyHint",
            )

    def test_tools_call_proofs_payouts_answers_every_payout(self):
        tmp, root = make_root()
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            reply = s.call_tool("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})
        self.assertNotEqual(reply["result"].get("isError"), True)
        payload = json.loads(tool_text(reply))
        self.assertIn("summary", payload)
        ids = [a["payout_id"] for a in payload["answers"]]
        self.assertEqual(ids, ["po_1ExampleLanded", "po_1ExampleLate", "po_1ExampleMissing"])


@unittest.skipUnless(
    INGEST, "run scripts/fetch-engines.py first (CI does): the server runs only the pinned ingest release"
)
class RootEscapes(unittest.TestCase):
    """A .. path, an absolute path and a symlink out of the root must each be refused, never served."""

    def _refuses(self, s, path):
        reply = s.call_tool("read_file", {"path": path})
        self.assertEqual(reply["result"].get("isError"), True, f"{path} was not refused")
        text = tool_text(reply)
        # The refusal is error text only, with no file content leaked through it.
        self.assertNotIn("root:", text)
        self.assertNotIn("/bin/", text)
        return text

    def test_dotdot_absolute_and_symlink_out_of_root_are_refused(self):
        tmp, root = make_root()
        self.addCleanup(tmp.cleanup)
        os.symlink("/etc/hostname", str(root / "escape.csv"))
        with MCPServer(root) as s:
            self._refuses(s, "../../../etc/passwd")
            self._refuses(s, "/etc/passwd")
            self._refuses(s, "escape.csv")


@unittest.skipUnless(
    INGEST, "run scripts/fetch-engines.py first (CI does): the server runs only the pinned ingest release"
)
class AgreesWithCLI(unittest.TestCase):
    def test_proofs_payouts_answers_match_quarter_proofs_payouts(self):
        tmp, root = make_root()
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            reply = s.call_tool("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})
        mcp_answers = {a["payout_id"]: a for a in answers_of(reply)}

        out = root / "cli_out"
        cli = run_cli_proofs(root, out)
        self.assertIn(cli.returncode, (0, 1), cli.stderr)
        with (out / "answers.csv").open(encoding="utf-8") as f:
            cli_rows = {r["payout_id"]: r for r in csv.DictReader(f)}

        self.assertEqual(set(mcp_answers), set(cli_rows))
        for pid, row in cli_rows.items():
            a = mcp_answers[pid]
            # The answer fields the spec pins, compared byte for byte.
            self.assertEqual(str(a["amount_minor"]), row["amount_minor"], pid)
            self.assertEqual(a["currency"], row["currency"], pid)
            self.assertEqual(a["expected_arrival"], row["expected_arrival"], pid)
            self.assertEqual(a["status"], row["status"], pid)
            self.assertEqual(a["payout_line"], row["payout_line"], pid)
            self.assertEqual(a["why"], row["why"], pid)
            bank = a["bank"]
            if bank is None:
                self.assertEqual(row["bank_where"], "", pid)
                self.assertEqual(row["bank_reference"], "", pid)
            else:
                self.assertEqual(bank["where"], row["bank_where"], pid)
                self.assertEqual(bank["reference"], row["bank_reference"], pid)
                self.assertEqual(str(bank["amount_minor"]), row["bank_amount_minor"], pid)


@unittest.skipUnless(
    INGEST, "run scripts/fetch-engines.py first (CI does): the server runs only the pinned ingest release"
)
class NoNames(unittest.TestCase):
    def test_no_customer_name_or_email_in_the_answer_or_listing_output(self):
        """The money answer and the folder listing never carry a customer name or email (spec gate: beyond the CLI)."""
        tmp, root = make_root(bank=BANK_WITH_NAME)
        self.addCleanup(tmp.cleanup)
        blob = io.StringIO()
        with MCPServer(root) as s:
            blob.write(tool_text(s.call_tool("list_files", {})))
            blob.write(tool_text(s.call_tool("check_file", {"path": "bank.csv"})))
            blob.write(tool_text(s.call_tool("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})))
        text = blob.getvalue()
        self.assertNotIn(PLANTED_NAME, text)
        self.assertNotIn(PLANTED_EMAIL, text)
        self.assertNotIn("Secretname", text)

    def test_read_file_masks_the_email_but_not_the_name(self):
        """The documented behaviour (0.3.2): read_file masks the email to its first character and leaves the name.
        Names are never masked; the email is on the display path. The first character of jo.secret@... is `j`."""
        tmp, root = make_root(bank=BANK_WITH_NAME)
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            text = tool_text(s.call_tool("read_file", {"path": "bank.csv"}))
        self.assertNotIn(PLANTED_EMAIL, text)
        self.assertIn("j***@example.com", text)
        self.assertIn(PLANTED_NAME, text)

    def test_read_file_description_does_not_overclaim(self):
        """The read_file tool description names exactly what is and is not masked, so it does not overclaim."""
        tmp, root = make_root()
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            tools = s.request("tools/list")["result"]["tools"]
        desc = next(t["description"] for t in tools if t["name"] == "read_file")
        self.assertIn("long digit runs, card numbers and email addresses are masked; names are not", desc)
        self.assertNotIn("Text is masked", desc)

    def test_read_file_does_mask_digit_runs(self):
        """What read_file's masking does cover: long digit runs in references, ids and free text are starred out."""
        tmp, root = make_root(payouts=ONE_PAYOUT_CSV, bank=BANK_WITH_DIGITS)
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            text = tool_text(s.call_tool("read_file", {"path": "bank.csv"}))
        self.assertNotIn(REF_RUN, text)
        self.assertNotIn(ACCT_RUN, text)
        self.assertIn("****", text)


@unittest.skipUnless(
    INGEST, "run scripts/fetch-engines.py first (CI does): the server runs only the pinned ingest release"
)
class Masking(unittest.TestCase):
    def test_proofs_payouts_masks_references_exactly_as_the_cli_does(self):
        tmp, root = make_root(payouts=ONE_PAYOUT_CSV, bank=BANK_WITH_DIGITS)
        self.addCleanup(tmp.cleanup)
        with MCPServer(root) as s:
            reply = s.call_tool("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})
        mcp_text = tool_text(reply)
        answers = answers_of(reply)
        self.assertEqual(len(answers), 1)
        mcp_ref = answers[0]["bank"]["reference"]

        out = root / "cli_out"
        cli = run_cli_proofs(root, out)
        self.assertIn(cli.returncode, (0, 1), cli.stderr)
        with (out / "answers.csv").open(encoding="utf-8") as f:
            cli_ref = next(csv.DictReader(f))["bank_reference"]

        # The masked reference is identical between the MCP tool and the CLI...
        self.assertEqual(mcp_ref, cli_ref)
        self.assertIn("*", mcp_ref)
        # ...and the raw digit runs appear nowhere in the MCP tool output.
        self.assertNotIn(REF_RUN, mcp_text)
        self.assertNotIn(ACCT_RUN, mcp_text)


if __name__ == "__main__":
    unittest.main()
