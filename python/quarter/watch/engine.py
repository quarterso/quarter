# SPDX-License-Identifier: Apache-2.0
"""Quarter Watch v1 (F5): monitors on a pipeline's outputs.

A monitor watches what a pipeline produces. ``run_once`` performs one scheduled run at a fixed
clock: it runs the pipeline through the one flows core (reading sources through the Rust reader,
matching, writing outputs), evaluates each monitor against the result, and appends the decided
lines to ``alerts.jsonl`` (hash-chained, as the run receipts are) and one state line per run to
``runs.jsonl``. It reads only and moves no money.

Monitors live beside the pipeline, in the same file (``[[monitor]]`` and ``[[alert]]``). A secret
is never accepted in the file: a webhook URL, a password or an SMTP URL is refused at its line and
never printed. Delivery (email, Slack) reads its settings from the environment only
(QUARTER_SMTP_URL, QUARTER_ALERT_TO, QUARTER_SLACK_WEBHOOK) and carries no amount or counterparty
unless an ``[[alert]]`` sets ``send_amounts = true``.

The monitor rules (kept from Watch v0 and decided in the fixtures contract):
  * event monitors (check_failed, run_failed) fire on first sight and resolve on the next pass;
    an error re-notifies every 24h (critical 4h) at most 3 times; one line per new day while firing.
  * threshold monitors (rows, stale_input) fire after 2 breaching runs and resolve after 2 clean.
  * a missing input is recorded ``not_evaluated``, never a pass, and listed on the run_failed alert.
  * dedup key monitor:entity:day (a notice adds its status); a same-day repeat only raises the count.
  * only error and critical notify at once; warning and info go to the digest.
  * paging budget of 5 at-once notifications a day per folder; the rest go to the digest.
  * a mute keeps evaluating (its daily lines say ``muted``) and ends with one ``mute_ended`` notice.
"""

from __future__ import annotations

import csv
import hashlib
import json
import os
import re
import smtplib
import ssl
import tomllib
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from email.message import EmailMessage
from pathlib import Path
from urllib.parse import unquote, urlsplit

from quarter import money
from quarter.pipeline import execute, spec

ALERTS_FORMAT = "quarter-watch-alerts/1"
RUNS_FORMAT = "quarter-watch-runs/1"
STATE_FILE = ".watch-state.json"
ALERTS_FILE = "alerts.jsonl"
RUNS_FILE = "runs.jsonl"

SEVERITIES = ("info", "warning", "error", "critical")
PAGE_AT_ONCE = frozenset({"error", "critical"})
PAGING_BUDGET = 5
RENOTIFY_LIMIT = 3
RENOTIFY_AFTER = {"error": timedelta(hours=24), "critical": timedelta(hours=4)}

WHENS = ("check_failed", "rows", "stale_input", "run_failed")
# The output-row statuses each check marks as a failure (as in quarter.pipeline.execute).
CHECKED = {"payout_missing": ("missing",), "payout_short": ("short", "over"), "payout_late": ("late",)}

# A secret is never accepted in the pipeline file.
SECRET_SAYS = (
    "a secret is never accepted in the pipeline file; "
    "set it in the environment (QUARTER_SLACK_WEBHOOK, QUARTER_SMTP_URL)"
)
ALERT_KEYS = frozenset({"to", "send_amounts"})
ALERT_TARGETS = frozenset({"file", "email", "slack"})


class Refused(Exception):
    """A pipeline file or a mute cannot be used; the message says what is wrong and where."""


@dataclass(frozen=True)
class Monitor:
    id: str
    when: str
    severity: str
    args: dict = field(default_factory=dict)


@dataclass(frozen=True)
class Alert:
    to: str
    send_amounts: bool = False


@dataclass(frozen=True)
class Config:
    pipeline: spec.Pipeline
    monitors: list[Monitor]
    alerts: list[Alert]


# --------------------------------------------------------------------------- canon / hashing


def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# --------------------------------------------------------------------------- loading & checking


def _secret_line(text: str) -> tuple[int, str] | None:
    """The 1-based line of the first secret-bearing key under an ``[[alert]]`` table, or None.

    A table-scoped scan: inside an ``[[alert]]`` table, any key other than ``to``/``send_amounts``
    (a url, a password, an smtp string) is a secret and is refused at its line. The value itself is
    never returned, so it cannot leak into a refusal.
    """
    in_alert = False
    for i, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if line.startswith("[["):
            in_alert = line.startswith("[[alert]]")
            continue
        if line.startswith(("[", "#")) or not line:
            if line.startswith("["):
                in_alert = False
            continue
        if in_alert and "=" in line:
            key = line.split("=", 1)[0].strip()
            if key not in ALERT_KEYS:
                return i, key
    return None


def _load(path) -> Config:
    """Read and check a watch pipeline file. Raises ``Refused`` (message, line) on a secret or a
    bad monitor/alert; the flows part is validated and built by the one flows loader."""
    path = Path(path)
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as e:
        raise Refused(f"{path}: {e.strerror}") from None

    secret = _secret_line(text)
    if secret is not None:
        line, key = secret
        raise Refused(f"alert {key}: {SECRET_SAYS} (line {line})")

    try:
        raw = tomllib.loads(text) if path.suffix == ".toml" else json.loads(text)
    except (tomllib.TOMLDecodeError, json.JSONDecodeError) as e:
        raise Refused(f"{path.name}: not a valid pipeline file: {e}") from None

    try:
        pipeline = spec.load(path)
    except spec.Refused as e:
        raise Refused(str(e)) from None

    monitors = _monitors(raw, pipeline)
    alerts = _alerts(raw)
    return Config(pipeline, monitors, alerts)


def _monitors(raw: dict, pipeline: spec.Pipeline) -> list[Monitor]:
    checks = {c.rule for c in pipeline.checks}
    outputs = {o.path.relative_to(pipeline.root).as_posix() for o in pipeline.outputs}
    sources = {s.id for s in pipeline.sources}
    out: list[Monitor] = []
    seen: set[str] = set()
    for i, m in enumerate(raw.get("monitor", []), start=1):
        if not isinstance(m, dict):
            raise Refused(f"monitor {i}: want a table")
        mid = m.get("id")
        if not isinstance(mid, str) or not spec.NAME.fullmatch(mid):
            raise Refused(f"monitor {mid or i}: needs an id of lower-case letters, digits, - and _")
        if mid in seen:
            raise Refused(f"monitor {mid} is named twice")
        seen.add(mid)
        when = m.get("when")
        if when not in WHENS:
            raise Refused(f"monitor {mid}: when = {when!r} is not known; use {', '.join(WHENS)}")
        severity = m.get("severity", "warning")
        if severity not in SEVERITIES:
            raise Refused(f"monitor {mid}: severity {severity!r} is not one of {', '.join(SEVERITIES)}")
        allowed = {"id", "when", "severity"} | _when_keys(when)
        for key in m:
            if key not in allowed:
                raise Refused(f"monitor {mid}: unknown key {key}")
        args = _when_args(mid, when, m, checks, outputs, sources)
        out.append(Monitor(mid, when, severity, args))
    return out


def _when_keys(when: str) -> set[str]:
    return {
        "check_failed": {"check"},
        "rows": {"output", "column", "equals", "more_than"},
        "stale_input": {"source", "unchanged_runs"},
        "run_failed": set(),
    }[when]


def _when_args(mid, when, m, checks, outputs, sources) -> dict:
    if when == "check_failed":
        check = m.get("check")
        if check not in checks:
            raise Refused(f"monitor {mid}: check {check!r} is not a check of this pipeline")
        return {"check": check}
    if when == "rows":
        for key in ("output", "column", "equals", "more_than"):
            if key not in m:
                raise Refused(f"monitor {mid}: a rows monitor needs {key}")
        if m["output"] not in outputs:
            raise Refused(f"monitor {mid}: output {m['output']!r} is not an output of this pipeline")
        if type(m["more_than"]) is not int or m["more_than"] < 0:
            raise Refused(f"monitor {mid}: more_than must be a whole number of at least 0")
        return {"output": m["output"], "column": m["column"], "equals": m["equals"], "more_than": m["more_than"]}
    if when == "stale_input":
        if m.get("source") not in sources:
            raise Refused(f"monitor {mid}: source {m.get('source')!r} is not a source of this pipeline")
        if type(m.get("unchanged_runs")) is not int or m["unchanged_runs"] < 1:
            raise Refused(f"monitor {mid}: unchanged_runs must be a whole number of at least 1")
        return {"source": m["source"], "unchanged_runs": m["unchanged_runs"]}
    return {}


def _alerts(raw: dict) -> list[Alert]:
    out: list[Alert] = []
    for i, a in enumerate(raw.get("alert", []), start=1):
        if not isinstance(a, dict):
            raise Refused(f"alert {i}: want a table")
        to = a.get("to")
        if to not in ALERT_TARGETS:
            raise Refused(f"alert {i}: to = {to!r} is not one of {', '.join(sorted(ALERT_TARGETS))}")
        send = a.get("send_amounts", False)
        if not isinstance(send, bool):
            raise Refused(f"alert {to}: send_amounts must be true or false")
        out.append(Alert(to, send))
    return out


def check(pipeline_path):
    """Validate a watch pipeline file; raise ``Refused`` (with its line) on a secret or a bad key."""
    _load(pipeline_path)


# --------------------------------------------------------------------------- state


def _blank_state() -> dict:
    return {
        "run_counter": 0,
        "budget": {"day": None, "used": 0},
        "day_counts": {},
        "mutes": {},
        "events": {},
        "thresholds": {},
        "stale": {},
    }


def _state_path(folder: Path) -> Path:
    return folder / STATE_FILE


def _load_state(folder: Path) -> dict:
    path = _state_path(folder)
    if path.exists():
        return {**_blank_state(), **json.loads(path.read_text(encoding="utf-8"))}
    return _blank_state()


def _save_state(folder: Path, state: dict) -> None:
    _state_path(folder).write_text(json.dumps(state, sort_keys=True), encoding="utf-8")


# --------------------------------------------------------------------------- time helpers


def _iso(dt: datetime) -> str:
    return dt.astimezone(UTC).isoformat()


def _parse(value: str) -> datetime:
    return datetime.fromisoformat(value).astimezone(UTC)


def _z(dt: datetime) -> str:
    return dt.astimezone(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


_DURATION = re.compile(r"^\s*(\d+)\s*([dh])\s*$")


def _duration(value: str) -> timedelta:
    m = _DURATION.match(str(value))
    if not m:
        raise Refused(f"a mute duration looks like 7d or 12h, not {value!r}")
    n, unit = int(m.group(1)), m.group(2)
    return timedelta(days=n) if unit == "d" else timedelta(hours=n)


# --------------------------------------------------------------------------- mute


def mute(folder, monitor, duration, why, now):
    """Register a mute on ``monitor``. Raises ``Refused`` for a duration over 30 days or no reason."""
    folder = Path(folder)
    span = _duration(duration)
    if span > timedelta(days=30):
        raise Refused("a mute lasts at most 30 days")
    if not why or not str(why).strip():
        raise Refused("a mute needs a reason (--why)")
    state = _load_state(folder)
    state["mutes"][monitor] = {
        "from": _z(now),
        "until": _z(now + span),
        "why": why,
        "ended_emitted": False,
    }
    _save_state(folder, state)


def unmute(folder, monitor):
    """Drop a mute on ``monitor``. Evaluation never stopped, so nothing resumes; the next firing
    run notifies as usual. Raises ``Refused`` when the monitor is not muted."""
    folder = Path(folder)
    state = _load_state(folder)
    if state["mutes"].pop(monitor, None) is None:
        raise Refused(f"{monitor} is not muted")
    _save_state(folder, state)


# --------------------------------------------------------------------------- output reading


def _read_table(path: Path) -> list[dict]:
    if not path.exists():
        return []
    return list(csv.DictReader(path.read_text(encoding="utf-8").splitlines()))


def _failing_rows(table: list[dict], rule: str, limit: int) -> list[dict]:
    out = []
    for row in table:
        if row.get("status") not in CHECKED.get(rule, ()):
            continue
        if rule == "payout_late" and int(row.get("business_days_late") or 0) <= limit:
            continue
        out.append(row)
    return out


# --------------------------------------------------------------------------- delivery


def _amount(row: dict | None) -> str | None:
    if not row or row.get("amount_minor") in (None, ""):
        return None
    minor = int(row["amount_minor"])
    shown = money.fmt(abs(minor), row.get("currency") or "USD")
    # A negative amount is a debit (a negative payout): say so, since the figure is shown without its sign.
    return f"{shown} debit" if minor < 0 else shown


def _message(line: dict, location: str | None, amount: str | None) -> str:
    # One field per line, each short, so an SMTP transfer encoding never wraps a token apart.
    parts = [
        f"monitor {line['monitor']}",
        f"status {line['status']}",
        f"entity {line['entity']}",
        f"day {line.get('day')}",
        f"severity {line['severity']}",
        f"see {ALERTS_FILE}",
        f"dedup {line['dedup_key']}",
    ]
    if location:
        parts.append(f"at {location}")
    if amount:
        parts.append(f"amount {amount}")
    return "\n".join(parts)


LOCAL_HOSTS = ("localhost", "127.0.0.1", "::1")


def _local(host: str | None) -> bool:
    return (host or "").lower() in LOCAL_HOSTS


def _smtp(parts):
    """An SMTP connection that is encrypted unless the server is on this machine: smtps:// is TLS from the start
    (port 465), smtp:// upgrades with STARTTLS (port 587). A server that will not encrypt is refused, so a password
    in QUARTER_SMTP_URL never crosses the network in clear."""
    context = ssl.create_default_context()
    if parts.scheme == "smtps":
        return smtplib.SMTP_SSL(parts.hostname, parts.port or 465, timeout=10, context=context)
    local = _local(parts.hostname)
    smtp = smtplib.SMTP(parts.hostname, parts.port or (25 if local else 587), timeout=10)
    if not local:
        try:
            smtp.starttls(context=context)
        except smtplib.SMTPNotSupportedError:
            smtp.close()
            raise smtplib.SMTPException("the SMTP server does not offer STARTTLS; use smtps:// or a server that does")
    return smtp


def _send_email(message: str) -> tuple[bool, str | None]:
    url = os.environ.get("QUARTER_SMTP_URL")
    to = os.environ.get("QUARTER_ALERT_TO")
    if not url or not to:
        return False, "QUARTER_SMTP_URL or QUARTER_ALERT_TO is not set"
    parts = urlsplit(url)
    if parts.scheme not in ("smtp", "smtps") or not parts.hostname:
        return False, "QUARTER_SMTP_URL must be smtp://host[:port] or smtps://host[:port]"
    msg = EmailMessage()
    msg["From"] = "quarter-watch@localhost"
    msg["To"] = to
    msg["Subject"] = "Quarter Watch alert"
    msg.set_content(message)
    try:
        with _smtp(parts) as smtp:
            if parts.username:
                smtp.login(unquote(parts.username), unquote(parts.password or ""))
            smtp.send_message(msg)
        return True, None
    except (OSError, smtplib.SMTPException) as e:  # delivery failures are recorded, never swallowed
        return False, f"{type(e).__name__}: {e}"


def _send_slack(message: str) -> tuple[bool, str | None]:
    url = os.environ.get("QUARTER_SLACK_WEBHOOK")
    if not url:
        return False, "QUARTER_SLACK_WEBHOOK is not set"
    target = urlsplit(url)
    if target.scheme != "https" and not (target.scheme == "http" and _local(target.hostname)):
        return False, "QUARTER_SLACK_WEBHOOK must be an https:// URL"
    body = json.dumps({"text": message}).encode("utf-8")
    req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            if 200 <= resp.status < 300:
                return True, None
            return False, f"HTTP {resp.status}"
    except urllib.error.HTTPError as e:
        return False, f"HTTP {e.code}"
    except OSError as e:
        return False, f"{type(e).__name__}: {e}"


# --------------------------------------------------------------------------- the run


def run_once(pipeline_path, now):
    """Perform one scheduled run at the fixed clock ``now`` (aware UTC)."""
    pipeline_path = Path(pipeline_path)
    cfg = _load(pipeline_path)
    folder = pipeline_path.parent.resolve()
    state = _load_state(folder)

    run_no = state["run_counter"] + 1
    state["run_counter"] = run_no
    day = now.astimezone(UTC).date().isoformat()

    record = execute.run(cfg.pipeline, now=_iso(now))
    match_ran = "summary" in record
    inputs = record.get("inputs", {})
    failed_step = record.get("failed_step")
    refused_source = failed_step[5:] if (not match_ran and failed_step and failed_step.startswith("read ")) else None
    table = _read_table(cfg.pipeline.outputs[0].path) if (match_ran and cfg.pipeline.outputs) else []

    # Chain bookkeeping: continue alerts.jsonl's hash chain from where it left off.
    existing = _read_jsonl(folder / ALERTS_FILE)
    chain = {"seq": len(existing) + 1, "prev": existing[-1]["hash"] if existing else None}
    new_lines: list[dict] = []

    def emit(body: dict) -> dict:
        full = {"format": ALERTS_FORMAT, "seq": chain["seq"], **body, "prev_hash": chain["prev"]}
        full["hash"] = _sha(_canon({k: v for k, v in full.items()}).encode())
        new_lines.append(full)
        chain["seq"] += 1
        chain["prev"] = full["hash"]
        return full

    def dedup(mid: str, entity: str, suffix: str | None = None) -> str:
        key = f"{mid}:{entity}:{day}"
        if suffix:
            key += f":{suffix}"
        return key.lower()

    def base(mid, status, entity, severity, notify, suffix=None) -> dict:
        return {
            "run": run_no,
            "monitor": mid,
            "status": status,
            "entity": entity,
            "day": day,
            "dedup_key": dedup(mid, entity, suffix),
            "severity": severity,
            "notify": notify,
        }

    def page(severity: str) -> tuple[str, str | None]:
        if severity not in PAGE_AT_ONCE:
            return "digest", None
        budget = state["budget"]
        if budget.get("day") != day:
            budget["day"], budget["used"] = day, 0
        if budget["used"] >= PAGING_BUDGET:
            return "digest", f"paging budget of {PAGING_BUDGET} used today"
        budget["used"] += 1
        return "now", None

    def mute_status(mid: str) -> tuple[bool, bool, dict | None]:
        m = state["mutes"].get(mid)
        if not m:
            return False, False, None
        frm, until = _parse(m["from"]), _parse(m["until"])
        if frm <= now < until:
            return True, False, m
        if now >= until and not m.get("ended_emitted"):
            return False, True, m
        return False, False, m

    def deliver(line: dict, location: str | None, amount: str | None) -> None:
        if line["notify"] != "now":
            return
        for ch in cfg.alerts:
            if ch.to == "file":
                continue
            message = _message(line, location, amount if ch.send_amounts else None)
            ok, why = _send_email(message) if ch.to == "email" else _send_slack(message)
            if not ok:
                emit(
                    {
                        "run": run_no,
                        "monitor": "watch-delivery",
                        "status": "delivery_failed",
                        "channel": ch.to,
                        "why": why,
                        "for_alert": line["dedup_key"],
                        "notify": "none",
                    }
                )

    def event_fire(mon: Monitor, entity: str, location=None, amount=None, extra=None) -> None:
        key = f"{mon.id}\x00{entity}"
        tr = state["events"].get(key)
        muted, just_ended, info = mute_status(mon.id)
        if tr is None or not tr["firing"]:
            notify, why = ("muted", None) if muted else page(mon.severity)
            line = base(mon.id, "fired", entity, mon.severity, notify)
            if why:
                line["why"] = why
            if extra:
                line.update(extra)
            emit(line)
            deliver(line, location, amount)
            state["events"][key] = {
                "firing": True,
                "first_fired_at": _iso(now),
                "first_fired_day": day,
                "last_notice_at": _iso(now),
                "renotify_count": 0,
                "last_line_day": day,
            }
            return
        if day == tr["last_line_day"]:
            return  # a same-day repeat only raises the count, never a new line
        if just_ended:
            notify, why = page(mon.severity)
            line = base(mon.id, "mute_ended", entity, mon.severity, notify, suffix="mute_ended")
            line["muted_from"] = info["from"]
            line["muted_until"] = info["until"]
            line["why"] = info["why"]
            emit(line)
            deliver(line, location, amount)
            info["ended_emitted"] = True
            tr["last_notice_at"] = _iso(now)
        elif muted:
            emit(base(mon.id, "still_firing", entity, mon.severity, "muted"))
        else:
            after = RENOTIFY_AFTER.get(mon.severity)
            due = after is not None and (now - _parse(tr["last_notice_at"])) >= after
            if mon.severity in PAGE_AT_ONCE and tr["renotify_count"] < RENOTIFY_LIMIT and due:
                tr["renotify_count"] += 1
                notify, why = page(mon.severity)
                line = base(mon.id, "still_firing", entity, mon.severity, notify)
                line["renotify"] = tr["renotify_count"]
                if why:
                    line["why"] = why
                emit(line)
                deliver(line, location, amount)
                tr["last_notice_at"] = _iso(now)
            elif mon.severity in PAGE_AT_ONCE:
                line = base(mon.id, "still_firing", entity, mon.severity, "none")
                line["why"] = f"re-notified {RENOTIFY_LIMIT} times already"
                emit(line)
            else:
                emit(base(mon.id, "still_firing", entity, mon.severity, "digest"))
        tr["last_line_day"] = day

    def event_resolve(mon: Monitor, entity: str) -> None:
        key = f"{mon.id}\x00{entity}"
        tr = state["events"].get(key)
        if not tr or not tr["firing"]:
            return
        hours = int((now - _parse(tr["first_fired_at"])).total_seconds() // 3600)
        notify, why = page(mon.severity)
        line = base(mon.id, "resolved", entity, mon.severity, notify, suffix="resolved")
        line["fired_for_hours"] = hours
        line["cleared_by_run"] = run_no
        if why:
            line["why"] = why
        emit(line)
        deliver(line, None, None)
        tr["firing"] = False

    def threshold(mon: Monitor, entity: str, breaching: bool, observed: int, limit: int) -> tuple[bool, str]:
        tr = state["thresholds"].setdefault(
            mon.id,
            {"firing": False, "breach_streak": 0, "clean_streak": 0, "first_fired_at": None},
        )
        if not tr["firing"]:
            if not breaching:
                tr["breach_streak"] = 0
                return False, "clean"
            tr["breach_streak"] += 1
            tr["clean_streak"] = 0
            if tr["breach_streak"] < 2:
                return False, f"breach {tr['breach_streak']} of 2"
            tr["firing"] = True
            tr["first_fired_at"] = _iso(now)
            notify, why = page(mon.severity)
            line = base(mon.id, "fired", entity, mon.severity, notify)
            line["observed"] = observed
            line["threshold"] = limit
            if why:
                line["why"] = why
            emit(line)
            deliver(line, None, None)
            return True, "firing"
        if breaching:
            tr["clean_streak"] = 0
            return True, "firing"
        tr["clean_streak"] += 1
        if tr["clean_streak"] < 2:
            return True, f"clean {tr['clean_streak']} of 2"
        hours = int((now - _parse(tr["first_fired_at"])).total_seconds() // 3600)
        notify, why = page(mon.severity)
        line = base(mon.id, "resolved", entity, mon.severity, notify, suffix="resolved")
        line["fired_for_hours"] = hours
        line["cleared_by_run"] = run_no
        if why:
            line["why"] = why
        emit(line)
        deliver(line, None, None)
        tr["firing"] = False
        tr["breach_streak"] = 0
        return False, "clean"

    # --- which monitors can be evaluated this run (a failed run leaves dependents not_evaluated)

    def evaluable(mon: Monitor) -> tuple[bool, str | None]:
        if mon.when == "run_failed":
            return True, None
        if not match_ran:
            if mon.when == "check_failed":
                src = f"source {refused_source} was refused, " if refused_source else "the run failed, "
                return False, f"{src}so the check did not run"
            if mon.when == "rows":
                return False, f"output {mon.args['output']} was not written"
            if mon.when == "stale_input":
                return False, f"source {mon.args['source']} was not read"
        if mon.when == "stale_input":
            src = next(s for s in cfg.pipeline.sources if s.id == mon.args["source"])
            if src.path.relative_to(cfg.pipeline.root).as_posix() not in inputs:
                return False, f"source {mon.args['source']} was not read"
        return True, None

    eval_map = {m.id: evaluable(m) for m in cfg.monitors}
    not_eval = [m.id for m in cfg.monitors if m.when != "run_failed" and not eval_map[m.id][0]]

    runs_status: dict[str, str] = {}
    firing_now: dict[str, bool] = {}

    for mon in cfg.monitors:
        ok, why = eval_map[mon.id]
        if not ok:
            emit({"run": run_no, "monitor": mon.id, "status": "not_evaluated", "why": why, "notify": "none"})
            runs_status[mon.id] = "not_evaluated"
            firing_now[mon.id] = False
            continue

        if mon.when == "run_failed":
            entity = cfg.pipeline.name
            if not match_ran:
                why = f"source {refused_source} was refused" if refused_source else f"the run failed at {failed_step}"
                event_fire(mon, entity, extra={"why": why, "not_evaluated": not_eval})
            else:
                event_resolve(mon, entity)
            firing = any(tr["firing"] for k, tr in state["events"].items() if k.startswith(f"{mon.id}\x00"))
            runs_status[mon.id] = "firing" if firing else "clean"
            firing_now[mon.id] = firing

        elif mon.when == "check_failed":
            limit = next(
                (c.args.get("after_business_days", 0) for c in cfg.pipeline.checks if c.rule == mon.args["check"]), 0
            )
            failing = _failing_rows(table, mon.args["check"], limit)
            current = set()
            for row in failing:
                entity = row["payout_id"]
                current.add(entity)
                event_fire(mon, entity, location=row.get("payout_line"), amount=_amount(row))
            for key, tr in list(state["events"].items()):
                mid, entity = key.split("\x00", 1)
                if mid == mon.id and tr["firing"] and entity not in current:
                    event_resolve(mon, entity)
            firing = any(tr["firing"] for k, tr in state["events"].items() if k.startswith(f"{mon.id}\x00"))
            muted = mute_status(mon.id)[0]
            runs_status[mon.id] = ("firing, muted" if muted else "firing") if firing else "clean"
            firing_now[mon.id] = firing

        elif mon.when == "rows":
            path = cfg.pipeline.root / mon.args["output"]
            observed = sum(1 for r in _read_table(path) if r.get(mon.args["column"]) == str(mon.args["equals"]))
            breaching = observed > mon.args["more_than"]
            firing, status = threshold(mon, mon.args["output"], breaching, observed, mon.args["more_than"])
            runs_status[mon.id] = status
            firing_now[mon.id] = firing

        elif mon.when == "stale_input":
            src = next(s for s in cfg.pipeline.sources if s.id == mon.args["source"])
            sha = inputs.get(src.path.relative_to(cfg.pipeline.root).as_posix())
            st = state["stale"].setdefault(mon.id, {"last_sha": None, "streak": 0})
            if sha == st["last_sha"]:
                st["streak"] += 1
            else:
                st["last_sha"], st["streak"] = sha, 1
            runs = mon.args["unchanged_runs"]
            breaching = st["streak"] >= runs
            firing, status = threshold(mon, mon.args["source"], breaching, st["streak"], runs)
            runs_status[mon.id] = status
            firing_now[mon.id] = firing

    # per-monitor sighting count for the day (a repeat within a day raises it; a new day resets it)
    counts: dict[str, int] = {}
    for mon in cfg.monitors:
        if not firing_now.get(mon.id):
            continue
        dc = state["day_counts"].setdefault(mon.id, {"day": None, "n": 0})
        dc["n"] = dc["n"] + 1 if dc["day"] == day else 1
        dc["day"] = day
        counts[mon.id] = dc["n"]

    if new_lines:
        with (folder / ALERTS_FILE).open("a", encoding="utf-8") as fh:
            for line in new_lines:
                fh.write(json.dumps(line, sort_keys=True, ensure_ascii=False) + "\n")

    run_line = {"format": RUNS_FORMAT, "run": run_no, "monitors": runs_status}
    if counts:
        run_line["count"] = counts
    with (folder / RUNS_FILE).open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(run_line, sort_keys=True, ensure_ascii=False) + "\n")

    _save_state(folder, state)
    return run_line


# --------------------------------------------------------------------------- chain


def _read_jsonl(path: Path) -> list[dict]:
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def verify_chain(folder):
    """Re-check ``alerts.jsonl``; return ``(ok, detail)``, naming the first bad line when broken."""
    path = Path(folder) / ALERTS_FILE
    prev = None
    for i, raw in enumerate(path.read_text(encoding="utf-8").splitlines() if path.exists() else [], start=1):
        if not raw.strip():
            continue
        obj = json.loads(raw)
        body = {k: v for k, v in obj.items() if k != "hash"}
        if _sha(_canon(body).encode()) != obj.get("hash"):
            return False, f"line {i}: its contents do not match its hash"
        if body.get("prev_hash") != prev:
            return False, f"line {i}: its prev_hash does not match the line before it"
        prev = obj["hash"]
    return True, f"chain intact ({len(_read_jsonl(path))} lines)"
