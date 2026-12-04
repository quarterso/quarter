#!/bin/sh
# Every example, from the repository root after `cargo build --locked`. CI runs this.
set -eu
for d in ingest receipts pulley-exit guard flows proofs proofs-gross-to-net; do
  sh "examples/$d/run.sh"
done
