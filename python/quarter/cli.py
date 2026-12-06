# SPDX-License-Identifier: Apache-2.0
"""quarter: open tools for money in software, on your machine. One command, a subcommand per product.

    quarter flows check PIPELINE.toml   Quarter Flows: check a pipeline file; nothing is read or run
    quarter flows run PIPELINE.toml     run it: outputs, a run record under runs/ and a receipt
    quarter flows runs FOLDER           list a folder's runs and check their receipt chain
    quarter proofs JOB ...              Quarter Proofs: every check of the pinned release (payouts, close, ...)
    quarter watch run PIPELINE.toml     Quarter Watch: monitor a pipeline's outputs; alerts with receipts
    quarter watch alerts FOLDER         list the alerts beside a pipeline's runs (verify checks the chain)
    quarter ingest ...                  Quarter Ingest: read, check and clean bank and payment files
    quarter receipts ...                Quarter Receipts: verify a receipt, manage a key
    quarter mcp --root FOLDER           Quarter MCP: one read-only front door to every engine, over stdio

Exit 0 when the run is ok, 1 when a step or check failed, 2 when the input is refused.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

from quarter import files, mcp
from quarter.pipeline import execute, spec
from quarter.watch import cli as watch


def _n(count: int, word: str) -> str:
    return f"{count} {word}{'' if count == 1 else 's'}"


def _usage() -> int:
    print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
    return 2


def main(argv=None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    products = {
        "flows": flows,
        "proofs": _proofs,
        "watch": watch.main,
        "ingest": lambda rest: _handoff(files.BINARY, "QUARTER_INGEST_BIN", rest),
        "receipts": lambda rest: _handoff("quarter-receipt", "QUARTER_RECEIPT_BIN", rest),
        "mcp": mcp.main,
    }
    if not args or args[0] not in products:
        return _usage()
    return products[args[0]](args[1:])


def _handoff(name: str, setting: str, rest: list[str]) -> int:
    """Quarter Ingest and Quarter Receipts are Rust binaries: hand them the arguments and return their exit code."""
    try:
        path = files.find(name, setting)
    except files.BinaryMissing as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2
    return subprocess.run([path, *rest], check=False).returncode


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
            f"quarter: {why}. `quarter proofs` runs the pinned Quarter Proofs release: use the release archive, "
            "which carries tools.lock and engines/ beside quarter.pyz, or set QUARTER_TOOLS_LOCK and QUARTER_ENGINES "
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


def flows(args: list[str]) -> int:
    """Quarter Flows: check, run or list pipelines."""
    if len(args) != 2 or args[0] not in ("check", "run", "runs"):
        return _usage()
    cmd, target = args
    if cmd == "runs":
        for path in execute._records(Path(target)):
            r = json.loads(path.read_text())
            print(
                f"{r['started_at']} {r['pipeline']} {r['status']}"
                + (f" at {r['failed_step']}" if r.get("failed_step") else "")
            )
        print(f"receipts chain: {'ok' if execute.verify_runs(target) else 'BROKEN'}")
        return 0
    try:
        p = spec.load(target)
    except spec.Refused as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2
    if cmd == "check":
        print(
            f"{p.name}: {_n(len(p.sources), 'source')}, {_n(len(p.steps), 'step')}, "
            f"{_n(len(p.checks), 'check')}, {_n(len(p.outputs), 'output')}"
        )
        return 0
    rec = execute.run(p)
    for s in rec["steps"]:
        print(f"{s['step']}: {s['status']}: {s['detail']}")
    if rec.get("summary"):
        print(rec["summary"])
    for out in rec["outputs"]:
        print(f"wrote {out}")
    print(
        f"run {rec['status']}"
        + (f" at {rec['failed_step']}" if rec["failed_step"] else "")
        + f"; record {Path(rec['record_file']).relative_to(p.root)}; receipt {rec['receipt']['receipt_sha256'][:16]}"
        " (hash-chained, not signed)"
    )
    return 0 if rec["status"] == "ok" else 1


if __name__ == "__main__":
    sys.exit(main())
