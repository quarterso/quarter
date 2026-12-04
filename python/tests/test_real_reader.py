# SPDX-License-Identifier: Apache-2.0
"""Quarter Proofs (payouts) against the REAL Rust reader (F2, one reader).

A small synthetic Stripe payout CSV is written to a temp folder and read through the real quarter-ingest binary
(QUARTER_INGEST_BIN), and the records it produces go straight into the payouts job. Nothing here is canned: if the reader does
not carry `payout_status` and `expected_arrival`, or the job does not use them, these tests fail.

Skipped unless QUARTER_INGEST_BIN names the built binary (CI and the laptop set it), like RealBinary in test_files.py.
All ids and amounts are made up.
"""

import contextlib
import csv
import io
import os
import sys
import tempfile
import unittest
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter import cli, files
from quarter.files import Record
from quarter.nickel import payouts as nickel

HEADER = (
    "payout_id,effective_at_utc,currency,gross,fee,net,reporting_category,payout_expected_arrival_date,payout_status"
)


def csv_row(pid, amount, effective, expected, status):
    # A payout row is the outflow to the bank, so gross and net are negative in the processor's file.
    return f"{pid},{effective} 00:00:00,usd,-{amount}.00,0.00,-{amount}.00,payout,{expected},{status}"


def read_payouts(*rows):
    """Write the rows as a Stripe payout CSV and read them back through the real binary."""
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "payouts.csv"
        path.write_text("\n".join([HEADER, *rows]) + "\n")
        records = files.read(path, kind="stripe")
    return [r for r in records if r.type == "payout"]


def credit(day, minor, line, cites=()):
    # A bank credit, as the bank reader writes one. Built here: the bank side is not what these tests pin.
    rec = {
        "type": "bank_line",
        "external_id": f"bafp_{line}",
        "amount_minor": minor,
        "currency": "usd",
        "counterparty": {"name": "PROCESSOR TRANSFER"},
    }
    return Record(
        "bank",
        "bank_line",
        f"bafp_{line}",
        minor,
        "usd",
        date.fromisoformat(day),
        frozenset(cites),
        line,
        "bank.bai",
        "bank-file",
        rec,
    )


# Closes the bank file's window well after every payout below, so "not yet in the file" never explains an answer.
LAST_LINE = credit("2026-11-30", -1, line=99)


def answer_for(payout_records, bank_records, pid):
    result = nickel.tie(payout_records, [*bank_records, LAST_LINE])
    return next(a for a in result["answers"] if a["payout_id"] == pid)


@unittest.skipUnless(os.environ.get("QUARTER_INGEST_BIN"), "set QUARTER_INGEST_BIN to the built quarter-ingest to run")
class RealReaderFailedPayout(unittest.TestCase):
    def test_the_reader_carries_the_processors_own_status(self):
        recs = read_payouts(
            csv_row("po_F2PAID", 100, "2026-11-02", "2026-11-02", "paid"),
            csv_row("po_F2FAIL", 200, "2026-11-02", "2026-11-02", "failed"),
            csv_row("po_F2CANC", 300, "2026-11-02", "2026-11-02", "canceled"),
        )
        got = {r.source_id: r.record.get("payout_status") for r in recs}
        self.assertEqual(got, {"po_F2PAID": "paid", "po_F2FAIL": "failed", "po_F2CANC": "canceled"})

    def test_a_failed_payout_with_no_reversal_row_is_failed(self):
        recs = read_payouts(csv_row("po_F2FAIL", 200, "2026-11-02", "2026-11-02", "failed"))
        self.assertFalse([r for r in recs if r.type == "transfer"], "the fixture must have no reversal row")
        a = answer_for(recs, [], "po_F2FAIL")
        self.assertEqual(a["status"], "failed")
        self.assertNotIn(a["status"], ("missing", "late", "not_proved", "landed"))
        self.assertEqual(a["processor_status"], "failed")

    def test_a_failed_payout_stays_failed_when_a_credit_of_the_same_amount_lands(self):
        # The money did not move; a look-alike credit must not turn it into a landed payout.
        recs = read_payouts(csv_row("po_F2FAIL", 200, "2026-11-02", "2026-11-02", "failed"))
        a = answer_for(recs, [credit("2026-11-02", 20000, line=2)], "po_F2FAIL")
        self.assertEqual(a["status"], "failed")

    def test_a_canceled_payout_with_no_reversal_row_is_failed(self):
        recs = read_payouts(csv_row("po_F2CANC", 300, "2026-11-02", "2026-11-02", "canceled"))
        a = answer_for(recs, [], "po_F2CANC")
        self.assertEqual(a["status"], "failed")

    def test_a_paid_payout_is_not_failed(self):
        recs = read_payouts(csv_row("po_F2PAID", 100, "2026-11-02", "2026-11-02", "paid"))
        a = answer_for(recs, [credit("2026-11-02", 10000, line=2, cites={"po_F2PAID"})], "po_F2PAID")
        self.assertEqual(a["status"], "landed")

    def test_disagreement_between_the_signals_is_flagged(self):
        # Status failed, but no reversal row cites it: the two signals disagree, and the answer says so.
        recs = read_payouts(csv_row("po_F2FAIL", 200, "2026-11-02", "2026-11-02", "failed"))
        a = answer_for(recs, [], "po_F2FAIL")
        self.assertTrue(a["signals_disagree"])


@unittest.skipUnless(os.environ.get("QUARTER_INGEST_BIN"), "set QUARTER_INGEST_BIN to the built quarter-ingest to run")
class RealReaderExpectedArrival(unittest.TestCase):
    def test_the_reader_carries_expected_arrival_beside_the_effective_day(self):
        [r] = read_payouts(csv_row("po_F2ARR", 100, "2026-11-02", "2026-11-05", "in_transit"))
        self.assertEqual(r.occurred_on, date(2026, 11, 2))
        self.assertTrue(str(r.record.get("expected_arrival")).startswith("2026-11-05"), r.record)
        self.assertEqual(r.record.get("payout_status"), "in_transit")

    def test_the_window_uses_expected_arrival_and_the_answer_names_it(self):
        # Effective on the 2nd, expected on the 5th. A credit on the 5th is on time, not late.
        recs = read_payouts(csv_row("po_F2ARR", 100, "2026-11-02", "2026-11-05", "paid"))
        a = answer_for(recs, [credit("2026-11-05", 10000, line=2)], "po_F2ARR")
        self.assertEqual(a["status"], "landed")
        self.assertEqual(a["expected_arrival"], "2026-11-05")
        self.assertEqual(a["arrival_from"], "expected_arrival")

    def test_without_an_expected_arrival_the_effective_day_is_used_and_named(self):
        recs = read_payouts(csv_row("po_F2EFF", 100, "2026-11-02", "", "paid"))
        a = answer_for(recs, [credit("2026-11-05", 10000, line=2)], "po_F2EFF")
        self.assertEqual(a["expected_arrival"], "2026-11-02")
        self.assertIn("effective", a["arrival_from"])
        self.assertNotEqual(a["arrival_from"], "expected_arrival")
        self.assertEqual(a["status"], "late")

    def test_two_payouts_in_one_file_each_name_their_own_date(self):
        recs = read_payouts(
            csv_row("po_F2ONE", 100, "2026-11-02", "2026-11-05", "paid"),
            csv_row("po_F2TWO", 400, "2026-11-02", "", "paid"),
        )
        result = nickel.tie(recs, [credit("2026-11-05", 10000, line=2), LAST_LINE])
        by = {a["payout_id"]: a for a in result["answers"]}
        self.assertEqual(by["po_F2ONE"]["arrival_from"], "expected_arrival")
        self.assertIn("effective", by["po_F2TWO"]["arrival_from"])


if __name__ == "__main__":
    unittest.main()


# F2.3: Stripe's itemized Payouts report with its default columns has no balance_transaction_id, so a payout and its
# reversal share the payout id. 0.2.0 and 0.3.0 refused such a file; the whole hero command now answers it.
DEFAULT_PAYOUTS = Path(__file__).resolve().parents[2] / "fixtures" / "processor" / "stripe-payouts-default-columns.csv"


@unittest.skipUnless(os.environ.get("QUARTER_INGEST_BIN"), "set QUARTER_INGEST_BIN to the built quarter-ingest to run")
class RealReaderDefaultPayoutsReport(unittest.TestCase):
    def test_proofs_answers_a_default_payouts_report_with_a_reversal(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            payouts = folder / "payouts.csv"
            payouts.write_bytes(DEFAULT_PAYOUTS.read_bytes())
            bank = folder / "bank.csv"
            bank.write_text("Date,Description,Amount\n2026-11-03,STRIPE TRANSFER,1748.60\n2026-11-30,FEE,-1.00\n")
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = cli.main(["proofs", "payouts", str(payouts), str(bank)])
            # Exit 2 is bad input: the reader refused the file, as 0.2.0 and 0.3.0 did.
            self.assertEqual(code, 1, err.getvalue())
            with (folder / "proofs" / "answers.csv").open(encoding="utf-8") as f:
                rows = {r["payout_id"]: r["status"] for r in csv.DictReader(f)}
        self.assertEqual(rows, {"po_1DefaultPaid": "landed", "po_1DefaultReversed": "failed"})
        self.assertIn("1 landed, 1 failed", out.getvalue().splitlines()[0])
