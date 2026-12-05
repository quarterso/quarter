# SPDX-License-Identifier: Apache-2.0
"""The gate for `quarter mcp`: the stdio protocol, byte-equal answers, confinement, no network and masking.

Runs against the real engines. QUARTER_INGEST_BIN and QUARTER_RECEIPT_BIN override the binaries; by default they are
target/debug/quarter-ingest and target/debug/quarter-receipt under the repository root.
"""

import io
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

ROOT = Path(__file__).resolve().parent.parent.parent
os.environ.setdefault("QUARTER_INGEST_BIN", str(ROOT / "target/debug/quarter-ingest"))
os.environ.setdefault("QUARTER_RECEIPT_BIN", str(ROOT / "target/debug/quarter-receipt"))

from quarter import mcp, proofs

VECTORS = ROOT / "crates/receipt/vectors"
VECTOR_KEY = "f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7"


def _sandbox() -> Path:
    folder = Path(tempfile.mkdtemp())
    shutil.copy(ROOT / "examples/flows/exports/payouts.csv", folder)
    shutil.copy(ROOT / "examples/flows/exports/bank.csv", folder)
    r = folder / "r"
    r.mkdir()
    shutil.copy(VECTORS / "receipts/1.json", r / "1.json")
    shutil.copy(VECTORS / "result.json", r / "result.json")
    shutil.copytree(VECTORS / "log", r / "log")
    return folder


class _Base(unittest.TestCase):
    def setUp(self):
        self.folder = _sandbox()
        self.server = mcp.Server(self.folder)
        self.addCleanup(self.server.close)
        self.addCleanup(lambda: shutil.rmtree(self.folder, ignore_errors=True))

    def ask(self, msg):
        return self.server.answer(msg)

    def call(self, name, args):
        return self.ask(
            {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}
        )["result"]


class Protocol(_Base):
    def test_initialize_capabilities_and_a_notification_gets_no_answer(self):
        a = self.ask({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": mcp.PROTOCOL}})
        self.assertEqual(a["result"]["capabilities"], {"tools": {}})
        self.assertEqual(a["result"]["serverInfo"]["name"], "quarter")
        self.assertIsNone(self.ask({"jsonrpc": "2.0", "method": "notifications/initialized"}))

    def test_tools_list_names_all_nine_read_only_tools(self):
        tools = self.ask({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})["result"]["tools"]
        names = [t["name"] for t in tools]
        self.assertEqual(
            names,
            [
                "list_files",
                "check_file",
                "read_file",
                "proofs_payouts",
                "receipts_verify",
                "proofs_gross_to_net",
                "proofs_webhooks",
                "guard_check",
                "watch_alerts",
            ],
        )
        for t in tools:
            self.assertTrue(t["annotations"]["readOnlyHint"], t["name"])
            self.assertFalse(t["annotations"]["openWorldHint"], t["name"])

    def test_unknown_method_and_unknown_tool(self):
        self.assertIn("error", self.ask({"jsonrpc": "2.0", "id": 9, "method": "nope"}))
        self.assertTrue(self.call("nope_tool", {})["isError"])


class Confinement(_Base):
    def test_a_path_outside_the_folder_is_refused(self):
        for path in ["../../etc/hosts", "/etc/hosts", "r/../../etc/passwd"]:
            self.assertTrue(self.call("read_file", {"path": path})["isError"], path)
            self.assertTrue(self.call("check_file", {"path": path})["isError"], path)
        out = self.call("proofs_payouts", {"payouts": "../payouts.csv", "bank": "bank.csv"})
        self.assertTrue(out["isError"])

    def test_a_symlink_that_leads_out_is_refused(self):
        link = self.folder / "escape.csv"
        try:
            link.symlink_to("/etc/hosts")
        except (OSError, NotImplementedError):
            self.skipTest("no symlinks here")
        self.assertTrue(self.call("read_file", {"path": "escape.csv"})["isError"])

    def test_nothing_is_written_into_the_shared_folder(self):
        before = sorted(p.name for p in self.folder.iterdir())
        self.call("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})
        self.assertEqual(sorted(p.name for p in self.folder.iterdir()), before)


class ByteEqual(_Base):
    def _ref_proofs(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "a"
            buf = io.StringIO()
            with redirect_stdout(buf):
                code = proofs.payouts([str(self.folder / "payouts.csv"), str(self.folder / "bank.csv"), "--out", str(out)])
            summary = "".join(ln for ln in buf.getvalue().splitlines(keepends=True) if not ln.startswith("Answers:"))
            answers = (out / "answers.csv").read_text(encoding="utf-8")
        return code, summary, answers

    def test_proofs_payouts_answer_equals_the_command_line_masked(self):
        res = self.call("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})
        sc = res["structuredContent"]
        code, summary, answers = self._ref_proofs()
        self.assertEqual(sc["exit"], code)
        self.assertEqual(sc["summary"], mcp.mask(summary))
        self.assertEqual(sc["answers_csv"], mcp.mask(answers))
        self.assertEqual(sc["exit"], 1)  # one late, one missing

    def test_read_file_equals_the_ingest_engines_own_answer(self):
        binary = os.environ["QUARTER_INGEST_BIN"]
        child = subprocess.Popen(
            [binary, "mcp", "--root", str(self.folder), "--ephemeral-key"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        try:
            child.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {}}) + "\n")
            child.stdin.flush()
            child.stdout.readline()
            req = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": "read_file", "arguments": {"path": "bank.csv"}}}
            child.stdin.write(json.dumps(req) + "\n")
            child.stdin.flush()
            engine = json.loads(child.stdout.readline())["result"]
        finally:
            child.stdin.close()
            child.stdout.close()
            child.terminate()
            child.wait(timeout=5)
        mine = self.call("read_file", {"path": "bank.csv"})
        self.assertEqual(mine["structuredContent"], engine["structuredContent"])

    def test_receipts_verify_accepts_the_committed_vector(self):
        res = self.call("receipts_verify", {"receipt": "r/1.json", "result": "r/result.json", "log": "r/log", "key": VECTOR_KEY})
        self.assertEqual(res["structuredContent"]["exit"], 0)


class NoNetwork(_Base):
    def test_tools_open_no_socket(self):
        real = socket.socket

        def blocked(*a, **k):
            raise AssertionError("a tool tried to open a network socket")

        socket.socket = blocked
        try:
            self.assertFalse(self.call("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})["isError"])
            self.assertFalse(self.call("list_files", {})["isError"])
            self.assertEqual(
                self.call("receipts_verify", {"receipt": "r/1.json", "result": "r/result.json", "log": "r/log", "key": VECTOR_KEY})[
                    "structuredContent"
                ]["exit"],
                0,
            )
        finally:
            socket.socket = real


class Pending(_Base):
    def test_unbundled_tools_answer_that_their_engine_has_not_landed(self):
        for name, args in [
            ("proofs_gross_to_net", {"payouts": "payouts.csv"}),
            ("proofs_webhooks", {"events": "payouts.csv"}),
            ("guard_check", {"path": "."}),
            ("watch_alerts", {}),
        ]:
            res = self.call(name, args)
            self.assertTrue(res["isError"], name)
            self.assertIn("not in this bundle yet", res["content"][0]["text"], name)


class Masking(unittest.TestCase):
    def test_card_account_and_email_are_masked_but_dates_and_small_amounts_are_not(self):
        self.assertEqual(mcp.mask("card 4111 1111 1111 1111 end"), "card ****1111 end")
        self.assertEqual(mcp.mask("card 4111111111111111 end"), "card ****1111 end")
        self.assertEqual(mcp.mask("acct 1234567890"), "acct ****7890")
        self.assertEqual(mcp.mask("to jo.doe@example.com now"), "to ****@example.com now")
        self.assertEqual(mcp.mask("on 2026-11-02 paid 310.40"), "on 2026-11-02 paid 310.40")
        self.assertEqual(mcp.mask("amount_minor 174860"), "amount_minor ****4860")


class ToolsLock(unittest.TestCase):
    def test_lock_pins_six_engines_and_the_verifier_accepts_its_shape(self):
        data = json.loads((ROOT / "tools.lock").read_text(encoding="utf-8"))
        self.assertEqual(
            set(data["tools"]), {"ingest", "proofs", "flows", "receipts", "guard", "watch"}
        )
        self.assertEqual(data["tools"]["ingest"]["version"], "0.3.2")
        self.assertEqual(data["tools"]["guard"]["version"], "0.3.0")
        self.assertNotIn("recurring", data["tools"])
        out = subprocess.run(
            [sys.executable, "-I", str(ROOT / "scripts/verify-toolslock.py")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(out.returncode, 0, out.stderr)

    def test_sha256_and_attestation_against_released_tags_is_not_verified_offline(self):
        data = json.loads((ROOT / "tools.lock").read_text(encoding="utf-8"))
        # Honest marker: the released-archive checks need network and are not done in this bundle.
        self.assertFalse(data["tools"]["ingest"]["attestation"]["verified"])
        self.skipTest("archive SHA-256 and attestation need network against the release tags; see tools.lock offline_note")


if __name__ == "__main__":
    unittest.main()
