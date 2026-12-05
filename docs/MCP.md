<!-- SPDX-License-Identifier: Apache-2.0 -->
# The quarter MCP server

One read-only front door to every Quarter engine, over stdio:

    quarter mcp --root FOLDER

One JSON-RPC 2.0 message a line (protocol `2025-06-18`). Every tool is read only, confined to the folder, opens no
network, and masks the text it returns (card numbers, grouped account numbers, runs of six or more digits, and
e-mail local parts keep at most their last four or their domain). Each tool answers the same as the matching command
line, byte for byte in its answer fields.

| Tool | Job | Engine | State |
|---|---|---|---|
| `list_files` | what is in this folder | ingest | wired (proxies `quarter-ingest mcp`) |
| `check_file` | what a file is and every problem | ingest | wired |
| `read_file` | records, each citing its line | ingest | wired |
| `proofs_payouts` | did every payout reach the bank | proofs | wired (`quarter proofs payouts`) |
| `receipts_verify` | is the receipt chain intact | receipts | wired (`quarter-receipt verify`) |
| `proofs_gross_to_net` | what makes up each payout | proofs | advertised; engine not bundled yet |
| `proofs_webhooks` | missed or double-processed events | proofs | advertised; engine not bundled yet |
| `guard_check` | money mistakes in code | guard | advertised; engine not bundled yet |
| `watch_alerts` | what is firing now | watch | advertised; engine not bundled yet |

The file tools are proxied to the ingest binary's own MCP server, so their answers, confinement and masking are the
engine's own. `proofs_payouts` runs the proofs command into a throwaway folder and returns the summary and
`answers.csv`; nothing is written in the shared folder. `receipts_verify` runs the receipt binary.

The engines are pinned by `tools.lock` at the repository root. The plugin, the `.mcpb` bundle
(`plugins/quarter/mcpb/manifest.json`) and the slash commands (`plugins/quarter/commands/`) all run this one server.
Client config snippets are in `plugins/quarter/mcpb/CONFIG.md`.

## Not done yet

- **Four tools are advertised but their engines are not in this bundle.** `proofs_gross_to_net`, `proofs_webhooks`,
  `guard_check` and `watch_alerts` are listed by `tools/list` with `readOnlyHint` so the front door is complete, but a
  call returns a plain "not in this bundle yet" answer. They wire to real engines as those ship (gross-to-net and
  webhooks with the next proofs release; guard with F4; watch with F5). `guard` exists as an unmerged crate in another
  lane's worktree; it was not pulled in here.
- **`tools.lock` SHA-256 and attestation are not verified against the released tags.** This bundle was built with no
  network, so the released 0.3.2 archives were not fetched. `archive_sha256` is empty and `attestation.verified` is
  false. `scripts/verify-toolslock.py` fills and checks them (`gh attestation verify --repo quarterso/<tool>`) when run
  online. The engines built and tested here are the hub's current 0.3.0, not the pinned 0.3.2.
- **Job skills (plan section 3) are not added.** The six Quarter Guard coding skills stay. The five slash commands
  (plan section 4) are added; the plain-language job skills are left for a follow-up.
- **Editor config snippets are a starting point.** Lane D owns the final Codex, Cursor, VS Code, Windsurf and Zed
  exports; `CONFIG.md` here is a convenience copy.
