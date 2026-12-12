# SPDX-License-Identifier: Apache-2.0
"""quarter-money.pyz, built by scripts/build-pyz.py as the release builds it, exits with main()'s code: 0, 1 or 2.

A pyz built with zipapp's -m option exited 0 even when a payout was late or missing (found by the R1 archive smoke)."""

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stand_in import StandIn
from test_proofs_cli import BANK, LANDED, PAYOUTS

ROOT = Path(__file__).resolve().parents[2]
ENGINES = ROOT / "engines"


def _builder():
    spec = importlib.util.spec_from_file_location("build_pyz", ROOT / "scripts" / "build-pyz.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Pyz(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.dir = Path(cls.tmp.name).resolve()
        cls.pyz = _builder().build(cls.dir / "quarter-money.pyz")
        (cls.dir / "payouts.csv").write_text("payouts report bytes")
        (cls.dir / "bank.csv").write_text("bank statement bytes")

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def run_pyz(self, *args, payouts=PAYOUTS, engines=ENGINES, lock=None):
        with StandIn(outputs={"payouts.csv": payouts, "bank.csv": BANK}):
            env = {
                **os.environ,
                "QUARTER_ENGINES": str(engines),
                "QUARTER_TOOLS_LOCK": str(lock or ROOT / "tools.lock"),
            }
            return subprocess.run(
                [sys.executable, "-I", str(self.pyz), *args], capture_output=True, text=True, check=False, env=env
            )

    def setUp(self):
        # `quarter-money proofs` runs the pinned Quarter Proofs release, so these need the engines. A guard that passes
        # by not running is no guard: on CI a missing engine fails; only a local run may skip.
        if not (ENGINES / "proofs").is_dir():
            if os.environ.get("CI"):
                self.fail("the pinned engines are not fetched (scripts/fetch-engines.py)")
            self.skipTest("run scripts/fetch-engines.py first")

    def test_with_no_engines_beside_it_proofs_refuses_and_says_where_they_must_be(self):
        run = self.run_pyz("proofs", "payouts", "a.csv", "b.csv", engines=self.dir / "none")
        self.assertEqual(run.returncode, 2)
        self.assertIn("runs the pinned Quarter Proofs release", run.stderr)
        self.assertIn("QUARTER_ENGINES", run.stderr)
        self.assertEqual(run.stdout, "")
        bare = self.run_pyz("proofs", "payouts", "a.csv", "b.csv", lock=self.dir / "no-tools.lock")
        self.assertEqual((bare.returncode, bare.stdout), (2, ""))
        self.assertIn("tools.lock could not be read", bare.stderr)
        self.assertNotIn("Traceback", bare.stderr)

    def proofs(self, out, payouts=PAYOUTS):
        files = (self.dir / "payouts.csv", self.dir / "bank.csv")
        return self.run_pyz("proofs", "payouts", *map(str, files), "--out", str(self.dir / out), payouts=payouts)

    def test_exit_1_when_a_payout_needs_a_look(self):
        run = self.proofs("late")
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertEqual(
            run.stdout.splitlines()[0],
            "3 payouts against the bank (2026-11-02 to 2026-11-20): 1 landed, 1 late, 1 missing.",
        )

    def test_the_old_name_gives_the_same_answer_and_exit_code(self):
        """quarter.pyz, until 0.5.0: the pinned engine's own answer, byte for byte, after one warning."""
        old = _builder().build(self.dir / "quarter.pyz", old_name=True)
        for out, payouts, code in (("same-late", PAYOUTS, 1), ("same-landed", LANDED, 0)):
            new = self.proofs(out, payouts=payouts)
            with mock.patch.object(self, "pyz", old):
                was = self.proofs(out + "-old", payouts=payouts)
            self.assertEqual((was.returncode, was.stdout.replace(out + "-old", out)), (code, new.stdout))
            self.assertEqual(new.returncode, code)
            self.assertEqual(was.stderr.replace(out + "-old", out).split("\n", 1)[1], new.stderr)
            self.assertIn("quarter.pyz is now quarter-money.pyz", was.stderr)
            files = [sorted((f.name, f.read_bytes()) for f in (self.dir / d).iterdir()) for d in (out, out + "-old")]
            self.assertEqual([n for n, _ in files[0]], [n for n, _ in files[1]])

    def test_exit_0_when_every_payout_landed(self):
        run = self.proofs("landed", payouts=LANDED)
        self.assertEqual(run.returncode, 0, run.stderr)

    def test_exit_2_on_a_usage_error(self):
        self.assertEqual(self.run_pyz("proofs").returncode, 2)
        self.assertEqual(self.run_pyz().returncode, 2)

    def test_holds_no_cached_bytecode(self):
        import zipfile

        with zipfile.ZipFile(self.pyz) as z:
            names = z.namelist()
        self.assertIn("__main__.py", names)
        self.assertFalse([n for n in names if "__pycache__" in n or n.endswith(".pyc")])


if __name__ == "__main__":
    unittest.main()
