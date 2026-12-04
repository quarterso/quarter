#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check that a packed .mcpb holds exactly the staged files, byte for byte. Standard library only.

    python3 -I scripts/check-mcpb.py STAGE_DIR BUNDLE.mcpb

It fails (exit 1) when a staged file is missing from the bundle, when a file's SHA-256 differs from the staged one,
when the bundle holds any file that was not staged, or when it holds two entries of one name or an unsafe path. So a packer, or anything it pulls in, cannot add to or change
what ships. Directories are not compared, only files.
"""

from __future__ import annotations

import hashlib
import sys
import zipfile
from pathlib import Path


def staged(stage: Path) -> dict[str, str]:
    return {
        p.relative_to(stage).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in sorted(stage.rglob("*"))
        if p.is_file()
    }


def packed(bundle: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    with zipfile.ZipFile(bundle) as z:
        for info in z.infolist():
            if info.is_dir():
                continue
            name = info.filename
            if name.startswith("/") or ".." in Path(name).parts:
                raise SystemExit(
                    f"FAIL {bundle.name}: unsafe path in the bundle: {name!r}"
                )
            if name in out:
                raise SystemExit(
                    f"FAIL {bundle.name}: two entries named {name!r}; a host could unpack either one"
                )
            out[name] = hashlib.sha256(z.read(info)).hexdigest()
    return out


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(__doc__)
        return 2
    stage, bundle = Path(argv[0]), Path(argv[1])
    want, have = staged(stage), packed(bundle)
    fails = [f"missing from the bundle: {n}" for n in sorted(want.keys() - have.keys())]
    fails += [
        f"not staged, but in the bundle: {n}" for n in sorted(have.keys() - want.keys())
    ]
    fails += [
        f"SHA-256 differs: {n}"
        for n in sorted(want.keys() & have.keys())
        if want[n] != have[n]
    ]
    for f in fails:
        print(f"FAIL {f}")
    print(
        f"{bundle.name}: {len(have)} files, {len(want)} staged; "
        + ("matches" if not fails else f"{len(fails)} problem(s)")
    )
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
