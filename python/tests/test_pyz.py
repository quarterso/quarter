# SPDX-License-Identifier: Apache-2.0
"""quarter.pyz, built by scripts/build-pyz.py as the release builds it, exits with main()'s code: 0, 1 or 2.

A pyz built with zipapp's -m option exited 0 even when a payout was late or missing (found by the R1 archive smoke)."""

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stand_in import StandIn
from test_proofs_cli import BANK, LANDED, PAYOUTS

ROOT = Path(__file__).resolve().parents[2]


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
        cls.pyz = _builder().build(cls.dir / "quarter.pyz")
        (cls.dir / "payouts.csv").write_text("payouts report bytes")
        (cls.dir / "bank.csv").write_text("bank statement bytes")

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def run_pyz(self, *args, payouts=PAYOUTS):
        with StandIn(outputs={"payouts.csv": payouts, "bank.csv": BANK}):
            return subprocess.run(
                [sys.executable, "-I", str(self.pyz), *args], capture_output=True, text=True, check=False
            )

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
