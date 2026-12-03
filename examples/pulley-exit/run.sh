#!/bin/sh
# Pulley exit check on a synthetic export folder with gaps. Standard library Python only; no build needed.
set -eu
out=$(mktemp -d)
python3 -I verify/tests/pulley_build.py "$out/exports"
if python3 -I verify/pulley_exit.py "$out/exports" --out "$out/report"; then
  echo "the sample folder has missing exports, so the check should exit 1" >&2
  exit 1
fi
test -s "$out/report/report.json"
grep -q MISSING "$out/report/report.txt"
echo "pulley-exit: ok (missing exports found; report in $out/report)"
