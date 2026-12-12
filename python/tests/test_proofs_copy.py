# SPDX-License-Identifier: Apache-2.0
"""The Proofs files this repository carries must be the pinned Quarter Proofs release's own files, byte for byte.

Quarter Flows' pipeline steps and `quarter-money proofs` import them in process, so a fix in Quarter Proofs reaches them
only when the copy moves with the pin. This test fails the moment the pin moves without the copy, or the copy is
edited here. It needs the pinned engine (scripts/fetch-engines.py; CI fetches it).
"""

import os
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENGINE = ROOT / "engines" / "proofs" / "python" / "quarter"
OURS = ROOT / "python" / "quarter"
SHARED = ("money.py", "bizdays.py", "files.py", *sorted(f"nickel/{p.name}" for p in (OURS / "nickel").glob("*.py")))


class ProofsCopy(unittest.TestCase):
    def test_every_shared_file_is_the_pinned_releases(self):
        if not ENGINE.is_dir():
            # A guard that passes by not running is no guard. On CI a missing engine is a failure; only a local run
            # without the engines may skip.
            if os.environ.get("CI"):
                self.fail("the pinned Quarter Proofs engine is not fetched, so the copy cannot be checked")
            self.skipTest("run scripts/fetch-engines.py first")
        self.assertIn("nickel/payouts.py", SHARED)
        for name in SHARED:
            with self.subTest(name):
                self.assertTrue((ENGINE / name).is_file(), f"{name} is not in the pinned Quarter Proofs")
                self.assertEqual((OURS / name).read_bytes(), (ENGINE / name).read_bytes(), name)


if __name__ == "__main__":
    unittest.main()
