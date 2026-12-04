#!/bin/sh
# Quarter Files: check, read and clean a sample BAI2 statement. Run from the repository root after
# `cargo build --locked`. QUARTER_INGEST_BIN overrides the binary.
set -eu
bin=${QUARTER_INGEST_BIN:-target/debug/quarter-files}
out=$(mktemp -d)
"$bin" check fixtures/bankfiles/operating.bai > "$out/check.json"
grep -q '"bank-file"' "$out/check.json"
"$bin" read fixtures/bankfiles/operating.bai > "$out/records.jsonl"
test "$(wc -l < "$out/records.jsonl" | tr -d ' ')" -eq 4
"$bin" clean fixtures/bankfiles/operating.bai --out "$out/clean"
for f in records.csv records.jsonl report.json; do test -s "$out/clean/$f"; done
grep -q '"kind": "bank-file"' "$out/clean/report.json"
echo "quarter-files: ok (4 records; output in $out)"
