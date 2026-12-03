# Quarter Receipts: check a receipt without Quarter

A receipt says which key signed which result, and the hashes of the records the result rests on. `run.sh` checks
the committed test vector twice, offline, with the Rust command line and with the standard-library Python verifier.
It then shows that the same receipt checked against a different file is refused.

```sh
cargo build --locked
sh examples/receipts/run.sh
```

The format is in `crates/receipt/README.md`. What a receipt does and does not prove is in `docs/threat-model.md`.
