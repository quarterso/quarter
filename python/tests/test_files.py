# SPDX-License-Identifier: Apache-2.0
"""quarter.files: reading through the quarter-ingest binary's record contract (D662, one reader).

Most tests use a stand-in binary that prints canned output. The last runs the real binary when QUARTER_INGEST_BIN is
set (CI and the laptop do), and is skipped otherwise.
"""

import os
import sys
import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stand_in import CONTRACT, StandIn, lines

from quarter import files

BANK_LINE = {
    "line": 4,
    "kind": "bank-file",
    "file": "operating.bai",
    "record": {
        "type": "bank_line",
        "amount_minor": 1748860,
        "currency": "USD",
        "occurred_at": "2026-09-18",
        "external_id": "bafp_1",
        "counterparty": {"name": "STRIPE TRANSFER po_1AbC"},
        "account": "acctfp0123456789",
        "refs": [{"type": "payout", "source": "stripe", "external_id": "po_9RefOnly"}],
    },
}
PAYOUT = {
    "line": 2,
    "kind": "stripe",
    "file": "payouts.csv",
    "record": {
        "type": "payout",
        "amount_minor": 5000,
        "currency": "EUR",
        "occurred_at": "2026-11-02T08:00:00Z",
        "external_id": "po_9XyZ",
        "refs": [{"type": "transfer", "source": "stripe", "external_id": "txn_1"}],
    },
}


class Reads(unittest.TestCase):
    def test_a_bank_line_is_a_bank_record_citing_its_line(self):
        with StandIn(lines(CONTRACT, BANK_LINE)):
            [r] = files.read("operating.bai")
        self.assertEqual(r.side, "bank")
        self.assertEqual((r.amount_minor, r.currency, r.occurred_on), (1748860, "USD", date(2026, 9, 18)))
        self.assertEqual(r.source_id, "bafp_1")
        self.assertIn("po_1AbC", r.keys)  # from the counterparty text
        self.assertIn("po_9RefOnly", r.keys)  # from a payout ref the reader found in a reference
        self.assertEqual((r.line, r.file, r.kind), (4, "operating.bai", "bank-file"))

    def test_a_processor_payout_keeps_its_outflow_currency_and_refs(self):
        with StandIn(lines(CONTRACT, PAYOUT)):
            [r] = files.read("payouts.csv", kind="stripe")
        self.assertEqual((r.side, r.type, r.amount_minor, r.currency), ("processor", "payout", 5000, "EUR"))
        self.assertEqual(r.occurred_on, date(2026, 11, 2))
        self.assertTrue({"po_9XyZ", "txn_1"} <= r.keys)

    def test_an_unknown_contract_is_refused(self):
        with (
            StandIn(lines({**CONTRACT, "contract": "quarter-files-read/2"}, BANK_LINE)),
            self.assertRaises(files.ContractUnknown),
        ):
            files.read("operating.bai")

    def test_a_binary_without_the_contract_line_is_refused(self):
        with StandIn(""), self.assertRaises(files.ContractUnknown):
            files.read("operating.bai")

    def test_the_readers_refusal_comes_back_in_its_own_words(self):
        with (
            StandIn(stderr="quarter-ingest: line 3: the amount is not a number\n", code=1),
            self.assertRaises(files.ReadRefused) as cm,
        ):
            files.read("bad.csv")
        self.assertEqual(str(cm.exception), "line 3: the amount is not a number")

    def test_a_file_named_like_a_flag_is_passed_after_the_end_of_options(self):
        with StandIn(lines(CONTRACT)), mock.patch.object(files.subprocess, "run", wraps=files.subprocess.run) as run:
            files.read("-v.csv")
        argv = run.call_args.args[0]
        self.assertEqual(argv[-2:], ["--", "-v.csv"])

    def test_books_and_vendor_lists_are_not_read_here(self):
        books = {
            "line": None,
            "kind": "books",
            "file": "gl.csv",
            "record": {"type": "ledger_line", "amount_minor": 100, "day": "2026-11-01"},
        }
        with StandIn(lines(CONTRACT, books)), self.assertRaises(files.ReadRefused):
            files.read("gl.csv")

    def test_the_binary_is_found_beside_quarter_pyz_after_the_setting_and_before_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            beside = folder / "quarter-ingest"
            beside.write_text("#!/bin/sh\n")
            beside.chmod(0o755)
            pyz = folder / "quarter-money.pyz"
            with (
                mock.patch.object(files.sys, "argv", [str(pyz)]),
                mock.patch.dict(os.environ, {"QUARTER_INGEST_BIN": ""}),
            ):
                self.assertEqual(files.binary(), str(beside.resolve()))
                with mock.patch.dict(os.environ, {"QUARTER_INGEST_BIN": "/opt/q/quarter-ingest"}):
                    self.assertEqual(files.binary(), "/opt/q/quarter-ingest")
            with (
                mock.patch.object(files.sys, "argv", [str(folder / "elsewhere" / "quarter-money.pyz")]),
                mock.patch.dict(os.environ, {"QUARTER_INGEST_BIN": ""}),
                mock.patch.object(files.shutil, "which", return_value="/usr/local/bin/quarter-ingest"),
            ):
                self.assertEqual(files.binary(), "/usr/local/bin/quarter-ingest")

    def test_no_binary_says_where_it_looked(self):
        with (
            mock.patch.dict(os.environ, {"QUARTER_INGEST_BIN": ""}),
            mock.patch.object(files.shutil, "which", return_value=None),
            self.assertRaises(files.BinaryMissing) as cm,
        ):
            files.read("operating.bai")
        self.assertIn("QUARTER_INGEST_BIN", str(cm.exception))
        self.assertIn("PATH", str(cm.exception))


FIXTURES = Path(__file__).resolve().parents[2] / "fixtures"


@unittest.skipUnless(os.environ.get("QUARTER_INGEST_BIN"), "set QUARTER_INGEST_BIN to the built quarter-ingest to run")
class RealBinary(unittest.TestCase):
    def test_the_bai2_fixture_reads_through_the_real_binary(self):
        records = files.read(FIXTURES / "bankfiles" / "operating.bai")
        self.assertTrue(records)
        for r in records:
            self.assertEqual(r.side, "bank")
            self.assertIsInstance(r.line, int)

    def test_a_payout_reads_as_its_outflow_to_the_bank_positive(self):
        # The stand-ins above use this sign; this pins it to what the real reader writes.
        records = files.read(FIXTURES.parent / "examples" / "flows" / "exports" / "payouts.csv", kind="stripe")
        by_id = {r.source_id: r.amount_minor for r in records if r.type == "payout"}
        self.assertEqual(by_id["po_1ExampleLanded"], 174860)
        self.assertTrue(all(v > 0 for v in by_id.values()), by_id)

    def test_the_payout_report_fixture_reads_as_processor_payouts(self):
        records = files.read(FIXTURES / "processor" / "stripe-payout-reconciliation.csv", kind="stripe")
        self.assertTrue(records)
        self.assertTrue(all(r.side == "processor" for r in records))


if __name__ == "__main__":
    unittest.main()
