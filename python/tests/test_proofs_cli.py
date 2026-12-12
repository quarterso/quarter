# SPDX-License-Identifier: Apache-2.0
"""The hero: `quarter-money proofs payouts PAYOUTS BANK`, with no pipeline file. From strategy/hero-proofs (Quarter memory)."""

import contextlib
import csv
import io
import json
import socket
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stand_in import CONTRACT, StandIn, lines

from quarter import cli
from quarter.nickel import payouts as nickel


def payout(pid, minor, day, line):
    return {
        "line": line,
        "kind": "stripe",
        "file": "payouts.csv",
        "record": {
            "type": "payout",
            "external_id": pid,
            "occurred_at": day,
            "amount_minor": minor,
            "currency": "USD",
            "status": "posted",
        },
    }


def credit(day, minor, line):
    return {
        "line": line,
        "kind": "csv",
        "file": "bank.csv",
        "record": {
            "type": "bank_line",
            "external_id": f"b{line}",
            "occurred_at": day,
            "amount_minor": minor,
            "currency": "USD",
            "counterparty": {"name": "PROCESSOR TRANSFER Jo Example"},
        },
    }


PAYOUTS = lines(
    CONTRACT,
    payout("po_A", 174860, "2026-11-02", 2),
    payout("po_B", 92015, "2026-11-03", 3),
    payout("po_C", 31040, "2026-11-04", 4),
)
BANK = lines(CONTRACT, credit("2026-11-02", 174860, 2), credit("2026-11-05", 92015, 3), credit("2026-11-20", -1200, 4))
LANDED = lines(CONTRACT, payout("po_A", 174860, "2026-11-02", 2))


class Payouts(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name).resolve()
        (self.dir / "payouts.csv").write_text("payouts report bytes")
        (self.dir / "bank.csv").write_text("bank statement bytes")

    def run_cli(self, *args, payouts=PAYOUTS, bank=BANK, **reader):
        out, err = io.StringIO(), io.StringIO()
        with (
            StandIn(outputs={"payouts.csv": payouts, "bank.csv": bank}, **reader),
            contextlib.redirect_stdout(out),
            contextlib.redirect_stderr(err),
        ):
            code = cli.main(["proofs", "payouts", *[str(a) for a in args]])
        return code, out.getvalue(), err.getvalue()

    def files(self):
        return self.dir / "payouts.csv", self.dir / "bank.csv"

    def test_one_command_summary_lines_and_exit_1_when_a_payout_needs_a_look(self):
        code, out, _ = self.run_cli(*self.files())
        self.assertEqual(code, 1)
        first = out.splitlines()[0]
        self.assertEqual(first, "3 payouts against the bank (2026-11-02 to 2026-11-20): 1 landed, 1 late, 1 missing.")
        self.assertIn("- po_B 920.15 USD, expected 2026-11-03: late.", out)
        self.assertIn("- po_C 310.40 USD, expected 2026-11-04: missing.", out)
        self.assertNotIn("po_A 1,748.60", out)  # a payout that landed on time is not listed
        self.assertNotIn("Jo Example", out)

    def test_answers_cite_their_lines_and_receipts_chain(self):
        _, out, _ = self.run_cli(*self.files())
        folder = self.dir / "proofs"
        self.assertIn(f"Answers: {folder}", out)
        with (folder / "answers.csv").open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
        self.assertEqual([r["status"] for r in rows], ["landed", "late", "missing"])
        self.assertEqual((rows[0]["payout_line"], rows[0]["bank_where"]), ("payouts.csv line 2", "bank.csv line 2"))
        receipts = [json.loads(x) for x in (folder / "receipts.jsonl").read_text().splitlines()]
        self.assertEqual(len(receipts), 3)
        self.assertTrue(nickel.verify_chain(receipts))
        self.assertNotIn("Jo Example", (folder / "answers.csv").read_text())

    def test_exit_0_when_every_payout_landed(self):
        code, out, _ = self.run_cli(*self.files(), payouts=LANDED)
        self.assertEqual(code, 0)
        self.assertEqual(out.splitlines()[0], "1 payout against the bank (2026-11-02 to 2026-11-20): 1 landed.")

    def test_never_writes_over_an_earlier_answer_or_an_input(self):
        before = {p.name: p.read_bytes() for p in self.dir.iterdir()}
        self.run_cli(*self.files())
        self.run_cli(*self.files())
        self.assertTrue((self.dir / "proofs" / "answers.csv").is_file())
        self.assertTrue((self.dir / "proofs-2" / "answers.csv").is_file())
        self.assertEqual({n: (self.dir / n).read_bytes() for n in before}, before)
        code, _, err = self.run_cli(*self.files(), "--out", self.dir / "proofs")
        self.assertEqual((code, "not empty" in err), (2, True))

    def test_bad_input_is_exit_2_with_a_hint(self):
        code, _, err = self.run_cli(self.dir / "nope.csv", self.dir / "bank.csv")
        self.assertEqual(code, 2)
        self.assertIn("nope.csv: no such file", err)
        code, _, err = self.run_cli(*self.files(), payouts=lines(CONTRACT, credit("2026-11-02", 100, 2)))
        self.assertEqual(code, 2)
        self.assertIn("no payouts in", err)
        self.assertIn("Payouts report", err)
        code, _, err = self.run_cli(
            *self.files(), stderr="quarter-ingest: line 3: the amount is not a number\n", code=1
        )
        self.assertEqual(code, 2)
        self.assertIn("payouts.csv: line 3: the amount is not a number", err)
        self.assertEqual(self.run_cli()[0], 2)

    def test_a_failed_payout_needs_a_look(self):
        failed = lines(
            CONTRACT,
            {
                **payout("po_F", 5000, "2026-11-02", 2),
                "record": {**payout("po_F", 5000, "2026-11-02", 2)["record"], "status": "void"},
            },
        )
        code, out, _ = self.run_cli(*self.files(), payouts=failed)
        self.assertEqual(code, 1)
        self.assertIn("- po_F 50.00 USD, expected 2026-11-02: failed.", out)

    def test_a_file_where_the_answers_would_go_is_skipped_or_refused(self):
        (self.dir / "proofs").write_text("not a folder")
        code, _, _ = self.run_cli(*self.files())
        self.assertEqual(code, 1)
        self.assertTrue((self.dir / "proofs-2" / "answers.csv").is_file())
        code, _, err = self.run_cli(*self.files(), "--out", self.dir / "payouts.csv")
        self.assertEqual(code, 2)
        self.assertIn("is a file", err)

    def test_no_network(self):
        def refuse(*a, **k):
            raise AssertionError("proofs touched the network")

        with mock.patch.object(socket, "socket", refuse), mock.patch.object(socket, "getaddrinfo", refuse):
            code, _, _ = self.run_cli(*self.files())
        self.assertEqual(code, 1)


if __name__ == "__main__":
    unittest.main()
