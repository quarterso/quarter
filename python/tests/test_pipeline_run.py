# SPDX-License-Identifier: Apache-2.0
"""Running a pipeline file: sources read once through the readers, the Quarter Proofs match, checks, outputs with lineage, a
run record and a hash-chained receipt per run. The reader is a stand-in printing recorded JSON lines."""

import contextlib
import csv
import io
import json
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stand_in import CONTRACT, StandIn, lines

from quarter import cli
from quarter.pipeline import execute, spec


def payout(pid, minor, arrival, line):
    return {
        "line": line,
        "kind": "stripe",
        "file": "payouts.csv",
        "record": {
            "type": "payout",
            "external_id": pid,
            "occurred_at": arrival,
            "amount_minor": minor,
            "currency": "USD",
            "status": "posted",
        },
    }


def credit(day, minor, line, cites=None, ref=None):
    rec = {
        "type": "bank_line",
        "external_id": f"bafp_{line}",
        "occurred_at": day,
        "amount_minor": minor,
        "currency": "USD",
        "counterparty": {"name": "STRIPE TRANSFER A Person"},
    }
    if cites:
        rec["refs"] = [{"type": "payout", "source": "stripe", "external_id": cites}]
    if ref:
        rec["references"] = [{"kind": "bank", "id": ref}]
    return {"line": line, "kind": "bank-file", "file": "statement.bai", "record": rec}


PAYOUTS = lines(
    CONTRACT,
    payout("po_A", 10000, "2026-11-02", 2),
    payout("po_B", 20000, "2026-11-03", 3),
    payout("po_C", 30000, "2026-11-04", 4),
)
BANK = lines(
    CONTRACT,
    credit("2026-11-02", 10000, 4, cites="po_A", ref="BK-1"),
    credit("2026-11-05", 20000, 5),
    credit("2026-11-20", -500, 6),
)
FILE = """
[pipeline]
name = "payouts-vs-bank"

[[source]]
id = "payouts"
file = "exports/payouts.csv"
as = "stripe"

[[source]]
id = "bank"
file = "exports/statement.bai"

[[step]]
use = "match"
payouts = "payouts"
bank = "bank"

[[check]]
rule = "payout_missing"

[[output]]
to = "out/payouts.csv"

[[output]]
to = "out/payouts.jsonl"

[[output]]
to = "out/payouts.sqlite"
"""


class Run(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name).resolve()
        (self.dir / "exports").mkdir()
        (self.dir / "exports/payouts.csv").write_text("payout report bytes")
        (self.dir / "exports/statement.bai").write_text("bank file bytes")
        self.file = self.dir / "pipeline.toml"
        self.file.write_text(FILE)
        self.use(StandIn(outputs={"payouts.csv": PAYOUTS, "statement.bai": BANK}))

    def use(self, reader):
        reader.__enter__()
        self.addCleanup(reader.__exit__)

    def run_it(self, text=None, now="2026-12-03T12:00:00+00:00"):
        if text:
            self.file.write_text(text)
        return execute.run(spec.load(self.file), now=now)

    def test_a_run_matches_fails_the_check_with_its_rows_and_writes_everything(self):
        rec = self.run_it()
        self.assertEqual((rec["status"], rec["failed_step"]), ("failed", "check payout_missing"))
        self.assertIn("po_C", rec["steps"][-1]["detail"])
        self.assertEqual(
            [s["step"] for s in rec["steps"]], ["read payouts", "read bank", "match", "check payout_missing"]
        )
        with (self.dir / "out/payouts.csv").open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
        self.assertEqual(
            [(r["payout_id"], r["status"]) for r in rows], [("po_A", "landed"), ("po_B", "late"), ("po_C", "missing")]
        )
        # Lineage: every row names the source lines it came from.
        self.assertEqual(rows[0]["payout_line"], "payouts.csv line 2")
        self.assertEqual(rows[0]["bank_where"], "statement.bai line 4")
        self.assertEqual(rows[0]["arrival_from"], "effective_at")
        db = sqlite3.connect(self.dir / "out/payouts.sqlite")
        self.addCleanup(db.close)
        self.assertEqual(db.execute("SELECT count(*), sum(amount_minor) FROM answers").fetchone(), (3, 60000))
        jsonl = [json.loads(x) for x in (self.dir / "out/payouts.jsonl").read_text().splitlines()]
        self.assertEqual(jsonl[1]["business_days_late"], 2)
        self.assertNotIn("A Person", (self.dir / "out/payouts.jsonl").read_text())
        saved = json.loads(Path(rec["record_file"]).read_text())
        self.assertEqual(saved["receipt"]["receipt_sha256"], rec["receipt"]["receipt_sha256"])
        self.assertEqual(saved["receipt"]["signed"], False)
        self.assertEqual(set(saved["inputs"]), {"exports/payouts.csv", "exports/statement.bai"})
        self.assertTrue(execute.verify_runs(self.dir))

    def test_reruns_write_the_same_bytes_and_chain_their_receipts(self):
        first = self.run_it()
        before = {p.name: p.read_bytes() for p in (self.dir / "out").iterdir()}
        second = self.run_it(now="2026-12-04T12:00:00+00:00")
        self.assertEqual({p.name: p.read_bytes() for p in (self.dir / "out").iterdir()}, before)
        self.assertEqual(second["receipt"]["prev_receipt_sha256"], first["receipt"]["receipt_sha256"])
        self.assertEqual(second["receipt"]["outputs"], first["receipt"]["outputs"])
        self.assertTrue(execute.verify_runs(self.dir))
        record = Path(first["record_file"])
        saved = json.loads(record.read_text())
        saved["receipt"]["checks"] = "edited"
        record.write_text(json.dumps(saved))
        self.assertFalse(execute.verify_runs(self.dir))

    def test_a_late_check_with_a_threshold(self):
        text = FILE.replace('rule = "payout_missing"', 'rule = "payout_late"\nafter_business_days = 2')
        self.assertEqual(self.run_it(text)["status"], "ok")
        text = FILE.replace('rule = "payout_missing"', 'rule = "payout_late"\nafter_business_days = 1')
        rec = self.run_it(text)
        self.assertEqual(rec["failed_step"], "check payout_late")
        self.assertIn("po_B", rec["steps"][-1]["detail"])

    def test_a_refused_source_stops_the_run_in_the_readers_words(self):
        self.use(StandIn(stderr="quarter-ingest: line 3: the amount is not a number\n", code=1))
        rec = self.run_it()
        self.assertEqual((rec["status"], rec["failed_step"]), ("failed", "read payouts"))
        self.assertEqual(rec["steps"][0]["detail"], "exports/payouts.csv: line 3: the amount is not a number")
        self.assertFalse((self.dir / "out").exists())

    def test_a_missing_source_file_is_named(self):
        (self.dir / "exports/statement.bai").unlink()
        rec = self.run_it()
        self.assertEqual(rec["failed_step"], "read bank")
        self.assertIn("exports/statement.bai: no such file", rec["steps"][1]["detail"])


class Cli(Run):
    def cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main([str(a) for a in args])
        return code, out.getvalue(), err.getvalue()

    def test_check_run_and_runs(self):
        code, out, _ = self.cli("flows", "check", self.file)
        self.assertEqual(code, 0)
        self.assertIn("payouts-vs-bank: 2 sources, 1 step, 1 check, 3 outputs", out)
        code, out, _ = self.cli("flows", "run", self.file)
        self.assertEqual(code, 1)
        self.assertIn("check payout_missing: failed", out)
        self.assertIn("- po_C 300.00 USD, expected 2026-11-04: missing.", out)
        code, out, _ = self.cli("flows", "runs", self.dir)
        self.assertEqual(code, 0)
        self.assertIn("payouts-vs-bank failed", out)
        self.assertIn("receipts chain: ok", out)

    def test_a_product_is_named_first(self):
        for args in ((), ("check", self.file), ("nope", "run", self.file)):
            self.assertEqual(self.cli(*args)[0], 2)

    def test_a_bad_file_is_exit_2_before_anything_runs(self):
        self.file.write_text(FILE.replace('use = "match"', 'use = "shell"'))
        code, _, err = self.cli("flows", "run", self.file)
        self.assertEqual(code, 2)
        self.assertIn("step shell is not known", err)
        self.assertFalse((self.dir / "runs").exists())


if __name__ == "__main__":
    unittest.main()
