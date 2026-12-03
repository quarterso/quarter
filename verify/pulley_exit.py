# SPDX-License-Identifier: Apache-2.0
"""Pulley exit check: did you save all of your Pulley exports, and do they open? Standard library only.

    python3 -I pulley_exit.py FOLDER [--out DIR] [--as FILE=KIND ...] [--today YYYY-MM-DD]

FOLDER holds what you downloaded from Pulley. The check reads it on your machine and sends nothing anywhere: no
network, no upload, no account. It never unpacks an archive to disk.

Pulley's own help page, "Exporting your data from Pulley" (help.pulley.com/en/articles/17154936, read 2026-12-03),
lists these exports. The check looks for each one:

  data_room        Company, Data Room, Download All                   one ZIP of every document
  cap_table        Cap Table (or Dashboard), Download Cap Table,      one Excel file (.xlsx)
                   keep "All Time" checked
  certificates     Certificates, Download All Certificates            an archive (only if you issued electronic
                                                                      certificates through Pulley)
  granted_report   Company, Reports, Granted Securities Report        Excel (.xlsx) or CSV
  vesting_report   Company, Reports, Vesting Details Report           Excel (.xlsx) or CSV
  exercised_report Company, Reports, Exercised Options Report         Excel (.xlsx) or CSV
  cancelled_report Company, Reports, Cancelled Securities Report      Excel (.xlsx) or CSV

A file is matched to an export by its name and type (a ZIP with "certificate" in its name is the certificates
archive; any other ZIP is the data room; an .xlsx or .csv naming a report is that report; another .xlsx is the cap
table). If a name does not say what a file is, tell the check with --as FILE=KIND.

For each file it says: ok, empty, does not open (with why) or header only (opens but holds no rows). A ZIP is opened
and every member's checksum tested, after a size check so a hostile archive cannot fill memory.

Every file gets a receipt: its name, export kind, size, SHA-256 and the time it was checked. The report gets a receipt
of its own that names the hash of the file receipts before it, so anyone can later prove what was saved and when.

What it never does: it gives no legal or tax advice, and it does not check that your cap table is right. It only says
whether your exports were saved and open. Check with your lawyer or accountant.

Exit 0 when every export is present and opens, 1 when something is missing or does not open, 2 on bad input.
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import io
import json
import re
import sys
import zipfile
import zlib
from datetime import date, datetime, timezone
from pathlib import Path

VERSION = "0.1.0"
FORMAT = "quarter-pulley-exit/1"
DEADLINE = date(2026, 12, 8)  # Pulley's last day (announced 2026-09-15)
DATA_ACCESS_END = date(2027, 1, 31)  # expected end of limited data access (one source: BPM, 2026-09-17)
SOURCE = "help.pulley.com/en/articles/17154936 (read 2026-12-03)"
NOT_ADVICE = ("This only says whether your exports were saved and open. It is not legal or tax advice, and it does not "
              "check that your cap table is right. Check with your lawyer or accountant.")
MAX_UNPACKED = 4 * 1024 ** 3  # a ZIP that would unpack past this is not tested member by member
MAX_SHEET = 200 * 1024 ** 2
EXPORTS = [  # kind, title, where in Pulley, file types, required
    ("data_room", "Data Room", "Company, then Data Room, then Download All", (".zip",), True),
    ("cap_table", "Cap table (All Time)", "Cap Table (or Dashboard), then Download Cap Table, keep All Time checked",
     (".xlsx",), True),
    ("certificates", "Share certificates", ("Certificates, then Download All Certificates (only if you issued "
     "electronic certificates through Pulley)"), (".zip",), False),
    ("granted_report", "Granted Securities Report", "Company, then Reports, then Granted Securities Report",
     (".xlsx", ".csv"), True),
    ("vesting_report", "Vesting Details Report", "Company, then Reports, then Vesting Details Report",
     (".xlsx", ".csv"), True),
    ("exercised_report", "Exercised Options Report", "Company, then Reports, then Exercised Options Report",
     (".xlsx", ".csv"), True),
    ("cancelled_report", "Cancelled Securities Report", "Company, then Reports, then Cancelled Securities Report",
     (".xlsx", ".csv"), True),
]
KINDS = {e[0]: e for e in EXPORTS}
REPORT_WORDS = {"granted_report": ("granted",), "vesting_report": ("vesting",), "exercised_report": ("exercised",),
                "cancelled_report": ("cancelled", "canceled")}


class InputError(Exception):
    """A folder or option this cannot use."""


def _sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def _canon(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def classify(path: Path) -> str | None:
    """The export a file looks like, from its name and type, or None."""
    name, ext = path.name.lower(), path.suffix.lower()
    if ext == ".zip":
        return "certificates" if "certificate" in name else "data_room"
    if ext in (".xlsx", ".csv"):
        for kind, words in REPORT_WORDS.items():
            if any(w in name for w in words):
                return kind
        if ext == ".xlsx":
            return "cap_table"
    return None


def _zip_check(path: Path) -> tuple[str, str]:
    try:
        with zipfile.ZipFile(path) as z:
            infos = z.infolist()
            if not infos:
                return "header_only", "the archive is empty: it holds no files"
            if sum(i.file_size for i in infos) > MAX_UNPACKED:
                return "ok", f"{len(infos)} files; too large to test each file's checksum, so only its index was read"
            try:
                bad = z.testzip()
            except zlib.error:  # a damaged compressed member raises instead of being named
                return "does_not_open", "a file inside the archive is damaged (it does not decompress)"
            if bad is not None:
                return "does_not_open", f"the file {bad} inside the archive is damaged"
            files = [i for i in infos if not i.is_dir()]
            folders = {i.filename.split("/", 1)[0] for i in infos if "/" in i.filename}
            return "ok", f"{len(files)} files" + (f" in {len(folders)} top folders" if folders else "")
    except (zipfile.BadZipFile, OSError, RuntimeError, NotImplementedError, EOFError) as e:
        return "does_not_open", f"not a readable ZIP ({type(e).__name__}: {str(e)[:80]})"


def _xlsx_check(path: Path) -> tuple[str, str]:
    try:
        with zipfile.ZipFile(path) as z:
            names = set(z.namelist())
            if "[Content_Types].xml" not in names or "xl/workbook.xml" not in names:
                return "does_not_open", "not an Excel workbook (no workbook inside)"
            if sum(i.file_size for i in z.infolist()) <= MAX_UNPACKED:
                try:
                    bad = z.testzip()
                except zlib.error:
                    bad = "a part"
                if bad is not None:
                    return "does_not_open", f"the workbook is damaged ({bad} does not read)"
            sheets = sorted(n for n in names if re.fullmatch(r"xl/worksheets/sheet\d+\.xml", n))
            if not sheets:
                return "does_not_open", "the workbook has no sheets"
            rows = 0
            for s in sheets:
                info = z.getinfo(s)
                if info.file_size > MAX_SHEET:
                    return "ok", f"{len(sheets)} sheets; a sheet is too large to count its rows"
                rows += len(re.findall(rb"<row[\s>]", z.read(s)))
            if rows <= 1:
                return "header_only", f"{len(sheets)} sheet(s), {rows} row(s): opens, but holds no data rows"
            return "ok", f"{len(sheets)} sheet(s), {rows} rows"
    except (zipfile.BadZipFile, OSError, KeyError, RuntimeError, EOFError, zlib.error) as e:
        return "does_not_open", f"not a readable Excel file ({type(e).__name__})"


def _csv_check(data: bytes) -> tuple[str, str]:
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        try:
            text = data.decode("cp1252")
        except UnicodeDecodeError:
            return "does_not_open", "not readable text"
    try:
        rows = [r for r in csv.reader(io.StringIO(text)) if any(c.strip() for c in r)]
    except csv.Error as e:
        return "does_not_open", f"not a readable CSV ({e})"
    if len(rows) <= 1:
        return "header_only", f"{len(rows)} row(s): opens, but holds no data rows"
    return "ok", f"{len(rows) - 1} data rows, {len(rows[0])} columns"


def check_file(path: Path, kind: str, now: datetime) -> dict:
    data = path.read_bytes()
    rec = {"file": path.name, "kind": kind, "bytes": len(data), "sha256": _sha(data),
           "checked_at": now.replace(microsecond=0).isoformat().replace("+00:00", "Z")}
    ext = path.suffix.lower()
    if not data:
        status, detail = "empty", "the file is 0 bytes: download it again"
    elif ext not in KINDS[kind][3]:
        status, detail = "does_not_open", f"a {KINDS[kind][1]} should be {' or '.join(KINDS[kind][3])}, not {ext}"
    elif ext == ".zip":
        status, detail = _zip_check(path)
    elif ext == ".xlsx":
        status, detail = _xlsx_check(path)
    else:
        status, detail = _csv_check(data)
    return {**rec, "status": status, "detail": detail}


def run(folder, overrides: dict | None = None, today: date | None = None, now: datetime | None = None) -> dict:
    """The full report as a dict, receipts included."""
    folder = Path(folder)
    if not folder.is_dir():
        raise InputError(f"{folder}: no such folder")
    now = now or datetime.now(timezone.utc)
    today = today or now.date()
    overrides = overrides or {}
    for name, kind in overrides.items():
        if kind not in KINDS:
            raise InputError(f"--as {name}={kind}: the kind must be one of {', '.join(KINDS)}")
        if not (folder / name).is_file():
            raise InputError(f"--as {name}={kind}: no file {name} in {folder}")
    files, ignored = [], []
    for p in sorted(folder.iterdir()):
        if not p.is_file() or p.name.startswith("."):
            continue
        kind = overrides.get(p.name) or classify(p)
        if kind is None:
            ignored.append(p.name)
        else:
            files.append(check_file(p, kind, now))
    by_kind: dict[str, list[dict]] = {}
    for f in files:
        by_kind.setdefault(f["kind"], []).append(f)
    exports = []
    for kind, title, where, types, required in EXPORTS:
        found = by_kind.get(kind, [])
        good = [f for f in found if f["status"] in ("ok", "header_only")]
        if good:
            state = "saved"
        elif found:
            state = "saved but does not open" if any(f["status"] == "does_not_open" for f in found) else "empty"
        else:
            state = "missing" if required else "missing (skip if you never issued electronic certificates)"
        exports.append({"kind": kind, "title": title, "state": state, "where_in_pulley": where,
                        "files": [f["file"] for f in found], "required": required})
    todo = [e for e in exports if e["state"] != "saved"]
    blocking = [e for e in todo if e["required"] or e["state"] in ("saved but does not open", "empty")]
    days = (DEADLINE - today).days
    report = {"format": FORMAT, "tool": f"pulley_exit {VERSION}", "folder": folder.name, "today": today.isoformat(),
              "deadline": DEADLINE.isoformat(), "days_left": days, "data_access_end": DATA_ACCESS_END.isoformat(),
              "source": SOURCE, "exports": exports, "files": files, "ignored": ignored, "to_do": len(todo),
              "complete": not blocking, "not_advice": NOT_ADVICE}
    report["receipts"] = receipts(files, report)
    return report


def receipts(files: list[dict], report: dict) -> list[dict]:
    """One receipt per file, then one for the report, each naming the hash of the one before."""
    out, prev = [], None
    for seq, f in enumerate(files, start=1):
        body = {"format": FORMAT, "seq": seq, "type": "file", "file": f, "prev_receipt_sha256": prev}
        prev = _sha(_canon(body).encode())
        out.append({**body, "receipt_sha256": prev})
    summary = {k: report[k] for k in ("folder", "today", "deadline", "complete", "to_do")}
    summary["exports"] = [{k: e[k] for k in ("kind", "state", "files")} for e in report["exports"]]
    body = {"format": FORMAT, "seq": len(files) + 1, "type": "report", "report": summary, "prev_receipt_sha256": prev}
    out.append({**body, "receipt_sha256": _sha(_canon(body).encode())})
    return out


def verify(rows: list[dict]) -> bool:
    prev = None
    for r in rows:
        body = {k: v for k, v in r.items() if k != "receipt_sha256"}
        if body.get("prev_receipt_sha256") != prev or _sha(_canon(body).encode()) != r.get("receipt_sha256"):
            return False
        prev = r["receipt_sha256"]
    return True


def text(r: dict) -> str:
    when = (f"{r['days_left']} day(s) until Pulley closes on {r['deadline']}" if r["days_left"] > 0 else
            f"Pulley closed on {r['deadline']}; limited data access is expected until {r['data_access_end']}")
    lines = [f"Pulley exit check, {r['today']}: {when}.", ""]
    mark = {"saved": "saved", "missing": "MISSING", "empty": "EMPTY", "saved but does not open": "BROKEN"}
    for e in r["exports"]:
        label = "OPTIONAL" if e["state"].startswith("missing (skip") else mark.get(e["state"], "MISSING")
        lines.append(f"  {label:<8} {e['title']}"
                     + (f": {', '.join(e['files'])}" if e["files"] else ""))
    for f in r["files"]:
        if f["status"] != "ok":
            lines.append(f"    {f['file']}: {f['status'].replace('_', ' ')}. {f['detail'][:1].upper()}{f['detail'][1:]}.")
    todo = [e for e in r["exports"] if e["state"] != "saved"]
    if todo:
        lines += ["", "Still to download from Pulley:"]
        lines += [f"  - {e['title']}: {e['where_in_pulley']}." for e in todo]
    else:
        lines += ["", "Every export is saved and opens."]
    if r["ignored"]:
        lines.append(f"Not recognised (name them with --as FILE=KIND): {', '.join(r['ignored'])}")
    lines += ["", (f"Receipts: {len(r['receipts'])}, chained; the last one is {r['receipts'][-1]['receipt_sha256'][:16]}."
              " Save them with --out."), "", r["not_advice"]]
    return "\n".join(lines)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="pulley_exit.py", description=__doc__.splitlines()[0])
    ap.add_argument("folder", help="the folder holding your Pulley downloads")
    ap.add_argument("--out", help="write report.txt, report.json and receipts.jsonl into this new or empty folder")
    ap.add_argument("--as", dest="as_", action="append", default=[], metavar="FILE=KIND",
                    help="say which export a file is; kinds: " + ", ".join(KINDS))
    ap.add_argument("--today", help="the date to count days from (YYYY-MM-DD); default today")
    a = ap.parse_args(argv)
    try:
        overrides = {}
        for item in a.as_:
            name, sep, kind = item.partition("=")
            if not sep or not name or not kind:
                raise InputError(f"--as {item!r}: use FILE=KIND")
            overrides[name] = kind
        today = None
        if a.today:
            try:
                today = date.fromisoformat(a.today)
            except ValueError:
                raise InputError("--today must be YYYY-MM-DD") from None
        r = run(a.folder, overrides, today)
        if a.out:
            out = Path(a.out)
            if out.exists() and any(out.iterdir()):
                raise InputError(f"{out}: not empty; give a new or empty folder")
            out.mkdir(parents=True, exist_ok=True)
            (out / "report.txt").write_text(text(r) + "\n", encoding="utf-8")
            (out / "report.json").write_text(json.dumps({k: v for k, v in r.items() if k != "receipts"}, indent=1)
                                             + "\n", encoding="utf-8")
            (out / "receipts.jsonl").write_text("".join(_canon(x) + "\n" for x in r["receipts"]), encoding="utf-8")
    except InputError as e:
        print(f"pulley_exit: {e}", file=sys.stderr)
        return 2
    print(text(r))
    return 0 if r["complete"] else 1


if __name__ == "__main__":
    sys.exit(main())
