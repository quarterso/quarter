#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Fetch the pinned Quarter engines for this machine, verified, into a local engines/ folder.

For each engine the MCP server needs, this downloads the release asset tools.lock pins for the target, checks its
SHA-256 against tools.lock, runs ``gh attestation verify --repo quarterso/<tool>
--signer-workflow quarterso/<tool>/.github/workflows/release.yml``, unpacks it, and re-checks the extracted entry's
SHA-256 against ``engine_sha256``. Any mismatch stops everything and leaves nothing half-written: it fails closed.

    python3 -I scripts/fetch-engines.py [--target aarch64-apple-darwin] [--engines engines]   # default: this machine

Needs network and the gh CLI. Run at install or build time, never at MCP runtime. Exit 0 all verified, 1 a failure.
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "python"))
from quarter.mcp import Refused, _proofs_engine_sha, _proofs_tree_sha, host_target, pinned


class Failed(Exception):
    pass


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _gh(args: list[str], into: Path | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(args, capture_output=True, text=True, check=False, cwd=into)


def fetch_one(name: str, spec: dict, target: str, engines: Path, tmp: Path) -> None:
    repo = spec["repo"]
    tag = spec["tag"]
    try:
        asset, pinned_engine = pinned(spec, target)
    except Refused as e:
        raise Failed(f"{name}: {e}") from None
    want = spec["assets"].get(asset)
    if not want:
        raise Failed(f"{name}: tools.lock has no SHA-256 for {asset}")
    work = tmp / name
    work.mkdir(parents=True)
    dl = _gh(["gh", "release", "download", tag, "--repo", repo, "--pattern", asset, "--dir", str(work), "--clobber"])
    if dl.returncode != 0:
        raise Failed(f"{name}: download failed: {dl.stderr.strip()}")
    got = _sha256(work / asset)
    if got != want:
        raise Failed(f"{name}: SHA-256 mismatch for {asset}: pinned {want}, downloaded {got}")
    att = _gh(
        ["gh", "attestation", "verify", str(work / asset), "--repo", repo, "--signer-workflow", spec["attestation"]["signer_workflow"]]
    )
    if att.returncode != 0:
        raise Failed(f"{name}: attestation verify failed: {att.stderr.strip() or att.stdout.strip()}")

    dest = engines / name
    if dest.exists():
        shutil.rmtree(dest)
    if asset.endswith(".tar.gz"):
        with tarfile.open(work / asset) as tf:
            members = tf.getnames()
            top = members[0].split("/")[0]
            tf.extractall(work / "x", filter="data")
        shutil.move(str(work / "x" / top), str(dest))
    else:  # a bare artifact such as a .pyz
        dest.mkdir(parents=True)
        shutil.copy(work / asset, dest / asset)

    # Re-check the extracted entry against engine_sha256 (fail closed).
    if spec.get("package_dir"):
        got_entry = _proofs_engine_sha(dest / spec["entry"], dest / spec["package_dir"])
    elif spec.get("engine") == "tree":  # a package folder with no launcher (Flows): its tree digest
        got_entry = _proofs_tree_sha(dest / spec["entry"])
    else:
        got_entry = _sha256(dest / spec["entry"])
    if got_entry != pinned_engine:
        shutil.rmtree(dest)
        raise Failed(f"{name}: extracted entry SHA-256 mismatch: pinned {pinned_engine}, found {got_entry}")
    for binname in spec.get("binaries", []):
        (dest / binname).chmod(0o755)
    print(f"{name}: verified {asset} (sha256 ok, attestation ok) -> {dest}")


def main(argv=None) -> int:
    import json

    parser = argparse.ArgumentParser(prog="fetch-engines")
    parser.add_argument("--target", default=None, help="release target triple (default: this machine's)")
    parser.add_argument("--engines", default=str(ROOT / "engines"))
    parser.add_argument("--lock", default=str(ROOT / "tools.lock"))
    a = parser.parse_args(argv)
    if not shutil.which("gh"):
        print("fetch-engines: the gh CLI is required (network + gh auth)", file=sys.stderr)
        return 1
    lock = json.loads(Path(a.lock).read_text(encoding="utf-8"))
    engines = Path(a.engines)
    engines.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        try:
            for name in lock["mcp_engines"]:
                fetch_one(name, lock["tools"][name], a.target or host_target(), engines, Path(tmp))
        except Failed as e:
            print(f"fetch-engines: {e}", file=sys.stderr)
            return 1
    print("fetch-engines: all engines verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())
