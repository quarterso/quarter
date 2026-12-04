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
import csv
import hashlib
import io
import json
import sys
from pathlib import Path

from quarter import files
from quarter.nickel import gross_to_net as gtn
from quarter.nickel import payouts as nickel
from quarter.nickel import webhooks
from quarter.pipeline import execute, spec

NEEDS_A_LOOK = ("late", "short", "over", "missing", "not_proved", "failed")
HINT_PAYOUTS = (
    "Export the Payouts report: one row per payout, with its expected arrival date (in the Dashboard, under Reports)."
)
# The gross-to-net answer, column by column, for answers.csv (bank columns are added only when a bank file is given).
GTN_COLUMNS = (
    "payout_id",
    "currency",
    "payout_minor",
    "charges_minor",
    "refunds_minor",
    "disputes_minor",
    "fees_minor",
    "other_minor",
    "rows_net_minor",
    "difference_minor",
    "rows",
    "status",
    "lines",
)
GTN_BANK_COLUMNS = ("bank_date", "bank_amount_minor", "bank_where")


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


def _run(path: Path, kind: str) -> tuple[list[dict], str]:
    """The reader's raw records for one file (as the readers print them), and the file's hash."""
    try:
        data = path.read_bytes()
    except FileNotFoundError:
        raise Refused(f"{path.name}: no such file") from None
    try:
        _head, items = files.run(path, kind)
    except (files.ReadRefused, files.ContractUnknown, files.BinaryMissing) as e:
        raise Refused(f"{path.name}: {str(e).removeprefix('quarter-files: ')}") from None
    return items, hashlib.sha256(data).hexdigest()


def _taken(folder: Path) -> bool:
    """A path that holds something already: a file, or a folder that is not empty."""
    return folder.exists() and (not folder.is_dir() or any(folder.iterdir()))


def _folder(near: Path, out: str | None, name: str = "proofs") -> Path:
    if out:
        folder = Path(out)
        if folder.exists() and not folder.is_dir():
            raise Refused(f"{folder}: is a file; give a new or empty folder for the answers")
        if _taken(folder):
            raise Refused(f"{folder}: not empty; give a new or empty folder")
        return folder
    folder, n = near.parent / name, 1
    while _taken(folder):
        n += 1
        folder = near.parent / f"{name}-{n}"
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


def _gtn_bank(payouts_records, bank_records, inputs: dict) -> dict:
    """Payout id -> its bank line (date, amount, where) and landing status, from the existing payouts match."""
    tie = nickel.tie(payouts_records, bank_records, inputs)
    out = {}
    for a in tie["answers"]:
        bank = a["bank"] or {}
        out[a["payout_id"]] = {
            "status": a["status"],
            "bank_date": bank.get("date"),
            "bank_amount_minor": bank.get("amount_minor"),
            "bank_where": bank.get("where"),
        }
    return out


def _gtn_csv(answers: list[dict], without: list[dict], columns: tuple, lines: dict) -> str:
    text = io.StringIO()
    w = csv.DictWriter(text, fieldnames=columns, lineterminator="\n", extrasaction="ignore")
    w.writeheader()

    def guard(row: dict) -> dict:
        return {k: ("'" + v if isinstance(v, str) and v[:1] in ("=", "+", "-", "@") else v) for k, v in row.items()}

    for a in answers:
        w.writerow(guard({**a, "lines": "; ".join(lines.get(a["payout_id"], []))}))
    for g in without:
        w.writerow(guard({**g, "lines": "; ".join(g["lines"]), "status": "rows_without_a_payout"}))
    return text.getvalue()


def gross_to_net(args: list[str]) -> int:
    parser = argparse.ArgumentParser(
        prog="quarter proofs gross-to-net", description="Does each payout equal the itemized rows that make it up?"
    )
    parser.add_argument("recon", help="the processor's itemized payout reconciliation report (CSV)")
    parser.add_argument(
        "payouts",
        nargs="?",
        help="the Payouts report (CSV); without it, the reconciliation report's own payout rows are used",
    )
    parser.add_argument("bank", nargs="?", help="the bank statement (CSV, OFX, BAI2 or camt.053) to land each payout")
    parser.add_argument("--out", help="a new or empty folder for the answers (default: gross-to-net next to RECON)")
    try:
        a = parser.parse_args(args)
    except SystemExit as e:
        return 2 if e.code else 0
    try:
        recon, recon_sha = _read(Path(a.recon), "stripe")
        inputs = {"recon_sha256": recon_sha}
        payout_records = None
        if a.payouts:
            payout_records, payouts_sha = _read(Path(a.payouts), "stripe")
            if not any(r.type == "payout" for r in payout_records):
                raise Refused(f"no payouts in {Path(a.payouts).name}. {HINT_PAYOUTS}")
            inputs["payouts_sha256"] = payouts_sha
        bank = None
        if a.bank:
            bank, bank_sha = _read(Path(a.bank), None)
            inputs["bank_sha256"] = bank_sha
        folder = _folder(Path(a.recon), a.out, "gross-to-net")
    except Refused as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2

    result = gtn.prove(recon, payout_records, inputs)
    columns = GTN_COLUMNS
    bank_look = False
    if bank is not None:
        landed = _gtn_bank(payout_records or [r for r in recon if r.type == "payout"], bank, inputs)
        columns = GTN_COLUMNS + GTN_BANK_COLUMNS
        for ans in result["answers"]:
            info = landed.get(ans["payout_id"], {})
            ans["bank_date"] = info.get("bank_date")
            ans["bank_amount_minor"] = info.get("bank_amount_minor")
            ans["bank_where"] = info.get("bank_where")
            if info.get("status") != "landed":
                bank_look = True
        result["receipts"] = gtn.receipts(result["answers"], result["inputs"])

    folder.mkdir(parents=True, exist_ok=True)
    (folder / "answers.csv").write_text(
        _gtn_csv(result["answers"], result["rows_without_payout"], columns, result["lines"]), encoding="utf-8"
    )
    (folder / "answers.json").write_text(
        json.dumps(
            {
                "format": result["format"],
                "answers": result["answers"],
                "rows_without_payout": [w["payout_id"] for w in result["rows_without_payout"]],
                "counts": result["counts"],
            },
            indent=1,
            sort_keys=False,
        )
        + "\n",
        encoding="utf-8",
    )
    (folder / "receipts.jsonl").write_text(
        "".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n" for r in result["receipts"]),
        encoding="utf-8",
    )
    print(gtn.summary(result))
    print(f"Answers: {folder} (answers.csv and answers.json per payout; receipts.jsonl: hash-chained)")
    off = any(ans["status"] in ("off", "not_proved") for ans in result["answers"])
    return 1 if off or result["rows_without_payout"] or bank_look else 0


def _write_webhooks_csv(folder: Path, result: dict) -> None:
    text = io.StringIO()
    w = csv.DictWriter(text, fieldnames=webhooks.COLUMNS, lineterminator="\n")
    w.writeheader()
    # A cell a spreadsheet would read as a formula is written with a leading quote (as the pipeline output does).
    for a in result["answers"]:
        w.writerow(
            {
                k: ("'" + v if isinstance(v, str) and v[:1] in ("=", "+", "-", "@") else v)
                for k, v in webhooks.csv_row(a).items()
            }
        )
    (folder / "answers.csv").write_text(text.getvalue(), encoding="utf-8")


def webhooks_job(args: list[str]) -> int:
    parser = argparse.ArgumentParser(
        prog="quarter proofs webhooks", description="Did the app process every event, once and in order?"
    )
    parser.add_argument("events", help="the processor's event export (JSON lines)")
    parser.add_argument("log", help="the app's processed-event log (CSV with event_id and processed_at)")
    parser.add_argument(
        "--as-of", dest="as_of", help="the time ages are measured to (default: the newest time in either file)"
    )
    parser.add_argument("--out", help="a new or empty folder for the answers (default: proofs next to the log)")
    try:
        a = parser.parse_args(args)
    except SystemExit as e:
        return 2 if e.code else 0
    try:
        events, events_sha = _run(Path(a.events), "stripe-events")
        log, log_sha = _run(Path(a.log), "events-log")
        folder = _folder(Path(a.log), a.out)
        result = webhooks.check(events, log, as_of=a.as_of, inputs={"events_sha256": events_sha, "log_sha256": log_sha})
    except (Refused, webhooks.Refused) as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2
    folder.mkdir(parents=True, exist_ok=True)
    _write_webhooks_csv(folder, result)
    (folder / "receipts.jsonl").write_text(
        "".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n" for r in result["receipts"]),
        encoding="utf-8",
    )
    print(webhooks.summary(result))
    print(f"Answers: {folder} (answers.csv: every event and the lines it rests on; receipts.jsonl: hash-chained)")
    return 0 if all(x["status"] in ("processed", "pending") for x in result["answers"]) else 1


def main(args: list[str]) -> int:
    """Quarter Proofs: one job per subcommand."""
    jobs = {"payouts": payouts, "gross-to-net": gross_to_net, "webhooks": webhooks_job}
    if not args or args[0] not in jobs:
        print(
            "usage: quarter proofs payouts PAYOUTS.csv BANK [--out DIR]\n"
            "       quarter proofs gross-to-net RECON.csv [PAYOUTS.csv] [BANK.csv] [--out DIR]\n"
            "       quarter proofs webhooks EVENTS LOG [--as-of TIME] [--out DIR]",
            file=sys.stderr,
        )
        return 2
    return jobs[args[0]](args[1:])
