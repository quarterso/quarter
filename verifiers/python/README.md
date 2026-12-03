# A second verifier, in Python

`verify_receipt.py` checks a receipt with Python 3.9 or later and the standard library only. It was written from the format description in `crates/receipt/README.md`, to show that the description is enough to build a verifier in another language.

Present it as a format check and a reference to read, not as a hardened verifier: its Ed25519 code is about 60 lines of plain Python that no outside reviewer has examined.

## What it checks

The same things as the Rust verifier, in the same order:

1. The receipt is strict JSON with exactly the fields the format allows.
2. The key is the one you passed with `--key`, if you passed one.
3. The Ed25519 signature over the statement, following RFC 8032 section 5.1.7 with the stricter rules the Rust side uses: S below the group order, no small-order key or R, no cofactor.
4. The result hash, if you passed `--result`.
5. The inclusion proof, if the receipt has one, and the log files, if you passed `--log`.

Verification handles no secret, so the code does not need to run in constant time. It is slower than the Rust verifier.

## Run it

From this directory. The test `crates/receipt/tests/repository.rs` runs this command and compares the output.

```sh
python3 verify_receipt.py \
  --key f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7 \
  --result ../../crates/receipt/vectors/result.json \
  --log ../../crates/receipt/vectors/log \
  ../../crates/receipt/vectors/receipts/1.json
```

```json
{
  "valid": true,
  "issued_at": "2026-11-25T12:01:00.000000Z",
  "key": "f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7",
  "key_pinned": true,
  "result_checked": true,
  "proof_checked": true,
  "logged": {
    "day": "2026-11-25",
    "index": 1,
    "size": 3,
    "root": "993e16210361c19040e89f5c91c0243bf9e91ed6dd4eda4ef920cfa914377efe"
  }
}
```

It prints one line of JSON for each receipt and exits 0 only if every receipt is valid. Without `--key`, a receipt signed by any key is valid.

## How it is tested

- `test_verify_receipt.py` checks the Ed25519 code against tests 1 to 3 of RFC 8032 section 7.1, refuses every one-bit change to a signature and a key, and refuses a large S, small-order points and bad point encodings. It verifies every vector. It refuses each vector receipt after a one-bit change at any byte, a changed result, another key and a changed log.
- `crates/receipt/tests/repository.rs` runs those tests from `cargo test`. It also issues fresh receipts in Rust and checks that both verifiers give the same verdict on each of them, on a list of field changes and on a one-bit change at every byte of one of them.

Run the Python tests alone with:

```text
python3 -m unittest discover -s verifiers/python
```

## Where it differs from the Rust verifier

- It refuses a receipt written as a JSON array. The Rust reader accepts that form.
- It refuses a public key whose encoding is not the one RFC 8032 allows for the point. The Rust library may accept a few such encodings. Finding the private key for one is not feasible, so no real receipt is affected.
- It does not print the `check` name, because it has no masking.
- It reads log files with a plain `open`. It does not refuse links or pipes as the Rust code does. Point it only at files you trust to be files.
