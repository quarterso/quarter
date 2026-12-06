#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The check run before any release. Standard library only.

  python3 -I scripts/release-check.py [--corpus PATH/TO/MANIFEST.json]

Fails (exit 1) when a tracked file:
  - matches, by SHA-256, any file in the sample-file collection's manifest (none of those may ship);
  - holds code of the closed parts (network clients, the tie-out engine) under crates/;
  - holds an email address outside reserved test names (.invalid, .example, .test, example.com) and quarterfi.com;
  - names a retired product or command (Cent, Nickel, Dime, Quarter Files, Quarter Pipelines, QUARTER_FILES_BIN,
    or a bare `quarter run`) anywhere but CHANGELOG.md, which keeps the history.
Then lists, for a person to read, every run of 9 or more digits in fixtures/ (test files must hold invented numbers).
Secrets are checked separately with gitleaks, as CI does: gitleaks dir . --no-banner --redact
"""
import hashlib, json, re, subprocess, sys
from pathlib import Path

CLOSED = re.compile(r"reqwest|tokio|api\.stripe\.com|mercury\.com|plaid\.com|api\.ramp\.com|\btieout\b|\btie_books\b|\bgraph::")
EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@([A-Za-z0-9-]+\.)+[A-Za-z]{2,}")
# Reserved test names (RFC 2606) and Quarter's own address.
OK_EMAIL = re.compile(r"(@example\.(com|org|net)|\.(invalid|example|test)|@quarterfi\.com|@users\.noreply\.github\.com)$", re.I)
LONG = re.compile(r"\d{9,}")
# The names retired before any announcement (renamed 2026-12-03). Case-sensitive, so ordinary words stay usable.
RETIRED = re.compile(r"\b(Cent|Nickel|Dime)\b|Quarter Files|Quarter Pipelines|QUARTER_FILES_BIN|\bquarter (run|check|runs)\b")
HISTORY = ("CHANGELOG.md", "scripts/release-check.py")


def main():
    args = sys.argv[1:]
    manifest = Path(args[args.index("--corpus") + 1]) if "--corpus" in args else None
    files = subprocess.run(["git", "ls-files", "-co", "--exclude-standard"], capture_output=True, text=True,
                           check=True).stdout.split()
    bad = []
    corpus = set()
    if manifest:
        data = json.loads(manifest.read_text())
        entries = data if isinstance(data, list) else data.get("files", data.values() if isinstance(data, dict) else [])
        for e in entries:
            if isinstance(e, dict) and e.get("sha256"):
                corpus.add(e["sha256"].lower())
        print(f"corpus manifest: {len(corpus)} hashes")
    for name in files:
        p = Path(name)
        if not p.is_file():
            continue
        raw = p.read_bytes()
        if hashlib.sha256(raw).hexdigest() in corpus:
            bad.append(f"{name}: is a file from the sample-file collection")
        text = raw.decode("utf-8", "replace")
        if name.startswith("crates/") and name.endswith(".rs"):
            for m in CLOSED.finditer(text):
                bad.append(f"{name}: closed code marker {m.group(0)!r}")
        if name not in HISTORY and not name.endswith((".png", ".gz", ".jpg")):
            for m in RETIRED.finditer(text):
                bad.append(f"{name}: retired name {m.group(0)!r}")
        # A command negated with ! is exempt from `set -e`, so a check written `! grep ...` can never stop a script.
        if name.endswith(".sh") and re.search(r"^\s*set -\w*e", text, re.M):
            for n, line in enumerate(text.splitlines(), 1):
                if re.match(r"\s*! ", line):
                    bad.append(f"{name}:{n}: a negated command cannot fail a set -e script; use if ...; then exit 1; fi")
        for m in EMAIL.finditer(text):
            if not OK_EMAIL.search(m.group(0)) and name not in ("LICENSE",) and not name.endswith("/LICENSE"):
                bad.append(f"{name}: email address {m.group(0)}")
    print(f"files checked: {len(files)}")
    for name in files:
        if name.startswith("fixtures/"):
            runs = sorted(set(LONG.findall(Path(name).read_text("utf-8", "replace"))))
            if runs:
                print(f"review {name}: {len(runs)} digit runs of 9 or more, e.g. {', '.join(runs[:3])}")
    # The Proofs files this repository carries must be the pinned release's own (python/tests/test_proofs_copy.py).
    # Checked here too, so a release cannot be cut on a copy nobody compared. --strict (used for a release) fails
    # when the pinned engine is not fetched; without it the line says the copy was NOT CHECKED.
    engine, ours = Path("engines/proofs/python/quarter"), Path("python/quarter")
    shared = ["money.py", "bizdays.py", "files.py", *sorted(f"nickel/{q.name}" for q in (ours / "nickel").glob("*.py"))]
    if engine.is_dir():
        for name in shared:
            if not (engine / name).is_file() or (ours / name).read_bytes() != (engine / name).read_bytes():
                bad.append(f"python/quarter/{name}: differs from the pinned Quarter Proofs release")
        print(f"proofs copy: {len(shared)} files compared with the pinned release")
    elif "--strict" in args:
        bad.append("the pinned Quarter Proofs engine is not fetched, so the Proofs copy was not checked")
    else:
        print("proofs copy: NOT CHECKED (no pinned engine; run scripts/fetch-engines.py, and use --strict for a release)")
    for b in bad:
        print("FAIL", b)
    print("release check:", "FAILED" if bad else "passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
