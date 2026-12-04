# Threat notes

These notes say what the two crates protect, what they do not, and where a careful user can still go wrong. They describe the code at this commit. No independent security review has been done.

## 1. What a receipt shows

A receipt that verifies shows three things.

1. The holder of the private key for `key` signed exactly this statement: the check name, the engine version text, the set of input hashes, the issue time text and the result hash.
2. If you hold the result and its canonical bytes hash to `result_sha256`, the result is the one the statement names, digit for digit.
3. If the receipt carries a log proof, the receipt was in a log of `size` receipts for that day whose head the same key signed.

If you pinned the key, you also know which key signed. If you did not, you know only that some key did.

## 2. What a receipt does not show

- **That the inputs were true.** The statement cites SHA-256 hashes of records. It does not hold the records, and a hash says nothing about whether a record matched the world.
- **That the inputs were complete or the right ones.** The signer chose which hashes to cite. A record left out leaves no trace.
- **That the result follows from the inputs.** Nothing in the receipt lets you redo the work. It records that the signer stated this result for these inputs.
- **When it was made.** `issued_at` is text the signer wrote. A signer can write any past time. The log refuses a future day when a receipt is appended, and that is a check on the signer's own clock, not a proof to others.
- **Who holds the key.** The format has no names, no certificates, no expiry and no revocation. You need your own way to get the right public key and to learn that a key was withdrawn.
- **That it is the only receipt.** A signer can sign two receipts for the same check and inputs with different results. Each verifies on its own.
- **That it was meant for you.** A statement names no audience and carries no nonce. Anyone who holds a receipt can show it again, at any time.
- **Anything in confidence.** A receipt and a log are plain text. The check name, the times and the hashes are readable by anyone who holds them.

## 3. Keys

What the code does:

- A signing key is a 32-byte Ed25519 seed, kept in a file as 64 lower-case hex characters and a line feed.
- `Signer::generate` makes the seed with the `rand` crate's `random`, creates the file with mode 0600 and refuses to overwrite a file that exists.
- `Signer::open` refuses a file that is a symbolic link or not a regular file, a file that its group or others can read or write, and on macOS a file with an access control list. On macOS it runs `/bin/ls` to see the list, because the standard library cannot.
- The command line program never prints a seed.

What the code does not do, and what is expected of whoever runs it:

- The seed sits in the file and in process memory unencrypted. There is no passphrase and no support for a hardware key or a key service. Anyone who can read the file as its owner, or as root, can sign.
- `Signer::open` opens the path twice, once to check write permissions and once to check read permissions and read. A file swapped between the two is checked only by the second.
- `Signer::from_seed` takes raw seed bytes. Where those bytes come from and where they go afterwards is the caller's concern.
- Rotation, expiry and revocation are outside the format. If you rotate keys, publish which key was valid when, through a channel your verifiers already trust.
- If a seed leaks, treat every receipt under that key as unproven, old ones too, because the thief can write any `issued_at`. A log head that you copied somewhere the thief cannot reach still pins the receipts that were in the log at that time.
- Back up a seed with the same care as the seed. Keep it out of logs, tickets and chat.
- The seed in `crates/receipt/vectors/test-seed` is public. Never use it.

For verifiers:

- Pin the key. `Receipt::verify(None, ..)` and `quarter-receipt verify` without `--key` accept a receipt signed by any key. The program's output says `"key_pinned": false` in that case.
- Get the public key from a source you trust for other reasons. A key that arrives next to the receipt proves nothing.

## 4. The signature check

- The check is Ed25519 with `verify_strict` from `ed25519-dalek`: S below the group order, the key and R not of small order, no cofactor. Refusing a large S closes the known way to turn a valid signature into a second valid one.
- The signed message starts with a prefix that names what is signed, `open-finance-receipt/1 statement` or `open-finance-receipt/1 log head`, each ending in a line feed. A signature over a log head cannot be passed off as a signature over a statement.
- The verifier builds the signed bytes again from the parsed statement. It never trusts the byte layout of the file.
- A known looseness: the Rust reader also accepts a receipt, a statement or a log proof written as a JSON array of its fields in declaration order, because that is how `serde` reads a struct. Such a receipt carries the same data and the same signature, so nothing false is accepted. It does mean two spellings of one receipt. A verifier in another language should refuse the array form. The Python verifier does.

## 5. The log

- The head of each day is signed with the same key that signs receipts. Someone without the key cannot edit, remove, reorder or add receipts without failing the check against the log.
- The key holder can write a day again and sign a new head. Nothing in this repository watches for that. There is no outside witness and no consistency proof between heads.
- A receipt that carries a proof pins the lines of its day up to its own tree size. If a later copy of the log changed those lines, that receipt fails against it.
- Log files are opened without following links, and files over the size limit, pipes and devices are refused. The directory itself is trusted: point the log at a directory that only the signer can write.

## 6. Masking

Masking is `schema::mask`. It hides two patterns in text. It is not a detector of personal data, and passing text through it does not make the text safe to publish.

Where these crates apply it:

- `quarter-receipt verify` masks the `check` name it prints, and the program masks its own error messages.
- `Statement::new` refuses a `check` or `engine` name that masking would change, because signed text cannot be masked later.
- Nothing else is masked for you. A result, a record id and a file path pass through as given.

Rule 1, long digit runs:

- Every run of six or more numeric characters, with nothing between them, becomes `****` followed by the last four characters of the run.
- A numeric character is any character Unicode classes as a number: ASCII digits, digits of other scripts, and also fractions, superscripts and Roman numeral characters.
- A run of five or fewer is left as it is.

Rule 2, card numbers written in groups. A stretch of text is masked as one card number, to `****` and its last four digits, only when all of this holds:

- It uses the ASCII digits `0` to `9`.
- It starts where the character before is not a digit, and it is not inside a word: no ASCII letter or underscore comes before it without a space or other punctuation in between. Hyphens and digits do not end a word.
- The first group has exactly four digits. It starts with 3, 4, 5 or 6, or lies between 2221 and 2720.
- The groups are joined by one ASCII space each, or by one ASCII hyphen each. It is the same character throughout.
- Each later group has 1 to 6 digits. Every group but the first and last has at least 3. The last has at least 2.
- There are 12 to 19 digits in all, and they pass the Luhn check.
- No group is followed directly by an ASCII letter or an underscore, and a number joined by hyphens is not followed by a hyphen and then a letter or an underscore.
- A group that is followed directly by another ASCII punctuation mark and then a digit, such as an expiry `12/28`, an amount `49.99` or a date, is not counted as part of the card.

When several lengths fit, the longest one that passes is taken.

What is joined and what is not:

| Between the groups | Joined as one card |
|---|---|
| One ASCII space (U+0020) | Yes |
| One ASCII hyphen (U+002D) | Yes |
| Two or more spaces or hyphens | No |
| A mix of spaces and hyphens in one number | No |
| A dot, a slash, a comma, an underscore | No |
| A tab or a line break | No |
| A no-break space (U+00A0) or any other Unicode space | No |
| An en dash (U+2013) or any other Unicode dash | No |

When the groups are not joined, each group is a short run and stays visible. A 16-digit card written `4111.1111.1111.1111` is shown in full.

Other stated limits, each checked by a doctest in `crates/schema/README.md`:

- A grouped number that fails the Luhn check is shown in full. One mistyped digit is enough.
- A grouped card whose first group is not four digits, or that starts with 0, 1, 7, 8 or 9, is shown in full.
- A grouped card that touches a letter or an underscore on either side, such as `card4111 1111 1111 1111`, is shown in full.
- A grouped card whose last group is followed directly by a punctuation mark and a digit is shown in full, because of the last rule above: that group is left out and the rest fails the checks. An unquoted spreadsheet row such as `4111 1111 1111 1111,49.99` is the common case. With a space after the comma, or with the card in quotes, it is masked.
- Account numbers, IBANs, sort codes, phone numbers and tax ids written in groups of five digits or fewer are shown in full.
- The last four digits always stay. With the text around them they may still identify an account.
- Names, addresses, email addresses, and ids that mix letters and digits are never touched.
- Masking a second time can change the text again. If the four digits kept from a card and the groups after it together form another card number, the second pass masks that too. `5555 5555 5555 4444 3333 2222 1111` becomes `****4444 3333 2222 1111` and then `********1111`.

What is tested: on 20,000 random strings, no run of six or more numeric characters is left after `mask`. See `masking_holds_on_random_strings` in `crates/schema/src/gate.rs`.

A separate point about records: a record carries a counterparty name, an email address and a memo only as SHA-256 hashes. The hashes have no salt. Anyone with a list of likely names or addresses can hash the list and match it. Treat those hashes as identifiers that can be reversed by guessing.

Email masking, on the display path only:

- The `read --mask` output and every MCP read run one more step after `schema::mask`: email addresses in the text shown are masked. A local part of `[A-Za-z0-9._%+-]+`, an `@`, and a domain of dot-separated `[A-Za-z0-9-]+` labels become the local part's first character, `***`, the `@` and the domain kept: `jane.doe@example.com` is shown as `j***@example.com`. A domain needs a dot between two non-empty labels and a last label of at least two ASCII letters, so `10@12.50` (a quantity at a price) and `jane@example.` (a trailing dot) are left alone, while a sentence period after a real domain is kept as text: `jane@example.com.` is shown as `j***@example.com.`. A second pass changes nothing. `@handle`, `a@b` with no dot, amounts and dates are left alone.
- This step is for display only. It does not touch `schema::mask`, receipts or the bytes a record is built from, where an email passes through as before (see `crates/schema/README.md`). To summarise what is shown through `read --mask` and MCP: long digit runs, card numbers and email addresses are masked; names are not.
- Names are never masked, anywhere. An MCP client may send a tool's output to its model provider; the names in the file pass through to the provider (emails are masked). Do not share a folder whose files hold names you cannot send there.
- A non-ASCII local part is not masked. The local part is matched as `[A-Za-z0-9._%+-]+`, so an address such as `josé@example.com` is left alone and passes through to an MCP client's model provider. Mask or remove such text yourself before sharing.

## 7. Canonical bytes: where it goes wrong

Hashes and signatures are over canonical JSON. Two programs agree only if they write the same bytes.

- **A `serde_json` feature can change the bytes.** The Rust code relies on `serde_json` keeping object keys sorted. If any crate in your build turns on the `preserve_order` feature of `serde_json`, keys come out in insertion order: receipts from other builds stop verifying, and receipts from yours verify nowhere else. The `arbitrary_precision` feature breaks the number rules in a similar way. Cargo turns a feature on for the whole build when any dependency asks for it. Check with `cargo tree -e features -i serde_json`. The crate's own tests fail under either feature, but they run only when you test this crate in your build.
- **A key given twice.** `serde_json::Value` keeps the last one and says nothing. `result_sha256` takes a `Value`, so it cannot see the duplicate. Read results with `receipt::Strict`, which refuses it. The command line does.
- **Numbers.** Only integers from -(2^53 - 1) to 2^53 - 1 are allowed in a result. Fractions, exponents and minus zero are refused, because programs write them differently. Put money in minor units. JavaScript reads larger integers inexactly, which is why they are refused.
- **Text is not normalised.** `é` as one code point and as `e` plus a combining accent are different bytes and different hashes. Upper and lower case differ. Normalise before you build the result if your sources disagree.
- **Keys must be ASCII in a result.** JCS sorts keys by UTF-16 code units and this code sorts by bytes. The two orders are the same for ASCII, and other keys are refused.
- **Do not hash the file you received.** Parse it, check it, and write the canonical bytes again. A receipt file may order its fields in any way. The test vectors happen to be stored in canonical bytes; a receipt from elsewhere may not be.
- **One spelling for a time.** `YYYY-MM-DDTHH:MM:SS.ffffffZ`, always UTC, always six fraction digits. `2026-11-25T12:00:00Z` is refused in a record and in a statement.
- **Hex is lower case.** An upper-case hash or key is refused.
- **Absent, not null.** In a record, an optional field with no value is left out, and `null` is refused. The one exception in the formats is a receipt's `log`, which may be `null`. `log` is not signed.
- **Depth.** The Rust JSON reader refuses more than 127 arrays or objects inside one another.
- **Other languages.** Python's `json` accepts `NaN`, a key given twice, a byte order mark and `-0`, and treats `True` as the integer 1. JavaScript's `JSON.parse` keeps the last of two equal keys. A second verifier must close each of these. `verifiers/python/verify_receipt.py` shows how.
- **The result is what you hash.** A receipt covers the JSON value given to it. If you show a person a formatted report built from that value, the receipt does not cover the formatting.

## 8. Not covered at all

- Availability. A hostile input can make the verifier refuse. Sizes are capped so that it does not read without limit.
- Side channels in signing. Signing is done by `ed25519-dalek`; this repository adds nothing and has measured nothing.
- The Python verifier is a format check. It is not written to resist anything beyond a wrong or altered receipt.
- Windows. The crates do not build there.
