# SPDX-License-Identifier: Apache-2.0
"""Run every test in verify/tests. Exits 1 when a test fails, and also when no test ran at all."""
import sys
import unittest
from pathlib import Path

here = Path(__file__).resolve().parent / "tests"
suite = unittest.defaultTestLoader.discover(str(here), top_level_dir=str(here))
result = unittest.TextTestRunner(verbosity=1).run(suite)
if result.testsRun == 0:
    print("no tests ran: the test folder was not found or nothing in it was collected", file=sys.stderr)
    sys.exit(1)
sys.exit(0 if result.wasSuccessful() else 1)
