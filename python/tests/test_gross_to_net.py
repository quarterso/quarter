# SPDX-License-Identifier: Apache-2.0
"""Gross to net: rows sorted into buckets add up to the payout. Built with Records, so no Rust binary is needed."""

import sys
import unittest
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter.files import Record
from quarter.nickel import gross_to_net as gtn


def rec(type_, external_id, amount_minor, payout, *, currency="USD", line=2, refs=None, charge=None):
    refs = list(refs or [])
    if payout:
        refs.append({"external_id": payout, "type": "payout"})
    if charge:
        refs.insert(0, {"external_id": charge, "type": "payment"})
    record = {
        "type": type_,
        "external_id": external_id,
        "amount_minor": amount_minor,
        "currency": currency,
        "refs": refs,
    }
    keys = frozenset({r["external_id"] for r in refs})
    return Record(
        "processor",
        type_,
        external_id,
        amount_minor,
        currency,
        date(2026, 11, 2),
        keys,
        line,
        "recon.csv",
        "stripe",
        record,
    )


def payout(pid, amount_minor, *, currency="USD", line=2):
    record = {"type": "payout", "external_id": pid, "amount_minor": amount_minor, "currency": currency}
    return Record(
        "processor",
        "payout",
        pid,
        amount_minor,
        currency,
        date(2026, 11, 6),
        frozenset(),
        line,
        "payouts.csv",
        "stripe",
        record,
    )


class GrossToNet(unittest.TestCase):
    def one(self, recon, payouts):
        return gtn.prove(recon, payouts, {"recon_sha256": "x"})

    def test_buckets_and_signs(self):
        recon = [
            rec("payment", "ch_a", 10000, "po_1", line=2),
            rec("transfer", "fee_txn_a", -320, "po_1", line=2),
            rec("refund", "re_b", 2500, "po_1", line=3, charge="ch_a"),
        ]
        a = self.one(recon, [payout("po_1", 9180)])["answers"][0]
        self.assertEqual(
            (a["charges_minor"], a["refunds_minor"], a["fees_minor"], a["rows_net_minor"], a["rows"], a["status"]),
            (10000, -2500, -320, 7180, 2, "off"),
        )

    def test_dispute_and_reversal_net_to_zero(self):
        recon = [
            rec("payment", "ch_a", 22000, "po_9", line=2),
            rec("transfer", "fee_txn_a", -668, "po_9", line=2),
            rec("transfer", "txn_b", -22000, "po_9", line=3, charge="ch_a"),
            rec("transfer", "txn_c", 22000, "po_9", line=4, charge="ch_a"),
        ]
        a = self.one(recon, [payout("po_9", 21332)])["answers"][0]
        self.assertEqual((a["disputes_minor"], a["rows_net_minor"], a["status"]), (0, 21332, "ties"))

    def test_adjustment_is_other(self):
        recon = [
            rec("payment", "ch_a", 30000, "po_7", line=2),
            rec("transfer", "fee_txn_a", -900, "po_7", line=2),
            rec("transfer", "txn_b", -100, "po_7", line=3),  # no payment ref -> other
        ]
        a = self.one(recon, [payout("po_7", 29000)])["answers"][0]
        self.assertEqual((a["other_minor"], a["disputes_minor"], a["status"]), (-100, 0, "ties"))

    def test_not_proved_when_no_rows(self):
        a = self.one([], [payout("po_4", 3000)])["answers"][0]
        self.assertEqual((a["status"], a["rows"], a["rows_net_minor"]), ("not_proved", 0, None))

    def test_rows_without_a_payout(self):
        recon = [rec("payment", "ch_a", 7000, "po_5", line=2), rec("transfer", "fee_txn_a", -233, "po_5", line=2)]
        result = self.one(recon, [payout("po_1", 100)])
        self.assertEqual([w["payout_id"] for w in result["rows_without_payout"]], ["po_5"])
        self.assertEqual(result["answers"][0]["status"], "not_proved")

    def test_yen_is_zero_decimal(self):
        recon = [
            rec("payment", "ch_a", 12000, "po_6", currency="JPY"),
            rec("transfer", "fee_txn_a", -432, "po_6", currency="JPY"),
        ]
        a = self.one(recon, [payout("po_6", 11568, currency="JPY")])["answers"][0]
        self.assertEqual((a["currency"], a["rows_net_minor"], a["status"]), ("JPY", 11568, "ties"))

    def test_receipts_chain(self):
        recon = [rec("payment", "ch_a", 100, "po_1")]
        result = self.one(recon, [payout("po_1", 100)])
        self.assertEqual(len(result["receipts"]), 1)
        self.assertTrue(gtn.verify_chain(result["receipts"]))

    def test_no_customer_name_in_answers(self):
        recon = [rec("payment", "ch_a", 100, "po_1")]
        recon[0].record["counterparty"] = {"name": "Jo Example"}
        result = self.one(recon, [payout("po_1", 100)])
        self.assertNotIn("Jo Example", str(result["answers"]))


class MixedCurrency(unittest.TestCase):
    def test_a_row_in_another_currency_is_never_added_to_the_payout(self):
        # A USD payout of 100.00 whose rows are 100.00 USD and 5.00 EUR: adding them would be wrong either way.
        rows = [
            rec("payment", "ch_usd", 10000, "po_MIX", line=2),
            rec("payment", "ch_eur", 500, "po_MIX", currency="EUR", line=3),
        ]
        result = gtn.prove(rows, [payout("po_MIX", 10000)])
        (a,) = result["answers"]
        self.assertEqual((a["status"], a["rows_net_minor"], a["difference_minor"]), ("not_proved", None, None))
        why = result["whys"]["po_MIX"]
        self.assertIn("USD", why)
        self.assertIn("EUR", why)
        self.assertIn("recon.csv line 3", why)
        self.assertNotIn("recon.csv line 2", why)

    def test_rows_in_the_payouts_currency_still_tie(self):
        rows = [rec("payment", "ch_a", 10000, "po_ONE", currency="usd", line=2)]
        (a,) = gtn.prove(rows, [payout("po_ONE", 10000, currency="USD")])["answers"]
        self.assertEqual(a["status"], "ties")


if __name__ == "__main__":
    unittest.main()
