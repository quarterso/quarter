# SPDX-License-Identifier: Apache-2.0
"""Quarter Watch on the command line: monitors on a pipeline's outputs, from your own machine.

    quarter watch check PIPELINE.toml            check the file and its monitors; nothing runs
    quarter watch run PIPELINE.toml              run on the schedule in the foreground, one line a run
    quarter watch run PIPELINE.toml --at TIME    run once at a fixed UTC instant (scripted, reproducible)
    quarter watch alerts FOLDER [--open]         list the alerts beside a pipeline's runs
    quarter watch alerts verify FOLDER           re-check the alert chain
    quarter watch mute FOLDER MONITOR --for 7d --why "..."
    quarter watch unmute FOLDER MONITOR
    quarter watch dashboard FOLDER [--out FILE]  one static HTML page of what ran and what fired

Exit 0 when the command did its job, 1 when the chain is broken, 2 when the file or folder is refused.
A scheduled run never fails because a monitor fired; firing is the monitor working.
"""

from __future__ import annotations

import argparse
import re
import sys
import time
import tomllib
from datetime import UTC, datetime, timedelta
from pathlib import Path

from quarter.watch import dashboard, engine

_EVERY = re.compile(r"^\s*(\d+)\s*([dh])\s*$")
_AT = re.compile(r"^([01]?\d|2[0-3]):([0-5]\d)$")
FIRING = frozenset({"fired", "still_firing"})


def main(args: list[str]) -> int:
    """Quarter Watch: one job per subcommand."""
    jobs = {
        "check": _check,
        "run": _run,
        "alerts": _alerts,
        "mute": _mute,
        "unmute": _unmute,
        "dashboard": _dashboard,
    }
    if not args or args[0] not in jobs:
        print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
        return 2
    try:
        return jobs[args[0]](args[1:])
    except engine.Refused as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2


# --------------------------------------------------------------------------- schedule


def _schedule(pipeline: Path) -> tuple[str, object] | None:
    """Read and check the optional ``[schedule]`` table: exactly one of ``every`` or ``at``."""
    raw = tomllib.loads(pipeline.read_text(encoding="utf-8"))
    sched = raw.get("schedule")
    if sched is None:
        return None
    if not isinstance(sched, dict):
        raise engine.Refused("schedule: want a table ([schedule])")
    for key in sched:
        if key not in ("every", "at"):
            raise engine.Refused(f"schedule: unknown key {key}; a schedule sets every or at")
    if ("every" in sched) == ("at" in sched):
        raise engine.Refused("schedule: set exactly one of every or at")
    if "every" in sched:
        m = _EVERY.match(str(sched["every"]))
        if not m:
            raise engine.Refused(f"schedule: every looks like 1d or 12h, not {sched['every']!r}")
        n, unit = int(m.group(1)), m.group(2)
        return "every", timedelta(days=n) if unit == "d" else timedelta(hours=n)
    m = _AT.match(str(sched["at"]))
    if not m:
        raise engine.Refused(f"schedule: at looks like 06:00 (UTC), not {sched['at']!r}")
    return "at", (int(m.group(1)), int(m.group(2)))


def _next_run(after: datetime, kind: str, value: object) -> datetime:
    if kind == "every":
        return after + value
    hour, minute = value
    nxt = after.replace(hour=hour, minute=minute, second=0, microsecond=0)
    return nxt if nxt > after else nxt + timedelta(days=1)


# --------------------------------------------------------------------------- subcommands


def _check(args: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="quarter watch check")
    parser.add_argument("pipeline")
    a = _parse(parser, args)
    if a is None:
        return 2
    pipeline = Path(a.pipeline)
    cfg = engine._load(pipeline)  # validates monitors and alerts, or raises Refused
    sched = _schedule(pipeline)
    when = {"every": "every {}", "at": "at {} UTC"}
    schedule_text = "no schedule" if sched is None else when[sched[0]].format(_fmt_schedule(sched))
    print(
        f"{cfg.pipeline.name}: {_n(len(cfg.monitors), 'monitor')}, "
        f"{_n(len(cfg.alerts), 'alert channel')}, {schedule_text}"
    )
    return 0


def _run(args: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="quarter watch run")
    parser.add_argument("pipeline")
    parser.add_argument("--at", help="run once at this UTC instant (ISO 8601) instead of looping on the schedule")
    a = _parse(parser, args)
    if a is None:
        return 2
    pipeline = Path(a.pipeline)
    if a.at is not None:
        print(_run_line(engine.run_once(pipeline, now=_instant(a.at))))
        return 0

    sched = _schedule(pipeline)
    if sched is None:
        print("quarter: no [schedule] in the file; add one, or run once with --at TIME", file=sys.stderr)
        return 2
    print(f"watching {pipeline} on its schedule; stop with Ctrl-C", file=sys.stderr)
    try:
        while True:
            now = datetime.now(UTC)
            print(_run_line(engine.run_once(pipeline, now=now)), flush=True)
            time.sleep(max(0.0, (_next_run(now, *sched) - datetime.now(UTC)).total_seconds()))
    except KeyboardInterrupt:
        print("stopped", file=sys.stderr)
        return 0


def _alerts(args: list[str]) -> int:
    if args and args[0] == "verify":
        parser = argparse.ArgumentParser(prog="quarter watch alerts verify")
        parser.add_argument("folder")
        a = _parse(parser, args[1:])
        if a is None:
            return 2
        ok, detail = engine.verify_chain(Path(a.folder))
        print(detail)
        return 0 if ok else 1

    parser = argparse.ArgumentParser(prog="quarter watch alerts")
    parser.add_argument("folder")
    parser.add_argument("--open", action="store_true", help="only monitors that are still firing")
    a = _parse(parser, args)
    if a is None:
        return 2
    lines = engine._read_jsonl(Path(a.folder) / engine.ALERTS_FILE)
    shown = _open_only(lines) if a.open else lines
    for line in shown:
        print(_alert_line(line))
    if not shown:
        print("no open alerts" if a.open else "no alerts yet")
    return 0


def _mute(args: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="quarter watch mute")
    parser.add_argument("folder", help="the pipeline file or its folder")
    parser.add_argument("monitor")
    parser.add_argument("--for", dest="span", required=True, help="how long, e.g. 7d or 12h (at most 30d)")
    parser.add_argument("--why", required=True, help="why it is muted")
    parser.add_argument("--at", help="the UTC instant the mute starts (ISO 8601); defaults to now")
    a = _parse(parser, args)
    if a is None:
        return 2
    now = _instant(a.at) if a.at else datetime.now(UTC)
    engine.mute(_folder(a.folder), a.monitor, a.span, a.why, now=now)
    print(f"muted {a.monitor} for {a.span}: {a.why}")
    return 0


def _unmute(args: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="quarter watch unmute")
    parser.add_argument("folder", help="the pipeline file or its folder")
    parser.add_argument("monitor")
    a = _parse(parser, args)
    if a is None:
        return 2
    engine.unmute(_folder(a.folder), a.monitor)
    print(f"unmuted {a.monitor}")
    return 0


def _dashboard(args: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="quarter watch dashboard")
    parser.add_argument("folder")
    parser.add_argument("--out", help="where to write the page (default: dashboard.html in the folder)")
    a = _parse(parser, args)
    if a is None:
        return 2
    folder = Path(a.folder)
    if not folder.is_dir():
        raise engine.Refused(f"{folder}: no such folder")
    out = Path(a.out) if a.out else folder / "dashboard.html"
    out.write_text(dashboard.render(folder), encoding="utf-8")
    print(f"wrote {out}")
    return 0


# --------------------------------------------------------------------------- helpers


def _parse(parser: argparse.ArgumentParser, args: list[str]):
    try:
        return parser.parse_args(args)
    except SystemExit:
        return None


def _instant(value: str) -> datetime:
    try:
        return engine._parse(value)
    except ValueError:
        raise engine.Refused(f"--at wants a UTC time like 2026-11-09T06:00:00Z, not {value!r}") from None


def _folder(target: str) -> Path:
    path = Path(target)
    return path.parent if path.is_file() else path


def _n(count: int, word: str) -> str:
    return f"{count} {word}{'' if count == 1 else 's'}"


def _fmt_schedule(sched: tuple[str, object]) -> str:
    if sched[0] == "every":
        total = int(sched[1].total_seconds())
        return f"{total // 86400}d" if total % 86400 == 0 else f"{total // 3600}h"
    return f"{sched[1][0]:02d}:{sched[1][1]:02d}"


def _run_line(run_line: dict) -> str:
    monitors = ", ".join(f"{mid}={status}" for mid, status in sorted(run_line["monitors"].items()))
    return f"run {run_line['run']}: {monitors or 'no monitors'}"


def _open_only(lines: list[dict]) -> list[dict]:
    """The latest line of each monitor:entity whose last firing/resolved state is still firing."""
    latest: dict[tuple[str, str], dict] = {}
    for line in lines:
        status = line.get("status")
        if status in FIRING or status == "resolved":
            latest[(line["monitor"], line.get("entity", ""))] = line
    return [line for line in latest.values() if line.get("status") in FIRING]


def _alert_line(line: dict) -> str:
    if line.get("status") == "delivery_failed":
        return f"[{line['channel']}] delivery_failed for {line.get('for_alert')}: {line.get('why')}"
    parts = [
        f"[{line.get('severity', '-')}]",
        line.get("monitor", "-"),
        line.get("entity", "-"),
        line.get("day", "-"),
        line.get("status", "-"),
        f"({line.get('notify', '-')})",
    ]
    if line.get("why"):
        parts.append(f"- {line['why']}")
    return " ".join(parts)
