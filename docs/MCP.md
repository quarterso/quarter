<!-- SPDX-License-Identifier: Apache-2.0 -->
# The quarter MCP server

One read-only front door to every Quarter engine, over stdio:

    quarter-money mcp --root FOLDER

One JSON-RPC 2.0 message a line (protocol `2025-06-18`). Every tool is read only, confined to the folder, opens no
network at runtime, and masks the text it returns (card numbers, grouped account numbers, runs of six or more digits,
and e-mail local parts keep at most their last four or their domain). Each tool answers the same as the matching
command line, byte for byte in its answer fields.

| Tool | Job | Engine (pinned by tools.lock) |
|---|---|---|
| `list_files` | what is in this folder | ingest 0.3.12 (`quarter-ingest mcp`, proxied) |
| `check_file` | what a file is and every problem | ingest 0.3.12 |
| `read_file` | records, each citing its line, with a head of the file's warnings | ingest 0.3.12 |
| `proofs_payouts` | did every payout reach the bank | proofs 0.3.21 (`quarter-proofs payouts`) |
| `proofs_gross_to_net` | what makes up each payout | proofs 0.3.21 (`quarter-proofs gross-to-net`) |
| `proofs_webhooks` | missed or double-processed events | proofs 0.3.21 (`quarter-proofs webhooks`) |
| `proofs_recurring` | recurring charges, price rises, duplicates, fees | proofs 0.3.21 (`quarter-proofs recurring`) |
| `proofs_spend` | where the money went, by your own rules | proofs 0.3.21 (`quarter-proofs spend`) |
| `proofs_books_bank` | do the books agree with the bank | proofs 0.3.21 (`quarter-proofs books-bank`) |
| `proofs_ap` | a vendor paid twice, or into a new account | proofs 0.3.21 (`quarter-proofs ap`) |
| `proofs_journal` | journal entries for payouts that tie | proofs 0.3.21 (`quarter-proofs journal`) |
| `proofs_flux` | what changed in the books this month | proofs 0.3.21 (`quarter-proofs flux`) |
| `proofs_feed` | a bank feed gap, or entries posted twice | proofs 0.3.21 (`quarter-proofs feed`) |
| `proofs_tie_out` | does the ledger tie to the trial balance | proofs 0.3.21 (`quarter-proofs tie-out`) |
| `proofs_anomalies` | ledger entries a reviewer would ask about | proofs 0.3.21 (`quarter-proofs anomalies`) |
| `proofs_close` | is the month ready to close | proofs 0.3.21 (`quarter-proofs close`) |
| `proofs_1099` | vendors paid over a threshold, and who has no W-9 | proofs 0.3.21 (`quarter-proofs 1099`) |
| `proofs_schedule` | does a schedule you keep tie to the ledger | proofs 0.3.21 (`quarter-proofs schedule`) |
| `proofs_payroll` | does the payroll register tie to the ledger | proofs 0.3.21 (`quarter-proofs payroll`) |
| `proofs_aging` | does the receivables aging tie to the A/R account | proofs 0.3.21 (`quarter-proofs aging`) |
| `proofs_ap_aging` | does the payables aging tie to the A/P account | proofs 0.3.21 (`quarter-proofs ap-aging`) |
| `proofs_review` | what a reviewer would ask about in the trial balance | proofs 0.3.21 (`quarter-proofs review`) |
| `proofs_after_close` | what moved in a closed month after close (two trial balances of one day, same basis) | proofs 0.3.21 (`quarter-proofs after-close`) |
| `proofs_cash` | Reconciles one bank account's statements to the books, month by month, for your proof of cash: each month, fiscal year and the trailing 12 months, and the tax return figures you type in. Every figure cites its lines. | proofs 0.3.21 (`quarter-proofs cash`) |
| `proofs_verify_pack` | is this close pack what was written | proofs 0.3.21 (`quarter-proofs verify-pack`) |
| `guard_check` | money mistakes in code | guard 0.3.3 (`quarter-guard check`) |
| `receipts_verify` | is the receipt chain intact | receipts 0.3.2 (`quarter-receipt verify`) |
| `watch_alerts` | what is firing now | watch 0.3.2 (`quarter-watch alerts`) |

Every proofs tool that reads a general ledger (`proofs_books_bank`, `proofs_feed`, `proofs_tie_out`, `proofs_close`,
`proofs_flux`, `proofs_anomalies`, `proofs_1099`, `proofs_schedule`, `proofs_payroll`, `proofs_aging`,
`proofs_ap_aging` and `proofs_cash`) takes an optional `accounts`: the QuickBooks Online Account List export, inside the folder, passed
to the engine as `--accounts`. QuickBooks Online's current general ledger (with a Distribution account column) is read
with it; without it, that ledger is refused in Quarter Ingest's own words, naming the export to run.

The file tools are proxied to the ingest binary's own MCP server, so their answers, confinement and masking are the
engine's own. The proofs tools run the proofs release into a throwaway folder and return the summary and the
answers; nothing is written in the shared folder. `guard_check`, `receipts_verify` and `watch_alerts` run their
release binaries and return the output. Every answer is masked.

`read_file` returns a `head` beside the records, passed through as the engine wrote it. It holds the file's warnings:
one-sided transactions (the other side is not in the file), merged transactions (the file does not show which lines
belong together), and accounts whose opening balance or totals the file does not state. For a bank file it also lists
the statements: each one's account number masked to its last four digits, its currency, opening and closing balances,
and the dates it covers.

## Engines: pinned, fetched and verified

`tools.lock` at the repository root pins each engine to a published release: repo, tag, the release-asset SHA-256 for
every target, the extracted-entry SHA-256, and the attestation signer workflow. `scripts/fetch-engines.py` downloads
the asset for this machine, checks its SHA-256 against the lock and runs `gh attestation verify --repo quarterso/<tool>
--signer-workflow quarterso/<tool>/.github/workflows/release.yml`, then unpacks it into `engines/` and re-checks the
extracted entry's SHA-256. It fails closed on any mismatch, and runs at install or build time with network, never at
MCP runtime. `scripts/verify-toolslock.py` re-checks the lock and the downloaded archives.

**Fail closed at runtime.** Before the server runs an engine it recomputes that engine's SHA-256 (a binary or pyz
file, or a tree digest of the proofs package) and compares it to `tools.lock`. On a mismatch the tool refuses rather
than answer, so a swapped or wrong-version engine never produces an answer.

The plugin, the `.mcpb` bundle (`plugins/quarter/mcpb/manifest.json`) and the slash commands
(`plugins/quarter/commands/`) all run this one server. Client config and the engine-fetch decision are in
`plugins/quarter/mcpb/CONFIG.md`.

## Not done yet

- **flows is pinned but not wired.** `tools.lock` pins flows 0.3.2 for the bundle, but no MCP tool calls it, so
  `fetch-engines.py` does not fetch it for this server.
- **Plan section 3 plain-language job skills are not added.** The six Quarter Guard coding skills stay; the five slash
  commands (plan section 4) are added. Section 4 lists no command for `recurring`, so none was added; the tool is
  reachable directly and through the `.mcpb` manifest.
- **The `.mcpb` fetches engines at install rather than bundling them.** See `CONFIG.md` for why.
