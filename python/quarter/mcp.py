# SPDX-License-Identifier: Apache-2.0
"""quarter-money mcp: one read-only MCP server over stdio, one front door to every Quarter engine, confined to one folder.

    quarter-money mcp --root FOLDER

One JSON-RPC 2.0 message a line. Every tool is read-only, confined to the folder (no ``..``, no absolute path, no
symlink that leads out), opens no network at runtime, and has its text masked (long digit runs, cards and e-mails keep
at most their last four). Each tool answers the same as the matching command line, byte for byte in its answer fields.
Every proofs tool that reads a general ledger takes an optional `accounts`: the QuickBooks Online Account List, passed
as --accounts, which QuickBooks Online's current general ledger (with a Distribution account column) is read with.

    list_files, check_file, read_file   Quarter Ingest    the quarter-ingest binary's own MCP, proxied here
    proofs_payouts                       Quarter Proofs    quarter-proofs payouts
    proofs_gross_to_net                  Quarter Proofs    quarter-proofs gross-to-net
    proofs_webhooks                      Quarter Proofs    quarter-proofs webhooks
    proofs_recurring                     Quarter Proofs    quarter-proofs recurring
    proofs_spend                         Quarter Proofs    quarter-proofs spend
    proofs_books_bank                    Quarter Proofs    quarter-proofs books-bank
    proofs_ap                            Quarter Proofs    quarter-proofs ap
    proofs_journal                       Quarter Proofs    quarter-proofs journal
    proofs_flux                          Quarter Proofs    quarter-proofs flux
    proofs_feed                          Quarter Proofs    quarter-proofs feed
    proofs_tie_out                       Quarter Proofs    quarter-proofs tie-out
    proofs_anomalies                     Quarter Proofs    quarter-proofs anomalies
    proofs_close                         Quarter Proofs    quarter-proofs close
    proofs_1099                          Quarter Proofs    quarter-proofs 1099
    proofs_schedule                      Quarter Proofs    quarter-proofs schedule
    proofs_payroll                       Quarter Proofs    quarter-proofs payroll
    proofs_aging                         Quarter Proofs    quarter-proofs aging
    proofs_ap_aging                      Quarter Proofs    quarter-proofs ap-aging
    proofs_review                        Quarter Proofs    quarter-proofs review
    proofs_after_close                   Quarter Proofs    quarter-proofs after-close
    proofs_cash                          Quarter Proofs    quarter-proofs cash
    proofs_verify_pack                   Quarter Proofs    quarter-proofs verify-pack
    guard_check                          Quarter Guard     quarter-guard check
    receipts_verify                      Quarter Receipts  quarter-receipt verify
    watch_alerts                         Quarter Watch     quarter-watch alerts

The engines are the published releases pinned by tools.lock at the repository root; scripts/fetch-engines.py fetches
and verifies them (SHA-256 + attestation) before a build. Before it runs an engine the server re-checks that engine's
SHA-256 against tools.lock and refuses on a mismatch, so a wrong or swapped engine version never answers.

Standard library only.
"""

from __future__ import annotations

import csv
import hashlib
import io
import json
import math
import os
import platform
import re
import subprocess
import sys
import tempfile
import typing
from pathlib import Path

PROTOCOL = "2025-06-18"

# Masking the text a model is shown, the same rule the ingest reader uses: keep at most the last four.
MASK_FROM = 6
SHOWN = 4
_EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})")
_CARD = re.compile(r"\d(?:[ -]?\d){12,18}")
_RUN = re.compile(r"\d{" + str(MASK_FROM) + r",}")

_REPO_ROOT = Path(__file__).resolve().parents[2]


def _keep_last(match: re.Match[str]) -> str:
    digits = re.sub(r"\D", "", match.group(0))
    return "****" + digits[-SHOWN:]


# An ISO 8601 date and time (2026-11-25T12:01:00.000000Z): a timestamp, not an account number, so never masked.
_ISO = re.compile(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?")


def _mask_digits(text: str) -> str:
    text = _CARD.sub(_keep_last, text)
    return _RUN.sub(_keep_last, text)


def mask(text: str) -> str:
    """Mask e-mails to their domain, grouped card/account numbers and every six-or-more digit run to the last four.
    ISO timestamps are left whole."""
    text = _EMAIL.sub(lambda m: "****@" + m.group(1), text)
    out, last = [], 0
    for m in _ISO.finditer(text):
        out.append(_mask_digits(text[last : m.start()]))
        out.append(m.group(0))
        last = m.end()
    out.append(_mask_digits(text[last:]))
    return "".join(out)


# Fields that hold amounts, counts and line numbers. They are never masked: an amount is the answer, not a secret,
# and masking `174860` to `****4860` would hide every payout over 9,999.99 and break the JSON it sits in.
_KEEP = frozenset({"business_days_late", "count", "payout_line", "line", "exit"})
_WHOLE_NUMBER = re.compile(r"-?\d+")
# Journal lines carry amounts in major units (debit and credit columns): kept whole too, decimals included.
_DECIMAL_KEYS = frozenset({"debit", "credit"})
_DECIMAL = re.compile(r"-?\d+(?:\.\d+)?")


def _keep(key) -> bool:
    return isinstance(key, str) and (key.endswith("_minor") or key in _KEEP)


def _mask_value(value, key=None):
    """Mask the text in a value: strings only, field by field. Numbers stay numbers, and amount fields stay whole."""
    if isinstance(value, str):
        if _keep(key) and _WHOLE_NUMBER.fullmatch(value):
            return value
        if key in _DECIMAL_KEYS and _DECIMAL.fullmatch(value):
            return value
        return mask(value)
    if isinstance(value, list):
        return [_mask_value(v, key) for v in value]
    if isinstance(value, dict):
        return {k: _mask_value(v, k) for k, v in value.items()}
    return value


def mask_csv(text: str) -> str:
    """Mask a CSV answer table cell by cell, never its amount, count or line columns."""
    if not text:
        return text
    rows = list(csv.reader(io.StringIO(text, newline="")))
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\r\n" if "\r\n" in text else "\n")
    writer.writerow(rows[0])
    for row in rows[1:]:
        writer.writerow([_mask_value(cell, rows[0][i] if i < len(rows[0]) else None) for i, cell in enumerate(row)])
    return out.getvalue()


def mask_jsonl(text: str) -> list:
    """Parse JSON lines and mask each record's text fields; the result is real JSON, amounts intact."""
    return [_mask_value(json.loads(line)) for line in text.splitlines() if line.strip()]


def _proofs_tree_sha(package_dir: Path) -> str:
    """A digest over every .py in the proofs package: sha and relative path of each file, sorted, then hashed."""
    rels = sorted("./" + p.relative_to(package_dir).as_posix() for p in package_dir.rglob("*.py") if p.is_file())
    blob = "".join(f"{hashlib.sha256((package_dir / rel[2:]).read_bytes()).hexdigest()}  {rel}\n" for rel in rels)
    return hashlib.sha256(blob.encode()).hexdigest()


def _proofs_engine_sha(launcher: Path, package_dir: Path) -> str:
    """The proofs engine digest: the package tree AND the launcher script that is actually run, so a changed
    launcher is refused at runtime as well as at fetch time."""
    launcher_sha = hashlib.sha256(launcher.read_bytes()).hexdigest()
    return hashlib.sha256(f"tree {_proofs_tree_sha(package_dir)}\nlauncher {launcher_sha}\n".encode()).hexdigest()


TARGETS = {
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "aarch64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
    ("Linux", "x86_64"): "x86_64-unknown-linux-gnu",
    ("Linux", "amd64"): "x86_64-unknown-linux-gnu",
}


def host_target() -> str | None:
    """This machine's release target triple, or None when no Quarter release is built for it."""
    return TARGETS.get(
        (platform.system(), platform.machine().lower() if platform.system() == "Linux" else platform.machine())
    )


def pinned(spec: dict, target: str | None) -> tuple[str, str]:
    """(asset, engine_sha256) pinned for this target. Platform-independent engines (proofs, watch) have one pin;
    per-target engines (ingest, receipts, guard) are refused on a target with no release."""
    if "targets" not in spec:
        return spec["asset"], spec["engine_sha256"]
    if target not in spec["targets"]:
        raise Refused(f"no {spec.get('repo', 'engine')} release is pinned for this machine ({target or 'unknown'})")
    pin = spec["targets"][target]
    return pin["asset"], pin["engine_sha256"]


class Refused(Exception):
    """A tool refused the request; the message is the reason shown to the caller."""


def _error(msg_id, code: int, message: str) -> dict:
    return {"jsonrpc": "2.0", "id": msg_id, "error": {"code": code, "message": message}}


def _text_error(message: str) -> dict:
    return {"content": [{"type": "text", "text": message}], "isError": True}


# --- engines ---------------------------------------------------------------
_ENGINES = {
    "ingest": {"env": "QUARTER_INGEST_BIN", "rel": "ingest/quarter-ingest", "kind": "bin"},
    "receipts": {"env": "QUARTER_RECEIPT_BIN", "rel": "receipts/quarter-receipt", "kind": "bin"},
    "guard": {"env": "QUARTER_GUARD_BIN", "rel": "guard/quarter-guard", "kind": "bin"},
    "watch": {"env": "QUARTER_WATCH_BIN", "rel": "watch/quarter-watch.pyz", "kind": "pyz"},
    "proofs": {"env": "QUARTER_PROOFS_BIN", "rel": "proofs/python/bin/quarter-proofs", "kind": "proofs"},
    # Flows ships its source, with no launcher: the package folder is the entry, run as `-m quarter.pipeline`.
    "flows": {"env": "QUARTER_FLOWS_DIR", "rel": "flows/python/quarter", "kind": "tree", "module": "quarter.pipeline"},
}
# Runs a package engine's module with only that engine's folder on the path: `-I` keeps this package off it.
_TREE_LAUNCH = (
    "import runpy, sys; sys.path.insert(0, sys.argv[1]); module = sys.argv[2]; sys.argv = [module, *sys.argv[3:]]; "
    "runpy.run_module(module, run_name='__main__', alter_sys=True)"
)


def _load_lock() -> dict:
    path = Path(os.environ.get("QUARTER_TOOLS_LOCK", _REPO_ROOT / "tools.lock"))
    return json.loads(path.read_text(encoding="utf-8"))["tools"]


def _engines_dir() -> Path:
    return Path(os.environ.get("QUARTER_ENGINES", _REPO_ROOT / "engines"))


class Engines:
    """Find each pinned engine and refuse to run one whose SHA-256 is not the one tools.lock pins (fail closed)."""

    def __init__(self, lock: dict, engines_dir: Path, use_env: bool = True):
        self.lock = lock
        self.dir = engines_dir
        self.use_env = use_env
        self._ok: dict[str, Path] = {}

    def _path(self, name: str) -> Path:
        spec = _ENGINES[name]
        override = os.environ.get(spec["env"]) if self.use_env else None
        return Path(override) if override else self.dir / spec["rel"]

    def path(self, name: str) -> Path:
        """The engine's entry path, checked once against tools.lock; Refused if missing or the wrong version."""
        if name in self._ok:
            return self._ok[name]
        path = self._path(name)
        if not path.exists():
            raise Refused(f"engine {name} not found at {path}; run scripts/fetch-engines.py")
        if name not in self.lock:
            raise Refused(f"engine {name} has no pin in tools.lock")
        _, want = pinned(self.lock[name], host_target())
        if not want:
            raise Refused(f"engine {name} has no pinned SHA-256 in tools.lock")
        if _ENGINES[name]["kind"] == "proofs":
            got = _proofs_engine_sha(path, path.parent.parent / "quarter")
        elif _ENGINES[name]["kind"] == "tree":
            got = _proofs_tree_sha(path)
        else:
            got = hashlib.sha256(path.read_bytes()).hexdigest()
        if got != want:
            raise Refused(
                f"engine {name} does not match tools.lock (pinned {want[:12]}, found {got[:12]}): refusing to run it"
            )
        self._ok[name] = path
        return path

    def command(self, name: str, args: list[str]) -> list[str]:
        """The command line that runs the engine, checked against tools.lock first."""
        path = self.path(name)
        spec = _ENGINES[name]
        if spec["kind"] == "bin":
            return [str(path), *args]
        if spec["kind"] == "tree":
            return [sys.executable, "-I", "-c", _TREE_LAUNCH, str(path.parent), spec["module"], *args]
        return [sys.executable, "-I", str(path), *args]

    def run(self, name: str, args: list[str], *, extra_env: dict | None = None) -> subprocess.CompletedProcess:
        cmd = self.command(name, args)
        env = {**os.environ, **(extra_env or {})}
        return subprocess.run(cmd, capture_output=True, text=True, check=False, env=env)


# --- tool schemas ----------------------------------------------------------
_KIND = {"type": "string", "description": "Read the file as this kind only."}


def _ro(name: str, description: str, schema: dict) -> dict:
    return {
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {"readOnlyHint": True, "openWorldHint": False},
    }


_FILE_TOOLS = [
    _ro(
        "list_files",
        "List the files under the shared folder, with their sizes.",
        {
            "type": "object",
            "properties": {"path": {"type": "string", "description": "A folder inside the shared folder."}},
        },
    ),
    _ro(
        "check_file",
        "Say what a finance export is, which reader reads it, and every problem in it at once.",
        {"type": "object", "required": ["path"], "properties": {"path": {"type": "string"}, "as": _KIND}},
    ),
    _ro(
        "read_file",
        "Read a finance export into records of one shape, each citing the line it came from. In what it shows, "
        "long digit runs, card numbers and email addresses are masked; names are not, and an MCP client may send them "
        "to its model provider.",
        {
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": {"type": "string"},
                "as": _KIND,
                "offset": {"type": "integer", "minimum": 0},
                "limit": {"type": "integer", "minimum": 1, "maximum": 1000},
            },
        },
    ),
]

_OTHER_TOOLS = [
    _ro(
        "proofs_payouts",
        "Did every payout reach the bank? One answer per payout (landed, late, short, over, missing, not proved, failed).",
        {
            "type": "object",
            "required": ["payouts", "bank"],
            "properties": {"payouts": {"type": "string"}, "bank": {"type": "string"}},
        },
    ),
    _ro(
        "proofs_gross_to_net",
        "What makes up each payout: gross, fees and net. Proves each payout equals its itemized rows.",
        {
            "type": "object",
            "required": ["reconciliation"],
            "properties": {
                "reconciliation": {"type": "string", "description": "The itemized reconciliation report."},
                "payouts": {"type": "string"},
                "bank": {"type": "string"},
            },
        },
    ),
    _ro(
        "proofs_webhooks",
        "Did my app miss or double-process events? One answer per event against the processed-event log.",
        {
            "type": "object",
            "required": ["events", "log"],
            "properties": {
                "events": {"type": "string"},
                "log": {"type": "string"},
                "as_of": {"type": "string", "description": "Treat this UTC time as now (ISO 8601)."},
            },
        },
    ),
    _ro(
        "proofs_recurring",
        "Which charges recur, which rose in price, which are duplicates or fees, across one or more bank downloads.",
        {
            "type": "object",
            "required": ["files"],
            "properties": {
                "files": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "One or more bank export files.",
                },
                "fees": {"type": "string", "description": "An optional fees file."},
            },
        },
    ),
    _ro(
        "proofs_spend",
        "Where did the money go in a month? Money out by the categories your own rules file names, never guessed.",
        {
            "type": "object",
            "required": ["files"],
            "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "description": "Bank and card statements."},
                "rules": {"type": "string", "description": "Your category rules file (TOML: [[rule]] name, contains)."},
                "month": {"type": "string", "description": "The month to total, YYYY-MM; default the latest."},
            },
        },
    ),
    _ro(
        "proofs_books_bank",
        "Do the books agree with the bank? The bank account's ledger lines against its statements, line by line.",
        {
            "type": "object",
            "required": ["books", "bank"],
            "properties": {
                "books": {"type": "string", "description": "A general ledger export."},
                "bank": {"type": "array", "items": {"type": "string"}, "description": "That account's statements."},
                "account": {
                    "type": "string",
                    "description": "The bank account's name in the ledger; left out, the refusal lists them.",
                },
                "days": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Business days a line may take to clear (default 3).",
                },
            },
        },
    ),
    _ro(
        "proofs_ap",
        "Did we pay a vendor twice, or into a new bank account? From the payment files the bank sent (NACHA).",
        {
            "type": "object",
            "required": ["files"],
            "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "description": "Payment files (NACHA)."},
                "days": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Days within which a repeat is a duplicate (default 14).",
                },
            },
        },
    ),
    _ro(
        "proofs_journal",
        "Journal entries for the books, one balanced entry per payout that ties gross to net. The rest are listed.",
        {
            "type": "object",
            "required": ["reconciliation"],
            "properties": {
                "reconciliation": {"type": "string", "description": "The itemized reconciliation report."},
                "payouts": {"type": "string"},
                "accounts": {
                    "type": "object",
                    "description": "Rename accounts: bank, charges, refunds, disputes, fees, other.",
                    "properties": {
                        k: {"type": "string"} for k in ("bank", "charges", "refunds", "disputes", "fees", "other")
                    },
                    "additionalProperties": False,
                },
            },
        },
    ),
    _ro(
        "proofs_flux",
        "What changed in the books this month? Each account against another month: up, down, new, stopped or flipped.",
        {
            "type": "object",
            "required": ["books"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "month": {"type": "string", "description": "The month to explain, YYYY-MM; default the latest."},
                "against": {"type": "string", "description": "The month to compare with; default the month before."},
                "pct": {"type": "number", "description": "Flag a change of at least this percent; default 10."},
                "min": {"type": "number", "description": "And of at least this amount, in major units; default 500."},
                "top": {"type": "integer", "description": "How many top movers to rank, 0 to 50; default 5."},
            },
        },
    ),
    _ro(
        "proofs_feed",
        "Did the bank feed drop out, or post entries twice? The bank account in the ledger against the bank.",
        {
            "type": "object",
            "required": ["books", "bank"],
            "properties": {
                "books": {"type": "string", "description": "A general ledger export."},
                "bank": {"type": "array", "items": {"type": "string"}, "description": "Statements of that account."},
                "account": {"type": "string", "description": "The bank account's name in the books."},
                "days": {"type": "integer", "description": "Business days a line may take to clear; default 3."},
                "gap": {
                    "type": "integer",
                    "description": "Business days with no books line that make a gap; default 3.",
                },
            },
        },
    ),
    _ro(
        "proofs_tie_out",
        "Does the ledger tie to the trial balance? Each account, with every difference explained or shown.",
        {
            "type": "object",
            "required": ["books", "trial_balance"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "trial_balance": {"type": "string", "description": "The trial balance the ledger should tie to."},
                "opening": {"type": "string", "description": "The trial balance at the start, if not zero."},
            },
        },
    ),
    _ro(
        "proofs_anomalies",
        "Which ledger entries would a reviewer ask about? Duplicates, round amounts, weekend dates, near a limit.",
        {
            "type": "object",
            "required": ["books"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "days": {"type": "integer", "description": "Days within which a repeat is a duplicate; default 3."},
                "round": {"type": "number", "description": "Whole thousands of at least this are round; default 1000."},
                "rare": {"type": "integer", "description": "Flag accounts used at most this often; default off."},
                "rare_min": {"type": "number", "description": "And a line of at least this much; default 500."},
                "limit": {"type": "number", "description": "An approval limit: entries within 2% below it."},
            },
        },
    ),
    _ro(
        "proofs_close",
        "Is the month ready to close? Every check that applies to one folder of exports, as one index.",
        {
            "type": "object",
            "required": ["folder", "month"],
            "properties": {
                "folder": {
                    "type": "string",
                    "description": "The folder with the ledger, trial balance and statements.",
                },
                "month": {"type": "string", "description": "The month to close, YYYY-MM."},
                "account": {"type": "string", "description": "The bank account's name in the books."},
                "days": {"type": "integer", "description": "Business days a line may take to clear; default 3."},
                "gap": {
                    "type": "integer",
                    "description": "Business days with no books line that make a gap; default 3.",
                },
            },
        },
    ),
    _ro(
        "proofs_1099",
        "Which vendors were paid at or over a threshold in a year, and which have no W-9 on your list?",
        {
            "type": "object",
            "required": ["books", "year", "threshold"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "year": {"type": "string", "description": "The calendar year, YYYY."},
                "threshold": {
                    "type": "number",
                    "description": "The reporting threshold, in major units. Yours to give.",
                },
                "w9": {
                    "type": "string",
                    "description": "A CSV of vendors with a W-9 on file (a vendor or name column).",
                },
                "card_accounts": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Accounts in the books that pay by card or through a processor.",
                },
            },
        },
    ),
    _ro(
        "proofs_schedule",
        "Does a schedule you keep (prepaids, accruals, fixed assets) tie to the ledger balance on one day?",
        {
            "type": "object",
            "required": ["books", "schedule", "as_of"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "schedule": {"type": "string", "description": "A CSV with account, amount and side (or type) columns."},
                "as_of": {"type": "string", "description": "The day the schedule stands at, YYYY-MM-DD."},
                "opening": {"type": "string", "description": "The trial balance at the start, if not zero."},
            },
        },
    ),
    _ro(
        "proofs_payroll",
        "Does the payroll register tie to the ledger? Gross, each tax and net pay, each on its own.",
        {
            "type": "object",
            "required": ["books", "register", "map", "from", "to"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "register": {"type": "string", "description": "The payroll register: a CSV, one row per pay run."},
                "map": {"type": "string", "description": "A CSV of component, account and side (debit or credit)."},
                "from": {"type": "string", "description": "The first day of the period, YYYY-MM-DD."},
                "to": {"type": "string", "description": "The last day of the period, YYYY-MM-DD."},
                "by": {"type": "string", "enum": ["pay_date", "period_end"], "description": "Default pay_date."},
            },
        },
    ),
    _ro(
        "proofs_aging",
        "Does the receivables aging summary tie to the A/R account, in total and by customer, on the aging's day?",
        {
            "type": "object",
            "required": ["books", "aging", "account"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "aging": {"type": "string", "description": "The A/R aging summary (QuickBooks CSV or Xero .xlsx)."},
                "account": {"type": "string", "description": "The A/R control account, as the ledger names it."},
                "opening": {"type": "string", "description": "The trial balance at the start, if not zero."},
            },
        },
    ),
    _ro(
        "proofs_ap_aging",
        "Does the payables aging summary tie to the A/P account, in total and by vendor, on the aging's day?",
        {
            "type": "object",
            "required": ["books", "aging", "account"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "aging": {"type": "string", "description": "The A/P aging summary (QuickBooks CSV or Xero .xlsx)."},
                "account": {"type": "string", "description": "The A/P control account, as the ledger names it."},
                "opening": {"type": "string", "description": "The trial balance at the start, if not zero."},
            },
        },
    ),
    _ro(
        "proofs_review",
        "What would a reviewer ask about before close? Suspense, undeposited funds and the opening balance account, "
        "from the trial balance.",
        {
            "type": "object",
            "required": ["trial_balance"],
            "properties": {
                "trial_balance": {"type": "string", "description": "The trial balance export to review."},
                "suspense": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "More account names to read as suspense, each by its exact name.",
                },
                "undeposited": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "More account names to read as undeposited funds, each by its exact name.",
                },
                "opening": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "More account names to read as the opening balance account, each by its exact name.",
                },
            },
        },
    ),
    _ro(
        "proofs_after_close",
        "Did a closed month change after you closed it? Two trial balances at the same day, the one you closed on and "
        "one exported later, both on the same basis (accrual or cash): every account that moved, and by how much.",
        {
            "type": "object",
            "required": ["closed", "later"],
            "properties": {
                "closed": {"type": "string", "description": "The trial balance you closed the month on."},
                "later": {"type": "string", "description": "A trial balance at the same day, exported later."},
            },
        },
    ),
    _ro(
        "proofs_cash",
        "Reconciles one bank account's statements to the books, month by month, for your proof of cash: each month, "
        "fiscal year and the trailing 12 months, and the tax return figures you type in. Every figure cites its lines.",
        {
            "type": "object",
            "required": ["books", "bank", "account", "from", "to"],
            "properties": {
                "books": {"type": "array", "items": {"type": "string"}, "description": "General ledger exports."},
                "bank": {"type": "array", "items": {"type": "string"}, "description": "Statements of the account."},
                "account": {"type": "string", "description": "The books account that is this bank account."},
                "from": {"type": "string", "description": "First month under review, YYYY-MM."},
                "to": {"type": "string", "description": "Last month, YYYY-MM; at most 36 months from the first."},
                "opening": {
                    "type": "string",
                    "description": "The bank balance at the start of the first month, as an amount (a bank CSV "
                    "carries none).",
                },
                "map": {"type": "string", "description": "CSV of account,kind (bank, revenue, expense, other)."},
                "classify": {
                    "type": "string",
                    "description": "TOML rules that class each bank line, first match wins.",
                },
                "tax": {"type": "string", "description": "CSV of fiscal_year,line,amount typed from the return."},
                "fiscal_year_end": {"type": "string", "description": "Last month of the fiscal year, MM; default 12."},
            },
        },
    ),
    _ro(
        "proofs_verify_pack",
        "Is this close pack exactly what was written? Every file, the seal and the index, against each other.",
        {
            "type": "object",
            "required": ["pack"],
            "properties": {"pack": {"type": "string", "description": "A folder `quarter-money proofs close` wrote."}},
        },
    ),
    _ro(
        "guard_check",
        "Money mistakes in this code (float money, unsigned webhooks, and more). Checks files and folders.",
        {
            "type": "object",
            "required": ["paths"],
            "properties": {
                "paths": {"type": "array", "items": {"type": "string"}, "description": "Files or folders to check."}
            },
        },
    ),
    _ro(
        "receipts_verify",
        "Is this answer's receipt chain intact? Verify a receipt offline against its result and log.",
        {
            "type": "object",
            "required": ["receipt"],
            "properties": {
                "receipt": {"type": "string"},
                "result": {"type": "string"},
                "log": {"type": "string"},
                "key": {"type": "string", "description": "The public key (hex) the receipt must be signed by."},
            },
        },
    ),
    _ro(
        "watch_alerts",
        "What is firing now? List the alerts beside a pipeline's runs, or re-check the alert chain.",
        {
            "type": "object",
            "required": ["folder"],
            "properties": {
                "folder": {"type": "string", "description": "A folder that holds a pipeline's runs and alerts."},
                "open": {"type": "boolean", "description": "Only the alerts still open."},
                "verify": {"type": "boolean", "description": "Re-check the alert hash chain instead of listing."},
            },
        },
    ),
]


# The proofs tools that read a general ledger: each takes the QuickBooks Online Account List as `accounts`.
_LEDGER_TOOLS = (
    "proofs_books_bank",
    "proofs_feed",
    "proofs_tie_out",
    "proofs_close",
    "proofs_flux",
    "proofs_anomalies",
    "proofs_1099",
    "proofs_schedule",
    "proofs_payroll",
    "proofs_aging",
    "proofs_ap_aging",
    "proofs_cash",
)
for _tool in _OTHER_TOOLS:
    if _tool["name"] in _LEDGER_TOOLS:
        _tool["inputSchema"]["properties"]["accounts"] = {
            "type": "string",
            "description": "The QuickBooks Online Account List export, for a general ledger with a Distribution "
            "account column (passed as --accounts).",
        }


def _whole(job: str, a: dict, key: str, most: int) -> list[str]:
    """`--key N` for a whole number from 0 to most, or nothing when the caller left it out."""
    v = a.get(key)
    if v is None:
        return []
    if isinstance(v, bool) or not isinstance(v, int) or not 0 <= v <= most:
        raise Refused(f"{job} {key} must be a whole number from 0 to {most}")
    return [f"--{key.replace('_', '-')}", str(v)]


def _amount(job: str, a: dict, key: str) -> list[str]:
    v = a.get(key)
    if v is None:
        return []
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or v < 0:
        raise Refused(f"{job} {key} must be a number, 0 or above")
    return [f"--{key.replace('_', '-')}", str(v)]


def _name(job: str, a: dict, key: str) -> list[str]:
    v = a.get(key)
    if v is None:
        return []
    if not isinstance(v, str) or not v.strip() or v.startswith("-"):
        raise Refused(f"{job} {key} must be a name, and not start with a dash")
    return [f"--{key.replace('_', '-')}", v]


def _shape(tool: dict, a: dict) -> None:
    """Refuse a list where the tool takes one string, or anything else where it takes a list, before any path is
    looked up: a string where a list belongs would otherwise be read letter by letter, each letter a missing file."""
    if not isinstance(a, dict):
        raise Refused("arguments must be an object of names and values")
    for key, spec in tool["inputSchema"].get("properties", {}).items():
        v = a.get(key)
        if v is None:
            continue
        if spec.get("type") == "array":
            if isinstance(v, str) and len(v) <= 200:
                raise Refused(f"{key} takes a list, even for one: write {json.dumps([v])}, not {json.dumps(v)}")
            if not isinstance(v, list):
                raise Refused(f"{key} takes a list")
            if spec.get("items", {}).get("type") == "string" and not all(isinstance(x, str) for x in v):
                raise Refused(f"{key} takes a list of strings")
        elif spec.get("type") == "string" and isinstance(v, list):
            raise Refused(f"{key} takes one string, not a list")
        elif spec.get("type") == "object" and not isinstance(v, dict):
            raise Refused(f"{key} takes an object of names and values")


_TOOL = {t["name"]: t for t in [*_FILE_TOOLS, *_OTHER_TOOLS]}


class Server:
    """Serve the twenty-eight tools under one folder. Nothing is written in the folder and nothing leaves the machine."""

    def __init__(self, root: Path, engines: Engines | None = None):
        self.root = root.resolve(strict=True)
        if not self.root.is_dir():
            raise NotADirectoryError(f"{self.root} is not a folder")
        self.engines = engines or Engines(_load_lock(), _engines_dir())
        self._ingest = None

    # --- confinement -------------------------------------------------------
    def inside(self, rel) -> Path:
        if rel is None:
            return self.root
        try:
            found = (self.root / rel).resolve(strict=True)
        except (FileNotFoundError, RuntimeError, OSError):
            raise Refused("no such file in the shared folder") from None
        if found == self.root or self.root in found.parents:
            return found
        raise Refused("that path is outside the shared folder")

    # --- ingest engine proxy ----------------------------------------------
    def _ingest_child(self) -> subprocess.Popen:
        if self._ingest is None:
            binary = self.engines.path("ingest")  # checked against tools.lock
            child = subprocess.Popen(
                [str(binary), "mcp", "--root", str(self.root), "--ephemeral-key"],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
                bufsize=1,
            )
            req = {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": PROTOCOL}}
            child.stdin.write(json.dumps(req) + "\n")
            child.stdin.flush()
            child.stdout.readline()
            self._ingest = child
        return self._ingest

    def _proxy(self, name: str, args: dict) -> dict:
        child = self._ingest_child()
        req = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}
        child.stdin.write(json.dumps(req) + "\n")
        child.stdin.flush()
        line = child.stdout.readline()
        if not line:
            raise Refused("the ingest engine stopped")
        return json.loads(line)["result"]

    # --- proofs ------------------------------------------------------------
    def _accounts(self, a: dict) -> list[str]:
        """`--accounts FILE` when the caller gave the Account List, inside the folder like every other file."""
        return ["--accounts", str(self.inside(a["accounts"]))] if a.get("accounts") else []

    def _proofs_job(self, subcommand: str, positional: list[Path], flags: list[str]) -> dict:
        ingest = self.engines.path("ingest")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "answers"
            done = self.engines.run(
                "proofs",
                [subcommand, *[str(p) for p in positional], *flags, "--out", str(out)],
                extra_env={"QUARTER_INGEST_BIN": str(ingest)},
            )
            if done.returncode == 2:
                raise Refused(done.stderr.strip() or "the input was refused")
            # Drop the trailing "Answers: <folder>" (journal: "Entries: <folder>") line: it names our throwaway temp folder.
            summary = "".join(
                ln for ln in done.stdout.splitlines(keepends=True) if not ln.startswith(("Answers:", "Entries:"))
            )
            answers = out / "answers.csv"
            jsonl = out / "answers.jsonl"
            receipts = out / "receipts.jsonl"
            rows = mask_jsonl(jsonl.read_text(encoding="utf-8")) if jsonl.exists() else []
            signed = mask_jsonl(receipts.read_text(encoding="utf-8")) if receipts.exists() else []
            if not rows and not signed and answers.exists():
                # A job that writes only answers.csv (journal): its rows, masked field by field.
                rows = _mask_value(list(csv.DictReader(io.StringIO(answers.read_text(encoding="utf-8")))))
            journal = out / "journal.csv"
            value = {
                "exit": done.returncode,
                "summary": mask(summary),
                # One record per answer, real JSON with amounts as numbers. Payouts writes its answers inside each
                # receipt, so they come from there when there is no answers.jsonl.
                "answers": rows or [r["answer"] for r in signed if isinstance(r, dict) and "answer" in r],
                "answers_csv": mask_csv(answers.read_text(encoding="utf-8")) if answers.exists() else "",
                "receipts": signed,
            }
            if journal.exists():
                value["journal"] = _mask_value(list(csv.DictReader(io.StringIO(journal.read_text(encoding="utf-8")))))
                value["journal_csv"] = mask_csv(journal.read_text(encoding="utf-8"))
        return value

    def proofs_payouts(self, a: dict) -> dict:
        return self._proofs_job("payouts", [self.inside(a.get("payouts")), self.inside(a.get("bank"))], [])

    def proofs_gross_to_net(self, a: dict) -> dict:
        pos = [self.inside(a.get("reconciliation"))]
        if a.get("payouts"):
            pos.append(self.inside(a["payouts"]))
        if a.get("bank"):
            pos.append(self.inside(a["bank"]))
        return self._proofs_job("gross-to-net", pos, [])

    def proofs_webhooks(self, a: dict) -> dict:
        flags = ["--as-of", a["as_of"]] if a.get("as_of") else []
        return self._proofs_job("webhooks", [self.inside(a.get("events")), self.inside(a.get("log"))], flags)

    def proofs_recurring(self, a: dict) -> dict:
        files = a.get("files") or []
        if not files:
            raise Refused("recurring needs at least one file")
        pos = [self.inside(f) for f in files]
        flags = ["--fees", str(self.inside(a["fees"]))] if a.get("fees") else []
        return self._proofs_job("recurring", pos, flags)

    def proofs_spend(self, a: dict) -> dict:
        files = a.get("files") or []
        if not files:
            raise Refused("spend needs at least one file")
        flags = ["--rules", str(self.inside(a["rules"]))] if a.get("rules") else []
        if a.get("month"):
            flags += ["--month", str(a["month"])]
        return self._proofs_job("spend", [self.inside(f) for f in files], flags)

    def proofs_books_bank(self, a: dict) -> dict:
        bank = a.get("bank") or []
        if not bank:
            raise Refused("books_bank needs at least one bank statement")
        flags = ["--account", str(a["account"])] if a.get("account") else []
        if a.get("days") is not None:
            flags += ["--days", str(int(a["days"]))]
        flags += self._accounts(a)
        return self._proofs_job("books-bank", [self.inside(a.get("books")), *[self.inside(b) for b in bank]], flags)

    def proofs_ap(self, a: dict) -> dict:
        files = a.get("files") or []
        if not files:
            raise Refused("ap needs at least one payment file")
        flags = ["--days", str(int(a["days"]))] if a.get("days") is not None else []
        return self._proofs_job("ap", [self.inside(f) for f in files], flags)

    def proofs_journal(self, a: dict) -> dict:
        pos = [self.inside(a.get("reconciliation"))]
        if a.get("payouts"):
            pos.append(self.inside(a["payouts"]))
        flags = []
        for key, name in sorted((a.get("accounts") or {}).items()):
            flags += ["--account", f"{key}={name}"]
        return self._proofs_job("journal", pos, flags)

    # --- guard -------------------------------------------------------------
    def proofs_flux(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("flux needs at least one books export")
        flags = []
        for key in ("month", "against"):
            if a.get(key) is not None:
                if not (isinstance(a[key], str) and re.fullmatch(r"\d{4}-(0[1-9]|1[0-2])", a[key])):
                    raise Refused(f"flux {key} must be a month written YYYY-MM")
                flags += [f"--{key}", a[key]]
        for key in ("pct", "min"):
            if a.get(key) is not None:
                v = a[key]
                if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or v < 0:
                    raise Refused(f"flux {key} must be a number, 0 or above")
                flags += [f"--{key}", str(v)]
        flags += _whole("flux", a, "top", 50) + self._accounts(a)
        return self._proofs_job("flux", [self.inside(b) for b in books], flags)

    def proofs_feed(self, a: dict) -> dict:
        bank = a.get("bank") or []
        if not bank:
            raise Refused("feed needs at least one bank statement")
        flags = _name("feed", a, "account") + _whole("feed", a, "days", 366) + _whole("feed", a, "gap", 366)
        flags += self._accounts(a)
        return self._proofs_job("feed", [self.inside(a.get("books")), *[self.inside(b) for b in bank]], flags)

    def proofs_tie_out(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("tie_out needs at least one books export")
        flags = ["--trial-balance", str(self.inside(a.get("trial_balance")))]
        if a.get("opening"):
            flags += ["--opening", str(self.inside(a["opening"]))]
        flags += self._accounts(a)
        return self._proofs_job("tie-out", [self.inside(b) for b in books], flags)

    def proofs_anomalies(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("anomalies needs at least one books export")
        flags = _whole("anomalies", a, "days", 366) + _whole("anomalies", a, "rare", 1000)
        for key in ("round", "rare_min", "limit"):
            flags += _amount("anomalies", a, key)
        flags += self._accounts(a)
        return self._proofs_job("anomalies", [self.inside(b) for b in books], flags)

    def proofs_close(self, a: dict) -> dict:
        month = a.get("month")
        if not (isinstance(month, str) and re.fullmatch(r"\d{4}-(0[1-9]|1[0-2])", month)):
            raise Refused("close month must be a month written YYYY-MM")
        flags = ["--month", month, *_name("close", a, "account")]
        flags += _whole("close", a, "days", 366) + _whole("close", a, "gap", 366) + self._accounts(a)
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "pack"
            done = self.engines.run(
                "proofs",
                ["close", str(self.inside(a.get("folder"))), *flags, "--out", str(out)],
                extra_env={"QUARTER_INGEST_BIN": str(self.engines.path("ingest"))},
            )
            if done.returncode == 2:
                raise Refused(done.stderr.strip() or "the input was refused")
            # The pack lives in our throwaway folder: the index is the answer, and each check's own tool gives its rows.
            summary = "".join(ln for ln in done.stdout.splitlines(keepends=True) if not ln.startswith("Pack:"))
            index = out / "index.json"
            return {
                "exit": done.returncode,
                "summary": mask(summary),
                "index": _mask_value(json.loads(index.read_text(encoding="utf-8"))) if index.exists() else None,
            }

    def proofs_1099(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("1099 needs at least one books export")
        year, threshold = a.get("year"), a.get("threshold")
        if not (isinstance(year, str) and re.fullmatch(r"\d{4}", year)):
            raise Refused("1099 year must be a calendar year written YYYY")
        bad = isinstance(threshold, bool) or not isinstance(threshold, (int, float))
        if bad or not math.isfinite(threshold) or threshold <= 0:
            raise Refused("1099 threshold must be a number above 0")
        flags = ["--year", year, "--threshold", str(threshold)]
        if a.get("w9"):
            flags += ["--w9", str(self.inside(a["w9"]))]
        cards = a.get("card_accounts") or []
        if not isinstance(cards, list):
            raise Refused("1099 card_accounts must be a list of account names")
        for name in cards:
            flags += _name("1099", {"card_account": name}, "card_account")
        flags += self._accounts(a)
        return self._proofs_job("1099", [self.inside(b) for b in books], flags)

    def proofs_schedule(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("schedule needs at least one books export")
        day = a.get("as_of")
        if not (isinstance(day, str) and re.fullmatch(r"\d{4}-\d{2}-\d{2}", day)):
            raise Refused("schedule as_of must be a day written YYYY-MM-DD")
        flags = ["--schedule", str(self.inside(a.get("schedule"))), "--as-of", day]
        if a.get("opening"):
            flags += ["--opening", str(self.inside(a["opening"]))]
        flags += self._accounts(a)
        return self._proofs_job("schedule", [self.inside(b) for b in books], flags)

    def proofs_payroll(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("payroll needs at least one books export")
        flags = ["--register", str(self.inside(a.get("register"))), "--map", str(self.inside(a.get("map")))]
        for key in ("from", "to"):
            day = a.get(key)
            if not (isinstance(day, str) and re.fullmatch(r"\d{4}-\d{2}-\d{2}", day)):
                raise Refused(f"payroll {key} must be a day written YYYY-MM-DD")
            flags += [f"--{key}", day]
        if a.get("by") is not None:
            if a["by"] not in ("pay_date", "period_end"):
                raise Refused("payroll by must be pay_date or period_end")
            flags += ["--by", a["by"]]
        flags += self._accounts(a)
        return self._proofs_job("payroll", [self.inside(b) for b in books], flags)

    def proofs_aging(self, a: dict) -> dict:
        return self._aging("aging", "A/R", a)

    def proofs_ap_aging(self, a: dict) -> dict:
        return self._aging("ap-aging", "A/P", a)

    def _aging(self, job: str, control: str, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused(f"{job} needs at least one books export")
        if not a.get("aging"):
            raise Refused(f"{job} needs the {control} aging summary file")
        account = _name(job, a, "account")
        if not account:
            raise Refused(f"{job} account must be a name, and not start with a dash")
        flags = ["--aging", str(self.inside(a.get("aging"))), *account]
        if a.get("opening"):
            flags += ["--opening", str(self.inside(a["opening"]))]
        flags += self._accounts(a)
        return self._proofs_job(job, [self.inside(b) for b in books], flags)

    def proofs_review(self, a: dict) -> dict:
        if not a.get("trial_balance"):
            raise Refused("review needs the trial balance file")
        flags = []
        for key in ("suspense", "undeposited", "opening"):
            names = a.get(key) or []
            if not isinstance(names, list):
                raise Refused(f"review {key} must be a list of account names")
            for name in names:
                flags += _name("review", {key: name}, key)
        return self._proofs_job("review", [self.inside(a["trial_balance"])], flags)

    def proofs_after_close(self, a: dict) -> dict:
        if not a.get("closed") or not a.get("later"):
            raise Refused("after_close needs the closed trial balance and a later one")
        return self._proofs_job("after-close", [self.inside(a["closed"]), self.inside(a["later"])], [])

    def proofs_cash(self, a: dict) -> dict:
        books = a.get("books") or []
        if not books:
            raise Refused("cash needs at least one books export")
        bank = a.get("bank") or []
        if not bank:
            raise Refused("cash needs at least one bank statement")
        if not a.get("account"):
            raise Refused("cash needs the books account that is this bank account")
        flags = ["--bank", *[str(self.inside(b)) for b in bank], *_name("cash", a, "account")]
        for key in ("from", "to"):
            v = a.get(key)
            if not (isinstance(v, str) and re.fullmatch(r"\d{4}-(0[1-9]|1[0-2])", v)):
                raise Refused(f"cash {key} must be a month written YYYY-MM")
            flags += [f"--{key}", v]
        v = a.get("opening")
        if v is not None:
            if not (isinstance(v, str) and re.fullmatch(r"-?[0-9][0-9,]*(\.[0-9]+)?", v)):
                raise Refused("cash opening must be an amount, like 1000.00")
            flags.append(f"--opening={v}")
        for key in ("map", "classify", "tax"):
            if a.get(key):
                flags += [f"--{key}", str(self.inside(a[key]))]
        flags += self._accounts(a)
        v = a.get("fiscal_year_end")
        if v is not None:
            if not (isinstance(v, str) and re.fullmatch(r"(0[1-9]|1[0-2])", v)):
                raise Refused("cash fiscal_year_end must be a month written MM")
            flags += ["--fiscal-year-end", v]
        return self._proofs_job("cash", [self.inside(b) for b in books], flags)

    def proofs_verify_pack(self, a: dict) -> dict:
        done = self.engines.run("proofs", ["verify-pack", str(self.inside(a.get("pack"))), "--json"])
        if done.returncode == 2:
            raise Refused(done.stderr.strip() or "the pack was refused")
        # It proves the pack agrees with itself; only a receipt over seal.json proves who made it.
        return {"exit": done.returncode, "result": _mask_value(json.loads(done.stdout))}

    def guard_check(self, a: dict) -> dict:
        paths = a.get("paths") or []
        if not paths:
            raise Refused("guard_check needs at least one path")
        done = self.engines.run("guard", ["check", *[str(self.inside(p)) for p in paths]])
        return _mask_value({"exit": done.returncode, "stdout": done.stdout, "stderr": done.stderr})

    # --- receipts ----------------------------------------------------------
    def receipts_verify(self, a: dict) -> dict:
        args = ["verify", str(self.inside(a.get("receipt")))]
        if a.get("result"):
            args += ["--result", str(self.inside(a["result"]))]
        if a.get("log"):
            args += ["--log", str(self.inside(a["log"]))]
        if a.get("key"):
            if not re.fullmatch(r"[0-9a-fA-F]+", a["key"]):
                raise Refused("key must be hex")
            args += ["--key", a["key"]]
        done = self.engines.run("receipts", args)
        return _mask_value({"exit": done.returncode, "stdout": done.stdout, "stderr": done.stderr})

    # --- watch -------------------------------------------------------------
    def watch_alerts(self, a: dict) -> dict:
        folder = self.inside(a.get("folder"))
        if a.get("verify"):
            args = ["alerts", "verify", str(folder)]
        else:
            args = ["alerts", str(folder)] + (["--open"] if a.get("open") else [])
        done = self.engines.run("watch", args)
        return _mask_value({"exit": done.returncode, "stdout": done.stdout, "stderr": done.stderr})

    # --- dispatch ----------------------------------------------------------
    _HANDLERS: typing.ClassVar[dict] = {
        "proofs_payouts": proofs_payouts,
        "proofs_gross_to_net": proofs_gross_to_net,
        "proofs_webhooks": proofs_webhooks,
        "proofs_recurring": proofs_recurring,
        "proofs_spend": proofs_spend,
        "proofs_books_bank": proofs_books_bank,
        "proofs_ap": proofs_ap,
        "proofs_journal": proofs_journal,
        "proofs_flux": proofs_flux,
        "proofs_feed": proofs_feed,
        "proofs_tie_out": proofs_tie_out,
        "proofs_anomalies": proofs_anomalies,
        "proofs_close": proofs_close,
        "proofs_1099": proofs_1099,
        "proofs_schedule": proofs_schedule,
        "proofs_payroll": proofs_payroll,
        "proofs_aging": proofs_aging,
        "proofs_ap_aging": proofs_ap_aging,
        "proofs_review": proofs_review,
        "proofs_after_close": proofs_after_close,
        "proofs_cash": proofs_cash,
        "proofs_verify_pack": proofs_verify_pack,
        "guard_check": guard_check,
        "receipts_verify": receipts_verify,
        "watch_alerts": watch_alerts,
    }

    def tools(self) -> list[dict]:
        return [*_FILE_TOOLS, *_OTHER_TOOLS]

    def answer(self, msg: dict):
        if "id" not in msg:
            return None
        msg_id = msg["id"]
        method = msg.get("method", "")
        if method == "initialize":
            asked = msg.get("params", {}).get("protocolVersion", PROTOCOL)
            result = {
                "protocolVersion": asked,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "quarter", "version": _version()},
                "instructions": "One read-only front door to every Quarter engine, confined to one folder. "
                "It never writes, sends or moves anything.",
            }
        elif method == "ping":
            result = {}
        elif method == "tools/list":
            result = {"tools": self.tools()}
        elif method == "tools/call":
            name = msg.get("params", {}).get("name")
            args = msg.get("params", {}).get("arguments") or {}
            if name in {"list_files", "check_file", "read_file"}:
                try:
                    _shape(_TOOL[name], args)
                    return {"jsonrpc": "2.0", "id": msg_id, "result": self._proxy(name, args)}
                except Refused as why:
                    return {"jsonrpc": "2.0", "id": msg_id, "result": _text_error(str(why))}
            handler = self._HANDLERS.get(name)
            if handler is None:
                result = _text_error("unknown tool")
            else:
                try:
                    _shape(_TOOL[name], args)
                    value = handler(self, args)
                    result = {
                        "content": [{"type": "text", "text": json.dumps(value)}],
                        "structuredContent": value,
                        "isError": False,
                    }
                except Refused as why:
                    result = _text_error(str(why))
        else:
            return _error(msg_id, -32601, "unknown method")
        return {"jsonrpc": "2.0", "id": msg_id, "result": result}

    def close(self) -> None:
        if self._ingest is not None:
            child = self._ingest
            self._ingest = None
            for stream in (child.stdin, child.stdout):
                if stream is not None:
                    stream.close()
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()


def _version() -> str:
    from quarter import VERSION

    return VERSION


def serve(root: Path, stdin=None, stdout=None) -> int:
    stdin = stdin or sys.stdin
    stdout = stdout or sys.stdout
    server = Server(root)
    try:
        for line in stdin:
            if not line.strip():
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                stdout.write(json.dumps(_error(None, -32700, "not JSON")) + "\n")
                stdout.flush()
                continue
            answer = server.answer(msg)
            if answer is not None:
                stdout.write(json.dumps(answer) + "\n")
                stdout.flush()
    finally:
        server.close()
    return 0


def main(args: list[str]) -> int:
    """quarter-money mcp --root FOLDER."""
    if len(args) == 2 and args[0] == "--root":
        root = Path(args[1])
    elif len(args) == 1 and args[0] not in ("-h", "--help"):
        root = Path(args[0])
    else:
        print("usage: quarter-money mcp --root FOLDER", file=sys.stderr)
        return 2
    try:
        return serve(root)
    except (FileNotFoundError, NotADirectoryError) as e:
        print(f"quarter-money: {e}", file=sys.stderr)
        return 2
