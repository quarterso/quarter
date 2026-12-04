# SPDX-License-Identifier: Apache-2.0
"""The pipeline file, read and checked whole before anything runs.

A pipeline file is TOML (or JSON with the same shape): [pipeline] with a name, then [[source]], [[step]], [[check]]
and [[output]] tables. Every name must be known and every key expected; a file never names code to run, so a shared
file is safe to run. Paths are relative to the file's folder and may not leave it.
"""

from __future__ import annotations

import json
import re
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

# The kinds `quarter-ingest read --as` takes (crates/readers/src/check.rs NAMES).
KINDS = frozenset(
    {
        "bank-file",
        "stripe",
        "paypal-activity",
        "shopify-payout-transactions",
        "shopify-payouts",
        "adyen-settlement-details",
        "amazon-settlement",
        "paypal-settlement",
        "books",
        "vendors",
        "csv",
    }
)
# Each step: the source-naming keys it requires.
STEPS = {"match": ("payouts", "bank"), "gross_to_net": ("recon",)}
# Source-naming keys a step may also take, but does not require.
STEP_OPTIONAL = {"gross_to_net": ("payouts", "bank")}
# Each check: the keys it takes, with the type and the least value of each.
CHECKS = {
    "payout_missing": {},
    "payout_short": {},
    "payout_late": {"after_business_days": (int, 0)},
    "payout_off": {},
}
FORMATS = {".csv": "csv", ".jsonl": "jsonl", ".sqlite": "sqlite"}
SECTIONS = {"pipeline", "source", "step", "check", "output", "monitor", "alert", "schedule"}
NAME = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")


class Refused(Exception):
    """The file cannot run; the message says what is wrong and where."""


@dataclass(frozen=True)
class Source:
    id: str
    path: Path
    kind: str | None


@dataclass(frozen=True)
class Step:
    use: str
    args: dict


@dataclass(frozen=True)
class Check:
    rule: str
    args: dict


@dataclass(frozen=True)
class Output:
    path: Path
    format: str


@dataclass(frozen=True)
class Pipeline:
    name: str
    root: Path
    file: Path
    sources: list[Source] = field(default_factory=list)
    steps: list[Step] = field(default_factory=list)
    checks: list[Check] = field(default_factory=list)
    outputs: list[Output] = field(default_factory=list)


def _keys(table, allowed: set[str], where: str) -> dict:
    if not isinstance(table, dict):
        raise Refused(f"{where}: want a table")
    for key in table:
        if key not in allowed:
            raise Refused(f"{where}: unknown key {key}")
    return table


def _inside(root: Path, text, where: str) -> Path:
    if not isinstance(text, str) or not text:
        raise Refused(f"{where}: want a path")
    path = (root / text).resolve()
    if Path(text).is_absolute() or not path.is_relative_to(root):
        raise Refused(f"{where}: {text} must stay inside the pipeline's folder")
    return root / text


def _list(raw: dict, section: str) -> list:
    items = raw.get(section, [])
    if not isinstance(items, list):
        raise Refused(f"{section}: want a list of tables ([[{section}]])")
    return items


def load(file) -> Pipeline:
    """The pipeline in `file`, or Refused naming the first thing wrong. Nothing is read but the file itself."""
    file = Path(file)
    try:
        text = file.read_text(encoding="utf-8")
    except OSError as e:
        raise Refused(f"{file}: {e.strerror}") from None
    if file.suffix == ".toml":
        try:
            raw = tomllib.loads(text)
        except tomllib.TOMLDecodeError as e:
            raise Refused(f"{file.name}: not TOML: {e}") from None
    elif file.suffix == ".json":
        try:
            raw = json.loads(text)
        except json.JSONDecodeError as e:
            raise Refused(f"{file.name}: not JSON: {e}") from None
    else:
        raise Refused(f"{file.name}: a pipeline file is .toml or .json")
    if not isinstance(raw, dict):
        raise Refused(f"{file.name}: want a table at the top")
    for section in raw:
        if section not in SECTIONS:
            raise Refused(f"unknown section {section}; a pipeline has {', '.join(sorted(SECTIONS))}")
    root = file.parent.resolve()

    head = _keys(raw.get("pipeline", {}), {"name"}, "pipeline")
    name = head.get("name")
    if not name:
        raise Refused("pipeline needs a name")
    if not isinstance(name, str) or not NAME.fullmatch(name):
        raise Refused(f"pipeline name {name!r}: lower-case letters, digits, - and _ only")

    sources: list[Source] = []
    for i, s in enumerate(_list(raw, "source"), start=1):
        sid = s.get("id") if isinstance(s, dict) else None
        where = f"source {sid or i}"
        _keys(s, {"id", "file", "as"}, where)
        if not isinstance(sid, str) or not NAME.fullmatch(sid):
            raise Refused(f"{where}: needs an id of lower-case letters, digits, - and _")
        if any(x.id == sid for x in sources):
            raise Refused(f"source {sid} is named twice")
        kind = s.get("as")
        if kind is not None and kind not in KINDS:
            raise Refused(f"{where}: as = {kind!r} is not a reader; known: {', '.join(sorted(KINDS))}")
        sources.append(Source(sid, _inside(root, s.get("file"), where), kind))
    ids = {s.id for s in sources}

    steps: list[Step] = []
    for i, s in enumerate(_list(raw, "step"), start=1):
        use = s.get("use") if isinstance(s, dict) else None
        if use not in STEPS:
            raise Refused(f"step {use or i} is not known; known: {', '.join(sorted(STEPS))}")
        optional = STEP_OPTIONAL.get(use, ())
        args = {k: v for k, v in _keys(s, {"use", *STEPS[use], *optional}, f"step {use}").items() if k != "use"}
        for key in STEPS[use]:
            if key not in args:
                raise Refused(f"step {use}: needs {key} (a source id)")
        for key in (*STEPS[use], *optional):
            if key in args and args[key] not in ids:
                raise Refused(f"step {use}: {key} = {args[key]!r}, but there is no source {args[key]}")
        steps.append(Step(use, args))
    if not steps:
        raise Refused("a pipeline needs at least one step")

    checks: list[Check] = []
    for i, c in enumerate(_list(raw, "check"), start=1):
        rule = c.get("rule") if isinstance(c, dict) else None
        if rule not in CHECKS:
            raise Refused(f"check {rule or i} is not known; known: {', '.join(sorted(CHECKS))}")
        args = {k: v for k, v in _keys(c, {"rule", *CHECKS[rule]}, f"check {rule}").items() if k != "rule"}
        for key, (kind, least) in CHECKS[rule].items():
            if key in args and (type(args[key]) is not kind or args[key] < least):
                raise Refused(f"check {rule}: {key} must be a whole number of at least {least}")
        checks.append(Check(rule, args))

    outputs: list[Output] = []
    for i, o in enumerate(_list(raw, "output"), start=1):
        where = f"output {o.get('to', i) if isinstance(o, dict) else i}"
        _keys(o, {"to"}, where)
        path = _inside(root, o.get("to"), where)
        fmt = FORMATS.get(path.suffix)
        if not fmt:
            raise Refused(f"{where}: write .csv, .jsonl or .sqlite")
        outputs.append(Output(path, fmt))

    return Pipeline(name, root, file, sources, steps, checks, outputs)
