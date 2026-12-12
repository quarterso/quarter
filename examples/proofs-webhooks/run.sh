#!/bin/sh
# Quarter Proofs webhooks: one command on the synthetic event export and processed-event log, then check the answers.
# Run from the repository root after `cargo build --locked`.
set -eu
export QUARTER_INGEST_BIN="${QUARTER_INGEST_BIN:-$PWD/target/debug/quarter-ingest}"
out=$(mktemp -d)
quarter="python3 -I $PWD/python/bin/quarter-money"
events=fixtures/events/stripe-events.jsonl
log=fixtures/events/processed-events.csv
# Not every event was processed once and in order, so the command exits 1 and names the ones that need a look.
if $quarter proofs webhooks "$events" "$log" --out "$out/answers" > "$out/summary.txt"; then
  echo "proofs webhooks should exit 1: some events are missed, duplicated, out of order or unknown" >&2
  exit 1
fi
head -1 "$out/summary.txt" | grep -q '^19 events against the processed-event log (as of 2026-11-30T12:00:05Z): 7 processed, 1 pending, 2 missed, 1 at risk, 1 duplicate, 2 out of order, 2 unknown, 3 not proved\.$'
grep -q 'evt_1QaA03 invoice.paid, created 2026-11-03T08:00:00Z: at risk' "$out/summary.txt"
grep -q 'evt_1QaA05 customer.subscription.updated, created 2026-11-12T15:00:00Z: out of order' "$out/summary.txt"
test "$(wc -l < "$out/answers/receipts.jsonl" | tr -d ' ')" -eq 19
# A customer email sits in the export payload and in a log note; it must never reach an answer or a receipt.
if grep -rq 'rosalind@example.com' "$out/answers"; then
  echo "an event payload leaked into the answers" >&2
  exit 1
fi
echo "proofs webhooks: ok (19 answers, no payload written; answers and receipts in $out/answers)"
