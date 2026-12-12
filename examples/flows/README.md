# Quarter Flows example: payouts against the bank

`pipeline.toml` reads a payouts report and a bank CSV through Quarter Ingest, matches each payout to the bank, and
fails the run if a payout is missing or more than one business day late. The files in `exports/` are synthetic.

```sh
cargo build --locked
cd examples/flows
QUARTER_INGEST_BIN=../../target/debug/quarter-ingest python3 -I ../../python/bin/quarter-money flows run pipeline.toml
```

It prints one line per step and the payouts that did not land, then writes `out/payouts.csv`, `out/payouts.sqlite`
and a run record under `runs/`. Each output row names the payout's line and the bank line it matched. Here one
payout landed, one arrived two business days late and one is missing, so the run exits 1. `quarter-money flows runs .` lists
the runs and checks that each run's receipt names the one before it. Receipts are hash-chained, not signed yet.
