# SPDX-License-Identifier: Apache-2.0
"""Run a checked pipeline: read each source once through the readers, run the steps and checks in order, write the
outputs, and keep a run record with a receipt chained to the run before it.

Outputs carry their lineage in every row: the payout's file and line, and the bank line's file and line. A failed
check fails the run and names the rule and the rows, but the outputs are still written, so the rows can be read.
Receipts are hash-chained, not signed, until the signed receipt format reaches the platform (D662 duplicate 3); the
record says so.
"""

from __future__ import annotations

import csv
import hashlib
import io
import json
import os
import sqlite3
import time
from datetime import UTC, datetime
from pathlib import Path

from quarter import files
from quarter.nickel import gross_to_net as gtn
from quarter.nickel import payouts as nickel
from quarter.pipeline.runner import Step, StepFailed, run_steps

FORMAT = "quarter-pipeline-run/1"
RUNS = "runs"
COLUMNS = (
    "payout_id",
    "amount_minor",
    "currency",
    "expected_arrival",
    "status",
    "rule",
    "business_days_late",
    "bank_date",
    "bank_amount_minor",
    "bank_currency",
    "bank_reference",
    "bank_where",
    "payout_line",
    "processor_status",
    "why",
    "arrival_from",
    "record_status",
    "signals_disagree",
)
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
INTEGERS = frozenset(
    {
        "amount_minor",
        "business_days_late",
        "bank_amount_minor",
        "payout_minor",
        "charges_minor",
        "refunds_minor",
        "disputes_minor",
        "fees_minor",
        "other_minor",
        "rows_net_minor",
        "difference_minor",
        "rows",
    }
)
CHECKED = {
    "payout_missing": ("missing",),
    "payout_short": ("short", "over"),
    "payout_late": ("late",),
    "payout_off": ("off",),
}


def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _rel(p, path: Path) -> str:
    return path.relative_to(p.root).as_posix()


def _reader(p, source):
    def read(ctx):
        rel = _rel(p, source.path)
        try:
            data = source.path.read_bytes()
        except FileNotFoundError:
            raise StepFailed(f"{rel}: no such file") from None
        try:
            records = files.read(source.path, source.kind)
        except (files.ReadRefused, files.ContractUnknown, files.BinaryMissing) as e:
            raise StepFailed(f"{rel}: {e}") from None
        ctx["records"][source.id] = records
        ctx["inputs"][rel] = _sha(data)
        return f"{len(records)} records"

    return read


def _matcher(p, step):
    def match(ctx):
        payout_src = next(s for s in p.sources if s.id == step.args["payouts"])
        bank_src = next(s for s in p.sources if s.id == step.args["bank"])
        inputs = {
            "payouts_sha256": ctx["inputs"][_rel(p, payout_src.path)],
            "bank_sha256": ctx["inputs"][_rel(p, bank_src.path)],
        }
        result = nickel.tie(ctx["records"][step.args["payouts"]], ctx["records"][step.args["bank"]], inputs)
        ctx["match"] = result
        return {s: n for s, n in result["counts"].items() if n}

    return match


def _gtn(p, step):
    def run(ctx):
        recon = ctx["records"][step.args["recon"]]
        payouts = ctx["records"][step.args["payouts"]] if "payouts" in step.args else None
        inputs = {"recon_sha256": ctx["inputs"][_rel(p, next(s for s in p.sources if s.id == step.args["recon"]).path)]}
        if "payouts" in step.args:
            src = next(s for s in p.sources if s.id == step.args["payouts"])
            inputs["payouts_sha256"] = ctx["inputs"][_rel(p, src.path)]
        result = gtn.prove(recon, payouts, inputs)
        ctx["gtn"] = result
        return {s: n for s, n in result["counts"].items() if n}

    return run


def _checker(check):
    def run_check(ctx):
        res = ctx.get("gtn") or ctx.get("match") or {}
        answers = res.get("answers", [])
        whys = res.get("whys", {})
        limit = check.args.get("after_business_days", 0)
        bad = [
            a
            for a in answers
            if a["status"] in CHECKED[check.rule]
            and (check.rule != "payout_late" or a["business_days_late"] > limit)
        ]
        if bad:
            parts = [
                f"{a['payout_id']} {a['status']}: {a.get('why') or whys.get(a['payout_id'], '')}" for a in bad
            ]
            raise StepFailed("; ".join(parts))
        return "none"

    return run_check


def rows(result: dict) -> list[dict]:
    """One flat row per payout answer, with the lines it came from."""
    out = []
    for a in result["answers"]:
        bank = a["bank"] or {}
        out.append(
            {
                "payout_id": a["payout_id"],
                "amount_minor": a["amount_minor"],
                "currency": a["currency"],
                "expected_arrival": a["expected_arrival"],
                "status": a["status"],
                "rule": a["rule"],
                "business_days_late": a["business_days_late"],
                "bank_date": bank.get("date"),
                "bank_amount_minor": bank.get("amount_minor"),
                "bank_currency": bank.get("currency"),
                "bank_reference": bank.get("reference"),
                "bank_where": bank.get("where"),
                "payout_line": a["payout_line"],
                "processor_status": a["processor_status"],
                "why": a["why"],
                "arrival_from": a["arrival_from"],
                "record_status": a["record_status"],
                "signals_disagree": a["signals_disagree"],
            }
        )
    return out


def gtn_rows(result: dict) -> list[dict]:
    """One flat row per gross-to-net answer, then the rows whose payout the report does not hold, each naming its
    file lines."""
    lines = result.get("lines", {})
    out = [{**a, "lines": "; ".join(lines.get(a["payout_id"], []))} for a in result["answers"]]
    for g in result.get("rows_without_payout", []):
        out.append(
            {
                "payout_id": g["payout_id"],
                "currency": g["currency"],
                "payout_minor": None,
                "charges_minor": g["charges_minor"],
                "refunds_minor": g["refunds_minor"],
                "disputes_minor": g["disputes_minor"],
                "fees_minor": g["fees_minor"],
                "other_minor": g["other_minor"],
                "rows_net_minor": g["rows_net_minor"],
                "difference_minor": None,
                "rows": g["rows"],
                "status": "rows_without_a_payout",
                "lines": "; ".join(g["lines"]),
            }
        )
    return out


def _type(column: str) -> str:
    return "INTEGER" if column in INTEGERS else "TEXT"


def write_output(output, table: list[dict], columns: tuple = COLUMNS) -> bytes:
    output.path.parent.mkdir(parents=True, exist_ok=True)
    tmp = output.path.with_name(output.path.name + ".tmp")
    tmp.unlink(missing_ok=True)
    if output.format == "csv":
        text = io.StringIO()
        w = csv.DictWriter(text, fieldnames=columns, lineterminator="\n")
        w.writeheader()
        # A cell a spreadsheet would read as a formula is written with a leading quote.
        w.writerows(
            {k: ("'" + v if isinstance(v, str) and v[:1] in ("=", "+", "-", "@") else v) for k, v in r.items()} for r in table
        )
        tmp.write_text(text.getvalue(), encoding="utf-8")
    elif output.format == "jsonl":
        tmp.write_text("".join(_canon(r) + "\n" for r in table), encoding="utf-8")
    else:
        db = sqlite3.connect(tmp)
        try:
            with db:
                db.execute(f"CREATE TABLE answers ({', '.join(f'{c} {_type(c)}' for c in columns)})")
                db.executemany(
                    f"INSERT INTO answers VALUES ({', '.join('?' for _ in columns)})",
                    [tuple(r[c] for c in columns) for r in table],
                )
        finally:
            db.close()
    os.replace(tmp, output.path)
    return output.path.read_bytes()


def _records(root: Path) -> list[Path]:
    return sorted((root / RUNS).glob("*.json"))


def run(p, now: str | None = None, sleep=time.sleep) -> dict:
    """Run the pipeline. Returns its record, which is also written under runs/ in the pipeline's folder."""
    started = now or datetime.now(UTC).replace(microsecond=0).isoformat()
    ctx = {"results": {}, "records": {}, "inputs": {}}
    runners = {"match": _matcher, "gross_to_net": _gtn}
    steps = [Step(f"read {s.id}", _reader(p, s)) for s in p.sources]
    steps += [Step(s.use, runners[s.use](p, s)) for s in p.steps]
    steps += [Step(f"check {c.rule}", _checker(c)) for c in p.checks]
    status, failed, done = run_steps(steps, ctx, sleep=sleep)
    outputs = {}
    if "gtn" in ctx:
        table = gtn_rows(ctx["gtn"])
        for o in p.outputs:
            outputs[_rel(p, o.path)] = _sha(write_output(o, table, GTN_COLUMNS))
    elif "match" in ctx:
        table = rows(ctx["match"])
        for o in p.outputs:
            outputs[_rel(p, o.path)] = _sha(write_output(o, table))
    previous = _records(p.root)
    prev = json.loads(previous[-1].read_text())["receipt"]["receipt_sha256"] if previous else None
    body = {
        "format": FORMAT,
        "pipeline": p.name,
        "started_at": started,
        "status": status,
        "steps": [[s["step"], s["status"]] for s in done],
        "checks": {s["step"]: s["status"] for s in done if s["step"].startswith("check ")},
        "inputs": ctx["inputs"],
        "outputs": outputs,
        "prev_receipt_sha256": prev,
        "signed": False,
    }
    receipt = {**body, "receipt_sha256": _sha(_canon(body).encode())}
    record = {
        "pipeline": p.name,
        "file": p.file.name,
        "started_at": started,
        "status": status,
        "failed_step": failed,
        "steps": done,
        "inputs": ctx["inputs"],
        "outputs": outputs,
        "receipt": receipt,
        "note": "The receipt is hash-chained to the run before it; it is not signed yet.",
    }
    if "gtn" in ctx:
        record["summary"] = gtn.summary(ctx["gtn"])
    elif "match" in ctx:
        record["summary"] = nickel.summary(ctx["match"])
    runs = p.root / RUNS
    runs.mkdir(exist_ok=True)
    stamp = started.replace("-", "").replace(":", "").replace("+0000", "Z")[:16]
    path = runs / f"{stamp}-{len(previous) + 1:04d}-{p.name}.json"
    path.write_text(json.dumps(record, indent=1, sort_keys=True, default=str) + "\n", encoding="utf-8")
    record["record_file"] = str(path)
    return record


def verify_runs(root) -> bool:
    """Whether every run record's receipt hashes to its own body and names the receipt of the run before it."""
    prev = None
    for path in _records(Path(root)):
        receipt = json.loads(path.read_text())["receipt"]
        body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
        if body.get("prev_receipt_sha256") != prev or _sha(_canon(body).encode()) != receipt.get("receipt_sha256"):
            return False
        prev = receipt["receipt_sha256"]
    return True
