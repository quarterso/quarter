#!/bin/sh
# Quarter Proofs gross to net: prove each payout equals its itemized rows, from the synthetic reconciliation report
# and Payouts report under fixtures/. Run from the repository root after `cargo build --locked`.
set -eu
export QUARTER_INGEST_BIN="${QUARTER_INGEST_BIN:-$PWD/target/debug/quarter-ingest}"
out=$(mktemp -d)
quarter="python3 -I $PWD/python/bin/quarter-money"
F=fixtures/processor/gross-to-net
# Six payouts tie, one is off by 10.00, one has no rows, and one payout's rows have no payout, so it exits 1.
if $quarter proofs gross-to-net "$F/payout-reconciliation.csv" "$F/payouts.csv" --out "$out/answers" > "$out/summary.txt"; then
  echo "gross-to-net should exit 1: one payout is off and one is not proved" >&2
  exit 1
fi
head -1 "$out/summary.txt" | grep -q '^8 payouts proved gross to net: 6 ties, 1 off, 1 not proved\.$'
grep -q '^po_GTN1Ties,USD,36153,39900,-2500,0,-1247,0,36153,0,4,ties' "$out/answers/answers.csv"
grep -q '^po_GTN3Off,USD,30012,32000,0,0,-988,0,31012,-1000,2,off' "$out/answers/answers.csv"
grep -q '^po_GTN6Yen,JPY,11568,12000,0,0,-432,0,11568,0,1,ties' "$out/answers/answers.csv"
grep -q '^po_GTN5NoPayout,.*,rows_without_a_payout,' "$out/answers/answers.csv"
# A customer name or email never reaches an output.
if grep -qi 'wrenfield\|pellmoor\|ashgrove\|brackenhill\|tidewell\|harumachi\|example' "$out/answers/answers.csv"; then
  echo "a customer name or address reached answers.csv" >&2
  exit 1
fi
test "$(wc -l < "$out/answers/receipts.jsonl" | tr -d ' ')" -eq 8
echo "gross-to-net: ok (6 ties, 1 off, 1 not proved, 1 without a payout; answers in $out/answers)"
