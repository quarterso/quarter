# SPDX-License-Identifier: Apache-2.0
"""Quarter Proofs on the command line: did every payout reach the bank? Two files in, one answer per payout.

    quarter proofs payouts PAYOUTS.csv BANK [--out DIR]

PAYOUTS is the processor's Payouts report (one row per payout); BANK is the bank's statement (CSV, OFX, BAI2,
camt.053). Both are read once through quarter-ingest. The answers go into a new folder next to the bank file (or
--out, which must be new or empty): answers.csv, every payout with the lines it rests on, and receipts.jsonl,
hash-chained. Nothing is written over an input, and nothing leaves the machine.

Exit 0 when every payout due landed on time, 1 when any needs a look (late, short, over, missing, not proved, or
failed, which usually means the processor could not pay into the bank account),
2 when a file cannot be read.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

from quarter import files
from quarter.nickel import payouts as nickel
from quarter.pipeline import execute, spec

NEEDS_A_LOOK = ("late", "short", "over", "missing", "not_proved", "failed")
HINT_PAYOUTS = (
    "Export the Payouts report: one row per payout, with its expected arrival date (in the Dashboard, under Reports)."
)


class Refused(Exception):
    """A file cannot be used; the message says which and why."""


def _read(path: Path, kind: str | None) -> tuple[list, str]:
    try:
        data = path.read_bytes()
    except FileNotFoundError:
        raise Refused(f"{path}: no such file") from None
    try:
        return files.read(path, kind), hashlib.sha256(data).hexdigest()
    except (files.ReadRefused, files.ContractUnknown, files.BinaryMissing) as e:
        raise Refused(f"{path.name}: {e}") from None


def _taken(folder: Path) -> bool:
    """A path that holds something already: a file, or a folder that is not empty."""
    return folder.exists() and (not folder.is_dir() or any(folder.iterdir()))


def _folder(bank: Path, out: str | None) -> Path:
    if out:
        folder = Path(out)
        if folder.exists() and not folder.is_dir():
            raise Refused(f"{folder}: is a file; give a new or empty folder for the answers")
        if _taken(folder):
            raise Refused(f"{folder}: not empty; give a new or empty folder")
        return folder
    folder, n = bank.parent / "proofs", 1
    while _taken(folder):
        n += 1
        folder = bank.parent / f"proofs-{n}"
    return folder


def payouts(args: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="quarter proofs payouts", description="Did every payout reach the bank?")
    parser.add_argument("payouts", help="the processor's Payouts report (CSV)")
    parser.add_argument("bank", help="the bank statement (CSV, OFX, BAI2 or camt.053)")
    parser.add_argument("--out", help="a new or empty folder for the answers (default: proofs next to the bank file)")
    try:
        a = parser.parse_args(args)
    except SystemExit as e:
        return 2 if e.code else 0
    try:
        processor, payouts_sha = _read(Path(a.payouts), "stripe")
        if not any(r.type == "payout" for r in processor):
            raise Refused(f"no payouts in {Path(a.payouts).name}. {HINT_PAYOUTS}")
        bank, bank_sha = _read(Path(a.bank), None)
        folder = _folder(Path(a.bank), a.out)
    except Refused as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2
    result = nickel.tie(processor, bank, {"payouts_sha256": payouts_sha, "bank_sha256": bank_sha})
    folder.mkdir(parents=True, exist_ok=True)
    execute.write_output(spec.Output(folder / "answers.csv", "csv"), execute.rows(result))
    (folder / "receipts.jsonl").write_text(
        "".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n" for r in result["receipts"]),
        encoding="utf-8",
    )
    print(nickel.summary(result))
    print(f"Answers: {folder} (answers.csv: every payout and the lines it rests on; receipts.jsonl: hash-chained)")
    return 1 if any(result["counts"][s] for s in NEEDS_A_LOOK) else 0


def main(args: list[str]) -> int:
    """Quarter Proofs: one job per subcommand."""
    jobs = {"payouts": payouts}
    if not args or args[0] not in jobs:
        print("usage: quarter proofs payouts PAYOUTS.csv BANK [--out DIR]", file=sys.stderr)
        return 2
    return jobs[args[0]](args[1:])
