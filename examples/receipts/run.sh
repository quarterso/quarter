#!/bin/sh
# Quarter Receipts: verify a signed receipt offline, with the Rust CLI and with the Python verifier, against the
# committed test vectors. Run from the repository root after `cargo build --locked`.
set -eu
bin=${QUARTER_RECEIPT_BIN:-target/debug/quarter-receipt}
v=crates/receipt/vectors
key=f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7
out=$(mktemp -d)
"$bin" verify "$v/receipts/1.json" --key "$key" --result "$v/result.json" --log "$v/log" > "$out/rust.json"
grep -q '"valid": *true' "$out/rust.json"
python3 -I verifiers/python/verify_receipt.py --key "$key" --result "$v/result.json" --log "$v/log" \
  "$v/receipts/1.json" > "$out/python.json"
grep -q '"valid": *true' "$out/python.json"
# The same receipt checked against a different result must fail: its result hash no longer matches.
printf '{"payouts": 0}\n' > "$out/other-result.json"
if "$bin" verify "$v/receipts/1.json" --key "$key" --result "$out/other-result.json" > "$out/wrong.json"; then
  echo "a receipt verified against the wrong result" >&2
  exit 1
fi
echo "receipts: ok (both verifiers accept the vector; the wrong result is refused)"
