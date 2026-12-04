# SPDX-License-Identifier: Apache-2.0
"""Independent spec tests for `quarter proofs gross-to-net`.

Written by the test-writer agent from the F3 spec, fixtures/processor/gross-to-net/{expected.json,README.md}
and the documented CLI contract ONLY. The gross-to-net implementation was never read. Expected values come
from expected.json (and, for the rows-without-a-payout buckets, derived by hand from the fixture CSV).

The receipts hash scheme (sha256 over the canonical body minus receipt_sha256) is the general nickel receipt
contract; this file recomputes it independently rather than calling the job's own verifier.
"""

import contextlib
import csv
import hashlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "python"))

from quarter import cli  # noqa: E402

FIX = ROOT / "fixtures" / "processor" / "gross-to-net"
RECON = FIX / "payout-reconciliation.csv"
PAYOUTS = FIX / "payouts.csv"
EXPECTED = json.loads((FIX / "expected.json").read_text(encoding="utf-8"))

# The 12 per-payout answer fields the spec names.
ANSWER_FIELDS = (
    "payout_id", "currency", "payout_minor", "charges_minor", "refunds_minor",
    "disputes_minor", "fees_minor", "other_minor", "rows_net_minor",
    "difference_minor", "rows", "status",
)


# --- independent receipt verifier (general nickel contract, not the job's code) ---

def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def verify_chain(rows: list[dict]) -> bool:
    prev = None
    for r in rows:
        body = {k: v for k, v in r.items() if k != "receipt_sha256"}
        if body.get("prev_receipt_sha256") != prev:
            return False
        if _sha(_canon(body).encode()) != r.get("receipt_sha256"):
            return False
        prev = r["receipt_sha256"]
    return True


def run_job(*args):
    """Run the CLI in-process against the real reader (QUARTER_INGEST_BIN) into a fresh empty --out dir."""
    out = Path(tempfile.mkdtemp()) / "proofs"
    sink_o, sink_e = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(sink_o), contextlib.redirect_stderr(sink_e):
        code = cli.main(["proofs", "gross-to-net", *[str(a) for a in args], "--out", str(out)])
    return code, out, sink_o.getvalue(), sink_e.getvalue()


class GrossToNetSpec(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not os.environ.get("QUARTER_INGEST_BIN"):
            raise unittest.SkipTest("QUARTER_INGEST_BIN must point at the quarter-ingest release binary")
        cls.code, cls.out, cls.stdout, cls.stderr = run_job(RECON, PAYOUTS)
        cls.answers_json = json.loads((cls.out / "answers.json").read_text(encoding="utf-8"))
        with (cls.out / "answers.csv").open(encoding="utf-8", newline="") as f:
            cls.answers_csv = list(csv.DictReader(f))

    # 1. every answer exactly
    def test_each_answer_matches_expected_json_exactly(self):
        got = {a["payout_id"]: a for a in self.answers_json["answers"]}
        want = {a["payout_id"]: a for a in EXPECTED["answers"]}
        self.assertEqual(set(got), set(want), "payout ids in answers.json differ from expected.json")
        for pid, w in want.items():
            g = got[pid]
            for field in ANSWER_FIELDS:
                self.assertEqual(g.get(field), w[field], f"{pid}.{field}")

    def test_counts_match_expected(self):
        self.assertEqual(self.answers_json.get("counts"), EXPECTED["counts"])

    def test_exit_code_is_1_when_a_payout_needs_a_look(self):
        # fixture has one 'off' and one 'not_proved', so the contract says exit 1.
        self.assertEqual(self.code, 1)

    # rows_without_a_payout
    def test_rows_without_a_payout_listed(self):
        self.assertEqual(self.answers_json.get("rows_without_payout"), EXPECTED["rows_without_payout"])

    def test_rows_without_a_payout_entry_in_csv(self):
        # po_GTN5NoPayout: one charge row, gross 70.00 -> 7000, fee 2.33 -> -233, net 6767 (derived from the fixture CSV).
        rows = {r["payout_id"]: r for r in self.answers_csv}
        self.assertIn("po_GTN5NoPayout", rows)
        r = rows["po_GTN5NoPayout"]
        self.assertEqual(r["status"], "rows_without_a_payout")
        self.assertEqual(r["charges_minor"], "7000")
        self.assertEqual(r["refunds_minor"], "0")
        self.assertEqual(r["disputes_minor"], "0")
        self.assertEqual(r["fees_minor"], "-233")
        self.assertEqual(r["other_minor"], "0")
        self.assertEqual(r["rows_net_minor"], "6767")
        self.assertEqual(r["rows"], "1")

    def test_answers_csv_matches_expected_minor_units(self):
        rows = {r["payout_id"]: r for r in self.answers_csv}
        for w in EXPECTED["answers"]:
            r = rows[w["payout_id"]]
            for field in ANSWER_FIELDS[2:11]:  # the minor-unit / count numeric fields
                want = "" if w[field] is None else str(w[field])
                self.assertEqual(r[field], want, f"csv {w['payout_id']}.{field}")
            self.assertEqual(r["status"], w["status"], f"csv {w['payout_id']}.status")
            self.assertEqual(r["currency"], w["currency"])

    # 2. byte-identical reruns
    def test_reruns_are_byte_identical(self):
        _, out1, _, _ = run_job(RECON, PAYOUTS)
        _, out2, _, _ = run_job(RECON, PAYOUTS)
        for name in ("answers.json", "answers.csv"):
            self.assertEqual(
                (out1 / name).read_bytes(), (out2 / name).read_bytes(), f"{name} differs between runs"
            )

    # 3. receipts chain verifies; a tampered line fails
    def test_receipts_chain_verifies(self):
        rows = [json.loads(x) for x in (self.out / "receipts.jsonl").read_text(encoding="utf-8").splitlines()]
        self.assertEqual(len(rows), len(EXPECTED["answers"]))
        self.assertTrue(verify_chain(rows), "untouched receipts chain must verify")

    def test_tampered_receipt_fails_verification(self):
        text = (self.out / "receipts.jsonl").read_text(encoding="utf-8")
        lines = text.splitlines()
        # mutate exactly one line: flip a status inside its recorded answer.
        self.assertIn('"status":"ties"', lines[0])
        lines[0] = lines[0].replace('"status":"ties"', '"status":"off"', 1)
        rows = [json.loads(x) for x in lines]
        self.assertFalse(verify_chain(rows), "a mutated receipt line must break the chain")

    # 4. no customer name or email in any output
    def test_no_customer_pii_in_any_output(self):
        secrets = set()
        with RECON.open(encoding="utf-8", newline="") as f:
            for row in csv.DictReader(f):
                for col in ("customer_email", "customer_name"):
                    v = (row.get(col) or "").strip()
                    if v:
                        secrets.add(v)
        self.assertTrue(secrets, "fixture should contain customer names/emails to search for")
        for path in sorted(self.out.iterdir()):
            if not path.is_file():
                continue
            blob = path.read_text(encoding="utf-8", errors="replace")
            for s in secrets:
                self.assertNotIn(s, blob, f"{s!r} leaked into {path.name}")

    # 5. yen (zero-decimal) and negative payout
    def test_yen_zero_decimal_payout(self):
        got = {a["payout_id"]: a for a in self.answers_json["answers"]}["po_GTN6Yen"]
        want = {a["payout_id"]: a for a in EXPECTED["answers"]}["po_GTN6Yen"]
        self.assertEqual(got["currency"], "JPY")
        for field in ANSWER_FIELDS:
            self.assertEqual(got.get(field), want[field], f"yen.{field}")
        # 12000 yen is 12000 minor units (exponent 0), fees 432 -> charges 12000, payout 11568.
        self.assertEqual(got["charges_minor"], 12000)
        self.assertEqual(got["fees_minor"], -432)
        self.assertEqual(got["payout_minor"], 11568)

    def test_negative_payout_is_a_bank_debit(self):
        got = {a["payout_id"]: a for a in self.answers_json["answers"]}["po_GTN8Negative"]
        want = {a["payout_id"]: a for a in EXPECTED["answers"]}["po_GTN8Negative"]
        for field in ANSWER_FIELDS:
            self.assertEqual(got.get(field), want[field], f"negative.{field}")
        self.assertEqual(got["payout_minor"], -11146)
        self.assertEqual(got["status"], "ties")

    # 6. real export (opt-in via env var, else skip)
    @unittest.skipUnless(os.environ.get("QUARTER_REAL_STRIPE"), "no real Stripe export yet")
    def test_real_exports_every_payout_ties(self):
        recon = Path(os.environ["QUARTER_REAL_STRIPE"]) / "stripe" / "payout-reconciliation.csv"
        self.assertTrue(recon.is_file(), f"expected a real reconciliation export at {recon}")
        code, out, _, _ = run_job(recon)
        data = json.loads((out / "answers.json").read_text(encoding="utf-8"))
        statuses = [a["status"] for a in data["answers"]]
        self.assertTrue(statuses, "real export had no payouts")
        self.assertEqual(set(statuses), {"ties"}, f"every real payout must tie, saw {sorted(set(statuses))}")
        self.assertEqual(code, 0)


if __name__ == "__main__":
    unittest.main()
