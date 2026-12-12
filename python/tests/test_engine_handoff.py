# SPDX-License-Identifier: Apache-2.0
"""`quarter-money ingest`, `quarter-money watch` and `quarter-money flows` run the engines tools.lock pins, never a copy in this repo.

Each command finds its engine in the engines folder, checks its SHA-256 against tools.lock, and hands it the
arguments. A missing or changed engine is refused with exit 2; there is nothing to fall back on.

The fixtures: fixtures/ar holds two accounts-receivable aging summaries in the exact layouts QuickBooks Online and
Xero export (rows, cell positions, total rows, Xero's ca="1" SUM formulas), with invented names and amounts; they are
quarterso/ingest's fixtures of the same name. The vendors' own demo exports are read only when QUARTER_REAL_EXPORTS
names a folder holding them. fixtures/watch-personal is
quarterso/watch's examples/watch-personal at v0.3.5 (made-up statements), the example the old in-repo copy refused.

These tests need the pinned engines (scripts/fetch-engines.py; CI fetches them). On CI a missing engine is a
failure, not a skip: a guard that passes by not running is no guard.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENGINES = Path(os.environ.get("QUARTER_ENGINES", ROOT / "engines"))
QUARTER = ROOT / "python/bin/quarter-money"
FIXTURES = Path(__file__).resolve().parent / "fixtures"
AR = (
    FIXTURES / "ar/quickbooks-ar-aging-summary.csv",
    FIXTURES / "ar/xero-ar-aging-summary.xlsx",
)
REAL = ("quickbooks-sample-ar-aging-summary-2026-12-06.csv", "xero-demo-us-ar-aging-summary-2026-12-31.xlsx")


def quarter(*args, cwd=None, env=None):
    base = {k: v for k, v in os.environ.items() if k != "QUARTER_INGEST_BIN"}
    return subprocess.run(
        [sys.executable, "-I", str(QUARTER), *map(str, args)],
        cwd=cwd,
        env={**base, **(env or {})},
        capture_output=True,
        text=True,
        check=False,
    )


class PinnedEngines(unittest.TestCase):
    def setUp(self):
        if not (ENGINES / "ingest").is_dir():
            if os.environ.get("CI"):
                self.fail("the pinned engines are not fetched, so the hand-offs cannot be checked")
            self.skipTest("run scripts/fetch-engines.py first")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)

    def test_ingest_check_reads_both_aging_layouts_with_no_problems(self):
        for path, rows in zip(AR, (17, 6)):
            with self.subTest(path.name):
                done = quarter("ingest", "check", path)
                self.assertEqual(done.returncode, 0, done.stderr)
                got = json.loads(done.stdout)
                self.assertEqual(got["problems"], [])
                self.assertEqual(
                    [(r["kind"], r["records"]) for r in got["reads_as"]], [("books", rows)], got["reads_as"]
                )

    def test_the_usage_says_a_callers_quarter_ingest_bin_is_not_hash_checked(self):
        done = subprocess.run(
            [sys.executable, "-I", str(QUARTER)], capture_output=True, text=True, check=False, env=dict(os.environ)
        )
        self.assertEqual(done.returncode, 2)
        self.assertIn("If you set QUARTER_INGEST_BIN, they use that binary", done.stderr)
        self.assertIn("its SHA-256 is not checked", done.stderr)

    def test_ingest_check_reads_the_real_demo_exports_when_given(self):
        folder = os.environ.get("QUARTER_REAL_EXPORTS")
        if not folder:
            self.skipTest("set QUARTER_REAL_EXPORTS to the folder of real demo-company exports")
        for name, rows in zip(REAL, (17, 6)):
            with self.subTest(name):
                done = quarter("ingest", "check", Path(folder) / name)
                self.assertEqual(done.returncode, 0, done.stderr)
                got = json.loads(done.stdout)
                self.assertEqual(got["problems"], [])
                self.assertEqual([(r["kind"], r["records"]) for r in got["reads_as"]], [("books", rows)])

    def test_ingest_is_the_pinned_release_whatever_quarter_ingest_bin_says(self):
        done = quarter("ingest", "--version", env={"QUARTER_INGEST_BIN": "/nonexistent/quarter-ingest"})
        self.assertEqual(done.returncode, 0, done.stderr)
        lock = json.loads((ROOT / "tools.lock").read_text(encoding="utf-8"))
        self.assertEqual(done.stdout.split(), ["quarter-ingest", lock["tools"]["ingest"]["version"]])

    def test_watch_run_on_personal_statements_fires_the_new_subscription_monitor(self):
        here = self.tmp / "watch-personal"
        shutil.copytree(FIXTURES / "watch-personal", here)
        done = quarter("watch", "run", "pipeline.toml", "--at", "2026-12-01T06:00:00Z", cwd=here)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("new-subscriptions=firing", done.stdout)
        self.assertTrue((here / "alerts.jsonl").is_file())

    def test_flows_check_passes_on_the_flows_example(self):
        done = quarter("flows", "check", ROOT / "examples/flows/pipeline.toml")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.strip(), "payouts-vs-bank: 2 sources, 1 step, 2 checks, 2 outputs")

    def test_each_hand_off_refuses_when_its_engine_is_missing(self):
        empty = self.tmp / "engines"
        empty.mkdir()
        for name, args in (("ingest", ["--version"]), ("watch", ["check", "p.toml"]), ("flows", ["check", "p.toml"])):
            with self.subTest(name):
                done = quarter(name, *args, env={"QUARTER_ENGINES": str(empty)})
                self.assertEqual((done.returncode, done.stdout), (2, ""))
                self.assertIn(f"engine {name} not found", done.stderr)
                self.assertIn(f"`quarter-money {name}` runs the pinned Quarter", done.stderr)

    def test_each_hand_off_refuses_a_changed_engine(self):
        engines = self.tmp / "engines"
        shutil.copytree(ENGINES, engines, symlinks=True)
        (engines / "ingest/quarter-ingest").write_bytes((engines / "ingest/quarter-ingest").read_bytes() + b"\0")
        with open(engines / "watch/quarter-watch.pyz", "ab") as f:
            f.write(b"\0")
        flows_cli = engines / "flows/python/quarter/pipeline/cli.py"
        flows_cli.write_text(flows_cli.read_text(encoding="utf-8") + "\n# changed\n", encoding="utf-8")
        for name in ("ingest", "watch", "flows"):
            with self.subTest(name):
                done = quarter(name, "--version", env={"QUARTER_ENGINES": str(engines)})
                self.assertEqual((done.returncode, done.stdout), (2, ""))
                self.assertIn(f"engine {name} does not match tools.lock", done.stderr)


if __name__ == "__main__":
    unittest.main()
