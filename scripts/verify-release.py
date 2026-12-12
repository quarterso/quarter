#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Verify a release, draft or published, before anyone is told to download it. Standard library and `gh` only.

    python3 -I scripts/verify-release.py v0.3.1 [--repo quarterso/quarter]

It downloads every asset into a new temporary folder and fails (exit 1) unless:
  - every archive, quarter-money.pyz and quarter.pyz is listed in SHA256SUMS with a matching SHA-256;
  - every one of them has a build attestation from this repository's release workflow (gh attestation verify);
  - the archive for this machine (macOS arm64 or x86_64, Linux x86_64) unpacks, its quarter-ingest reports the
    tag's version, `quarter-money.pyz proofs payouts` answers "landed" on two small made-up files beside it, and
    `quarter-money.pyz watch run` on quarterso/watch's examples/watch-personal, at the tag the archive's tools.lock pins,
    fires new-subscriptions. `quarter.pyz`, the old name until 0.5.0, gives the same stdout and exit code, and warns.
Nothing it downloads is installed or kept; the folder is removed at the end.
"""

from __future__ import annotations

import hashlib
import json
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

PAYOUTS = (
    "payout_id,effective_at_utc,currency,gross,fee,net,reporting_category,payout_expected_arrival_date,payout_status\n"
    "po_1VerifyLanded,2026-11-02 00:00:00,usd,-100.00,0.00,-100.00,payout,2026-11-02,paid\n"
)
BANK = "Date,Description,Amount\n2026-11-02,PAYMENT PROCESSOR TRANSFER,100.00\n2026-11-20,Monthly fee,-1.00\n"


def run(cmd: list[str], **kw) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, capture_output=True, text=True, check=False, **kw)


def target() -> str | None:
    system, machine = platform.system(), platform.machine().lower()
    if system == "Darwin":
        return "aarch64-apple-darwin" if machine in ("arm64", "aarch64") else "x86_64-apple-darwin"
    if system == "Linux" and machine in ("x86_64", "amd64"):
        return "x86_64-unknown-linux-gnu"
    return None


def watch_personal(q: Path, d: Path) -> str | None:
    """Run the archive's `quarter-money watch` on quarterso/watch's examples/watch-personal at the pinned Watch tag. None when
    new-subscriptions fires, else what went wrong."""
    tag = json.loads((q / "tools.lock").read_text(encoding="utf-8"))["tools"]["watch"]["tag"]
    tarball = d / "watch-src.tar.gz"
    got = subprocess.run(
        ["gh", "api", f"repos/quarterso/watch/tarball/{tag}"], capture_output=True, check=False
    )
    if got.returncode:
        return f"quarterso/watch {tag} could not be downloaded: {got.stderr.decode(errors='replace').strip()[:200]}"
    tarball.write_bytes(got.stdout)
    with tarfile.open(tarball) as tar:
        tar.extractall(d / "watch-src", filter="data")
    example = next((d / "watch-src").iterdir()) / "examples/watch-personal"
    if not (example / "pipeline.toml").is_file():
        return f"quarterso/watch {tag} has no examples/watch-personal"
    done = run(
        [sys.executable, "-I", str(q / "quarter-money.pyz"), "watch", "run", "pipeline.toml", "--at", "2026-12-01T06:00:00Z"],
        cwd=example,
    )
    if done.returncode != 0 or "new-subscriptions=firing" not in done.stdout:
        return f"quarter-money watch run on watch-personal exit {done.returncode}: {(done.stdout + done.stderr).strip()[:300]}"
    return None


def main(argv: list[str]) -> int:
    if not argv or argv[0].startswith("-"):
        print(__doc__)
        return 2
    tag = argv[0]
    repo = argv[argv.index("--repo") + 1] if "--repo" in argv else "quarterso/quarter"
    fails: list[str] = []
    meta = run(["gh", "release", "view", tag, "-R", repo, "--json", "isDraft,assets"])
    if meta.returncode:
        print(meta.stderr.strip())
        return 1
    info = json.loads(meta.stdout)
    names = [a["name"] for a in info["assets"]]
    print(f"{tag}: {'draft' if info['isDraft'] else 'published'}, {len(names)} assets")
    with tempfile.TemporaryDirectory(prefix="verify-release-") as tmp:
        d = Path(tmp)
        got = run(["gh", "release", "download", tag, "-R", repo, "-D", str(d)])
        if got.returncode:
            print(got.stderr.strip())
            return 1
        sums = {}
        for line in (d / "SHA256SUMS").read_text().splitlines():
            digest, name = line.split(maxsplit=1)
            sums[name.lstrip("*")] = digest
        shipped = [n for n in names if n != "SHA256SUMS"]
        for n in shipped:
            have = hashlib.sha256((d / n).read_bytes()).hexdigest()
            if sums.get(n) != have:
                fails.append(f"{n}: SHA-256 {'missing from SHA256SUMS' if n not in sums else 'does not match'}")
            att = run(
                [
                    "gh",
                    "attestation",
                    "verify",
                    str(d / n),
                    "-R",
                    repo,
                    "--signer-workflow",
                    f"{repo}/.github/workflows/release.yml",
                ]
            )
            if att.returncode:
                fails.append(f"{n}: no build attestation from {repo}'s release workflow")
        print(f"checksums and attestations: {len(shipped)} files checked")
        t = target()
        archive = next((d / n for n in shipped if t and n.endswith(f"{t}.tar.gz")), None)
        if archive is None:
            print(f"smoke: no archive for this machine ({platform.system()} {platform.machine()}); skipped")
        else:
            with tarfile.open(archive) as tar:
                tar.extractall(d / "x", filter="data")
            q = next((d / "x").iterdir())
            version = run([str(q / "quarter-ingest"), "--version"]).stdout.strip()
            if version != f"quarter-ingest {tag.lstrip('v')}":
                fails.append(f"{archive.name}: quarter-ingest says {version!r}, not {tag.lstrip('v')}")
            (d / "payouts.csv").write_text(PAYOUTS)
            (d / "bank.csv").write_text(BANK)
            hero = run(
                [
                    sys.executable,
                    "-I",
                    str(q / "quarter-money.pyz"),
                    "proofs",
                    "payouts",
                    "payouts.csv",
                    "bank.csv",
                    "--out",
                    str(d / "answers"),
                ],
                cwd=d,
            )
            if hero.returncode != 0 or "1 landed" not in hero.stdout:
                fails.append(
                    f"{archive.name}: quarter-money proofs payouts exit {hero.returncode}: "
                    f"{(hero.stdout + hero.stderr).strip()[:300]}"
                )
            print(f"smoke: {archive.name}: {version}; quarter-money proofs payouts exit {hero.returncode}")
            shutil.rmtree(d / "answers", ignore_errors=True)  # a job refuses an output folder that is not empty
            old = run([sys.executable, "-I", str(q / "quarter.pyz"), *hero.args[3:]], cwd=d)
            if (old.returncode, old.stdout) != (hero.returncode, hero.stdout) or "is now quarter-money.pyz" not in old.stderr:
                fails.append(f"{archive.name}: quarter.pyz does not answer as quarter-money.pyz does, with the warning")
            watched = watch_personal(q, d)
            if watched:
                fails.append(f"{archive.name}: {watched}")
            else:
                print(f"smoke: {archive.name}: quarter-money watch run on watch-personal: new-subscriptions=firing")
    for f in fails:
        print(f"FAIL {f}")
    print("release verified" if not fails else f"release NOT verified: {len(fails)} problem(s)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
