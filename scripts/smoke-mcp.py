#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Smoke-test a packaged `quarter-money mcp` as a user would start it: over stdio, one tool per engine.

    python3 -I scripts/smoke-mcp.py --engines ENGINES -- COMMAND...

COMMAND starts the server for one folder, with {root} where the folder goes, for example
`python3 -I dist/quarter-money.pyz mcp --root {root}` (the release archive) or
`python3 -I bundle/server/quarter/__main__.py mcp --root {root}` (the unpacked .mcpb). ENGINES is the engines folder
that package ships; the sample files come from the engines' own published examples, so nothing here is invented.

It sends initialize, checks tools/list names all twenty-eight tools, then calls read_file (ingest), proofs_payouts (proofs),
guard_check (guard), receipts_verify (receipts) and watch_alerts (watch). Every call must answer without isError.
It prints one line per call and exits 0 only when all pass. Standard library only; no network.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOOLS = {
    "list_files",
    "check_file",
    "read_file",
    "proofs_payouts",
    "proofs_gross_to_net",
    "proofs_webhooks",
    "proofs_recurring",
    "proofs_spend",
    "proofs_books_bank",
    "proofs_ap",
    "proofs_journal",
    "proofs_flux",
    "proofs_feed",
    "proofs_tie_out",
    "proofs_anomalies",
    "proofs_close",
    "proofs_1099",
    "proofs_schedule",
    "proofs_payroll",
    "proofs_aging",
    "proofs_ap_aging",
    "proofs_review",
    "proofs_after_close",
    "proofs_cash",
    "proofs_verify_pack",
    "guard_check",
    "receipts_verify",
    "watch_alerts",
}
VECTOR_KEY = "f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7"


def sample_folder(engines: Path, into: Path) -> Path:
    """The files each engine's own release ships as examples, plus the receipt test vectors and a watch run."""
    proofs_ex = engines / "proofs/examples"
    shutil.copy(proofs_ex / "proofs/exports/payouts.csv", into / "payouts.csv")
    shutil.copy(proofs_ex / "proofs/exports/bank.csv", into / "bank.csv")
    (into / "code").mkdir()
    shutil.copy(
        engines / "guard/examples/stripe-payout/payout.py", into / "code/payout.py"
    )
    vectors = ROOT / "crates/receipt/vectors"
    (into / "r").mkdir()
    shutil.copy(vectors / "receipts/1.json", into / "r/1.json")
    shutil.copy(vectors / "result.json", into / "r/result.json")
    shutil.copytree(vectors / "log", into / "r/log")
    watch = into / "watch"
    shutil.copytree(ROOT / "python/tests/fixtures/watch", watch)
    (watch / "exports").mkdir(exist_ok=True)
    (watch / "out").mkdir(exist_ok=True)
    env = {
        "QUARTER_INGEST_BIN": str(engines / "ingest/quarter-ingest"),
        "PATH": "/usr/bin:/bin",
    }
    for bank, at in [
        ("bank-missing.csv", "2026-11-09T06:00:00Z"),
        ("bank-all.csv", "2026-11-10T06:00:00Z"),
    ]:
        shutil.copy(watch / bank, watch / "exports/bank.csv")
        subprocess.run(
            [
                sys.executable,
                "-I",
                str(engines / "watch/quarter-watch.pyz"),
                "run",
                "pipeline.toml",
                "--at",
                at,
            ],
            cwd=watch,
            env=env,
            capture_output=True,
            text=True,
            check=True,
        )
    return into


def main(argv: list[str]) -> int:
    if "--" not in argv or argv[:1] != ["--engines"]:
        print(__doc__, file=sys.stderr)
        return 2
    engines = Path(argv[1]).resolve()
    command = argv[argv.index("--") + 1 :]
    calls = [
        ("read_file", {"path": "bank.csv"}),
        ("proofs_payouts", {"payouts": "payouts.csv", "bank": "bank.csv"}),
        ("guard_check", {"paths": ["code/payout.py"]}),
        (
            "receipts_verify",
            {
                "receipt": "r/1.json",
                "result": "r/result.json",
                "log": "r/log",
                "key": VECTOR_KEY,
            },
        ),
        ("watch_alerts", {"folder": "watch"}),
    ]
    with tempfile.TemporaryDirectory() as tmp:
        root = sample_folder(engines, Path(tmp).resolve())
        cmd = [part.replace("{root}", str(root)) for part in command]
        proc = subprocess.Popen(
            cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1
        )
        failed = 0

        def ask(msg_id, method, params):
            proc.stdin.write(
                json.dumps(
                    {"jsonrpc": "2.0", "id": msg_id, "method": method, "params": params}
                )
                + "\n"
            )
            line = proc.stdout.readline()
            if not line:
                raise SystemExit(f"smoke-mcp: the server stopped (exit {proc.poll()})")
            return json.loads(line)

        try:
            init = ask(0, "initialize", {"protocolVersion": "2025-06-18"})
            print(f"initialize: {init['result']['serverInfo']}")
            proc.stdin.write(
                json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"})
                + "\n"
            )
            names = {t["name"] for t in ask(1, "tools/list", {})["result"]["tools"]}
            ok = names == TOOLS
            failed += not ok
            print(
                f"tools/list: {len(names)} tools {'ok' if ok else 'WRONG: ' + str(sorted(names ^ TOOLS))}"
            )
            for i, (name, args) in enumerate(calls, start=2):
                res = ask(i, "tools/call", {"name": name, "arguments": args}).get(
                    "result", {}
                )
                bad = res.get("isError", True)
                failed += bad
                text = res.get("content", [{}])[0].get("text", "")
                print(
                    f"{name}: {'ERROR ' + text[:200] if bad else 'ok ' + text[:120].replace(chr(10), ' ')}"
                )
        finally:
            proc.stdin.close()
            proc.wait(timeout=30)
    print(
        "smoke-mcp: all engines answered"
        if not failed
        else f"smoke-mcp: {failed} failure(s)"
    )
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
