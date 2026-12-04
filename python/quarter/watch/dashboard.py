# SPDX-License-Identifier: Apache-2.0
"""One static HTML page from a watch folder's runs and alerts: what ran, what fired, the receipts.

No server and no script: ``render`` returns a self-contained page (inline CSS, no JavaScript) built
from ``runs.jsonl`` and ``alerts.jsonl`` beside the pipeline. Every value is HTML-escaped. The page
is derived only from those files and the chain check, so a fixed-clock rerun is byte-identical.
"""

from __future__ import annotations

from html import escape
from pathlib import Path

from quarter.watch import engine

_STYLE = (
    "body{font:14px/1.5 system-ui,sans-serif;margin:2rem;color:#1a1a1a}"
    "h1{font-size:1.4rem}h2{font-size:1.1rem;margin-top:2rem}"
    "table{border-collapse:collapse;width:100%;margin-top:.5rem}"
    "th,td{border:1px solid #ddd;padding:.3rem .5rem;text-align:left;vertical-align:top}"
    "th{background:#f3f3f3}code{font-family:ui-monospace,monospace;font-size:.85em}"
    ".fired{color:#b00020}.resolved{color:#0a7d33}.muted{color:#8a6d00}"
    ".ok{color:#0a7d33}.broken{color:#b00020}"
)


def render(folder) -> str:
    folder = Path(folder)
    runs = engine._read_jsonl(folder / engine.RUNS_FILE)
    alerts = engine._read_jsonl(folder / engine.ALERTS_FILE)
    ok, detail = engine.verify_chain(folder)
    chain = f'<p class="{"ok" if ok else "broken"}">Receipt chain: {escape(detail)}</p>'
    return (
        '<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'
        f"<title>Quarter Watch: {escape(folder.name)}</title>\n<style>{_STYLE}</style>\n"
        "</head>\n<body>\n"
        f"<h1>Quarter Watch: {escape(folder.name)}</h1>\n{chain}\n"
        f"{_runs_table(runs)}\n{_alerts_table(alerts)}\n"
        "</body>\n</html>\n"
    )


def _runs_table(runs: list[dict]) -> str:
    head = "<h2>Runs</h2>"
    if not runs:
        return f"{head}\n<p>No runs yet.</p>"
    rows = []
    for run in runs:
        monitors = "<br>".join(
            f'<span class="{_klass(status)}">{escape(mid)}: {escape(status)}</span>'
            for mid, status in sorted(run.get("monitors", {}).items())
        )
        rows.append(f"<tr><td>{escape(str(run.get('run')))}</td><td>{monitors}</td></tr>")
    body = "\n".join(rows)
    return f"{head}\n<table>\n<tr><th>Run</th><th>Monitors</th></tr>\n{body}\n</table>"


def _alerts_table(alerts: list[dict]) -> str:
    head = "<h2>Alerts</h2>"
    if not alerts:
        return f"{head}\n<p>No alerts yet.</p>"
    cols = ("seq", "severity", "monitor", "entity", "day", "status", "notify", "why", "receipt")
    header = "".join(f"<th>{c}</th>" for c in cols)
    rows = []
    for line in alerts:
        status = line.get("status", "")
        cells = [
            escape(str(line.get("seq", ""))),
            escape(str(line.get("severity", ""))),
            escape(str(line.get("monitor", ""))),
            escape(str(line.get("entity", line.get("channel", "")))),
            escape(str(line.get("day", ""))),
            f'<span class="{_klass(status)}">{escape(status)}</span>',
            escape(str(line.get("notify", ""))),
            escape(str(line.get("why", ""))),
            f"<code>{escape(str(line.get('hash', ''))[:16])}</code>",
        ]
        rows.append("<tr>" + "".join(f"<td>{c}</td>" for c in cells) + "</tr>")
    body = "\n".join(rows)
    return f"{head}\n<table>\n<tr>{header}</tr>\n{body}\n</table>"


def _klass(status: str) -> str:
    if status in ("fired", "still_firing", "not_evaluated", "delivery_failed"):
        return "fired"
    if status in ("resolved", "mute_ended"):
        return "resolved"
    return ""
