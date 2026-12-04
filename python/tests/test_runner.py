# SPDX-License-Identifier: Apache-2.0
"""The runner loop: steps in order, retries only on Transient, the first failure stops the run and is recorded."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter.pipeline.runner import Step, StepFailed, Transient, run_steps


class Runner(unittest.TestCase):
    def test_steps_run_in_order_and_see_earlier_results(self):
        ctx = {"results": {}}
        steps = [Step("a", lambda c: 1), Step("b", lambda c: c["results"]["a"] + 1)]
        status, failed, rows = run_steps(steps, ctx)
        self.assertEqual((status, failed), ("ok", None))
        self.assertEqual([r["detail"] for r in rows], [1, 2])
        self.assertEqual([r["attempts"] for r in rows], [1, 1])

    def test_transient_is_retried_with_a_doubling_pause_then_fails(self):
        pauses, calls = [], []

        def flaky(c):
            calls.append(1)
            if len(calls) < 3:
                raise Transient("503")
            return "ok"

        status, _, rows = run_steps([Step("fetch", flaky, retries=2)], {"results": {}}, sleep=pauses.append)
        self.assertEqual((status, rows[0]["attempts"], pauses), ("ok", 3, [5.0, 10.0]))
        calls.clear()
        status, failed, rows = run_steps([Step("fetch", flaky, retries=1)], {"results": {}}, sleep=pauses.append)
        self.assertEqual((status, failed), ("failed", "fetch"))
        self.assertEqual(rows[0]["detail"], "Transient after 2 attempts: 503")

    def test_the_first_failure_stops_the_run_and_says_why(self):
        rolled = []
        ran = []
        steps = [
            Step("load", lambda c: ran.append("load")),
            Step("prove", self._raise(StepFailed("no file"))),
            Step("after", lambda c: ran.append("after")),
        ]
        status, failed, rows = run_steps(steps, {"results": {}}, on_failure=lambda: rolled.append(1))
        self.assertEqual((status, failed, ran, rolled), ("failed", "prove", ["load"], [1]))
        self.assertEqual(rows[-1], {"step": "prove", "status": "failed", "attempts": 1, "detail": "no file"})
        _, _, rows = run_steps([Step("x", self._raise(KeyError("k")))], {"results": {}})
        self.assertEqual(rows[0]["detail"], "KeyError: 'k'")
        _, _, rows = run_steps([Step("x", self._raise(StepFailed("y" * 5000)))], {"results": {}})
        self.assertEqual(len(rows[0]["detail"]), 4000)

    @staticmethod
    def _raise(error):
        def fn(c):
            raise error

        return fn


if __name__ == "__main__":
    unittest.main()
