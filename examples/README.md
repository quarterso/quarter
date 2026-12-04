# Examples

One example per shipped tool. Each `run.sh` checks its own output, and CI runs them all (`run-all.sh`), so an
example here never goes stale.

| Example | What it shows |
|---|---|
| [ingest](ingest/) | Quarter Ingest: check, read and clean a bank file; every record cites its line |
| [proofs](proofs/) | Quarter Proofs: did every payout reach the bank? One command, two CSV files |
| [proofs-gross-to-net](proofs-gross-to-net/) | Quarter Proofs: does each payout equal its itemized rows (charges, refunds, disputes, fees)? |
| [receipts](receipts/) | Quarter Receipts: verify a signed receipt offline, in Rust and in Python |
| [pulley-exit](pulley-exit/) | Find the exports still missing before an equity platform closes |
| [flows](flows/) | Quarter Flows: one pipeline file matches payouts to a bank file, with checks, lineage and a receipt per run |
| [guard](guard/) | Quarter Guard: money skills for Claude Code, Cursor, AGENTS.md tools and any chat |
| [watch](watch/) | Quarter Watch: a monitor on a pipeline's outputs fires on a missing payout, then clears when it lands |

```sh
cargo build --locked
sh examples/run-all.sh
```
