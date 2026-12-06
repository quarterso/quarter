# SPDX-License-Identifier: Apache-2.0
"""Quarter Proofs, payouts against the bank: one answer and one chained receipt per payout, from records the readers wrote.

The scenario is the platform's payout_tie test, moved with the code: November 2026, where the 2nd is a Monday and
the 11th (Veterans Day) a bank holiday.
"""

import json
import sys
import unittest
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter.files import Record
from quarter.nickel import payouts as nickel


def payout(pid, minor, arrival, status="posted", line=2):
    # As the Rust reader writes a payout: its amount is the outflow to the bank, positive for a normal payout.
    rec = {"type": "payout", "external_id": pid, "amount_minor": minor, "currency": "usd", "status": status}
    return Record(
        "processor",
        "payout",
        pid,
        minor,
        "usd",
        date.fromisoformat(arrival),
        frozenset({pid}),
        line,
        "payouts.csv",
        "stripe",
        rec,
    )


def reversal(pid, minor, day, line=9):
    rec = {
        "type": "transfer",
        "external_id": f"txn_{pid}",
        "amount_minor": minor,
        "currency": "usd",
        "refs": [{"type": "transfer", "source": "stripe", "external_id": pid}],
    }
    return Record(
        "processor",
        "transfer",
        f"txn_{pid}",
        minor,
        "usd",
        date.fromisoformat(day),
        frozenset({pid}),
        line,
        "payouts.csv",
        "stripe",
        rec,
    )


def credit(day, minor, cites=(), ref=None, line=1, currency="usd"):
    rec = {
        "type": "bank_line",
        "external_id": f"bafp_{line}",
        "amount_minor": minor,
        "currency": currency,
        "counterparty": {"name": "STRIPE TRANSFER Rosalind Featherstone"},
    }
    if ref:
        rec["references"] = [{"kind": "bank", "id": ref}]
    return Record(
        "bank",
        "bank_line",
        f"bafp_{line}",
        minor,
        currency,
        date.fromisoformat(day),
        frozenset(cites),
        line,
        "bank.bai",
        "bank-file",
        rec,
    )


PAYOUTS = [
    payout("po_LAND", 10000, "2026-11-02"),
    payout("po_LATE", 20000, "2026-11-03"),
    payout("po_SHORT", 30000, "2026-11-04"),
    payout("po_MISS", 40000, "2026-11-05"),
    payout("po_TWINa", 5000, "2026-11-09"),
    payout("po_TWINb", 5000, "2026-11-09"),
    payout("po_FAIL", 6000, "2026-11-10", status="void"),
    payout("po_REV", 7000, "2026-11-10"),
    reversal("po_REV", 7000, "2026-11-12"),
    payout("po_SOON", 8000, "2026-11-19", status="pending"),
]
BANK = [
    credit("2026-11-02", 10000, {"po_LAND"}, ref="BK-1", line=2),
    credit("2026-11-05", 20000, ref="BK-2", line=3),
    credit("2026-11-04", 29900, {"po_SHORT"}, ref="BK-3", line=4),
    credit("2026-11-09", 5000, ref="BK-4", line=5),
    credit("2026-11-10", 1000, {"po_UNKNOWN"}, ref="BK-5", line=6),
    credit("2026-11-20", -500, ref="BK-6", line=7),
]


def payout_with(pid, minor, effective, **fields):
    r = payout(pid, minor, effective)
    rec = {**r.record, **fields}
    return Record(
        r.side, r.type, r.source_id, r.amount_minor, r.currency, r.occurred_on, r.keys, r.line, r.file, r.kind, rec
    )


class ProcessorStatusAndArrival(unittest.TestCase):
    """The reader carries the processor's own payout status and expected arrival when the file gives them."""

    def test_a_failed_status_is_failed_even_with_no_reversal_and_the_disagreement_is_flagged(self):
        r = nickel.tie([payout_with("po_F", 1000, "2026-11-02", payout_status="failed")], [credit("2026-11-30", -1)])
        a = r["answers"][0]
        self.assertEqual((a["status"], a["processor_status"]), ("failed", "failed"))
        self.assertIn("no reversal", a["signals_disagree"])

    def test_a_reversal_against_a_paid_status_is_failed_and_flagged(self):
        r = nickel.tie(
            [payout_with("po_R", 1000, "2026-11-02", payout_status="paid"), reversal("po_R", 1000, "2026-11-04")],
            [credit("2026-11-30", -1)],
        )
        a = r["answers"][0]
        self.assertEqual(a["status"], "failed")
        self.assertIn("says paid", a["signals_disagree"])

    def test_both_signals_agree_and_nothing_is_flagged(self):
        r = nickel.tie(
            [payout_with("po_B", 1000, "2026-11-02", payout_status="canceled"), reversal("po_B", 1000, "2026-11-04")],
            [credit("2026-11-30", -1)],
        )
        self.assertEqual((r["answers"][0]["status"], r["answers"][0]["signals_disagree"]), ("failed", None))

    def test_the_window_uses_expected_arrival_when_given_and_says_so(self):
        # Effective on the 2nd, expected on the 5th: a credit on the 5th has landed on time, not late.
        r = nickel.tie(
            [payout_with("po_E", 1000, "2026-11-02", expected_arrival="2026-11-05")],
            [credit("2026-11-05", 1000, line=2), credit("2026-11-30", -1, line=3)],
        )
        a = r["answers"][0]
        self.assertEqual(
            (a["status"], a["expected_arrival"], a["arrival_from"]), ("landed", "2026-11-05", "expected_arrival")
        )
        r = nickel.tie(
            [payout("po_E", 1000, "2026-11-02")], [credit("2026-11-05", 1000, line=2), credit("2026-11-30", -1, line=3)]
        )
        a = r["answers"][0]
        self.assertEqual((a["status"], a["arrival_from"]), ("late", "effective_at"))


class NegativePayout(unittest.TestCase):
    def test_a_negative_payout_is_a_debit_and_never_matched_to_a_credit(self):
        # Refunds and fees exceeded charges, so the processor debits the bank: the outflow is negative.
        neg = payout("po_NEG", -11146, "2026-11-16")
        r = nickel.tie([neg], [credit("2026-11-16", 11146, line=2), credit("2026-11-30", -1, line=3)])
        a = r["answers"][0]
        self.assertEqual((a["status"], a["amount_minor"], a["bank"]), ("not_proved", -11146, None))
        self.assertIn("debit", a["why"])


class Tie(unittest.TestCase):
    def test_each_answer(self):
        r = nickel.tie(PAYOUTS, BANK)
        got = {a["payout_id"]: a["status"] for a in r["answers"]}
        self.assertEqual(
            got,
            {
                "po_LAND": "landed",
                "po_LATE": "late",
                "po_SHORT": "short",
                "po_MISS": "missing",
                "po_TWINa": "not_proved",
                "po_TWINb": "not_proved",
                "po_FAIL": "failed",
                "po_REV": "failed",
                "po_SOON": "not_proved",
            },
        )
        by = {a["payout_id"]: a for a in r["answers"]}
        self.assertEqual((by["po_LAND"]["rule"], by["po_LAND"]["bank"]["reference"]), ("id", "BK-1"))
        self.assertEqual(by["po_LAND"]["bank"]["where"], "bank.bai line 2")
        self.assertEqual(by["po_LAND"]["payout_line"], "payouts.csv line 2")
        self.assertEqual((by["po_LATE"]["rule"], by["po_LATE"]["business_days_late"]), ("amount", 2))
        self.assertIn("299.00", by["po_SHORT"]["why"])
        self.assertIn("ends 2026-11-20", by["po_SOON"]["why"])
        self.assertIn("reversed", by["po_REV"]["why"])
        self.assertEqual(r["credits_citing_unknown_payouts"], ["po_UNKNOWN"])
        self.assertEqual((r["bank_from"], r["bank_to"]), ("2026-11-02", "2026-11-20"))
        self.assertEqual(r["counts"]["not_proved"], 3)

    def test_over_when_the_cited_credit_is_more(self):
        r = nickel.tie(
            [payout("po_X", 1000, "2026-11-02")],
            [credit("2026-11-02", 1200, {"po_X"}), credit("2026-11-30", -100, line=2)],
        )
        self.assertEqual(r["answers"][0]["status"], "over")

    def test_a_credit_in_another_currency_is_not_compared(self):
        r = nickel.tie(
            [payout("po_FX", 1000, "2026-11-02")],
            [credit("2026-11-02", 930, {"po_FX"}, currency="eur"), credit("2026-11-30", -1, line=2)],
        )
        a = r["answers"][0]
        self.assertEqual((a["status"], a["rule"], a["bank"]["amount_minor"]), ("not_proved", "id", 930))
        self.assertIn("the bank converted it, so the amount is not compared", a["why"])
        self.assertEqual(r["counts"]["landed"], 0)

    def test_a_tiny_credit_in_another_currency_that_cites_a_large_payout_is_never_landed(self):
        r = nickel.tie(
            [payout("po_FX", 1000000, "2026-11-02")],
            [credit("2026-11-02", 100, {"po_FX"}, currency="eur"), credit("2026-11-30", -1, line=2)],
        )
        self.assertEqual(r["answers"][0]["status"], "not_proved")

    def test_a_converted_credit_that_posts_late_is_not_proved_and_says_how_late(self):
        r = nickel.tie(
            [payout("po_FX", 1000, "2026-11-02")],
            [credit("2026-11-05", 930, {"po_FX"}, currency="eur"), credit("2026-11-30", -1, line=2)],
        )
        a = r["answers"][0]
        self.assertEqual((a["status"], a["business_days_late"]), ("not_proved", 3))

    def test_receipts_chain_and_never_carry_a_description(self):
        r = nickel.tie(PAYOUTS, BANK, inputs={"payouts_sha256": "a" * 64, "bank_sha256": "b" * 64})
        rows = r["receipts"]
        self.assertEqual(len(rows), len(r["answers"]))
        self.assertTrue(nickel.verify_chain(rows))
        self.assertIsNone(rows[0]["prev_receipt_sha256"])
        self.assertEqual(rows[1]["prev_receipt_sha256"], rows[0]["receipt_sha256"])
        self.assertEqual(rows[0]["inputs"]["bank_sha256"], "b" * 64)
        text = json.dumps(r)
        self.assertNotIn("Featherstone", text)
        self.assertNotIn("TRANSFER", text)
        tampered = json.loads(json.dumps(rows))
        tampered[2]["answer"]["status"] = "landed"
        self.assertFalse(nickel.verify_chain(tampered))

    def test_the_same_records_give_the_same_bytes(self):
        a, b = nickel.tie(PAYOUTS, BANK), nickel.tie(list(reversed(PAYOUTS)), list(reversed(BANK)))
        self.assertEqual(json.dumps(a, sort_keys=True), json.dumps(b, sort_keys=True))

    def test_summary(self):
        text = nickel.summary(nickel.tie(PAYOUTS, BANK))
        self.assertTrue(
            text.startswith(
                "9 payouts against the bank (2026-11-02 to 2026-11-20): "
                "1 landed, 1 late, 1 short, 1 missing, 3 not proved, 2 failed."
            )
        )
        self.assertIn("- po_MISS 400.00 USD, expected 2026-11-05: missing.", text)


if __name__ == "__main__":
    unittest.main()
