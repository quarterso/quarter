# Quarter Proofs: gross to net

Does each payout equal the itemized rows that make it up? This runs `quarter-money proofs gross-to-net` on two synthetic
files under [`fixtures/processor/gross-to-net`](../../fixtures/processor/gross-to-net): the processor's itemized
payout reconciliation report and its Payouts report.

```sh
cargo build --locked
sh examples/proofs-gross-to-net/run.sh
```

For every payout, the command sorts its rows into five buckets (charges, refunds, disputes, fees, other), adds them
up, and compares the total to what the Payouts report says reached the bank:

- six payouts **tie**, including a yen payout (zero-decimal), a full dispute with its fee, a balance adjustment, a
  negative payout (a debit from the bank) and a dispute won back (the dispute and its reversal net to zero);
- one is **off** by 10.00, with its rows' file lines named;
- one is **not proved**: the reconciliation report has no rows for it;
- one payout's rows have **no payout** in the Payouts report, so they are listed apart, never dropped.

The command exits 1 (a payout needs a look), writes `answers.csv`, `answers.json` and a hash-chained
`receipts.jsonl`, and never writes a customer name, email or description into any output.
