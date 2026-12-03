# receipt

A receipt is a small JSON file that says: this key signed a statement that names one result and the hashes of the records the result rests on. This crate issues receipts with Ed25519, keeps an optional append-only log of them, and verifies them offline with nothing but the public key.

## Status

Version 0.1.0, unreleased, not on crates.io. No independent security review has been done. Linux and macOS only: the crate uses Unix file permissions and does not build on Windows.

## Example: issue a receipt and verify it

The verifier below holds three things: the receipt, the answer and the issuer's public key. It needs no network and no access to the issuer's data.

```rust
use receipt::{Error, Hex, Receipt, Signer, Statement, result_sha256};
use schema::Sha256;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The issuer. A fixed seed keeps this example repeatable; a real key comes from Signer::generate.
    let signer = Signer::from_seed([7; 32]);
    let answer = json!({"verdict": "ties", "difference": {"minor": 0, "currency": "USD"}, "records": 3});
    // The hashes of the records the answer rests on, in any order.
    let inputs = [
        "aadc3001fe50e23afcbf5583f51ef15c558812073fc606cc99182ee5128d3302",
        "9e47f52fc98fcbbe1e970d8f790d525d93b168ef22055ead2a513286f6f06794",
    ]
    .into_iter()
    .map(|h| Sha256::try_from(h.to_owned()))
    .collect::<Result<Vec<_>, _>>()?;
    let statement = Statement::new(
        "payout_ties".to_owned().try_into()?,
        inputs,
        &answer,
        "0.1.0".to_owned().try_into()?,
        "2026-11-25T12:00:00.000000Z".to_owned().try_into()?,
    )?;
    let receipt = signer.sign(statement);
    let sent = String::from_utf8(receipt.canonical())?;
    let public_key = signer.key().to_string();

    // The verifier. It pins the key it expects, checks the signature, then checks the answer.
    let pinned: Hex<32> = public_key.parse()?;
    let read: Receipt = serde_json::from_str(&sent)?;
    read.verify(Some(&pinned), None)?;
    assert_eq!(result_sha256(&answer)?, read.statement.result_sha256);
    assert_eq!(read.statement.inputs().len(), 2);

    // One changed digit in the answer no longer matches the receipt.
    let changed = json!({"verdict": "ties", "difference": {"minor": 1, "currency": "USD"}, "records": 3});
    assert_ne!(result_sha256(&changed)?, read.statement.result_sha256);

    // One changed digit in the receipt breaks the signature.
    let forged: Receipt = serde_json::from_str(&sent.replace("T12:00:00", "T12:00:01"))?;
    assert!(matches!(forged.verify(Some(&pinned), None), Err(Error::Signature)));

    // A receipt signed by another key is refused when the key is pinned, and only then.
    let other = Signer::from_seed([8; 32]).sign(read.statement.clone());
    assert!(matches!(other.verify(Some(&pinned), None), Err(Error::WrongKey)));
    assert!(other.verify(None, None).is_ok());
    Ok(())
}
```

`verify` checks the signature. It does not see the answer, so compare `result_sha256` yourself, as above. Always pass the key you expect: with `None`, a receipt signed by any key verifies.

## Command line

The crate builds one program, `quarter-receipt`, with three commands: `keygen FILE` writes a new signing key that only its owner can read and prints the public key, `issue` signs a result file, and `verify` checks a receipt. Run `quarter-receipt help` for the options.

This command checks a test vector. Run it from `crates/receipt`. The test `tests/readme.rs` runs it and compares the output.

```sh
cargo run -q -- verify vectors/receipts/1.json \
  --key f04c348fd915e55b39a71fa1aad781b13a2df1e6fbf8a1a348239774b0c574b7 \
  --result vectors/result.json \
  --log vectors/log
```

```json
{
  "valid": true,
  "check": "payout_ties",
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

`verify` exits 0 for a valid receipt. For anything else it prints `{"valid": false, "error": "..."}` and exits 1.

## The receipt format

A receipt is one JSON object. Unknown fields are refused everywhere.

| Field | Type | Meaning |
|---|---|---|
| `statement` | object | What was signed. See the next table. |
| `key` | 64 lower-case hex characters | The signer's Ed25519 public key, 32 bytes, encoded as in RFC 8032. |
| `signature` | 128 lower-case hex characters | The Ed25519 signature, 64 bytes: R then S. |
| `log` | object, optional | An inclusion proof. See "The log". Absent or `null` when there is none. |

The statement:

| Field | Type | Meaning |
|---|---|---|
| `check` | 1 to 255 characters, each from `!` (0x21) to `~` (0x7E) | The name of the check that produced the result. No spaces. |
| `engine` | same as `check` | The version of the program that issued the receipt, as that program states it. |
| `inputs` | array of at most 100,000 strings, each 64 lower-case hex characters | The SHA-256 version hashes of the records the result rests on, in strictly ascending order, each once. May be empty. |
| `issued_at` | `YYYY-MM-DDTHH:MM:SS.ffffffZ`, exactly 27 characters | The time of signing in UTC, as the signer states it. It must be a real date and time in the years 0001 to 9999. No leap second. |
| `result_sha256` | 64 lower-case hex characters | The SHA-256 of the canonical bytes of the result. |

The issuer also refuses a `check` or `engine` that masking would change: six or more digits in a row, or a card number written in groups. Signed text cannot be masked later. A reader does not check this.

### Canonical bytes

Everything that is hashed or signed is JSON written one way:

- UTF-8, with no byte order mark and no space or line break between tokens.
- Object keys in ascending byte order, each once.
- Strings in double quotes. `"` is written `\"` and `\` is written `\\`. The characters U+0008, U+0009, U+000A, U+000C and U+000D are written `\b`, `\t`, `\n`, `\f` and `\r`. Any other character below U+0020 is written `\u00xx` with lower-case hex. Every other character is written as itself, including `/`, U+007F and all text outside ASCII.
- Integers in decimal with no plus sign, leading zero, fraction or exponent.
- `true`, `false` and `null`.

A result may hold only what has one spelling under these rules: integers from -(2^53 - 1) to 2^53 - 1, strings, booleans, null, arrays, and objects with ASCII keys. A fraction, an exponent, minus zero, a larger integer or a key outside ASCII is refused. A key given twice is refused when the result is read with `Strict`, as the command line reads it; a `serde_json::Value` built another way has already dropped one of the two. The JSON reader also refuses more than 127 arrays or objects inside one another. For this subset the bytes are the RFC 8785 (JCS) output. Text is not normalised: two strings that look the same but use different code points hash differently.

### The bytes that are signed

The signature is over two parts joined together, with nothing between them:

1. The 33 bytes of the ASCII text `open-finance-receipt/1 statement` followed by one line feed (0x0A).
2. The canonical bytes of the `statement` object. Its keys come out in this order: `check`, `engine`, `inputs`, `issued_at`, `result_sha256`.

For the vector `vectors/receipts/0.json` the second part is this one line, 377 bytes long. The test below checks it.

```rust
use receipt::{Receipt, result_sha256};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let vector = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/receipts/0.json"));
    let receipt: Receipt = serde_json::from_str(vector)?;
    let statement = serde_json::to_value(&receipt.statement)?.to_string();
    assert_eq!(statement.len(), 377);
    assert_eq!(
        statement,
        concat!(
            r#"{"check":"payout_ties","engine":"0.1.0","inputs":["#,
            r#""9e47f52fc98fcbbe1e970d8f790d525d93b168ef22055ead2a513286f6f06794","#,
            r#""aadc3001fe50e23afcbf5583f51ef15c558812073fc606cc99182ee5128d3302","#,
            r#""e069bd6c25622905de2d693e43a475f58199410a70547c91451499c52f119efe"],"#,
            r#""issued_at":"2026-11-25T12:00:00.000000Z","#,
            r#""result_sha256":"55a3e06b761282bf8111f3d1d121e21645c2f5606a0bf3be3f496b8554da8661"}"#,
        )
    );
    // The result hash is the SHA-256 of the canonical result, which is the whole of vectors/result.json.
    let result = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/result.json"));
    assert_eq!(result, r#"{"difference":{"currency":"USD","minor":0},"records":3,"verdict":"ties"}"#);
    let parsed: serde_json::Value = serde_json::from_str(result)?;
    assert_eq!(result_sha256(&parsed)?, receipt.statement.result_sha256);
    receipt.verify(None, None)?;
    Ok(())
}
```

### Verifying a receipt, step by step

A verifier in any language does this. Stop and refuse at the first step that fails.

1. Parse the receipt as strict JSON: UTF-8, no byte order mark, no key given twice, nothing after the value. Check every field against the tables above, and refuse unknown fields.
2. If you expect a key, compare it with `key`. Without this step the receipt only shows that somebody signed it.
3. Build the signed bytes from the parsed statement, as described above. Do not reuse the bytes of the file: the file may order its fields differently.
4. Check `signature` over those bytes under `key` with Ed25519 (RFC 8032, section 5.1.7), with three stricter rules: S is below the group order, neither the key nor R is a point of small order, and the equation is checked without multiplying by the cofactor. This is `verify_strict` in the `ed25519-dalek` crate.
5. If you hold the result, write it in canonical bytes, hash it with SHA-256 and compare with `result_sha256`.
6. If the receipt has a `log` field, check the inclusion proof as described below.

### The log

A log is optional. It is a directory with two files for each UTC day:

- `YYYY-MM-DD.leaves` holds one line for each receipt, in the order they were added: 64 lower-case hex characters and a line feed. The line is the receipt hash: the SHA-256 of the canonical bytes of an object with the receipt's `key`, `signature` and `statement`, and without `log`.
- `YYYY-MM-DD.head` holds the canonical bytes of an object with `root`, `signature` and `size`.

The lines of a day form a Merkle tree as in RFC 9162, section 2.1.1. A leaf is SHA-256 of the byte 0x00 and the 32-byte receipt hash. A node is SHA-256 of the byte 0x01, the left child and the right child. The head signature is over the 32 bytes of the ASCII text `open-finance-receipt/1 log head` followed by one line feed, joined to the canonical bytes of an object with `day`, `root` and `size`. For the vectors that object is:

```json
{"day":"2026-11-25","root":"993e16210361c19040e89f5c91c0243bf9e91ed6dd4eda4ef920cfa914377efe","size":3}
```

The `log` field of a receipt is an inclusion proof for the tree as it was when the receipt was added:

| Field | Type | Meaning |
|---|---|---|
| `index` | integer from 0 to 2^64 - 1 | The position of the receipt in its day. |
| `size` | integer from 0 to 2^64 - 1 | The number of receipts in the tree the proof is for. |
| `path` | array of strings, each 64 lower-case hex characters | The sibling hashes from the leaf up, as in RFC 9162, section 2.1.3. |
| `head_signature` | 128 lower-case hex characters | The signature of the head of that tree, by the same key as the receipt. |

To check a proof, compute the root from the receipt hash, `index`, `size` and `path` (RFC 9162, section 2.1.3.2), then check `head_signature` over the head bytes built from that root, `size` and the first ten characters of `issued_at`. With the log directory at hand, a verifier also checks that the day's lines hash to the signed head, that the receipt hash is among them, and that the first `size` lines still give the root the proof was signed over.

Limits of the log:

- The head is signed with the same key as the receipts. The log shows that nobody without the key edited, removed or reordered a day's receipts. It does not stop the key holder from writing a day again and signing a new head.
- There is no outside witness and no consistency proof between two heads. A receipt that carries a proof does pin the lines before it: a log that changed them is refused for that receipt.
- A day takes at most 2^20 receipts. A receipt dated after today is refused. Once a later day has a file, earlier days take no new receipts.

## Test vectors

`vectors/` holds a full worked case. Every value in it is made up. The test `the_vectors_are_reproduced_byte_for_byte_from_the_seed_and_the_inputs` builds every file again from the seed and the inputs and compares the bytes, which works because Ed25519 signatures are deterministic.

| File | What it is |
|---|---|
| `test-seed` | The signing seed of the test key, 32 bytes in hex. It is public on purpose. Never sign anything real with it. |
| `key.pub` | The public key of that test seed. |
| `result.json` | The result every vector receipt is for, already in canonical bytes. |
| `inputs` | 144 version hashes of made-up records, one per line. Receipt `n` cites lines `3n + 1` to `3n + 3`, sorted. |
| `receipts/0.json`, `1.json`, `2.json` | Three receipts in canonical bytes, issued one minute apart and added to one log. Their proofs are for trees of 1, 2 and 3 receipts. |
| `log/2026-11-25.leaves`, `log/2026-11-25.head` | The log after the three receipts were added. |

A second verifier should accept all three receipts with the key, the result and the log, and should refuse each of them after a change to any one byte.

## What you can rely on

Each line names the test that checks it, in `tests/receipt.rs` unless another file is named.

- A valid receipt was signed by the holder of `key` over exactly this statement. Flip one bit in any byte of a vector receipt and it no longer verifies: `every_one_byte_change_to_a_receipt_fails`.
- The order of fields in the file does not matter, and the order of `inputs` is fixed: `reordered_inputs_fail_and_reordered_fields_still_verify`.
- A pinned key refuses every other signer: `a_receipt_under_another_key_fails`.
- A result with more than one spelling is refused when a receipt is issued: `results_must_hash_exactly_and_match_their_receipt`.
- An edited, shortened, reordered or re-signed log is refused: `log_tampering_is_detected_and_refused_by_the_next_append`.
- A log file that is a pipe, a link to a device or over its size limit is refused without being read whole or waited on: `a_hostile_log_is_refused_without_reading_it_whole_or_waiting_on_it`.
- A link planted in the log directory is never written through: `planted_links_in_the_log_are_never_written_through`.
- A signing key file that others can read or write is refused: `keys_are_owner_only_never_overwritten_and_refused_when_others_can_read_or_write`.
- The Python verifier in `verifiers/python` agrees with this crate on every vector, on fresh receipts and on a one-bit change at every byte of one of them: `tests/repository.rs`, which runs only inside the repository.

## What it does not do

- It does not show that the inputs were true, complete or the right ones. The receipt cites hashes. It does not hold the records.
- It does not show that the result was worked out correctly from the inputs. It shows that the signer said so.
- It does not show when the receipt was made. `issued_at` is the signer's word.
- It does not tell you whose key it is. Getting the right public key, and learning that a key was withdrawn, is up to you. The format has no expiry and no revocation.
- It does not hide anything. A receipt and a log are plain text.
- It does not protect the signing key beyond file permissions. There is no hardware key support.

The full notes are in `docs/threat-model.md` at the root of the repository.

## License

Apache License 2.0. See `LICENSE` and `NOTICE`.
