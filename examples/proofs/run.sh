#!/bin/sh
# Quarter Proofs: one command on two synthetic CSV files (the Flows example's exports), then check the answers.
# Run from the repository root after `cargo build --locked`.
set -eu
export QUARTER_INGEST_BIN="${QUARTER_INGEST_BIN:-$PWD/target/debug/quarter-ingest}"
out=$(mktemp -d)
quarter="python3 -I $PWD/python/bin/quarter-money"
# One payout landed, one is late and one is missing, so the command exits 1 and names the two.
if $quarter proofs payouts examples/flows/exports/payouts.csv examples/flows/exports/bank.csv --out "$out/answers" > "$out/summary.txt"; then
  echo "proofs should exit 1: one payout is late and one is missing" >&2
  exit 1
fi
head -1 "$out/summary.txt" | grep -q '^3 payouts against the bank (2026-11-02 to 2026-11-20): 1 landed, 1 late, 1 missing\.$'
grep -q 'po_1ExampleMissing 310.40 USD, expected 2026-11-04: missing' "$out/summary.txt"
grep -q '^po_1ExampleLanded,174860,USD,2026-11-02,landed,' "$out/answers/answers.csv"
test "$(wc -l < "$out/answers/receipts.jsonl" | tr -d ' ')" -eq 3
echo "proofs: ok (1 landed, 1 late, 1 missing; answers and receipts in $out/answers)"
