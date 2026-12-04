#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Build quarter.pyz, the one-file quarter command, as the release does. Standard library only.

  python3 -I scripts/build-pyz.py OUT.pyz

The archive's __main__.py is the package's own python/quarter/__main__.py, which hands main()'s exit code to
sys.exit. zipapp's -m option is not used: the __main__.py it writes calls main() and drops the code, so every
run would exit 0, even when a payout needs a look.
"""
import shutil, sys, tempfile, zipapp
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def build(target):
    package = ROOT / "python" / "quarter"
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "build"
        shutil.copytree(package, src / "quarter", ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        shutil.copyfile(package / "__main__.py", src / "__main__.py")
        zipapp.create_archive(src, target, interpreter="/usr/bin/env python3")
    return Path(target)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print("usage: python3 -I scripts/build-pyz.py OUT.pyz", file=sys.stderr)
        sys.exit(2)
    build(sys.argv[1])
