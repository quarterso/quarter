# Quarter Proofs: did every payout reach the bank?

Export your processor's Payouts report and your bank statement as CSV, then:

```sh
quarter-money proofs payouts payouts.csv bank.csv
```

Every payout gets one answer: landed, late (with how many business days), short, over, missing, failed, or not
proved yet when the bank file ends before the payout could arrive. The answers, each citing the lines in both files,
go to `answers.csv` in a new folder next to the bank file, with hash-chained receipts. Nothing is written over an
input, and nothing leaves your machine. Exit 0 when every payout due landed on time, 1 when any needs a look, 2 when
a file cannot be read.

`run.sh` runs it on the synthetic files in `../flows/exports/`: one payout landed, one is late and one is missing.
