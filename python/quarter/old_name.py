# SPDX-License-Identifier: Apache-2.0
"""The old name of the command: quarter.pyz, and python/bin/quarter in a clone. It warns on stderr, then runs the same
command. Stdout, stdin and the exit code are the same under both names, so scripts and MCP clients keep working.
It goes away in 0.5.0."""

import sys

from quarter.cli import main as run


def main(old: str = "quarter.pyz", new: str = "quarter-money.pyz") -> int:
    if sys.stderr is not None:  # print() to a missing stderr would write to stdout, where MCP speaks
        print(
            f"{old} is now {new}. This name stops working in 0.5.0. Nothing else changes.", file=sys.stderr, flush=True
        )
    return run()


if __name__ == "__main__":
    sys.exit(main())
