#!/bin/sh
# Every example, from the repository root after `cargo build --locked`. CI runs this.
set -eu
for d in quarter-files receipts pulley-exit cent; do
  sh "examples/$d/run.sh"
done
