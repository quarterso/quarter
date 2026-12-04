# SPDX-License-Identifier: Apache-2.0
"""The one runner loop, used by `quarter flows run` and by the Quarter platform (D662: no second runner).

Each step gets the context (with what earlier steps returned in ctx["results"]) and returns a detail that is kept. A
step that fails stops the run, and its record says which step and why. A step marked retryable is tried again, with a
pause that doubles, when it raises Transient (a fetch that timed out, say); any other error fails at once.
"""

from __future__ import annotations

import time

RETRY_PAUSE = 5.0  # seconds before the first retry; doubles each time
DETAIL_MAX = 4000


class StepFailed(Exception):
    """A step's own finding that stops the run (a refused file, a check that failed)."""


class Transient(Exception):
    """A failure worth trying again (a timeout, a 429 or 503 from a source)."""


class Step:
    def __init__(self, name, fn, retries=0):
        self.name, self.fn, self.retries = name, fn, retries


def run_steps(steps, ctx, sleep=time.sleep, on_failure=None):
    """Run steps in order. Returns (status, failed step or None, one record per step run)."""
    rows = []
    for step in steps:
        attempts, pause = 0, RETRY_PAUSE
        while True:
            attempts += 1
            try:
                detail = step.fn(ctx)
                ctx["results"][step.name] = detail
                rows.append({"step": step.name, "status": "ok", "attempts": attempts, "detail": detail})
                break
            except Transient as e:
                if on_failure:
                    on_failure()
                if attempts <= step.retries:
                    sleep(pause)
                    pause *= 2
                    continue
                why = f"Transient after {attempts} attempts: {e}"
            except Exception as e:  # noqa: BLE001  any failure stops the run and is recorded, never swallowed
                if on_failure:
                    on_failure()
                why = str(e) if isinstance(e, StepFailed) else f"{type(e).__name__}: {e!s}"
            rows.append({"step": step.name, "status": "failed", "attempts": attempts, "detail": why[:DETAIL_MAX]})
            return "failed", step.name, rows
    return "ok", None, rows
