# SPDX-License-Identifier: Apache-2.0
"""Payouts against the bank: did every processor payout land in the bank account, and which ones did not?

Moved from the Quarter platform (payout_tie and the engine's match_bank, D662 one core), and now reading records the
Rust readers wrote (quarter.files), so the payout report and the bank file are read once, by one reader.

Matching has two rules, and nothing is guessed:
  1. id: a bank credit citing payout ids links to them when none already has a credit and, in their own currency,
     its amount equals theirs (their sum, when it cites several). A credit in another currency is linked but its
     amount cannot be compared, so the payout is `not_proved`, never `landed`: the bank converted it.
  2. amount, only for credits citing no payout id: same currency, the exact amount, posted from the payout's
     expected arrival date to ARRIVAL_WINDOW_DAYS business days later, and unique both ways (one credit for the
     payout and one payout for the credit).

Each payout gets one answer:
  landed       the credit posted on or before the expected arrival date
  late         the credit posted N business days after it
  short, over  a credit cites the payout id but is less, or more, than the payout
  missing      no credit, and the bank file runs past the end of the arrival window
  not_proved   the bank file ends before the window closes, starts after the payout, or several credits fit
  failed       the processor voided it, or a reversal in its file brought the money back
Each answer has a receipt naming the hash of the one before it, as one chain. A bank line's description is never
written anywhere: it can name people.
"""

from __future__ import annotations

import hashlib
import json
from collections import defaultdict
from dataclasses import dataclass
from datetime import date

from quarter import money
from quarter.bizdays import add_business_days, business_days

FORMAT = "quarter-nickel-payouts/1"
ARRIVAL_WINDOW_DAYS = 3  # a payout's bank credit may post on its arrival date or up to 3 business days later
STATUSES = ("landed", "late", "short", "over", "missing", "not_proved", "failed")


@dataclass(frozen=True)
class Payout:
    id: str
    amount_minor: int  # what reaches the bank; negative when the processor debits the bank
    currency: str
    arrival: date
    arrival_from: str  # expected_arrival when the file gives it, else effective_at
    status: str  # the record's status: posted, pending or void
    processor_status: str | None  # the processor's own word, when the file gives it: paid, failed, canceled, ...
    where: str


def _cur(code: str) -> str:
    return code.upper()


def _fmt(minor: int, currency: str) -> str:
    return money.fmt(minor, currency)


def _where(r) -> str:
    return f"{r.file} line {r.line}" if r.line is not None else r.file


def _uid(r) -> tuple:
    return (r.file, r.line, r.source_id)


def arrival_end(day: date) -> date:
    return add_business_days(day, ARRIVAL_WINDOW_DAYS)


FAILED_STATUSES = frozenset({"failed", "canceled"})


def _payout(r) -> Payout:
    expected = r.record.get("expected_arrival")
    arrival, arrival_from = (
        (date.fromisoformat(expected), "expected_arrival") if expected else (r.occurred_on, "effective_at")
    )
    return Payout(
        r.source_id,
        r.amount_minor,  # the reader writes a payout's outflow: what reaches the bank, negative for a bank debit
        r.currency,
        arrival,
        arrival_from,
        r.record.get("status", ""),
        r.record.get("payout_status"),
        _where(r),
    )


def payouts_of(records) -> tuple[list[Payout], dict[str, str], dict[str, str]]:
    """The payouts in a processor file; those that will not reach the bank, with why; and where the two signals of a
    failed payout (the processor's status and a reversal in the file) disagree. Either signal makes it failed: a
    failed payout is never read as unpaid."""
    payouts = [_payout(r) for r in records if r.type == "payout"]
    ids = {p.id for p in payouts}
    reversed_ = {pid for r in records if r.type != "payout" for pid in r.keys & ids}
    off, disagree = {}, {}
    for p in payouts:
        said = p.processor_status in FAILED_STATUSES
        if p.status == "void":
            off[p.id] = "voided"
        elif said:
            off[p.id] = p.processor_status
        elif p.id in reversed_:
            off[p.id] = "reversed"
        if said and p.id not in reversed_:
            disagree[p.id] = f"the processor says {p.processor_status}, but no reversal in the file cites it"
        elif p.id in reversed_ and p.processor_status and not said:
            disagree[p.id] = f"a reversal in the file cites it, but the processor says {p.processor_status}"
    return payouts, off, disagree


def match(payouts: list[Payout], credits: list) -> tuple[dict, dict[str, str]]:
    """Link payouts to bank credits. Returns (payout id -> credit, payout id -> why it is unmatched)."""
    by_id = {p.id: p for p in payouts}
    matched: dict = {}
    why: dict[str, str] = {}
    loose, short = [], {}
    for b in credits:
        cited = sorted(k for k in b.keys if k.startswith("po_"))
        hits = [by_id[k] for k in cited if k in by_id]
        taken = [p.id for p in hits if p.id in matched]
        converted = any(_cur(p.currency) != _cur(b.currency) for p in hits)
        if hits and not taken and (converted or sum(p.amount_minor for p in hits) == b.amount_minor):
            matched.update((p.id, b) for p in hits)
        elif hits:
            for p in hits:
                short.setdefault(p.id, b)
        elif not cited:
            loose.append(b)
    open_ = [p for p in payouts if p.id not in matched]
    cands = {
        p.id: [
            b
            for b in loose
            if _cur(b.currency) == _cur(p.currency)
            and b.amount_minor == p.amount_minor
            and p.arrival <= b.occurred_on <= arrival_end(p.arrival)
        ]
        for p in open_
    }
    back: dict[tuple, list[Payout]] = defaultdict(list)
    for p in open_:
        for b in cands[p.id]:
            back[_uid(b)].append(p)
    for p in open_:
        found, owed = cands[p.id], _fmt(p.amount_minor, p.currency)
        if not found and p.id in short:
            b = short[p.id]
            why[p.id] = f"bank credit on {b.occurred_on} cites it but is {_fmt(b.amount_minor, b.currency)}, not {owed}"
        elif not found:
            why[p.id] = (
                f"no bank credit cites {p.id} and none of {owed} posted from {p.arrival} to {arrival_end(p.arrival)}"
            )
        elif len(found) > 1:
            why[p.id] = (
                f"{len(found)} bank credits of {owed} posted in the arrival window, so none is matched by amount"
            )
        elif len(back[_uid(found[0])]) > 1:
            others = ", ".join(sorted(q.id for q in back[_uid(found[0])]))
            why[p.id] = f"the one bank credit of {owed} in the window also fits payouts {others}, so it is not matched"
        else:
            matched[p.id] = found[0]
    return matched, why


def _bank_line(b) -> dict:
    """What an answer says about a bank line: its day, amount, the bank's reference and where it is; never the text."""
    refs = [r.get("id") for r in b.record.get("references") or [] if r.get("kind") == "bank"]
    return {
        "date": b.occurred_on.isoformat(),
        "amount_minor": b.amount_minor,
        "currency": _cur(b.currency),
        "reference": refs[0] if refs else None,
        "where": _where(b),
    }


def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def tie(processor_records, bank_records, inputs: dict | None = None) -> dict:
    """Every payout's answer, the bank file's date range, the credits citing unknown payouts, and the receipts."""
    payouts, off, disagree = payouts_of(processor_records)
    payouts.sort(key=lambda p: (p.arrival, p.id))
    bank = sorted(bank_records, key=lambda b: (b.occurred_on, b.file, b.line or 0, b.source_id))
    credits = [b for b in bank if b.amount_minor > 0]
    matched, why = match([p for p in payouts if p.id not in off and p.amount_minor > 0], credits)
    days = [b.occurred_on for b in bank]
    first, last = (min(days), max(days)) if days else (None, None)
    answers = []
    for p in payouts:
        owed = _fmt(p.amount_minor, p.currency)
        a = {
            "payout_id": p.id,
            "amount_minor": p.amount_minor,
            "currency": _cur(p.currency),
            "expected_arrival": p.arrival.isoformat(),
            "arrival_from": p.arrival_from,
            "record_status": p.status,
            "processor_status": p.processor_status,
            "signals_disagree": disagree.get(p.id),
            "payout_line": p.where,
            "bank": None,
            "rule": None,
            "business_days_late": None,
        }
        if p.id in off:
            a.update(status="failed", why=f"the processor file shows it {off[p.id]}, so it is not expected at the bank")
        elif p.amount_minor <= 0:
            a.update(
                status="not_proved",
                why=f"a negative payout is a debit of {_fmt(-p.amount_minor, p.currency)} from "
                "the bank; matching debits is not built yet",
            )
        elif p.id in matched:
            b = matched[p.id]
            a.update(bank=_bank_line(b), rule="id" if p.id in b.keys else "amount")
            late = business_days(p.arrival, b.occurred_on) if b.occurred_on > p.arrival else 0
            if _cur(b.currency) != _cur(p.currency):
                # The credit cites the payout, so it arrived; in another currency its amount cannot be compared
                # here. That is not "landed": a credit of any size would read the same.
                a.update(
                    status="not_proved",
                    business_days_late=late or None,
                    why=f"a bank credit of {_fmt(b.amount_minor, b.currency)} on {b.occurred_on} cites it, but "
                    f"the payout is {owed}: the bank converted it, so the amount is not compared. Check it "
                    "against the bank's rate.",
                )
            elif late:
                a.update(
                    status="late",
                    business_days_late=late,
                    why=f"{owed} posted {b.occurred_on}, {late} business day(s) after {p.arrival}",
                )
            else:
                a.update(status="landed", why=f"{owed} posted {b.occurred_on}")
        else:
            cites = [b for b in credits if p.id in b.keys]
            fits = [
                b
                for b in credits
                if _cur(b.currency) == _cur(p.currency)
                and b.amount_minor == p.amount_minor
                and p.arrival <= b.occurred_on <= arrival_end(p.arrival)
            ]
            if cites:
                b = cites[0]
                a.update(
                    status="short" if b.amount_minor < p.amount_minor else "over",
                    bank=_bank_line(b),
                    rule="id",
                    why=f"bank credit on {b.occurred_on} cites {p.id} but is "
                    f"{_fmt(b.amount_minor, b.currency)}, not {owed}",
                )
            elif fits:
                a.update(status="not_proved", why=why.get(p.id, "several bank credits fit"))
            elif last is None:
                a.update(status="not_proved", why="the bank file has no lines")
            elif arrival_end(p.arrival) > last:
                a.update(
                    status="not_proved",
                    why=f"the bank file ends {last}, before the arrival window closes on {arrival_end(p.arrival)}",
                )
            elif p.arrival < first:
                a.update(status="not_proved", why=f"expected {p.arrival}, before the bank file starts ({first})")
            else:
                a.update(status="missing", why=why.get(p.id, f"no bank credit of {owed} found"))
        answers.append(a)
    unknown = sorted({k for b in credits for k in b.keys if k.startswith("po_")} - {p.id for p in payouts})
    result = {
        "format": FORMAT,
        "answers": answers,
        "bank_from": first and first.isoformat(),
        "bank_to": last and last.isoformat(),
        "credits_citing_unknown_payouts": unknown,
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
        f"{n} payout{'s' if n != 1 else ''} against the bank ({result['bank_from']} to {result['bank_to']}): "
        + ", ".join(f"{c[s]} {s.replace('_', ' ')}" for s in STATUSES if c[s])
        + "."
    )
    lines = [head] + [
        f"- {a['payout_id']} {_fmt(a['amount_minor'], a['currency'])}, expected "
        f"{a['expected_arrival']}: {a['status'].replace('_', ' ')}. {a['why'][:1].upper()}{a['why'][1:]}."
        for a in result["answers"]
        if a["status"] != "landed"
    ]
    if result["credits_citing_unknown_payouts"]:
        lines.append(
            "Bank credits cite payouts the processor file does not hold: "
            + ", ".join(result["credits_citing_unknown_payouts"])
        )
    return "\n".join(lines)
