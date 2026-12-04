#!/bin/sh
# Quarter Pipelines: run the payouts-against-the-bank pipeline on the synthetic files here, then check the answers,
# the rerun bytes and the receipt chain. Run from the repository root after `cargo build --locked`.
set -eu
export QUARTER_INGEST_BIN="${QUARTER_INGEST_BIN:-$PWD/target/debug/quarter-files}"
here=$(mktemp -d)
cp -R examples/pipelines/. "$here/"
quarter="python3 -I $PWD/python/bin/quarter"
cd "$here"
$quarter flows check pipeline.toml > /dev/null
# The missing payout fails its check, so the run exits 1 with the rows named.
if $quarter flows run pipeline.toml > first.txt; then
  echo "the run should fail its payout_missing check" >&2
  exit 1
fi
grep -q 'po_1ExampleMissing missing' first.txt
grep -q '^po_1ExampleLanded,174860,USD,2026-11-02,landed,' out/payouts.csv
grep -q '^po_1ExampleLate,92015,USD,2026-11-03,late,amount,2,' out/payouts.csv
cp out/payouts.csv first.csv
$quarter flows run pipeline.toml > /dev/null || true
cmp -s first.csv out/payouts.csv
$quarter flows runs . | grep -q 'receipts chain: ok'
echo "pipelines: ok (1 landed, 1 late, 1 missing; reruns identical; receipt chain ok; output in $here)"
