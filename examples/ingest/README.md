# Quarter Ingest: read, check and clean a bank file

`run.sh` takes the sample BAI2 statement in `fixtures/bankfiles/operating.bai` through the three commands:

1. `quarter-ingest check` says what the file is and lists every problem at once.
2. `quarter-ingest read` prints its 4 records as JSON lines, each citing the line it came from.
3. `quarter-ingest clean --out DIR` writes `records.csv` (typed, money in minor units), `records.jsonl` and
   `report.json` (the file's kind, SHA-256, each column's type and what `check` found).

```sh
cargo build --locked
sh examples/ingest/run.sh
```

Try it on your own export: `target/debug/quarter-ingest clean your-statement.bai --out cleaned`.
