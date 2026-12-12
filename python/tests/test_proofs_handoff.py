# SPDX-License-Identifier: Apache-2.0
"""`quarter-money proofs` is the pinned Quarter Proofs release: every job it has, the same answers, the same exit code.

There is one Proofs command, not two. These run the real pinned engines (scripts/fetch-engines.py; CI fetches them).
"""

import contextlib
import io
import os
import shutil
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from test_mcp import ENG, ING, _engines, _ref_proofs, _sandbox

from quarter import cli, mcp


def run(*args):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = cli.main(["proofs", *map(str, args)])
    return code, out.getvalue(), err.getvalue()


class Handoff(unittest.TestCase):
    def setUp(self):
        if not ING.exists():
            # A guard that passes by not running is no guard: on CI a missing engine fails; a local run may skip.
            if os.environ.get("CI"):
                self.fail("the pinned engines are not fetched (scripts/fetch-engines.py)")
            self.skipTest("run scripts/fetch-engines.py first")
        self.folder = _sandbox()
        self.addCleanup(lambda: shutil.rmtree(self.folder, ignore_errors=True))
        env = mock.patch.dict(os.environ, {"QUARTER_ENGINES": str(ENG), "QUARTER_INGEST_BIN": str(ING)})
        env.start()
        self.addCleanup(env.stop)

    def test_payouts_gives_the_pinned_engines_answers_and_exit_code(self):
        files = [self.folder / "payouts.csv", self.folder / "bank.csv"]
        code, out, _ = run("payouts", *files, "--out", self.folder / "cli-out")
        want_code, want_summary, want_answers = _ref_proofs("payouts", [str(f) for f in files], [])
        self.assertEqual(code, want_code)
        self.assertEqual((self.folder / "cli-out" / "answers.csv").read_text(), want_answers)
        self.assertTrue(out.startswith(want_summary.splitlines()[0]))

    def test_the_same_files_give_the_same_answers_over_the_command_and_over_mcp(self):
        files = [self.folder / "payouts.csv", self.folder / "bank.csv"]
        run("payouts", *files, "--out", self.folder / "cli-out")
        server = mcp.Server(self.folder, engines=_engines())
        self.addCleanup(server.close)
        over_mcp = server.proofs_payouts({"payouts": "payouts.csv", "bank": "bank.csv"})
        answers = (self.folder / "cli-out" / "answers.csv").read_text()
        self.assertEqual(mcp.mask_csv(answers), over_mcp["answers_csv"])

    def test_every_job_of_the_pinned_release_is_there_not_three(self):
        code, _, err = run()
        self.assertEqual(code, 2)
        for job in (
            "payouts",
            "gross-to-net",
            "webhooks",
            "books-bank",
            "feed",
            "tie-out",
            "close",
            "verify-pack",
            "schedule",
            "payroll",
            "aging",
            "ap-aging",
            "review",
            "1099",
            "flux",
            "anomalies",
            "recurring",
            "spend",
            "ap",
            "journal",
        ):
            self.assertIn(f"quarter proofs {job}", err, job)

    def test_a_check_the_old_command_never_had_runs(self):
        books = self.folder / "tie-out" / "books.csv"
        code, out, _ = run(
            "tie-out",
            books,
            "--trial-balance",
            self.folder / "tie-out" / "trial-balance.csv",
            "--out",
            self.folder / "tie",
        )
        self.assertEqual(code, 1)
        self.assertIn("Ledger against the trial balance", out)

    def test_a_refusal_is_the_engines_own_words_and_exit_2(self):
        code, out, err = run(
            "schedule",
            self.folder / "schedule" / "books.csv",
            "--schedule",
            self.folder / "schedule" / "books.csv",
            "--as-of",
            "2026-11-30",
        )
        self.assertEqual((code, out), (2, ""))
        self.assertIn("quarter:", err)


if __name__ == "__main__":
    unittest.main()
