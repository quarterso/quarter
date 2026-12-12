<a href="https://quarterfi.com"><img src="docs/poster.png" width="100%" alt="Quarter. AI-native finance. Open tools for money in software; every answer shows its source. Quarter Proofs, Ingest, Flows, Guard and Receipts. quarterfi.com"></a>

# Quarter

AI-native finance. Open tools for people who write money software, and every answer shows its source.

Everything here runs on your machine and reads files only. It opens no network connection, stores nothing and never moves money.

| Tool | What it does | Status |
|---|---|---|
| **Quarter Ingest** (`quarter-money ingest`) | Read, check and clean bank and payment exports (OFX, QFX, BAI2, camt.053, NACHA, bank CSV, Excel workbooks, Stripe, PayPal, Shopify, Adyen, Amazon, QuickBooks and Xero exports). Each record cites the line it came from. Serves a folder to an AI assistant over MCP. | Released from its own repository, [quarterso/ingest](https://github.com/quarterso/ingest). Works on our test files. Many public samples are still refused (see Honest limits). |
| **Quarter Guard** (`quarter-guard`) | Checks Python, JavaScript and TypeScript for money mistakes, such as money in a float, rounding with no rule or a webhook acted on before its signature is checked. No model, no network; text, JSON and SARIF output. | Released from its own repository, [quarterso/guard](https://github.com/quarterso/guard). |
| **The money skills** | Six skills that teach an AI coder to handle money correctly: minor units, business days, Stripe webhooks, Stripe and database sync, ledgers, payout reconciliation. | Works. Plain markdown, each skill citing its sources. |
| **The Quarter plugin** | Quarter Ingest and the money skills in one Claude Code plugin, plus exports for Cursor, AGENTS.md and any chat. | Installs from this repository: `/plugin marketplace add quarterso/quarter`, then `/plugin install quarter@quarter`. Not in Anthropic's directory yet. |
| **Quarter Receipts** | Ed25519 receipts over a result and the records it cites, an append-only log, and offline verifiers in Rust and Python. | Works. No independent security review yet. |
| **Quarter Proofs** (`quarter-money proofs`) | Nineteen checks, each one answer per item with the file lines it rests on: `payouts` (did every payout reach the bank?), `gross-to-net` (what is in each payout?), `webhooks` (did the app miss an event?), `recurring` (what do I pay every month, and did a price go up?), `spend` (where did the money go?), `books-bank` (do the books agree with the bank?), `ap` (did we pay a vendor twice?), `journal` (the entries for each payout), `flux` (what changed in the books this month?), `feed` (did the bank feed drop out, or post twice?), `tie-out` (does the ledger tie to the trial balance?), `anomalies` (which entries would a reviewer ask about?), `close` (is the month ready to close?), `1099` (which vendors were paid over a threshold, and who has no W-9?), `schedule` (does a prepaid, accrual or asset schedule tie to the ledger?), `payroll` (does the payroll register tie to the ledger, each part on its own?), `aging` (does the receivables aging tie to the A/R account, in total and by customer?), `ap-aging` (does the payables aging tie to the A/P account, in total and by vendor?) and `review` (what would a reviewer ask about in the trial balance before close?). Every check that reads a ledger takes `--accounts FILE`, the QuickBooks Online Account List, for the current QuickBooks Online general ledger. | Released from its own repository, [quarterso/proofs](https://github.com/quarterso/proofs). Works on synthetic files and is tested against the real reader in CI. The checks that read a ledger, a trial balance or an aging also ran on two public demo companies' real exports (QuickBooks Online and Xero US); the table is in the Proofs 0.3.18 release notes. Runs on real bank statements, processor reports and payroll registers are next. |
| **Quarter Flows** (`quarter-money flows`, v0) | One small `pipeline.toml` names the sources, steps, checks and outputs; `quarter-money flows run` reads each source once through Quarter Ingest, matches processor payouts to the bank (the Quarter Proofs match), runs the checks and writes CSV, JSON lines or SQLite, every row naming the file lines it came from, with a hash-chained receipt per run. Python 3.11 or newer, standard library only. | Works on synthetic files. Receipts are hash-chained, not signed yet. |

**Quarter Watch** (alerts beside a pipeline's runs) is released from [quarterso/watch](https://github.com/quarterso/watch) and served here as one MCP tool. Coming, not released yet: more Quarter Proofs jobs and **Quarter Data** (public data over MCP). See [ROADMAP.md](ROADMAP.md) and [EXCLUDED.md](EXCLUDED.md).

**The command is now `quarter-money`** (0.4.0). It was `quarter`. The old `quarter.pyz` still works and prints a warning; it goes away in 0.5.0. The MCP server and the plugin keep the name Quarter.

## Try it

```sh
cargo build --release -p quarter-files
target/release/quarter-ingest check fixtures/bankfiles/operating.ofx
target/release/quarter-ingest read fixtures/bankfiles/operating.ofx | head -3
target/release/quarter-ingest clean fixtures/bankfiles/operating.bai --out /tmp/operating-clean
```

`clean` writes `records.csv` (typed, money in minor units), `records.jsonl` and `report.json` (the file's kind, SHA-256, each column's type and every problem found).

An AI assistant can read one folder over MCP, and nothing outside it:

```sh
quarter-ingest mcp --root /path/to/exports
```

The plugin: `claude --plugin-dir plugins/quarter`. See [plugins/quarter/README.md](plugins/quarter/README.md).

## Use it in Claude, Cursor, VS Code

<!-- mcp-name: io.github.quarterso/quarter -->

**Claude Desktop.** Download `quarter-mcp-v<version>.mcpb` from the [latest release](https://github.com/quarterso/quarter/releases) and open it. It bundles, for your platform, the published Quarter engines (Ingest, Proofs, Guard, Receipts, Watch), each verified against `tools.lock` when the release was built and checked again before it runs; on first run it asks for the one folder Quarter may read.

**The release archive.** Unpack `quarter-v<version>-<target>.tar.gz`: `quarter-money.pyz` sits beside `tools.lock` and the verified `engines/`, so `python3 quarter-money.pyz mcp --root /path/to/exports` serves all twenty-eight tools with nothing else to set.

**Cursor** (`.cursor/mcp.json`) **or VS Code** (`.vscode/mcp.json`), pointing at the unpacked archive:

```json
{
  "mcpServers": {
    "quarter": {
      "command": "python3",
      "args": ["-I", "/path/to/quarter-v<version>-<target>/quarter-money.pyz", "mcp", "--root", "/path/to/exports"]
    }
  }
}
```

From a clone, run `python3 -I scripts/fetch-engines.py` once (it fetches this machine's pinned engines and checks each one's SHA-256 and build attestation), then use `python/bin/quarter-money` in place of `quarter-money.pyz`.

For reading files only, without the payout proofs, point at the single Rust binary instead:

```json
{
  "mcpServers": {
    "quarter-ingest": {
      "command": "quarter-ingest",
      "args": ["mcp", "--root", "/path/to/exports"]
    }
  }
}
```

Which server: use `quarter-money mcp` for all twenty-eight tools (files, payouts, gross to net, webhooks, recurring charges, spending, books against the bank, vendor payments, journal entries, flux, the bank feed, the trial balance tie-out, ledger anomalies, the month's close, the 1099 vendor list, a schedule against the ledger, the payroll register, the receivables aging against the A/R account, the payables aging against the A/P account, the trial balance review, what moved in a closed month, a bank account's statements against the books month by month, a close pack checked against itself, money code, receipts and alerts); use `quarter-ingest mcp` for the file tools only (`list_files`, `check_file`, `read_file`).

## Honest limits

- **Tested mostly on samples, not real files.** No format here has been confirmed on a real customer's export. [FORMATS.md](FORMATS.md) lists what each reader was tested on.
- **Many sample files are refused.** Of the 332 public sample files we test against, Quarter Ingest reads 133 whole: from banks, OFX 15 of 29, BAI2 8 of 23, camt.053 19 of 38, NACHA 39 of 48 and bank CSV 10 of 21 (91); from payment processors, Adyen 25 of 25, PayPal 11 of 23, Shopify 4 of 6, Amazon 1 of 6 and Stripe 1 of 1 (42). It reads none yet of the other formats in the collection, such as camt.052, camt.054, MT940, pain, IIF and QIF. Each of the other 199 is refused with its reason, 194 of them naming the line. `check` lists every problem at once. Measured with `quarter-ingest check` on 2026-12-04.
- **Books exports:** the QuickBooks and Xero readers read our own test files. Real Xero demo-company exports are refused today.
- **Your own Ingest binary is not checked.** Every `quarter-money` command runs the pinned release after checking its SHA-256. The one exception is yours to make: if you set `QUARTER_INGEST_BIN`, `quarter-money watch` and `quarter-money flows` read sources through that binary and do not check its hash. `quarter-money ingest` itself always runs the pinned release.
- **Not audits.** Receipts prove what was computed from which files. They do not prove the files are true.
- Pre-release (0.x). No independent security review. Linux and macOS for the Rust crates.

## Build and test

The Rust toolchain is pinned in `rust-toolchain.toml`. CI runs:

```sh
cargo build --locked
cargo test --workspace --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
cargo doc --locked --no-deps
cargo deny check
python3 -I verify/run_tests.py
python3 -m unittest discover -s verifiers/python
python3 -I -W error::ResourceWarning -m unittest discover -s python/tests
python3 -I scripts/validate-plugin.py plugins/quarter
sh examples/run-all.sh
```

## Where things are

| Path | What |
|---|---|
| `crates/quarter-files` | The command line tool and MCP server |
| `crates/readers` | The file readers |
| `crates/schema` | One JSON shape for a financial record, canonical bytes and masking |
| `crates/receipt` | Quarter Receipts: signing, the log and the Rust verifier |
| `verifiers/python` | A second receipt verifier, standard library only |
| `plugins/quarter` | The Claude Code plugin and the money skills |
| `verify/` | The Pulley exit check (Python 3.9 or newer, standard library only) |
| `fixtures/` | Test files Quarter wrote, with invented companies and numbers |
| `docs/threat-model.md` | What receipts and masking do and do not protect |
| `examples/` | One runnable example per tool, checked in CI |
| `scripts/` | The release check and the plugin validator |

## Community

- **Questions and ideas:** [Discussions](https://github.com/quarterso/quarter/discussions).
- **Bugs and requests:** issues. Look for **good first issue** if you want to help.
- **What is next:** [ROADMAP.md](ROADMAP.md). **What changed:** [CHANGELOG.md](CHANGELOG.md).
- **How to contribute:** [CONTRIBUTING.md](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md).
- **Examples you can run:** [examples/](examples/).

## Licence

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
