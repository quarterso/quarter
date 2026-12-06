# SPDX-License-Identifier: Apache-2.0
"""Gross to net: does a payout equal the itemized rows that make it up?

The processor's itemized payout reconciliation report lists every charge, refund, dispute, fee and adjustment that
rolls up into each payout. This proves, per payout, that the rows add up to what the Payouts report (or, failing that,
the reconciliation report's own payout rows) says reached the bank. Both files are read once through quarter-ingest.

Each row lands in one of five buckets, from the reader's record type and refs (D662, one reader, no re-parsing):
  charges    a `payment` record; counted at its gross (positive)
  refunds    a `refund` record; counted as an outflow (negated: the reader prints the refund's gross as positive)
  disputes   a `transfer` that cites a charge as a `payment` ref (a dispute, or a dispute reversal); kept with its
             own sign, so a won dispute and its reversal net to zero
  fees       a `transfer` whose id begins `fee_`; already negative
  other      any other `transfer` (a balance adjustment); kept with its own sign

rows_net is the five buckets added up; difference is the payout less rows_net. A payout ties when the difference is
zero, is off when it is not (its rows' lines are named), and is not_proved when the reconciliation report has no rows
for it, or when any of its rows is in another currency than the payout (nothing is converted). Rows whose payout the
Payouts report does not hold are listed apart, never dropped. A description, customer
name or email never reaches an output. Receipts are hash-chained like the payouts job, not signed.
"""

from __future__ import annotations

import hashlib
import json

from quarter import money

FORMAT = "quarter-nickel-gross-to-net/1"
STATUSES = ("ties", "off", "not_proved")
BUCKETS = ("charges_minor", "refunds_minor", "disputes_minor", "fees_minor", "other_minor")


def _cur(code: str) -> str:
    return (code or "USD").upper()


def _fmt(minor: int, currency: str, sign: bool = False) -> str:
    return money.fmt(minor, currency, sign=sign)


def _where(r) -> str:
    return f"{r.file} line {r.line}" if r.line is not None else r.file


def _payout_ref(r) -> str | None:
    """The payout a row rolls up into: the `payout` ref the reader kept on the record."""
    for ref in r.record.get("refs") or []:
        if isinstance(ref, dict) and ref.get("type") == "payout" and ref.get("external_id"):
            return ref["external_id"]
    # Fall back to any po_ id the record cites.
    return next((k for k in sorted(r.keys) if k.startswith("po_")), None)


def _bucket(r) -> str:
    """Which of the five buckets a non-payout row belongs in, from its type and refs."""
    if r.type == "payment":
        return "charges_minor"
    if r.type == "refund":
        return "refunds_minor"
    if r.type == "transfer":
        if str(r.source_id).startswith("fee_"):
            return "fees_minor"
        refs = r.record.get("refs") or []
        if any(isinstance(ref, dict) and ref.get("type") == "payment" for ref in refs):
            return "disputes_minor"
        return "other_minor"
    return "other_minor"


def _signed(r, bucket: str) -> int:
    """A row's contribution to its bucket. Refunds are an outflow, so the reader's positive gross is negated; every
    other bucket keeps the reader's sign (fees and disputes are already signed)."""
    return -r.amount_minor if bucket == "refunds_minor" else r.amount_minor


def _tally(rows: list) -> dict:
    """Sum the rows of one payout into the five buckets, with rows_net and the row count (distinct source lines)."""
    totals = dict.fromkeys(BUCKETS, 0)
    for r in rows:
        b = _bucket(r)
        totals[b] += _signed(r, b)
    totals["rows_net_minor"] = sum(totals[b] for b in BUCKETS)
    totals["rows"] = len({r.line for r in rows})
    return totals


def _answer(payout_id: str, payout_minor: int, currency: str, rows: list) -> tuple[dict, str]:
    """One payout's answer and a one-line why. `rows` are its itemized reconciliation records, in file order."""
    base = {"payout_id": payout_id, "currency": _cur(currency), "payout_minor": payout_minor}
    if not rows:
        answer = {
            **base,
            **dict.fromkeys(BUCKETS, None),
            "rows_net_minor": None,
            "difference_minor": None,
            "rows": 0,
            "status": "not_proved",
        }
        return answer, "no itemized rows in the reconciliation report add up to this payout"
    # Rows in another currency cannot be added to the payout's money: nothing is converted or guessed.
    other = sorted({_cur(r.currency) for r in rows} - {_cur(currency)})
    if other:
        answer = {
            **base,
            **dict.fromkeys(BUCKETS, None),
            "rows_net_minor": None,
            "difference_minor": None,
            "rows": len({r.line for r in rows}),
            "status": "not_proved",
        }
        lines = ", ".join(sorted({_where(r) for r in rows if _cur(r.currency) != _cur(currency)}))
        return answer, (
            f"the payout is in {_cur(currency)} but rows are in {', '.join(other)} ({lines}); "
            "amounts in different currencies are not added up"
        )
    t = _tally(rows)
    difference = payout_minor - t["rows_net_minor"]
    status = "ties" if difference == 0 else "off"
    answer = {
        **base,
        **{b: t[b] for b in BUCKETS},
        "rows_net_minor": t["rows_net_minor"],
        "difference_minor": difference,
        "rows": t["rows"],
        "status": status,
    }
    if status == "ties":
        why = f"{t['rows']} row(s) add to {_fmt(t['rows_net_minor'], currency)}, which matches the payout"
    else:
        lines = ", ".join(sorted({_where(r) for r in rows}))
        why = (
            f"{t['rows']} row(s) add to {_fmt(t['rows_net_minor'], currency)}, but the payout is "
            f"{_fmt(payout_minor, currency)}: off by {_fmt(difference, currency, sign=True)} ({lines})"
        )
    return answer, why


def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def prove(recon_records, payout_records=None, inputs: dict | None = None) -> dict:
    """Prove every payout against its itemized rows.

    `recon_records` is the itemized reconciliation report read through quarter-ingest. `payout_records` is the Payouts
    report, read the same way, and decides which payouts get an answer and the amount each should equal; when it is
    None, the reconciliation report's own payout rows stand in. Returns answers (one per payout, in report order), the
    payouts whose rows have no payout in the report, bucket-count tallies, and a hash-chained receipt per answer.
    """
    # The itemized rows, grouped by the payout they cite.
    by_payout: dict[str, list] = {}
    unassigned: list = []
    for r in recon_records:
        if r.type == "payout":
            continue
        pid = _payout_ref(r)
        if pid is None:
            unassigned.append(r)  # in no payout yet: not part of any proof here, and said, not dropped
            continue
        by_payout.setdefault(pid, []).append(r)

    if payout_records is None:
        payout_records = [r for r in recon_records if r.type == "payout"]
    payouts = [r for r in payout_records if r.type == "payout"]
    report_ids = {p.source_id for p in payouts}

    answers, whys, lines = [], {}, {}
    for p in payouts:
        rows = by_payout.get(p.source_id, [])
        answer, why = _answer(p.source_id, p.amount_minor, p.currency, rows)
        answers.append(answer)
        whys[p.source_id] = why
        lines[p.source_id] = sorted({_where(r) for r in rows})

    without = sorted(set(by_payout) - report_ids)
    rows_without_payout = []
    for pid in without:
        rows = by_payout[pid]
        t = _tally(rows)
        rows_without_payout.append(
            {
                "payout_id": pid,
                "currency": _cur(rows[0].currency),
                **{b: t[b] for b in BUCKETS},
                "rows_net_minor": t["rows_net_minor"],
                "rows": t["rows"],
                "lines": sorted({_where(r) for r in rows}),
            }
        )

    result = {
        "format": FORMAT,
        "answers": answers,
        "whys": whys,
        "lines": lines,
        "rows_without_payout": rows_without_payout,
        # Rows that cite no payout at all (money not paid out yet). They are in no payout's sum, so no answer here
        # speaks for them; the count and the lines say so.
        "rows_citing_no_payout": {"rows": len(unassigned), "lines": sorted({_where(r) for r in unassigned})[:50]},
        "counts": {s: sum(a["status"] == s for a in answers) for s in STATUSES},
        "inputs": inputs or {},
    }
    result["receipts"] = receipts(answers, result["inputs"])
    return result


def receipts(answers: list[dict], inputs: dict) -> list[dict]:
    """One receipt per answer, in answer order, each naming the hash of the one before."""
    out, prev = [], None
    for seq, a in enumerate(answers, start=1):
        body = {"format": FORMAT, "seq": seq, "answer": a, "inputs": inputs, "prev_receipt_sha256": prev}
        prev = _sha(_canon(body).encode())
        out.append({**body, "receipt_sha256": prev})
    return out


def verify_chain(rows: list[dict]) -> bool:
    """Whether each receipt's hash is its own body's, and each names the one before."""
    prev = None
    for r in rows:
        body = {k: v for k, v in r.items() if k != "receipt_sha256"}
        if body.get("prev_receipt_sha256") != prev or _sha(_canon(body).encode()) != r.get("receipt_sha256"):
            return False
        prev = r["receipt_sha256"]
    return True


def summary(result: dict) -> str:
    c, n = result["counts"], len(result["answers"])
    head = (
        f"{n} payout{'s' if n != 1 else ''} proved gross to net: "
        + ", ".join(f"{c[s]} {s.replace('_', ' ')}" for s in STATUSES if c[s])
        + "."
    )
    lines = [head] + [
        f"- {a['payout_id']} {_fmt(a['payout_minor'], a['currency'])}: {a['status'].replace('_', ' ')}. "
        f"{result['whys'][a['payout_id']][:1].upper()}{result['whys'][a['payout_id']][1:]}."
        for a in result["answers"]
        if a["status"] != "ties"
    ]
    if result["rows_without_payout"]:
        lines.append(
            "Rows whose payout the report does not hold: "
            + ", ".join(w["payout_id"] for w in result["rows_without_payout"])
        )
    loose = result.get("rows_citing_no_payout", {}).get("rows", 0)
    if loose:
        lines.append(f"{loose} row(s) cite no payout, so no payout's proof covers them (not paid out yet?).")
    return "\n".join(lines)
