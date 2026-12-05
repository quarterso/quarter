#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check tools.lock before a build uses the pinned engines (R2 section 3).

For each tool it checks every downloaded archive's SHA-256 against tools.lock, then runs
``gh attestation verify FILE --repo quarterso/<tool>``. It needs the release archives on disk (pass the folder they
were downloaded to) and, for attestation, network and gh. With neither, it validates the lock's shape and exits 0,
printing what it could not verify, so an offline run is honest rather than silently green.

    python3 -I scripts/verify-toolslock.py [--archives DIR]

Standard library only. Exit 0 all clear (or offline, shape ok), 1 a mismatch, 2 the lock is malformed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
from pathlib import Path

REQUIRED = {"ingest", "proofs", "flows", "receipts", "guard", "watch"}
FIELDS = ("repo", "version", "tag")


def load(path: Path) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    tools = data.get("tools")
    if not isinstance(tools, dict):
        raise TypeError("tools.lock: no tools object")
    missing = REQUIRED - set(tools)
    if missing:
        raise ValueError(f"tools.lock: missing tools {sorted(missing)}")
    for name, t in tools.items():
        for f in FIELDS:
            if not t.get(f):
                raise ValueError(f"tools.lock: {name} missing {f}")
        if not str(t["repo"]).startswith("quarterso/"):
            raise ValueError(f"tools.lock: {name} repo is not under quarterso/")
    return data


def verify(data: dict, archives: Path | None) -> int:
    ok = True
    for name, t in data["tools"].items():
        shas = t.get("archive_sha256") or {}
        if not shas:
            print(f"{name}: no archive SHA-256 pinned yet (offline); shape ok")
            continue
        for fname, want in shas.items():
            if archives is None:
                print(f"{name}: {fname} not checked (no --archives)")
                continue
            got = hashlib.sha256((archives / fname).read_bytes()).hexdigest()
            if got != want:
                print(f"{name}: {fname} SHA-256 mismatch: want {want}, got {got}")
                ok = False
            elif shutil.which("gh"):
                r = subprocess.run(
                    ["gh", "attestation", "verify", str(archives / fname), "--repo", t["attestation"]["repo"]],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                print(f"{name}: {fname} sha ok; attestation {'ok' if r.returncode == 0 else 'FAILED'}")
                ok = ok and r.returncode == 0
            else:
                print(f"{name}: {fname} sha ok; attestation not checked (no gh)")
    return 0 if ok else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="verify-toolslock")
    parser.add_argument("--lock", default=str(Path(__file__).resolve().parent.parent / "tools.lock"))
    parser.add_argument("--archives", help="folder the release archives were downloaded to")
    a = parser.parse_args(argv)
    try:
        data = load(Path(a.lock))
    except (ValueError, TypeError, json.JSONDecodeError) as e:
        print(f"verify-toolslock: {e}", file=sys.stderr)
        return 2
    return verify(data, Path(a.archives) if a.archives else None)


if __name__ == "__main__":
    sys.exit(main())
