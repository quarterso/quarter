# SPDX-License-Identifier: Apache-2.0
"""Read a file through the Rust readers (the quarter-ingest binary), as plain records. D662, one reader.

The binary prints its record contract first (`read --format jsonl --schema-version`), then one JSON record per line,
each citing the line of the file it came from. A contract this module does not know is refused, so a changed record
shape fails loudly instead of being read wrong. A refusal by the reader comes back as ReadRefused in its own words.

The binary is QUARTER_INGEST_BIN, else `quarter-ingest` in the folder the quarter command runs from (so an unpacked
release archive works with no install), else `quarter-ingest` on PATH. Standard library only.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from datetime import date
from pathlib import Path

BINARY = "quarter-ingest"
CONTRACTS = frozenset({"quarter-files-read/1"})
TIMEOUT_SECONDS = 120
BANK_KINDS = frozenset({"bank-file", "csv"})
# Books and vendor lists are not money movements; their own tools read them.
NOT_HERE = frozenset({"books", "vendors"})
# Ids a record can cite in its text: charges, payments, refunds, payouts, balance transactions, disputes.
CITED = re.compile(r"\b(?:ch|py|re|po|txn|dp|pyr)_[A-Za-z0-9]+\b")


class ReadRefused(Exception):
    """The reader refused the file; the message is its own reason, with the line it names."""


class ContractUnknown(Exception):
    """The binary prints a record contract this module does not know."""


class BinaryMissing(Exception):
    """No quarter-ingest binary was found."""


@dataclass(frozen=True)
class Record:
    side: str  # bank or processor
    type: str
    source_id: str
    amount_minor: int
    currency: str
    occurred_on: date
    keys: frozenset[str]  # ids this record cites
    line: int | None
    file: str
    kind: str
    record: dict  # the reader's own record, as printed


def find(name: str, setting: str) -> str:
    """A Quarter binary: its setting, then beside the quarter command (quarter.pyz), then PATH."""
    chosen = os.environ.get(setting)
    if chosen:
        return chosen
    here = Path(sys.argv[0]).resolve().parent
    beside = here / name
    if beside.is_file() and os.access(beside, os.X_OK):
        return str(beside)
    found = shutil.which(name)
    if found:
        return found
    raise BinaryMissing(f"{name} not found: looked at {setting}, in {here}, and on PATH")


def binary() -> str:
    """The quarter-ingest binary."""
    return find(BINARY, "QUARTER_INGEST_BIN")


def run(path, kind: str | None = None, date_format: str | None = None) -> tuple[dict, list[dict]]:
    """The contract line and the raw JSON lines for one file. date_format reads a bank CSV whose dates are ambiguous."""
    args = [binary(), "read", "--format", "jsonl", "--schema-version"]
    if kind:
        args += ["--as", kind]
    if date_format:
        args += ["--date-format", date_format]
    # "--" ends the options, so a file whose name starts with "-" is read as a file, never taken as a flag.
    done = subprocess.run(
        args + ["--", str(path)], capture_output=True, text=True, timeout=TIMEOUT_SECONDS, check=False
    )
    if done.returncode != 0:
        raise ReadRefused(done.stderr.strip().removeprefix("quarter-ingest: ") or f"exit status {done.returncode}")
    lines = done.stdout.splitlines()
    if not lines:
        raise ContractUnknown("no contract line: the binary is older than read --schema-version")
    head = json.loads(lines[0])
    if head.get("contract") not in CONTRACTS:
        raise ContractUnknown(
            f"unknown record contract {head.get('contract')!r}; this reader knows {sorted(CONTRACTS)}"
        )
    return head, [json.loads(line) for line in lines[1:]]


def to_record(item: dict) -> Record:
    """One JSON line as a Record. The reader's own record rides along unchanged."""
    rec, kind = item["record"], item["kind"]
    if kind in NOT_HERE:
        raise ReadRefused(f"{kind} files are not read through this module")
    when = rec.get("occurred_at") or rec.get("day")
    party = rec.get("counterparty")
    name = party.get("name") if isinstance(party, dict) else None
    # A ref names what this record cites by its external_id (schema crate): a payout, a transfer, a charge.
    refs = {r.get("external_id") for r in rec.get("refs") or [] if isinstance(r, dict) and r.get("external_id")}
    source_id = str(rec.get("external_id") or rec.get("entry") or f"line-{item.get('line')}")
    cited = frozenset(CITED.findall(" ".join(str(t) for t in (name, rec.get("description"), source_id) if t)))
    return Record(
        side="bank" if kind in BANK_KINDS else "processor",
        type=str(rec.get("type")),
        source_id=source_id,
        amount_minor=int(rec["amount_minor"]),
        currency=rec.get("currency") or "USD",
        occurred_on=date.fromisoformat(str(when)[:10]),
        keys=cited | frozenset(refs),
        line=item.get("line"),
        file=str(item.get("file") or ""),
        kind=kind,
        record=rec,
    )


def read(path, kind: str | None = None, date_format: str | None = None) -> list[Record]:
    """Every record of one file, in file order. Raises rather than returning a partial read."""
    _head, items = run(path, kind, date_format)
    return [to_record(i) for i in items]
