# Examples

One example per shipped tool. Each `run.sh` checks its own output, and CI runs them all (`run-all.sh`), so an
example here never goes stale.

| Example | What it shows |
|---|---|
| [quarter-files](quarter-files/) | Check, read and clean a bank file; every record cites its line |
| [receipts](receipts/) | Verify a signed receipt offline, in Rust and in Python |
| [pulley-exit](pulley-exit/) | Find the exports still missing before an equity platform closes |
| [pipelines](pipelines/) | One pipeline file matches payouts to a bank file, with checks, lineage and a receipt per run |
| [cent](cent/) | Money skills for Claude Code, Cursor, AGENTS.md tools and any chat |

```sh
cargo build --locked
sh examples/run-all.sh
```
