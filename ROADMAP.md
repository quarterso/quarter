# Roadmap

What we plan to build in the open, in order. Dates are targets, not promises; each item ships with tests, docs and an
example, and is listed in CHANGELOG.md when it lands. Ideas and votes are welcome in Discussions.

| When | What | Status |
|---|---|---|
| Now | Quarter Files (read, check, clean), Cent, the Quarter plugin, Quarter Receipts, the Pulley exit check | Released, 0.1.0 |
| December 2026 | **Quarter Pipelines v0**: one small `pipeline.toml` (sources, steps, checks, outputs), run with `quarter run`, with lineage and a receipt per run | In this repository (v0); MCP tool and plugin skill next |
| December 2026 | Quarter Files binaries for macOS and Linux on each release | Next |
| December 2026 | **Nickel**: payouts against your bank file (in, through Pipelines), Stripe against your app's accounts, gross to net per payout, webhook gaps | Planned |
| December 2026 | Signed receipts for every local tool: a key made on first run, so anyone can check your results | Planned |
| December 2026 | Cent measured: an evaluation that shows which skills change an AI coder's money code, and cuts the ones that do not | Planned |
| Later | More bank formats (camt.052 and camt.054 when people ask), Quarter Pipelines as an MCP tool and in the plugin, a desktop app | Ideas |

Not in this repository: hosted runs, alerts and team features. See EXCLUDED.md.
