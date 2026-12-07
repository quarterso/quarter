# SPDX-License-Identifier: Apache-2.0
"""scripts/release-check.py --strict compares every tools.lock pin with its repo's latest release. The network call is
stubbed here: a pin behind fails, a pin behind with a written held_back passes and prints the reason, a current pin
passes, and a GitHub that cannot be asked fails closed."""

import contextlib
import importlib.util
import io
import os
import sys
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location("release_check", ROOT / "scripts/release-check.py")
release_check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(release_check)


def lock(**extra):
    return {"repo": "quarterso/watch", "version": "0.3.2", "tag": "v0.3.2", **extra}


def latest(tag):
    return lambda repo: tag


class PinsBehind(unittest.TestCase):
    def test_an_engine_behind_its_latest_release_fails(self):
        bad, said = release_check.pins_behind({"watch": lock()}, latest("v0.3.5"))
        self.assertEqual(len(bad), 1)
        self.assertIn("pins v0.3.2, but quarterso/watch has released v0.3.5", bad[0])
        self.assertIn('"held_back"', bad[0])
        self.assertEqual(said, [])

    def test_an_engine_behind_with_a_written_reason_passes_and_says_it(self):
        bad, said = release_check.pins_behind(
            {"watch": lock(held_back="0.3.5 changes the alert format")}, latest("v0.3.5")
        )
        self.assertEqual(bad, [])
        self.assertEqual(said, ["pin watch: v0.3.2 held back from v0.3.5: 0.3.5 changes the alert format"])

    def test_a_blank_reason_is_no_reason(self):
        bad, _ = release_check.pins_behind({"watch": lock(held_back="  ")}, latest("v0.3.5"))
        self.assertEqual(len(bad), 1)

    def test_an_engine_at_its_latest_release_passes(self):
        bad, said = release_check.pins_behind({"watch": lock()}, latest("v0.3.2"))
        self.assertEqual((bad, said), ([], ["pin watch: v0.3.2 is the latest release"]))

    def test_versions_compare_as_numbers_not_text(self):
        bad, _ = release_check.pins_behind({"proofs": lock(tag="v0.3.9")}, latest("v0.3.17"))
        self.assertEqual(len(bad), 1)
        bad, _ = release_check.pins_behind({"proofs": lock(tag="v0.3.17")}, latest("v0.3.9"))
        self.assertEqual(bad, [])

    def test_github_not_answering_fails_closed(self):
        def unreachable(repo):
            raise OSError("could not resolve host")

        bad, said = release_check.pins_behind({"watch": lock()}, unreachable)
        self.assertEqual(said, [])
        self.assertIn("could not be read (could not resolve host)", bad[0])

    def test_without_strict_the_check_is_skipped_and_says_so(self):
        out = io.StringIO()
        before = os.getcwd()
        os.chdir(ROOT)
        self.addCleanup(os.chdir, before)
        guard = mock.patch.object(release_check, "pins_behind", side_effect=AssertionError("asked GitHub"))
        with mock.patch.object(sys, "argv", ["release-check.py"]), guard, contextlib.redirect_stdout(out):
            release_check.main()
        self.assertIn("pins: NOT CHECKED against the latest releases", out.getvalue())


if __name__ == "__main__":
    unittest.main()
