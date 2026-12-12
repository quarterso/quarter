# Roadmap

What we plan to build in the open, in order. Dates are targets, not promises; each item ships with tests, docs and an
example, and is listed in CHANGELOG.md when it lands. Ideas and votes are welcome in Discussions.

| When | What | Status |
|---|---|---|
| Now | Quarter Ingest (read, check, clean), the Quarter Guard money skills, the Quarter plugin, Quarter Receipts, the Pulley exit check | Released, 0.1.0 |
| December 2026 | **Quarter Flows v0**: one small `pipeline.toml` (sources, steps, checks, outputs), run with `quarter-money flows run`, with lineage and a receipt per run | In this repository (v0); MCP tool and plugin skill next |
| December 2026 | **Quarter Proofs** `quarter-money proofs payouts`, and binaries for macOS and Linux on each release | Released, 0.2.0 |
| December 2026 | **Quarter Proofs**, more jobs: webhook gaps, gross to net per payout, recurring charges, spend, books against bank, payables, journal entries, flux | Released from [quarterso/proofs](https://github.com/quarterso/proofs) |
| Next | **Quarter Proofs**: flux with top movers, bank feed gaps and duplicate entries | Built, not released yet |
| Next | **Quarter Proofs**: ledger to trial balance tie-out with each difference explained | Planned |
| December 2026 | Signed receipts for every local tool: a key made on first run, so anyone can check your results | Planned |
| December 2026 | Quarter Guard measured: an evaluation that shows which skills change an AI coder's money code, and cuts the ones that do not | Planned |
| Later | More bank formats (camt.052 and camt.054 when people ask), Quarter Flows as an MCP tool and in the plugin, a desktop app | Ideas |

Not in this repository: hosted runs, alerts and team features. See EXCLUDED.md.
