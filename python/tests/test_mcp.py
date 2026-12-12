# SPDX-License-Identifier: Apache-2.0
"""The gate for `quarter-money mcp`: the stdio protocol, byte-equal answers against the released CLIs on their released
examples, a wrong-version engine refused (fail closed), confinement, no network at runtime, and masking.

Runs against the verified engines under engines/ (populated by scripts/fetch-engines.py). Set QUARTER_ENGINES to
point elsewhere. These tests do no network: they run the local engine binaries only.
"""

import csv
import io
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

ROOT = Path(__file__).resolve().parents[2]
os.environ.setdefault("QUARTER_ENGINES", str(ROOT / "engines"))

from quarter import mcp

ENG = Path(os.environ["QUARTER_ENGINES"])
ING = ENG / "ingest/quarter-ingest"
PROOFS = ENG / "proofs/python/bin/quarter-proofs"
GUARD = ENG / "guard/quarter-guard"
WATCH = ENG / "watch/quarter-watch.pyz"
RECEIPT = ENG / "receipts/quarter-receipt"

PROOFS_EX = ENG / "proofs/examples"
PROOFS_FX = ENG / "proofs/fixtures"
# The Proofs release carries the cash fixtures under python/tests; the hub reads them from the fetched engine.
CASH_S1 = ENG / "proofs/python/tests/fixtures/cash/s1-clean"
# Synthetic Xero General Ledger Detail workbooks and a daily BAI2 file, from the same place.
XERO_FX = ENG / "proofs/python/tests/fixtures/xero"
BAI2_DAY = ENG / "proofs/python/tests/fixtures/chain/s6-daily-bai2/bank/2026-11-02.bai"
BAI2_ACCOUNT = "7730012345"  # the file's own (invented) account number; read_file shows only its last four
GUARD_EX = ENG / "guard/examples/stripe-payout"
VECTORS = ROOT / "crates/receipt/vectors"
VECTOR_KEY = "f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7"
WATCH_FX = Path(__file__).resolve().parent / "fixtures/watch"
WEBHOOK_ASOF = "2026-11-30T12:00:05Z"


def _ingest_env():
    env = dict(os.environ)
    env["QUARTER_INGEST_BIN"] = str(ING)
    return env


def _sandbox() -> Path:
    f = Path(tempfile.mkdtemp()).resolve()  # macOS: /var is a link to /private/var
    shutil.copy(PROOFS_EX / "proofs/exports/payouts.csv", f / "payouts.csv")
    shutil.copy(PROOFS_EX / "proofs/exports/bank.csv", f / "bank.csv")
    (f / "g2n").mkdir()
    shutil.copy(PROOFS_FX / "processor/gross-to-net/payout-reconciliation.csv", f / "g2n/recon.csv")
    shutil.copy(PROOFS_FX / "processor/gross-to-net/payouts.csv", f / "g2n/payouts.csv")
    (f / "wh").mkdir()
    shutil.copy(PROOFS_FX / "events/stripe-events.jsonl", f / "wh/events.jsonl")
    shutil.copy(PROOFS_FX / "events/processed-events.csv", f / "wh/log.csv")
    (f / "books").mkdir()
    shutil.copy(PROOFS_EX / "flux/exports/books.csv", f / "books/gl.csv")
    (f / "rec").mkdir()
    shutil.copy(PROOFS_EX / "recurring/exports/statements-q1.csv", f / "rec/q1.csv")
    shutil.copy(PROOFS_EX / "recurring/exports/statements-q1-redownload.csv", f / "rec/q1b.csv")
    (f / "spend").mkdir()
    shutil.copy(PROOFS_FX / "personal/avery/card-signed.csv", f / "spend/card.csv")
    shutil.copy(PROOFS_FX / "personal/avery/checking-signed.csv", f / "spend/checking.csv")
    shutil.copy(PROOFS_EX / "spend/rules.toml", f / "spend/rules.toml")
    (f / "bb").mkdir()
    shutil.copy(PROOFS_EX / "books-bank/exports/books.csv", f / "bb/books.csv")
    shutil.copy(PROOFS_EX / "books-bank/exports/bank.csv", f / "bb/bank.csv")
    for name in (
        "feed",
        "tie-out",
        "anomalies",
        "close",
        "1099",
        "schedule",
        "payroll",
        "aging",
        "review",
        "after-close",
    ):
        shutil.copytree(PROOFS_EX / name / "exports", f / name)
    shutil.copytree(CASH_S1, f / "cash")
    (f / "xero").mkdir()
    for name in ("gl-one-sided-payment.xlsx", "gl-two-invoices-shared-tax-reference.xlsx"):
        shutil.copy(XERO_FX / name, f / "xero" / name)
    (f / "bai").mkdir()
    shutil.copy(BAI2_DAY, f / "bai/operating.bai")
    # Invented in the exports' own layouts (no vendor file): a payables ledger and aging, and a QuickBooks Online
    # general ledger with a Distribution account column, read with its Account List.
    for name in ("ap-aging", "accounts"):
        shutil.copytree(Path(__file__).resolve().parent / "fixtures" / name, f / name)
    (f / "ap").mkdir()
    shutil.copy(PROOFS_EX / "ap/exports/week-1.ach", f / "ap/week-1.ach")
    shutil.copy(PROOFS_EX / "ap/exports/week-2.ach", f / "ap/week-2.ach")
    (f / "code").mkdir()
    shutil.copy(GUARD_EX / "payout.py", f / "code/payout.py")
    shutil.copy(GUARD_EX / "payout_fixed.py", f / "code/payout_fixed.py")
    r = f / "r"
    r.mkdir()
    shutil.copy(VECTORS / "receipts/1.json", r / "1.json")
    shutil.copy(VECTORS / "result.json", r / "result.json")
    shutil.copytree(VECTORS / "log", r / "log")
    # A watch alerts folder, produced by two runs at a fixed clock (setup writes here; the tool only reads).
    w = f / "watch"
    shutil.copytree(WATCH_FX, w)
    (w / "exports").mkdir(exist_ok=True)
    (w / "out").mkdir(exist_ok=True)
    for bank, at in [("bank-missing.csv", "2026-11-09T06:00:00Z"), ("bank-all.csv", "2026-11-10T06:00:00Z")]:
        shutil.copy(w / bank, w / "exports/bank.csv")
        subprocess.run(
            [sys.executable, "-I", str(WATCH), "run", "pipeline.toml", "--at", at],
            cwd=w,
            env=_ingest_env(),
            capture_output=True,
            text=True,
            check=True,
        )
    return f


def _ref_proofs(sub, positional, flags):
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "a"
        done = subprocess.run(
            [sys.executable, "-I", str(PROOFS), sub, *positional, *flags, "--out", str(out)],
            env=_ingest_env(),
            capture_output=True,
            text=True,
            check=False,
        )
        summary = "".join(
            ln for ln in done.stdout.splitlines(keepends=True) if not ln.startswith(("Answers:", "Entries:"))
        )
        answers = (out / "answers.csv").read_text(encoding="utf-8") if (out / "answers.csv").exists() else ""
    return done.returncode, summary, answers


def _engines(engines_dir=ENG):
    return mcp.Engines(mcp._load_lock(), engines_dir, use_env=False)


@unittest.skipUnless(
    ING.exists(), "run scripts/fetch-engines.py first (CI does): these tests run the pinned release engines"
)
class _Base(unittest.TestCase):
    def setUp(self):
        self.folder = _sandbox()
        self.server = mcp.Server(self.folder, engines=_engines())
        self.addCleanup(self.server.close)
        self.addCleanup(lambda: shutil.rmtree(self.folder, ignore_errors=True))

    def call(self, name, args):
        return self.server.answer(
            {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}
        )["result"]

    def sc(self, name, args):
        res = self.call(name, args)
        self.assertFalse(res["isError"], f"{name}: {res}")
        return res["structuredContent"]


class Protocol(_Base):
    def test_initialize_and_a_notification_gets_no_answer(self):
        a = self.server.answer(
            {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": mcp.PROTOCOL}}
        )
        self.assertEqual(a["result"]["capabilities"], {"tools": {}})
        self.assertEqual(a["result"]["serverInfo"]["name"], "quarter")
        self.assertIsNone(self.server.answer({"jsonrpc": "2.0", "method": "notifications/initialized"}))

    def test_tools_list_names_all_twenty_four_read_only_tools(self):
        tools = self.server.answer({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})["result"]["tools"]
        self.assertEqual(
            [t["name"] for t in tools],
            [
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
            ],
        )
        for t in tools:
            self.assertTrue(t["annotations"]["readOnlyHint"], t["name"])
            self.assertFalse(t["annotations"]["openWorldHint"], t["name"])


class ByteEqual(_Base):
    def _assert_proofs(self, tool, args, sub, positional, flags):
        sc = self.sc(tool, args)
        code, summary, answers = _ref_proofs(sub, positional, flags)
        self.assertEqual(sc["exit"], code, tool)
        self.assertEqual(sc["summary"], mcp.mask(summary), tool)
        self.assertEqual(sc["answers_csv"], mcp.mask_csv(answers), tool)
        return sc

    def test_proofs_payouts(self):
        sc = self._assert_proofs(
            "proofs_payouts",
            {"payouts": "payouts.csv", "bank": "bank.csv"},
            "payouts",
            [str(self.folder / "payouts.csv"), str(self.folder / "bank.csv")],
            [],
        )
        self.assertEqual(sc["exit"], 1)

    def test_proofs_gross_to_net(self):
        sc = self._assert_proofs(
            "proofs_gross_to_net",
            {"reconciliation": "g2n/recon.csv", "payouts": "g2n/payouts.csv"},
            "gross-to-net",
            [str(self.folder / "g2n/recon.csv"), str(self.folder / "g2n/payouts.csv")],
            [],
        )
        self.assertEqual(sc["exit"], 1)

    def test_proofs_webhooks(self):
        self._assert_proofs(
            "proofs_webhooks",
            {"events": "wh/events.jsonl", "log": "wh/log.csv", "as_of": WEBHOOK_ASOF},
            "webhooks",
            [str(self.folder / "wh/events.jsonl"), str(self.folder / "wh/log.csv")],
            ["--as-of", WEBHOOK_ASOF],
        )

    def test_proofs_recurring(self):
        sc = self._assert_proofs(
            "proofs_recurring",
            {"files": ["rec/q1.csv", "rec/q1b.csv"]},
            "recurring",
            [str(self.folder / "rec/q1.csv"), str(self.folder / "rec/q1b.csv")],
            [],
        )
        self.assertEqual(sc["exit"], 1)

    def test_proofs_spend(self):
        sc = self._assert_proofs(
            "proofs_spend",
            {"files": ["spend/card.csv", "spend/checking.csv"], "rules": "spend/rules.toml", "month": "2026-11"},
            "spend",
            [str(self.folder / "spend/card.csv"), str(self.folder / "spend/checking.csv")],
            ["--rules", str(self.folder / "spend/rules.toml"), "--month", "2026-11"],
        )
        self.assertEqual(sc["exit"], 0)
        self.assertTrue(any(a["kind"] == "category" for a in sc["answers"]))

    def test_proofs_books_bank(self):
        sc = self._assert_proofs(
            "proofs_books_bank",
            {"books": "bb/books.csv", "bank": ["bb/bank.csv"], "account": "Operating Checking"},
            "books-bank",
            [str(self.folder / "bb/books.csv"), str(self.folder / "bb/bank.csv")],
            ["--account", "Operating Checking"],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertEqual(sorted({a["kind"] for a in sc["answers"]}), ["bank_only", "books_only", "matched"])

    def test_proofs_books_bank_without_an_account_lists_the_ledger_accounts(self):
        reply = self.call("proofs_books_bank", {"books": "bb/books.csv", "bank": ["bb/bank.csv"]})
        self.assertTrue(reply["isError"])
        self.assertIn("Operating Checking", reply["content"][0]["text"])

    def test_proofs_ap(self):
        sc = self._assert_proofs(
            "proofs_ap",
            {"files": ["ap/week-1.ach", "ap/week-2.ach"]},
            "ap",
            [str(self.folder / "ap/week-1.ach"), str(self.folder / "ap/week-2.ach")],
            [],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertEqual(sorted(a["kind"] for a in sc["answers"] if a["kind"] != "paid"), ["bank_changed", "duplicate"])

    def test_proofs_flux(self):
        sc = self._assert_proofs(
            "proofs_flux",
            {"books": ["books/gl.csv"], "pct": 5, "min": 100},
            "flux",
            [str(self.folder / "books/gl.csv")],
            ["--pct", "5", "--min", "100"],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertIn("2026-11 against 2026-10", sc["summary"])
        with self.assertRaises(mcp.Refused):
            self.server.proofs_flux({"books": []})
        for bad in (
            {"month": "--out=/x"},
            {"month": "2026-13"},
            {"against": "2026-1"},
            {"pct": True},
            {"pct": float("nan")},
            {"min": float("inf")},
            {"min": -1},
            {"pct": "10"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_flux({"books": ["books/gl.csv"], **bad})

    def test_proofs_flux_top(self):
        sc = self._assert_proofs(
            "proofs_flux",
            {"books": ["books/gl.csv"], "top": 2},
            "flux",
            [str(self.folder / "books/gl.csv")],
            ["--top", "2"],
        )
        self.assertIn("exit", sc)
        for bad in (51, -1, True, 2.0, "2"):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_flux({"books": ["books/gl.csv"], "top": bad})

    def test_proofs_feed(self):
        sc = self._assert_proofs(
            "proofs_feed",
            {"books": "feed/books.csv", "bank": ["feed/bank.csv"], "account": "Operating Checking", "gap": 3},
            "feed",
            [str(self.folder / "feed/books.csv"), str(self.folder / "feed/bank.csv")],
            ["--account", "Operating Checking", "--gap", "3"],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertEqual(sorted({a["kind"] for a in sc["answers"]}), ["bank_only", "duplicate", "gap"])
        with self.assertRaises(mcp.Refused):
            self.server.proofs_feed({"books": "feed/books.csv", "bank": []})
        for bad in (
            {"account": "--out=/x"},
            {"account": ""},
            {"account": 7},
            {"days": 400},
            {"gap": True},
            {"gap": "3"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_feed({"books": "feed/books.csv", "bank": ["feed/bank.csv"], **bad})

    def test_proofs_tie_out(self):
        sc = self._assert_proofs(
            "proofs_tie_out",
            {"books": ["tie-out/books.csv"], "trial_balance": "tie-out/trial-balance.csv"},
            "tie-out",
            [str(self.folder / "tie-out/books.csv")],
            ["--trial-balance", str(self.folder / "tie-out/trial-balance.csv")],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertIn("differs", {a["kind"] for a in sc["answers"]})
        with self.assertRaises(mcp.Refused):
            self.server.proofs_tie_out({"books": [], "trial_balance": "tie-out/trial-balance.csv"})
        with self.assertRaises(mcp.Refused):
            self.server.proofs_tie_out({"books": ["tie-out/books.csv"], "trial_balance": "../outside.csv"})

    def test_proofs_anomalies(self):
        sc = self._assert_proofs(
            "proofs_anomalies",
            {"books": ["anomalies/books.csv"], "limit": 5000},
            "anomalies",
            [str(self.folder / "anomalies/books.csv")],
            ["--limit", "5000"],
        )
        self.assertEqual(sc["exit"], 1)
        with self.assertRaises(mcp.Refused):
            self.server.proofs_anomalies({"books": []})
        for bad in ({"limit": float("nan")}, {"round": -1}, {"rare": 1.5}, {"days": True}, {"rare_min": "500"}):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_anomalies({"books": ["anomalies/books.csv"], **bad})

    def test_proofs_close_gives_the_index_and_writes_nothing_in_the_folder(self):
        before = sorted(p.name for p in (self.folder / "close").iterdir())
        sc = self.sc("proofs_close", {"folder": "close", "month": "2026-11", "account": "Operating Checking"})
        self.assertEqual(sc["exit"], 1)
        self.assertTrue(sc["summary"].startswith("Close pack for 2026-11: 0 check(s) clear, 4 to review, 3 not run."))
        self.assertNotIn("Pack:", sc["summary"])
        states = {c["check"]: (c["blocking"], c["state"]) for c in sc["index"]["checks"]}
        self.assertEqual(states["tie-out"], (True, "review"))
        self.assertEqual(states["feed"], (True, "review"))
        self.assertEqual(states["flux"], (False, "not_run"))
        self.assertEqual(sorted(p.name for p in (self.folder / "close").iterdir()), before)
        self.assertEqual(sorted(p.name for p in self.folder.iterdir() if p.name.startswith("close")), ["close"])
        for bad in ({"month": "2026-13"}, {"month": "--out=/x"}, {"month": None}, {"account": "-x"}, {"days": -1}):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_close({"folder": "close", "month": "2026-11", **bad})
        with self.assertRaises(mcp.Refused):
            self.server.proofs_close({"folder": "../elsewhere", "month": "2026-11"})

    def test_proofs_1099(self):
        books, w9 = str(self.folder / "1099/books.csv"), str(self.folder / "1099/w9.csv")
        sc = self._assert_proofs(
            "proofs_1099",
            {"books": ["1099/books.csv"], "year": "2026", "threshold": 600, "w9": "1099/w9.csv"},
            "1099",
            [books],
            ["--year", "2026", "--threshold", "600", "--w9", w9],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertEqual([a["kind"] for a in sc["answers"]], ["no_w9", "over", "under", "card_only"])
        carded = self._assert_proofs(
            "proofs_1099",
            {"books": ["1099/books.csv"], "year": "2026", "threshold": 600, "card_accounts": ["Operating Checking"]},
            "1099",
            [books],
            ["--year", "2026", "--threshold", "600", "--card-account", "Operating Checking"],
        )
        self.assertEqual({a["kind"] for a in carded["answers"]}, {"card_only"})
        ok = {"books": ["1099/books.csv"], "year": "2026", "threshold": 600}
        for bad in (
            {"books": []},
            {"year": "26"},
            {"year": 2026},
            {"year": "--out"},
            {"threshold": 0},
            {"threshold": True},
            {"threshold": float("nan")},
            {"threshold": "600"},
            {"w9": "../outside.csv"},
            {"card_accounts": ["--out=/x"]},
            {"card_accounts": "Checking"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_1099({**ok, **bad})

    def test_proofs_schedule(self):
        sc = self._assert_proofs(
            "proofs_schedule",
            {"books": ["schedule/books.csv"], "schedule": "schedule/schedule.csv", "as_of": "2026-11-30"},
            "schedule",
            [str(self.folder / "schedule/books.csv")],
            ["--schedule", str(self.folder / "schedule/schedule.csv"), "--as-of", "2026-11-30"],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertEqual([a["kind"] for a in sc["answers"]], ["wrong_side", "differs", "not_in_ledger", "tied", "tied"])
        ok = {"books": ["schedule/books.csv"], "schedule": "schedule/schedule.csv", "as_of": "2026-11-30"}
        for bad in (
            {"books": []},
            {"as_of": "2026-11"},
            {"as_of": "--out=/x"},
            {"as_of": 20261130},
            {"schedule": "../outside.csv"},
            {"schedule": None},
            {"opening": "../tb.csv"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_schedule({**ok, **bad})

    def test_proofs_schedule_refuses_a_schedule_with_no_side_as_the_command_line_does(self):
        (self.folder / "schedule/bare.csv").write_text("account,amount\nPrepaid Insurance,1000.00\n")
        (self.folder / "schedule/blank.csv").write_text(
            "account,type,amount\nPrepaid Insurance,prepaid,1000.00\nAccrued Expenses,,4050.00\n"
        )
        for name, said in (("bare.csv", "add a `side` column"), ("blank.csv", "blank.csv line 3: no side")):
            args = {"books": ["schedule/books.csv"], "schedule": f"schedule/{name}", "as_of": "2026-11-30"}
            with self.assertRaises(mcp.Refused) as caught:
                self.server.proofs_schedule(args)
            self.assertIn(said, str(caught.exception))
            code, _, answers = _ref_proofs(
                "schedule",
                [str(self.folder / "schedule/books.csv")],
                ["--schedule", str(self.folder / f"schedule/{name}"), "--as-of", "2026-11-30"],
            )
            self.assertEqual((code, answers), (2, ""))
            res = self.call("proofs_schedule", args)
            self.assertTrue(res["isError"])
            self.assertNotIn("structuredContent", res)

    def _payroll(self):
        return {
            "books": ["payroll/books.csv"],
            "register": "payroll/register.csv",
            "map": "payroll/map.csv",
            "from": "2026-11-01",
            "to": "2026-11-30",
        }

    def _payroll_flags(self, register="register.csv", mapping="map.csv"):
        return [
            "--register",
            str(self.folder / "payroll" / register),
            "--map",
            str(self.folder / "payroll" / mapping),
            "--from",
            "2026-11-01",
            "--to",
            "2026-11-30",
        ]

    def test_proofs_payroll(self):
        books = [str(self.folder / "payroll/books.csv")]
        sc = self._assert_proofs("proofs_payroll", self._payroll(), "payroll", books, self._payroll_flags())
        self.assertEqual(sc["exit"], 1)
        self.assertEqual(
            {a["component"]: a["kind"] for a in sc["answers"]},
            {"employer_taxes": "differs", "gross": "differs", "employee_taxes": "tied", "net": "tied"},
        )
        by_end = self._assert_proofs(
            "proofs_payroll",
            {**self._payroll(), "by": "period_end"},
            "payroll",
            books,
            [*self._payroll_flags(), "--by", "period_end"],
        )
        self.assertIn("by period end", by_end["summary"])
        for bad in (
            {"books": []},
            {"from": "2026-11"},
            {"to": "--out=/x"},
            {"by": "week"},
            {"register": "../outside.csv"},
            {"map": None},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_payroll({**self._payroll(), **bad})

    def test_proofs_payroll_refuses_what_the_command_line_refuses(self):
        folder = self.folder / "payroll"
        head = "pay_date,period_end,gross,employee_taxes,employer_taxes,net\n"
        (folder / "blank.csv").write_text(head + "11/13/2026,11/08/2026,,2200.00,765.00,7800.00\n")
        (folder / "fine.csv").write_text(head + "11/13/2026,11/08/2026,10000.004,2200.00,765.00,7800.00\n")
        (folder / "waived.csv").write_text("component,account,side,other_side\ngross,Wages Expense,debit,payments\n")
        cases = (
            ("blank.csv", "map.csv", "the gross amount is blank"),
            ("fine.csv", "map.csv", "has more than 2 decimal(s)"),
            ("register.csv", "waived.csv", "an expense is never waived"),
        )
        for register, mapping, said in cases:
            args = {**self._payroll(), "register": f"payroll/{register}", "map": f"payroll/{mapping}"}
            with self.assertRaises(mcp.Refused) as caught:
                self.server.proofs_payroll(args)
            self.assertIn(said, str(caught.exception))
            code, _, answers = _ref_proofs(
                "payroll", [str(folder / "books.csv")], self._payroll_flags(register, mapping)
            )
            self.assertEqual((code, answers), (2, ""))
            res = self.call("proofs_payroll", args)
            self.assertTrue(res["isError"])
            self.assertNotIn("structuredContent", res)

    AR = "Accounts Receivable (A/R)"

    def _aging(self, aging="aging.csv", account=AR):
        return {"books": ["aging/books.csv"], "aging": f"aging/{aging}", "account": account}

    def _aging_flags(self, aging="aging.csv", account=AR):
        return ["--aging", str(self.folder / "aging" / aging), "--account", account]

    def test_proofs_aging(self):
        books = [str(self.folder / "aging/books.csv")]
        sc = self._assert_proofs("proofs_aging", self._aging(), "aging", books, self._aging_flags())
        self.assertEqual(sc["exit"], 1)
        kinds = [a["kind"] for a in sc["answers"]]
        self.assertEqual(kinds[0], "total_offset")
        self.assertNotIn("total_tied", kinds)
        self.assertNotIn("tied", kinds)
        total = sc["answers"][0]
        self.assertEqual((total["aging_minor"], total["ledger_minor"]), (240000, 240000))
        self.assertEqual((total["over_minor"], total["under_minor"]), (60000, 60000))
        self.assertIn("\nDoes not tie: USD total", sc["summary"])
        for bad in (
            {"books": []},
            {"aging": None},
            {"aging": "../outside.csv"},
            {"account": None},
            {"account": ""},
            {"account": 12},
            {"account": "--out=/x"},
            {"opening": "../tb.csv"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_aging({**self._aging(), **bad})

    def test_proofs_aging_refuses_what_the_command_line_refuses(self):
        folder = self.folder / "aging"
        text = (folder / "aging.csv").read_bytes().decode("utf-8")  # as written, with its CRLF line ends
        dated = '"As of Nov 30, 2026",,,,,,\r\n'
        self.assertEqual(text.count(dated), 1)
        (folder / "noday.csv").write_text(text.replace(dated, ""), encoding="utf-8", newline="")

        def cli(aging, account):
            return subprocess.run(
                [
                    sys.executable,
                    "-I",
                    str(PROOFS),
                    "aging",
                    str(folder / "books.csv"),
                    *self._aging_flags(aging, account),
                    "--out",
                    str(self.folder / "cli-out"),
                ],
                env=_ingest_env(),
                capture_output=True,
                text=True,
                check=False,
            )

        # An aging with no as-of day: the tool says exactly what the command line says. Proofs 0.3.18 passes on
        # Quarter Ingest's own reason for a books file it refuses: the report does not say the day it stands at.
        done = cli("noday.csv", self.AR)
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("noday.csv: refusing this CSV file: the report does not say the day it stands at", done.stderr)
        with self.assertRaises(mcp.Refused) as caught:
            self.server.proofs_aging(self._aging("noday.csv"))
        self.assertEqual(str(caught.exception), done.stderr.strip())
        res = self.call("proofs_aging", self._aging("noday.csv"))
        self.assertTrue(res["isError"])
        self.assertNotIn("structuredContent", res)
        # An account name that starts with a dash: the command line takes it for an option and refuses it; the tool
        # refuses it before it reaches the command line, so it can never pass as a flag.
        done = cli("aging.csv", "-Receivable")
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("argument --account: expected one argument", done.stderr)
        with self.assertRaises(mcp.Refused) as caught:
            self.server.proofs_aging(self._aging(account="-Receivable"))
        self.assertIn("must be a name, and not start with a dash", str(caught.exception))
        res = self.call("proofs_aging", self._aging(account="-Receivable"))
        self.assertTrue(res["isError"])
        self.assertNotIn("structuredContent", res)
        self.assertFalse((self.folder / "cli-out").exists())

    AP = "Accounts Payable (A/P)"

    def _ap(self, aging="aging.csv", account=AP):
        return {"books": ["ap-aging/books.csv"], "aging": f"ap-aging/{aging}", "account": account}

    def _ap_flags(self, aging="aging.csv", account=AP):
        return ["--aging", str(self.folder / "ap-aging" / aging), "--account", account]

    def _cli(self, *args):
        return subprocess.run(
            [sys.executable, "-I", str(PROOFS), *[str(a) for a in args], "--out", str(self.folder / "cli-out")],
            env=_ingest_env(),
            capture_output=True,
            text=True,
            check=False,
        )

    def _same_refusal(self, tool, args, done):
        """The tool refuses with exactly the command line's words, and answers nothing."""
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        with self.assertRaises(mcp.Refused) as caught:
            getattr(self.server, tool)(args)
        self.assertEqual(str(caught.exception), done.stderr.strip())
        res = self.call(tool, args)
        self.assertTrue(res["isError"])
        self.assertNotIn("structuredContent", res)

    def test_proofs_ap_aging(self):
        books = [str(self.folder / "ap-aging/books.csv")]
        sc = self._assert_proofs("proofs_ap_aging", self._ap(), "ap-aging", books, self._ap_flags())
        self.assertEqual(sc["exit"], 0)
        total = sc["answers"][0]
        self.assertEqual((total["kind"], total["ledger_side"], total["aging_minor"]), ("total_tied", "credit", 71010))
        glen = next(a for a in sc["answers"] if a["vendor"] == "Glen Paper Co.")
        # A vendor's debit balance stays on its own row.
        self.assertEqual((glen["kind"], glen["aging_minor"], glen["ledger_side"]), ("tied", -2500, "debit"))
        for bad in (
            {"books": []},
            {"aging": None},
            {"aging": "../outside.csv"},
            {"account": None},
            {"account": "--out=/x"},
            {"opening": "../tb.csv"},
            {"accounts": "../list.csv"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_ap_aging({**self._ap(), **bad})

    def test_proofs_ap_aging_refuses_what_the_command_line_refuses(self):
        # A receivables aging given as payables: the command line's own words, word for word.
        shutil.copy(self.folder / "aging/aging.csv", self.folder / "ap-aging/receivables.csv")
        done = self._cli("ap-aging", self.folder / "ap-aging/books.csv", *self._ap_flags("receivables.csv"))
        self.assertIn("not a payables aging summary", done.stderr)
        self._same_refusal("proofs_ap_aging", self._ap("receivables.csv"), done)
        self.assertFalse((self.folder / "cli-out").exists())

    def test_proofs_review(self):
        tb = str(self.folder / "review/trial-balance.csv")
        args = {
            "trial_balance": "review/trial-balance.csv",
            "suspense": ["Clearing"],
            "opening": ["Prior Owner Equity"],
        }
        flags = ["--suspense", "Clearing", "--opening", "Prior Owner Equity"]
        self._assert_proofs("proofs_review", args, "review", [tb], flags)
        self._assert_proofs("proofs_review", {"trial_balance": "review/trial-balance.csv"}, "review", [tb], [])
        for bad in (
            {"trial_balance": None},
            {"trial_balance": "../tb.csv"},
            {"suspense": "Clearing"},
            {"undeposited": ["-x"]},
            {"opening": [""]},
            {"opening": [12]},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_review({"trial_balance": "review/trial-balance.csv", **bad})

    def test_proofs_review_refuses_what_the_command_line_refuses(self):
        # A general ledger is not a trial balance: refused in the command line's words.
        done = self._cli("review", self.folder / "aging/books.csv")
        self._same_refusal("proofs_review", {"trial_balance": "aging/books.csv"}, done)

    def test_proofs_after_close(self):
        closed = str(self.folder / "after-close/closed.csv")
        later = str(self.folder / "after-close/later.csv")
        args = {"closed": "after-close/closed.csv", "later": "after-close/later.csv"}
        sc = self._assert_proofs("proofs_after_close", args, "after-close", [closed, later], [])
        self.assertEqual(sc["exit"], 1)
        kinds = [a["kind"] for a in sc["answers"]]
        self.assertEqual([k for k in kinds if k != "same"], ["changed", "changed", "new", "new", "gone"])
        self.assertIn("same basis (accrual or cash)", sc["summary"])
        for bad in (
            {"closed": None},
            {"later": None},
            {"closed": "../tb.csv"},
            {"later": "../tb.csv"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_after_close({**args, **bad})

    def test_proofs_after_close_refuses_what_the_command_line_refuses(self):
        # The same file twice: refused in the command line's words, word for word.
        tb = self.folder / "after-close/closed.csv"
        done = self._cli("after-close", tb, tb)
        self.assertIn("the same export", done.stderr)
        self._same_refusal(
            "proofs_after_close", {"closed": "after-close/closed.csv", "later": "after-close/closed.csv"}, done
        )

    def _cash_args(self):
        return {
            "books": ["cash/books.csv"],
            "bank": ["cash/bank.csv"],
            "account": "Operating Checking",
            "from": "2026-10",
            "to": "2026-12",
            "opening": "1000.00",
            "map": "cash/map.csv",
            "classify": "cash/classify.toml",
            "tax": "cash/tax.csv",
        }

    def test_proofs_cash(self):
        d = self.folder / "cash"
        flags = [
            "--bank",
            str(d / "bank.csv"),
            "--account",
            "Operating Checking",
            "--from",
            "2026-10",
            "--to",
            "2026-12",
            "--opening=1000.00",
            "--map",
            str(d / "map.csv"),
            "--classify",
            str(d / "classify.toml"),
            "--tax",
            str(d / "tax.csv"),
        ]
        sc = self._assert_proofs("proofs_cash", self._cash_args(), "cash", [str(d / "books.csv")], flags)
        self.assertEqual(sc["exit"], 1)
        with open(CASH_S1 / "answer-key.csv", newline="", encoding="utf-8") as f:
            key = list(csv.DictReader(f))
        rows = list(csv.DictReader(io.StringIO(sc["answers_csv"])))
        self.assertEqual(rows, key)
        for bad in (
            {"books": []},
            {"bank": []},
            {"account": None},
            {"account": "--out=/x"},
            {"from": "2026-13"},
            {"to": None},
            {"opening": "a lot"},
            {"fiscal_year_end": "13"},
            {"tax": "../tax.csv"},
        ):
            with self.assertRaises(mcp.Refused, msg=bad):
                self.server.proofs_cash({**self._cash_args(), **bad})

    def _list(self):
        return {"books": ["accounts/gl.csv"], "trial_balance": "accounts/tb.csv"}

    def test_a_ledger_tool_reads_the_current_quickbooks_ledger_with_accounts(self):
        flags = ["--trial-balance", str(self.folder / "accounts/tb.csv")]
        flags += ["--accounts", str(self.folder / "accounts/account-list.csv")]
        sc = self._assert_proofs(
            "proofs_tie_out",
            {**self._list(), "accounts": "accounts/account-list.csv"},
            "tie-out",
            [str(self.folder / "accounts/gl.csv")],
            flags,
        )
        self.assertEqual(sc["exit"], 0)
        self.assertIn("3 account(s) tie", sc["summary"])
        with self.assertRaises(mcp.Refused):
            self.server.proofs_tie_out({**self._list(), "accounts": "../account-list.csv"})

    def test_without_accounts_the_ledger_is_refused_in_ingests_words(self):
        done = self._cli("tie-out", self.folder / "accounts/gl.csv", "--trial-balance", self.folder / "accounts/tb.csv")
        self.assertIn("import the account list first", done.stderr)
        self._same_refusal("proofs_tie_out", self._list(), done)

    def test_every_ledger_tool_takes_accounts_and_no_other_does(self):
        tools = {t["name"]: t["inputSchema"]["properties"] for t in mcp._OTHER_TOOLS}
        takes = {n for n, props in tools.items() if "accounts" in props and n != "proofs_journal"}
        self.assertEqual(takes, set(mcp._LEDGER_TOOLS))

    def test_proofs_verify_pack_says_whole_then_names_what_changed(self):
        pack = self.folder / "pack"
        done = subprocess.run(
            [
                sys.executable,
                "-I",
                str(PROOFS),
                "close",
                str(self.folder / "close"),
                "--month",
                "2026-11",
                "--out",
                str(pack),
            ],
            env=_ingest_env(),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(done.returncode, 1, done.stderr)
        sc = self.sc("proofs_verify_pack", {"pack": "pack"})
        self.assertEqual((sc["exit"], sc["result"]["whole"], sc["result"]["problems"]), (0, True, []))
        with (pack / "tie-out" / "answers.csv").open("a") as fh:
            fh.write("x")
        (pack / "seal.json").write_text((pack / "seal.json").read_text().replace('"ready":false', '"ready":true'))
        sc = self.sc("proofs_verify_pack", {"pack": "pack"})
        self.assertEqual((sc["exit"], sc["result"]["whole"]), (1, False))
        self.assertIn("tie-out/answers.csv: changed since the pack was made", sc["result"]["problems"])
        self.assertIn("seal.json states another month, verdict or count than index.json", sc["result"]["problems"])
        with self.assertRaises(mcp.Refused):
            self.server.proofs_verify_pack({"pack": "../outside"})
        with self.assertRaises(mcp.Refused):
            self.server.proofs_verify_pack({"pack": "nowhere"})

    def test_proofs_journal(self):
        sc = self._assert_proofs(
            "proofs_journal",
            {
                "reconciliation": "g2n/recon.csv",
                "payouts": "g2n/payouts.csv",
                "accounts": {"bank": "Operating Checking"},
            },
            "journal",
            [str(self.folder / "g2n/recon.csv"), str(self.folder / "g2n/payouts.csv")],
            ["--account", "bank=Operating Checking"],
        )
        self.assertEqual(sc["exit"], 1)
        self.assertNotIn("Entries:", sc["summary"])
        first = sc["journal"][0]
        self.assertEqual((first["account"], first["debit"]), ("Operating Checking", "361.53"))
        self.assertEqual({a["status"] for a in sc["answers"]}, {"journaled", "not_journaled"})

    def test_journal_amounts_are_never_masked(self):
        self.assertEqual(
            mcp._mask_value({"debit": "1250000.00", "credit": "120000"}), {"debit": "1250000.00", "credit": "120000"}
        )
        self.assertEqual(mcp.mask("payout 1234567890"), "payout ****7890")

    def test_guard_check(self):
        sc = self.sc("guard_check", {"paths": ["code/payout.py"]})
        ref = subprocess.run(
            [str(GUARD), "check", str(self.folder / "code/payout.py")], capture_output=True, text=True, check=False
        )
        self.assertEqual(sc["exit"], ref.returncode)
        self.assertEqual(sc["stdout"], mcp.mask(ref.stdout))
        self.assertIn("C1", sc["stdout"])

    def test_receipts_verify(self):
        sc = self.sc(
            "receipts_verify", {"receipt": "r/1.json", "result": "r/result.json", "log": "r/log", "key": VECTOR_KEY}
        )
        ref = subprocess.run(
            [
                str(RECEIPT),
                "verify",
                str(self.folder / "r/1.json"),
                "--result",
                str(self.folder / "r/result.json"),
                "--log",
                str(self.folder / "r/log"),
                "--key",
                VECTOR_KEY,
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(sc["exit"], 0)
        self.assertEqual(sc["stdout"], mcp.mask(ref.stdout))

    def test_watch_alerts(self):
        sc = self.sc("watch_alerts", {"folder": "watch"})
        ref = subprocess.run(
            [sys.executable, "-I", str(WATCH), "alerts", str(self.folder / "watch")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(sc["stdout"], mcp.mask(ref.stdout))
        self.assertIn("payouts-missing", sc["stdout"])
        verify = self.sc("watch_alerts", {"folder": "watch", "verify": True})
        self.assertIn("chain intact", verify["stdout"])

    def _engine_read_file(self, path):
        """The ingest engine's own read_file answer, from its own MCP server on the same folder."""
        child = subprocess.Popen(
            [str(ING), "mcp", "--root", str(self.folder), "--ephemeral-key"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        try:
            child.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {}}) + "\n")
            child.stdin.flush()
            child.stdout.readline()
            req = {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "read_file", "arguments": {"path": path}},
            }
            child.stdin.write(json.dumps(req) + "\n")
            child.stdin.flush()
            return json.loads(child.stdout.readline())["result"]
        finally:
            child.stdin.close()
            child.stdout.close()
            child.terminate()
            child.wait(timeout=5)

    def test_read_file_equals_the_ingest_engines_own_answer(self):
        engine = self._engine_read_file("bank.csv")
        mine = self.call("read_file", {"path": "bank.csv"})
        self.assertEqual(mine["structuredContent"], engine["structuredContent"])

    def _head(self, path):
        """read_file through `quarter-money mcp`: the head is the engine's own, unchanged, and the text says the same."""
        mine = self.call("read_file", {"path": path})
        self.assertFalse(mine["isError"], mine)
        self.assertEqual(mine, self._engine_read_file(path))
        self.assertEqual(json.loads(mine["content"][0]["text"]), mine["structuredContent"])
        self.assertIn("records", mine["structuredContent"])  # the head sits beside the records
        return mine["structuredContent"]["head"]

    def test_read_file_carries_the_one_sided_head(self):
        head = self._head("xero/gl-one-sided-payment.xlsx")
        self.assertEqual(head["format"], "xero-general-ledger-detail")
        self.assertEqual(len(head["one_sided"]), 1)
        one = head["one_sided"][0]
        self.assertEqual(one["rows"], [8])
        self.assertEqual(one["note"], "the other side of this transaction is not in the file")
        self.assertEqual(one["account"], "Checking Account")
        self.assertEqual(head["merged"], [])
        self.assertTrue(all("totals not stated" in a["says"] for a in head["accounts"]))

    def test_read_file_carries_the_merged_head(self):
        head = self._head("xero/gl-two-invoices-shared-tax-reference.xlsx")
        self.assertEqual(head["one_sided"], [])
        self.assertEqual(len(head["merged"]), 1)
        merged = head["merged"][0]
        self.assertEqual(merged["rows"], [8, 9, 16, 17, 24, 25])
        self.assertEqual(merged["source"], "Receivable Invoice")
        self.assertIn("note", merged)

    def test_read_file_carries_a_bank_files_statements_masked(self):
        self.assertIn(BAI2_ACCOUNT, (self.folder / "bai/operating.bai").read_text(encoding="utf-8"))
        head = self._head("bai/operating.bai")
        self.assertEqual(len(head["statements"]), 1)
        st = head["statements"][0]
        self.assertEqual(st["account"], "****" + BAI2_ACCOUNT[-4:])
        self.assertEqual(st["currency"], "USD")
        self.assertEqual((st["opening_minor"], st["closing_minor"]), (500000, 500000))
        self.assertEqual((st["coverage"]["from"], st["coverage"]["through"]), ("2026-11-02", "2026-11-02"))
        self.assertNotIn(BAI2_ACCOUNT, json.dumps(head))
        self.assertNotIn(BAI2_ACCOUNT[:-4], json.dumps(head))


class FailClosed(_Base):
    def _fake_engines(self, swaps):
        """A copy of the real engines dir with some entries overwritten by a wrong-sha stand-in binary."""
        fake = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: shutil.rmtree(fake, ignore_errors=True))
        for name, rel in [
            ("ingest", "ingest/quarter-ingest"),
            ("receipts", "receipts/quarter-receipt"),
            ("guard", "guard/quarter-guard"),
            ("watch", "watch/quarter-watch.pyz"),
            ("proofs", "proofs"),
        ]:
            src = ENG / rel
            dst = fake / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            if src.is_dir():
                shutil.copytree(src, dst)
            else:
                shutil.copy(src, dst)
        for rel in swaps:  # overwrite with the ingest binary: a real, attested binary but the wrong one here
            (fake / rel).write_bytes((ENG / "ingest/quarter-ingest").read_bytes())
        return mcp.Engines(mcp._load_lock(), fake, use_env=False)

    def test_a_wrong_version_ingest_is_refused(self):
        server = mcp.Server(self.folder, engines=self._fake_engines(["ingest/quarter-ingest"]))
        self.addCleanup(server.close)
        # a 0.3.0-style ingest copied over the pinned entry would differ; here we overwrite ingest with a copy of
        # itself plus a trailing byte to force a different sha
        fake_bin = server.engines.dir / "ingest/quarter-ingest"
        fake_bin.write_bytes(fake_bin.read_bytes() + b"\x00")
        res = server.answer(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "read_file", "arguments": {"path": "bank.csv"}},
            }
        )["result"]
        self.assertTrue(res["isError"])
        self.assertIn("does not match tools.lock", res["content"][0]["text"])

    def test_a_swapped_guard_binary_is_refused(self):
        engines = self._fake_engines(["guard/quarter-guard"])  # guard entry is now the ingest binary: wrong sha
        server = mcp.Server(self.folder, engines=engines)
        self.addCleanup(server.close)
        res = server.answer(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "guard_check", "arguments": {"paths": ["code/payout.py"]}},
            }
        )["result"]
        self.assertTrue(res["isError"])
        self.assertIn("does not match tools.lock", res["content"][0]["text"])


class Confinement(_Base):
    def test_a_path_outside_the_folder_is_refused(self):
        for path in ["../../etc/hosts", "/etc/hosts", "r/../../etc/passwd"]:
            self.assertTrue(self.call("read_file", {"path": path})["isError"], path)
        self.assertTrue(self.call("proofs_payouts", {"payouts": "../payouts.csv", "bank": "bank.csv"})["isError"])
        self.assertTrue(self.call("guard_check", {"paths": ["/etc/hosts"]})["isError"])

    def test_nothing_is_written_into_the_shared_folder(self):
        before = sorted(p.name for p in self.folder.iterdir())
        self.call("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})
        self.call("proofs_recurring", {"files": ["rec/q1.csv", "rec/q1b.csv"]})
        self.assertEqual(sorted(p.name for p in self.folder.iterdir()), before)


class EveryHandlerHasASchema(unittest.TestCase):
    def test_every_handler_is_a_listed_tool(self):
        # _shape looks each call up in _TOOL; a handler with no listed tool would raise KeyError, not answer.
        self.assertLessEqual(set(mcp.Server._HANDLERS), set(mcp._TOOL))


class ArgumentShapes(_Base):
    def text(self, name, args):
        res = self.call(name, args)
        self.assertTrue(res["isError"], f"{name}: {res}")
        return res["content"][0]["text"]

    def test_a_string_where_a_list_belongs_says_so(self):
        msg = self.text("proofs_tie_out", {"books": "tie/books.csv", "trial_balance": "tie/tb.csv"})
        self.assertEqual(msg, 'books takes a list, even for one: write ["tie/books.csv"], not "tie/books.csv"')
        msg = self.text(
            "proofs_cash",
            {"books": "cash/books.csv", "bank": ["cash/bank.csv"], "account": "A", "from": "2026-10", "to": "2026-12"},
        )
        self.assertEqual(msg, 'books takes a list, even for one: write ["cash/books.csv"], not "cash/books.csv"')
        self.assertIn("bank takes a list", self.text("proofs_books_bank", {"books": "bb/books.csv", "bank": "b.csv"}))
        self.assertEqual(self.text("guard_check", {"paths": 3}), "paths takes a list")
        self.assertEqual(self.text("proofs_flux", {"books": [{"path": "x"}]}), "books takes a list of strings")

    def test_a_list_where_one_string_belongs_says_so(self):
        msg = self.text("proofs_books_bank", {"books": ["bb/books.csv"], "bank": ["bb/bank.csv"]})
        self.assertEqual(msg, "books takes one string, not a list")
        self.assertIn("object", self.text("proofs_journal", {"reconciliation": "x.csv", "accounts": "Cash"}))
        self.assertIn("object", self.text("proofs_tie_out", ["books.csv"]))

    def test_the_file_tools_check_shapes_too(self):
        # Before, a list path read as "that path is not a file", and list_files listed the whole folder.
        for name in ("read_file", "check_file", "list_files"):
            self.assertEqual(self.text(name, {"path": ["bank.csv"]}), "path takes one string, not a list", name)
        self.assertFalse(self.call("read_file", {"path": "bank.csv"})["isError"])

    def test_the_right_shapes_still_run(self):
        self.sc(
            "proofs_books_bank", {"books": "bb/books.csv", "bank": ["bb/bank.csv"], "account": "Operating Checking"}
        )


class NoNetwork(_Base):
    def test_tools_open_no_socket(self):
        real = socket.socket
        socket.socket = lambda *a, **k: (_ for _ in ()).throw(AssertionError("a tool opened a socket"))
        try:
            self.assertFalse(self.call("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"})["isError"])
            self.assertFalse(self.call("guard_check", {"paths": ["code/payout.py"]})["isError"])
            self.assertFalse(self.call("list_files", {})["isError"])
            self.assertEqual(
                self.sc(
                    "receipts_verify",
                    {"receipt": "r/1.json", "result": "r/result.json", "log": "r/log", "key": VECTOR_KEY},
                )["exit"],
                0,
            )
        finally:
            socket.socket = real


class Masking(unittest.TestCase):
    def test_card_account_and_email_masked_but_dates_and_small_amounts_not(self):
        self.assertEqual(mcp.mask("card 4111 1111 1111 1111 end"), "card ****1111 end")
        self.assertEqual(mcp.mask("card 4111111111111111 end"), "card ****1111 end")
        self.assertEqual(mcp.mask("acct 1234567890"), "acct ****7890")
        self.assertEqual(mcp.mask("to jo.doe@example.com now"), "to ****@example.com now")
        self.assertEqual(mcp.mask("on 2026-11-02 paid 310.40"), "on 2026-11-02 paid 310.40")
        self.assertEqual(mcp.mask("amount_minor 174860"), "amount_minor ****4860")

    def test_iso_timestamps_are_left_whole(self):
        self.assertEqual(mcp.mask("issued_at 2026-11-25T12:01:00.000000Z"), "issued_at 2026-11-25T12:01:00.000000Z")
        self.assertEqual(mcp.mask("at 2026-11-25 12:01:00+00:00 ok"), "at 2026-11-25 12:01:00+00:00 ok")
        self.assertEqual(mcp.mask("2026-11-25T12:01:00Z acct 1234567890"), "2026-11-25T12:01:00Z acct ****7890")


class AmountsAreNeverMasked(unittest.TestCase):
    """An amount is the answer, not a secret: masking 174860 to ****4860 hid every payout over 9,999.99."""

    def test_amount_fields_stay_whole_and_text_is_masked(self):
        got = mcp._mask_value(
            {"amount_minor": 174860, "bank": {"amount_minor": "174860", "reference": "REF1234566554"}}
        )
        self.assertEqual(got["amount_minor"], 174860)
        self.assertEqual(got["bank"]["amount_minor"], "174860")
        self.assertEqual(got["bank"]["reference"], "REF****6554")

    def test_a_csv_keeps_amount_columns_and_masks_text_columns(self):
        csv_text = "payout_id,amount_minor,bank_reference\npo_1,174860,REF1234566554\n"
        self.assertEqual(mcp.mask_csv(csv_text), "payout_id,amount_minor,bank_reference\npo_1,174860,REF****6554\n")

    def test_jsonl_answers_come_back_as_real_json(self):
        rows = mcp.mask_jsonl('{"amount_minor":174860,"why":"acct 1234567890"}\n')
        self.assertEqual(rows, [{"amount_minor": 174860, "why": "acct ****7890"}])


class ToolsLock(unittest.TestCase):
    def test_lock_pins_the_engines_with_real_shas(self):
        data = json.loads((ROOT / "tools.lock").read_text(encoding="utf-8"))
        tools = data["tools"]
        self.assertTrue({"ingest", "proofs", "receipts", "guard", "watch"} <= set(tools))
        self.assertEqual(tools["proofs"]["version"], "0.3.21")  # cash statement chains, Xero ledgers
        self.assertEqual(
            tools["ingest"]["version"], "0.3.12"
        )  # read_file's head: one-sided and merged transactions, a bank file's statements
        for name in data["mcp_engines"]:
            spec = tools[name]
            pins = list(spec["targets"].values()) if "targets" in spec else [spec]
            for pin in pins:
                self.assertIn(pin["asset"], spec["assets"])
                self.assertRegex(spec["assets"][pin["asset"]], r"^[0-9a-f]{64}$")
                self.assertRegex(pin["engine_sha256"], r"^[0-9a-f]{64}$")
        # The binaries are pinned per target, so a Mac install fetches the Mac build, never the Linux one.
        for name in ("ingest", "receipts", "guard"):
            self.assertEqual(
                set(tools[name]["targets"]), {"aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu"}
            )

    def test_pinned_picks_this_target_and_refuses_an_unknown_one(self):
        lock = json.loads((ROOT / "tools.lock").read_text(encoding="utf-8"))["tools"]
        asset, _ = mcp.pinned(lock["ingest"], "aarch64-apple-darwin")
        self.assertIn("aarch64-apple-darwin", asset)
        with self.assertRaises(mcp.Refused):
            mcp.pinned(lock["ingest"], "riscv64-unknown-linux-gnu")
        self.assertEqual(mcp.pinned(lock["proofs"], None)[0], "quarter-proofs-v0.3.21.tar.gz")

    def test_a_changed_proofs_launcher_is_refused_at_runtime(self):
        engines = Path(tempfile.mkdtemp()).resolve()
        lock = json.loads((ROOT / "tools.lock").read_text(encoding="utf-8"))["tools"]
        src = Path(os.environ.get("QUARTER_ENGINES", ROOT / "engines")) / "proofs"
        if not src.exists():
            self.skipTest("run scripts/fetch-engines.py first")
        shutil.copytree(src, engines / "proofs")
        launcher = engines / "proofs/python/bin/quarter-proofs"
        self.assertEqual(mcp.Engines(lock, engines, use_env=False).path("proofs"), launcher)
        launcher.write_text(launcher.read_text() + "\n# changed after fetch\n")
        with self.assertRaises(mcp.Refused):
            mcp.Engines(lock, engines, use_env=False).path("proofs")

    def test_fetch_engines_and_verifier_exist(self):
        self.assertTrue((ROOT / "scripts/fetch-engines.py").exists())
        out = subprocess.run(
            [sys.executable, "-I", str(ROOT / "scripts/verify-toolslock.py")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(out.returncode, 0, out.stderr)


if __name__ == "__main__":
    unittest.main()
