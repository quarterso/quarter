# SPDX-License-Identifier: Apache-2.0
"""quarter-money: open tools for money in software, on your machine. One command, a subcommand per product.

    quarter-money flows check PIPELINE.toml   Quarter Flows: check a pipeline file; nothing is read or run
    quarter-money flows run PIPELINE.toml     run it: outputs, a run record under runs/ and a receipt
    quarter-money flows runs FOLDER           list a folder's runs and check their receipt chain
    quarter-money proofs JOB ...              Quarter Proofs: every check of the pinned release (payouts, close, ...)
    quarter-money watch run PIPELINE.toml     Quarter Watch: monitor a pipeline's outputs; alerts with receipts
    quarter-money watch alerts FOLDER         list the alerts beside a pipeline's runs (verify checks the chain)
    quarter-money ingest ...                  Quarter Ingest: read, check and clean bank and payment files
    quarter-money receipts ...                Quarter Receipts: verify a receipt, manage a key
    quarter-money mcp --root FOLDER           Quarter MCP: one read-only front door to every engine, over stdio

Exit 0 when the run is ok, 1 when a step or check failed, 2 when the input is refused.

Ingest, Proofs, Watch and Flows are their own releases. Each command runs the release tools.lock pins, after checking
its SHA-256, with the same arguments and exit code. There is no second copy here to fall back on.

Watch and Flows read their sources through Quarter Ingest. If you set QUARTER_INGEST_BIN, they use that binary
instead of the pinned Ingest, and its SHA-256 is not checked: your choice, for that one binary. `quarter-money ingest`
itself always runs the pinned release.
"""

from __future__ import annotations

import os
import subprocess
import sys

from quarter import files, mcp


def _usage() -> int:
    parts = __doc__.strip().split("\n\n")
    print(parts[1] + "\n\n" + parts[-1], file=sys.stderr)
    return 2


def main(argv=None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    products = {
        "flows": lambda rest: _pinned("flows", rest),
        "proofs": _proofs,
        "watch": lambda rest: _pinned("watch", rest),
        "ingest": lambda rest: _pinned("ingest", rest),
        "receipts": lambda rest: _handoff("quarter-receipt", "QUARTER_RECEIPT_BIN", rest),
        "mcp": mcp.main,
    }
    if not args or args[0] not in products:
        return _usage()
    return products[args[0]](args[1:])


def _handoff(name: str, setting: str, rest: list[str]) -> int:
    """Quarter Receipts is a Rust binary: hand it the arguments and return its exit code."""
    try:
        path = files.find(name, setting)
    except files.BinaryMissing as e:
        print(f"quarter-money: {e}", file=sys.stderr)
        return 2
    return subprocess.run([path, *rest], check=False).returncode


def _refused(name: str, why) -> int:
    print(
        f"quarter-money: {why}. `quarter-money {name}` runs the pinned Quarter {name.capitalize()} release: use the release "
        "archive, which carries tools.lock and engines/ beside quarter-money.pyz, or set QUARTER_TOOLS_LOCK and "
        "QUARTER_ENGINES to a checkout's tools.lock and a folder scripts/fetch-engines.py filled.",
        file=sys.stderr,
    )
    return 2


def _pinned(name: str, rest: list[str]) -> int:
    """Run the Ingest, Watch or Flows release tools.lock pins, after checking its SHA-256, with the same arguments, and
    return its exit code. Its output is passed straight through, so `quarter-money watch run` on a schedule streams. The
    engine is found in the engines folder only, never through QUARTER_INGEST_BIN or the like, and there is no copy of
    the command here to fall back on. Watch and Flows read sources through Quarter Ingest: QUARTER_INGEST_BIN when it
    is set, else the pinned Ingest."""
    try:
        engines = mcp.Engines(mcp._load_lock(), mcp._engines_dir(), use_env=False)
        cmd = engines.command(name, rest)
        env = {**os.environ}
        if name != "ingest" and not env.get("QUARTER_INGEST_BIN"):
            env["QUARTER_INGEST_BIN"] = str(engines.path("ingest"))
    except (mcp.Refused, OSError, ValueError, KeyError) as e:  # no tools.lock, no engine, or the wrong engine
        return _refused(name, e if isinstance(e, mcp.Refused) else f"tools.lock could not be read ({type(e).__name__})")
    return subprocess.run(cmd, check=False, env=env).returncode


def _proofs(rest: list[str]) -> int:
    """Quarter Proofs is its own release. Run the one tools.lock pins, after checking its SHA-256, with the same
    arguments, and return its exit code. There is no second copy of the command here to fall back on: a build with no
    engines beside it says where they must be."""
    try:
        engines = mcp.Engines(mcp._load_lock(), mcp._engines_dir())
        entry = engines.path("proofs")
        env = {**os.environ}
        if not env.get("QUARTER_INGEST_BIN"):
            env["QUARTER_INGEST_BIN"] = str(engines.path("ingest"))
    except (mcp.Refused, OSError, ValueError, KeyError) as e:  # no tools.lock, no engine, or the wrong engine
        why = e if isinstance(e, mcp.Refused) else f"tools.lock could not be read ({type(e).__name__})"
        print(
            f"quarter-money: {why}. `quarter-money proofs` runs the pinned Quarter Proofs release: use the release archive, "
            "which carries tools.lock and engines/ beside quarter-money.pyz, or set QUARTER_TOOLS_LOCK and QUARTER_ENGINES "
            "to a checkout's tools.lock and a folder scripts/fetch-engines.py filled.",
            file=sys.stderr,
        )
        return 2
    done = subprocess.run(
        [sys.executable, "-I", str(entry), *rest], capture_output=True, text=True, check=False, env=env
    )
    sys.stdout.write(done.stdout)
    sys.stderr.write(done.stderr)
    return done.returncode


if __name__ == "__main__":
    sys.exit(main())
