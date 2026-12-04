# SPDX-License-Identifier: Apache-2.0
"""Webhooks against the processed-event log: did the app process every event the processor sent, once and in order?

The processor's event export (reader kind stripe-events) and the app's processed-event log (reader kind events-log)
are read once, by the Rust readers (quarter.files). Nothing from an event's payload is ever written: only ids, the
times the readers normalise, and the lines an answer rests on. No network.

Each event gets one answer. For an event in the export:
  processed     processed once, and not before an older event for the same object
  pending       not processed, and the processor's retries may still deliver it
  missed        never processed, and the log runs past the end of the retries
  at_risk       missed, and 25 to 30 days old, so the processor's 30-day window closes soon
  duplicate     processed more than once
  out_of_order  an older event for an object processed after a newer one for it was (also may be duplicate)
  not_proved    the files do not cover the event, so nothing is said
For an id only in the log:
  unknown       processed, and not in the export although the export covers when it was sent (also may be duplicate)
  not_proved    the export does not cover when it was processed

out_of_order beats duplicate; the other finding rides in `also`. Each answer has a receipt naming the hash of the one
before it, as one chain.
"""

from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass, field
from datetime import datetime, timedelta

FORMAT = "quarter-proofs-webhooks/1"
# Stripe retries delivery for up to 3 days (https://docs.stripe.com/webhooks#retries, read 2026-12-03); the job uses
# 3 days for live and sandbox, the cautious choice.
RETRY_DAYS = 3
# The Events API holds events for 30 days (https://docs.stripe.com/api/events, read 2026-12-03); an unprocessed event
# is at risk from 25 days, before that window closes.
AT_RISK_DAYS = 25
WINDOW_DAYS = 30
STATUSES = ("processed", "pending", "missed", "at_risk", "duplicate", "out_of_order", "unknown", "not_proved")
COLUMNS = (
    "event_id",
    "event_type",
    "object_id",
    "created_at",
    "status",
    "also",
    "processed_count",
    "first_processed_at",
    "last_processed_at",
    "newer_event_id",
    "age_days",
    "export_line",
    "log_lines",
    "why",
)


class Refused(Exception):
    """The files cannot be used; the message says which lines and why."""


@dataclass(frozen=True)
class Event:
    id: str
    event_type: str
    object_id: str | None
    created_raw: str
    created: datetime
    where: str


@dataclass
class Processing:
    """Every log row for one event id, in file order, with the earliest and latest by time."""

    rows: list = field(default_factory=list)  # (datetime, raw, line, where)

    def add(self, when: datetime, raw: str, line, where: str) -> None:
        self.rows.append((when, raw, line, where))

    @property
    def count(self) -> int:
        return len(self.rows)

    @property
    def first(self):
        return min(self.rows, key=lambda r: (r[0], r[2] or 0))

    @property
    def last(self):
        return max(self.rows, key=lambda r: (r[0], r[2] or 0))

    @property
    def where_lines(self) -> list[str]:
        return [r[3] for r in sorted(self.rows, key=lambda r: r[2] or 0)]


def _dt(raw: str) -> datetime:
    """An RFC 3339 time (as the readers write it, with a zone) as an aware datetime."""
    text = raw[:-1] + "+00:00" if raw.endswith("Z") else raw
    try:
        when = datetime.fromisoformat(text)
    except ValueError as exc:
        raise Refused(f"the time {raw!r} is not a valid RFC 3339 time") from exc
    if when.tzinfo is None:
        raise Refused(f"the time {raw!r} must name its zone")
    return when


def _where(item: dict) -> str:
    return f"{item.get('file') or ''} line {item['line']}" if item.get("line") is not None else str(item.get("file"))


def _events(items: list[dict]) -> tuple[list[Event], list[dict]]:
    """The events in the export, deduped in first-seen order, and the identical repeats that were dropped."""
    events: list[Event] = []
    seen: dict[str, tuple[Event, dict]] = {}
    repeats: list[dict] = []
    for item in items:
        rec = item["record"]
        if rec.get("type") != "event":
            raise Refused(f"{_where(item)}: not a stripe event (expected one event per line)")
        eid = rec.get("external_id")
        if not eid:
            raise Refused(f"{_where(item)}: an event with no id")
        if eid in seen:
            first_event, first_rec = seen[eid]
            if rec == first_rec:
                repeats.append({"event_id": eid, "line": _where(item), "repeats": first_event.where})
                continue
            raise Refused(
                f"the export gives {eid} twice, and the records differ: {first_event.where} and {_where(item)}"
            )
        event = Event(
            eid, rec.get("event_type"), rec.get("object_id"), rec["occurred_at"], _dt(rec["occurred_at"]), _where(item)
        )
        events.append(event)
        seen[eid] = (event, rec)
    return events, repeats


def _log(items: list[dict]) -> dict[str, Processing]:
    by_id: dict[str, Processing] = {}
    for item in items:
        rec = item["record"]
        if rec.get("type") != "processed_event":
            raise Refused(f"{_where(item)}: not a processed-event row (expected event_id and processed_at)")
        eid = rec.get("external_id")
        if not eid:
            raise Refused(f"{_where(item)}: a processed-event row with no event_id")
        raw = rec["occurred_at"]
        by_id.setdefault(eid, Processing()).add(_dt(raw), raw, item.get("line"), _where(item))
    return by_id


def _span(raws: list[str]) -> tuple[str | None, str | None]:
    """The oldest and newest of some RFC 3339 times, each as its own string."""
    if not raws:
        return None, None
    return min(raws, key=_dt), max(raws, key=_dt)


def _out_of_order(event: Event, by_object: dict[str | None, list[Event]], log: dict[str, Processing]) -> str | None:
    """The newest event for the same object that a later `created` sent yet the app processed before this event's last
    processing (newest, then smallest id). None when this event is in order. Events with no object are never ordered."""
    if event.object_id is None or event.id not in log:
        return None
    last_here = log[event.id].last[0]
    earlier = [
        other
        for other in by_object[event.object_id]
        if other.created > event.created and other.id in log and log[other.id].first[0] < last_here
    ]
    if not earlier:
        return None
    return min(earlier, key=lambda e: (-e.created.timestamp(), e.id)).id


def check(
    events_items: list[dict], log_items: list[dict], as_of: str | None = None, inputs: dict | None = None
) -> dict:
    """Every event's answer, the file ranges, the export's repeats, and the receipts."""
    events, repeats = _events(events_items)
    log = _log(log_items)

    export_from, export_to = _span([e.created_raw for e in events])
    log_raws = [row[1] for p in log.values() for row in p.rows]
    log_from, log_to = _span(log_raws)

    newest = max([r for r in [export_to, log_to] if r], key=_dt, default=None)
    if as_of is None:
        as_of, as_of_from = newest, "files"
    else:
        as_of_from = "flag"
        if newest is not None and _dt(as_of) < _dt(newest):
            raise Refused(f"--as-of {as_of} is before the files end ({newest}); as of may move later, never earlier")
    as_of_dt = _dt(as_of) if as_of else None

    by_object: dict[str | None, list[Event]] = {}
    for e in events:
        by_object.setdefault(e.object_id, []).append(e)

    answers = [_export_answer(e, log.get(e.id), by_object, log, as_of_dt, log_from, log_to) for e in events]
    answers.sort(key=lambda a: (_dt(a["created_at"]), a["event_id"]))

    only_in_log = sorted(
        (eid for eid in log if not any(e.id == eid for e in events)),
        key=lambda eid: (log[eid].first[0], eid),
    )
    answers += [_log_answer(eid, log[eid], export_from, export_to) for eid in only_in_log]

    result = {
        "format": FORMAT,
        "as_of": as_of,
        "as_of_from": as_of_from,
        "export_from": export_from,
        "export_to": export_to,
        "log_from": log_from,
        "log_to": log_to,
        "export_repeats": repeats,
        "counts": {s: sum(a["status"] == s for a in answers) for s in STATUSES},
        "answers": answers,
        "inputs": inputs or {},
    }
    result["receipts"] = receipts(answers, result["inputs"])
    return result


def _blank(event_id: str) -> dict:
    return {
        "event_id": event_id,
        "event_type": None,
        "object_id": None,
        "created_at": None,
        "status": None,
        "also": [],
        "processed_count": 0,
        "first_processed_at": None,
        "last_processed_at": None,
        "newer_event_id": None,
        "age_days": None,
        "export_line": None,
        "log_lines": [],
        "why": "",
    }


def _export_answer(event, processing, by_object, log, as_of_dt, log_from, log_to) -> dict:
    a = _blank(event.id)
    age = (as_of_dt - event.created).days
    a.update(
        event_type=event.event_type,
        object_id=event.object_id,
        created_at=event.created_raw,
        age_days=age,
        export_line=event.where,
    )
    if processing is None:
        _unprocessed(a, event, as_of_dt, age, log_from, log_to)
        return a

    a.update(
        processed_count=processing.count,
        first_processed_at=processing.first[1],
        last_processed_at=processing.last[1],
        log_lines=processing.where_lines,
    )
    newer = _out_of_order(event, by_object, log)
    if newer is not None:
        a.update(status="out_of_order", newer_event_id=newer)
        a["why"] = (
            f"{event.id} for {event.object_id} was processed at {processing.last[1]}, after the newer event {newer} for it was"
        )
        if processing.count > 1:
            a["also"] = ["duplicate"]
            a["why"] += f"; it was also processed {processing.count} times"
    elif processing.count > 1:
        a.update(
            status="duplicate", why=f"processed {processing.count} times, {processing.first[1]} to {processing.last[1]}"
        )
    else:
        a.update(status="processed", why=f"processed once at {processing.first[1]}")
    return a


def _unprocessed(a: dict, event, as_of_dt, age: int, log_from, log_to) -> None:
    if log_from is None:
        a.update(status="not_proved", why="the log has no rows, so it does not cover this event")
        return
    if event.created < _dt(log_from):
        a.update(status="not_proved", why=f"sent {event.created_raw}, before the log starts ({log_from})")
        return
    retries_end = event.created + timedelta(days=RETRY_DAYS)
    if _dt(log_to) >= retries_end:
        if AT_RISK_DAYS <= age < WINDOW_DAYS:
            a.update(
                status="at_risk",
                why=f"sent {event.created_raw}, not in the log, and {age} days old, so the processor's {WINDOW_DAYS}-day window closes soon",
            )
        elif age >= WINDOW_DAYS:
            a.update(
                status="missed",
                why=f"sent {event.created_raw}, not in the log, and {age} days old, so the processor no longer holds it for redelivery",
            )
        else:
            a.update(
                status="missed",
                why=f"sent {event.created_raw}, not in the log, and the log runs past the {RETRY_DAYS}-day retries",
            )
    elif as_of_dt < retries_end:
        a.update(
            status="pending",
            why=f"sent {event.created_raw}, not yet in the log, and the processor's {RETRY_DAYS}-day retries may still deliver it",
        )
    else:
        a.update(
            status="not_proved",
            why=f"sent {event.created_raw}, not in the log, but the log ends before the {RETRY_DAYS}-day retries do",
        )


def _log_answer(event_id: str, processing, export_from, export_to) -> dict:
    a = _blank(event_id)
    a.update(
        status="unknown",
        processed_count=processing.count,
        first_processed_at=processing.first[1],
        last_processed_at=processing.last[1],
        log_lines=processing.where_lines,
    )
    first = processing.first[0]
    if export_from is None:
        a.update(status="not_proved", why="the export has no events, so it does not cover this id")
    elif first < _dt(export_from) + timedelta(days=RETRY_DAYS):
        a.update(
            status="not_proved",
            why=f"processed {processing.first[1]}, which may be older than the export (from {export_from})",
        )
    elif first > _dt(export_to):
        a.update(
            status="not_proved",
            why=f"processed {processing.first[1]}, which may be newer than the export (to {export_to})",
        )
    else:
        a["why"] = f"processed {processing.first[1]} but not in the export, which covers that time"
    if processing.count > 1 and a["status"] == "unknown":
        a["also"] = ["duplicate"]
        a["why"] += f"; it was also processed {processing.count} times"
    elif processing.count > 1:
        a["also"] = ["duplicate"]
    return a


def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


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


def csv_row(a: dict) -> dict:
    """An answer flattened for answers.csv: `also` joined by a space, `log_lines` by '; '."""
    row = {k: a[k] for k in COLUMNS}
    row["also"] = " ".join(a["also"])
    row["log_lines"] = "; ".join(a["log_lines"])
    return row


def summary(result: dict) -> str:
    counts, n = result["counts"], len(result["answers"])
    head = (
        f"{n} events against the processed-event log (as of {result['as_of']}): "
        + ", ".join(f"{counts[s]} {s.replace('_', ' ')}" for s in STATUSES if counts[s])
        + "."
    )
    lines = [head]
    for a in result["answers"]:
        if a["status"] in ("processed", "pending"):
            continue
        label = a["status"].replace("_", " ")
        if a["created_at"] is not None:
            lines.append(f"- {a['event_id']} {a['event_type']}, created {a['created_at']}: {label}.")
        else:
            lines.append(f"- {a['event_id']}, processed {a['first_processed_at']}: {label}.")
    return "\n".join(lines)
