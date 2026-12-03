# schema

One JSON shape for a financial record, written so that the same record always has the same bytes and the same SHA-256 hash. The crate also holds the JSON Schema for that shape, a fixed-width UTC time format, and a masking function that hides long digit runs and card numbers in text.

## Status

Version 0.1.0, unreleased, not on crates.io. No independent security review has been done. Linux and macOS only: `read_private` uses Unix file permissions, so the crate does not build on Windows.

## Example: the hash of a record

The hash covers the record's body. Field order and spacing in the input do not change it. Any changed value does.

```rust
use schema::{Body, Coverage, Record, Timestamp};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let body: Body = serde_json::from_value(json!({
        "kind": "payment",
        "source": {"system": "stripe", "account": "acct_main", "id": "ch_1"},
        "occurred_at": "2026-08-02T13:21:21.000000Z",
        "status": "posted",
        "amount": {"minor": 49900, "currency": "USD"},
    }))?;

    // The canonical bytes: keys sorted, no spaces.
    let canonical = serde_json::to_value(&body)?.to_string();
    assert_eq!(
        canonical,
        concat!(
            r#"{"amount":{"currency":"USD","minor":49900},"kind":"payment","#,
            r#""occurred_at":"2026-08-02T13:21:21.000000Z","#,
            r#""source":{"account":"acct_main","id":"ch_1","system":"stripe"},"status":"posted"}"#,
        )
    );
    // The version hash is the SHA-256 of those bytes, in lower-case hex.
    let hash = body.version_hash();
    assert_eq!(hash, "6ee3dd8bc4560e96947ae70c7c0acaad5b6d1b2d7a27986b42d7dca1e3b2c0af");

    // The same body in another order, with other spacing, has the same hash.
    let respelled: Body = serde_json::from_str(
        r#"{ "status": "posted", "amount": {"currency": "USD", "minor": 49900},
             "occurred_at": "2026-08-02T13:21:21.000000Z", "kind": "payment",
             "source": {"id": "ch_1", "system": "stripe", "account": "acct_main"} }"#,
    )?;
    assert_eq!(respelled.version_hash(), hash);

    // One more cent is another hash.
    let mut changed = body.clone();
    changed.amount.minor = 49901;
    assert_eq!(
        changed.version_hash(),
        "32d523516f656ec7be462fee2ec7ba396aa54eeeeec70b66880dede365841218"
    );

    // A record wraps a body with its hash, the time it was read and how complete the read was.
    let as_of: Timestamp = "2026-08-03T00:00:00.000000Z".to_owned().try_into()?;
    let record = Record::new(body, as_of, Coverage::Complete {})?;
    assert_eq!(record.version_hash(), hash);

    // A record read back from JSON is refused if its hash is not the hash of its body.
    let mut wire = serde_json::to_value(&record)?;
    assert!(serde_json::from_value::<Record>(wire.clone()).is_ok());
    wire["body"]["amount"]["minor"] = json!(49901);
    assert!(serde_json::from_value::<Record>(wire).is_err());
    Ok(())
}
```

## Example: masking

`mask` replaces every run of six or more digits with `****` and the last four. It also finds a payment card number written in groups of digits and replaces the whole number the same way.

```rust
use schema::mask;

fn main() {
    // A long digit run keeps its last four digits. Five digits or fewer are left alone.
    assert_eq!(mask("acct 123456789"), "acct ****6789");
    assert_eq!(mask("ref 12345"), "ref 12345");

    // A card number written in groups, with spaces or with hyphens.
    assert_eq!(mask("card 4111 1111 1111 1111, thanks"), "card ****1111, thanks");
    assert_eq!(mask("4111-1111-1111-1111"), "****1111");
    assert_eq!(mask("Amex 3782 822463 10005."), "Amex ****0005.");

    // What follows the card is not swallowed.
    assert_eq!(mask("4111 1111 1111 1111 12/28"), "****1111 12/28");

    // Dates, phone numbers and ids written in short groups are left alone.
    assert_eq!(mask("2026-11-27 10:15:30"), "2026-11-27 10:15:30");
    assert_eq!(mask("+1 415-555-0123"), "+1 415-555-0123");
    assert_eq!(mask("INV-2026-1113-0001"), "INV-2026-1113-0001");
}
```

### What masking does not catch

Masking looks for long digit runs, grouped card numbers and grouped IBANs, and nothing else. It is not a detector of personal data. Each line below is true at this commit and is checked by the test run.

```rust
use schema::mask;

fn main() {
    // The groups of a card may be split by one space, punctuation or dash mark, repeated up to 3 times.
    // Mixing two marks in one number is not joined.
    for shown in [
        "4111.1111.1111.1111",
        "4111/1111/1111/1111",
        "4111\t1111\t1111\t1111",
        "4111\u{a0}1111\u{a0}1111\u{a0}1111",
        "4111\u{2013}1111\u{2013}1111\u{2013}1111",
        "4111  1111  1111  1111",
    ] {
        assert_eq!(mask(shown), "****1111");
    }
    assert_eq!(mask("4111 1111-1111 1111"), "4111 1111-1111 1111");

    // A grouped number is treated as a card only if its first group has exactly four digits,
    // it starts with 3, 4, 5 or 6 or with 2221 to 2720, it has 12 to 19 digits,
    // and it passes the Luhn check.
    assert_eq!(mask("37828 22463 10005"), "37828 22463 10005");
    assert_eq!(mask("9111 1111 1111 1114"), "9111 1111 1111 1114");
    assert_eq!(mask("4111 1111 1111 1112"), "4111 1111 1111 1112");

    // A grouped card that touches a letter or an underscore is taken for an id.
    assert_eq!(mask("card4111 1111 1111 1111"), "card4111 1111 1111 1111");
    assert_eq!(mask("4111 1111 1111 1111x"), "4111 1111 1111 1111x");
    assert_eq!(mask("4111-1111-1111-1111-x"), "4111-1111-1111-1111-x");

    // A grouped card followed directly by a punctuation mark and a digit is not masked.
    // An unquoted spreadsheet row is the common case. A space or a quote in between is enough.
    assert_eq!(mask("4111 1111 1111 1111,49.99"), "4111 1111 1111 1111,49.99");
    assert_eq!(mask("4111 1111 1111 1111/28"), "4111 1111 1111 1111/28");
    assert_eq!(mask("4111 1111 1111 1111, 49.99"), "****1111, 49.99");
    assert_eq!(mask("\"4111 1111 1111 1111\",\"49.99\""), "\"****1111\",\"49.99\"");

    // An IBAN in groups is masked. Other numbers in short groups are not joined: bank accounts, sort codes, phones.
    assert_eq!(mask("GB29 NWBK 6016 1331 9268 19"), "****6819");
    assert_eq!(mask("123 456 789"), "123 456 789");
    assert_eq!(mask("12-34-56-78"), "12-34-56-78");

    // Names, addresses, email addresses and mixed letters and digits are not touched.
    assert_eq!(mask("Ada Example, ada@example.org, A1B2C3D4E5F6"), "Ada Example, ada@example.org, A1B2C3D4E5F6");

    // The last four digits always stay visible.
    assert_eq!(mask("123456"), "****3456");

    // Masking a second time can change the text again, when the four digits kept from a card
    // and the groups after it together make another card number.
    let once = mask("5555 5555 5555 4444 3333 2222 1111");
    assert_eq!(once, "****4444 3333 2222 1111");
    assert_eq!(mask(&once), "********1111");
}
```

In a long run, a digit is any character Unicode calls numeric, so Arabic-Indic digits, fractions such as `½` and Roman numeral characters count. In a grouped card number only the ASCII digits `0` to `9` count.

## The record

A record is a JSON object with five fields. Unknown fields are refused everywhere.

| Field | Meaning |
|---|---|
| `body` | The record itself. Only the body is hashed. |
| `version_hash` | The SHA-256 of the body's canonical bytes, 64 lower-case hex characters. |
| `as_of` | When the record was read from its source. |
| `coverage` | How complete that read was: `{"state":"complete"}`, `{"state":"capped","cap":N}` or `{"state":"stale","reason":R}` where R is `source_late`, `source_stale` or `source_unknown`. |
| `terms` | Usage terms the record carries because of its source system. The list is fixed by the body's `source.system`; see `TERMS`. |

The body:

| Field | Meaning |
|---|---|
| `kind` | `payment`, `refund`, `payout`, `bank_line`, `invoice`, `bill`, `bill_payment` or `transfer`. |
| `source` | Where the record came from: `system` (`stripe`, `mercury`, `ramp`, `plaid`, `quickbooks`, `xero`, `bank_csv` or `other`), `account` and `id`. The last two are 1 to 255 characters from `!` to `~`. |
| `occurred_at` | A UTC time written `YYYY-MM-DDTHH:MM:SS.ffffffZ`. |
| `utc_offset` | Optional. Seconds east of UTC that the source gave the time in. Never zero; leave it out for UTC. At most 93,599 either side. |
| `status` | `posted`, `pending` or `void`. |
| `amount` | `minor`, a whole number of the currency's smallest unit, at most 2^53 - 1 either side of zero, and `currency`, three upper-case letters. |
| `counterparty` | Optional. Any of `external_id`, `name_sha256` and `email_sha256`, at least one. A name or an email address appears only as its SHA-256. |
| `links` | Optional. 1 to 20 references to other records or accounts: `rel`, `kind`, `account`, `id`. The `rel` must be the one `Rel::of` gives for the two kinds. |
| `references` | Optional. 1 to 4 references the source gave the record, each a `kind` (`bank`, `customer`, `end_to_end` or `check`) and an `id`: a bank's or a customer's reference, an end-to-end id or a check number. Ids only, never free text. |
| `memo_sha256` | Optional. The SHA-256 of the memo text. |

An optional field that has no value is left out. Writing it as `null`, or writing `links` or `references` as an empty list, is refused. That is what gives each record one spelling.

The canonical bytes are the JSON with keys in ascending byte order, no spaces, and strings escaped as `serde_json` escapes them. For what a record can hold, these are the RFC 8785 (JCS) bytes. `json_schema()` returns the JSON Schema (draft 2020-12) for the whole record.

## Other parts

- `iso`, `parse_time`, `parse_utc`: write a time as fixed-width UTC text with microseconds, so times compare correctly as text, and read a subset of ISO 8601.
- `State` and `Coverage::of`: whether a source is fresh, late, stale or unknown, given how often it should be read and when it last was.
- `FDX_TRANSACTION`, `FDX_STATUS`: a table that maps record fields to FDX API v6 Transaction field names.
- `read_private`: read a file only if its group and other users cannot read it.
- `luhn`, `cards`: the two halves of card masking.

## What you can rely on

Each line names the test that checks it, in `tests/schema.rs` unless another file is named.

- The hash does not depend on the order of fields in the input: `canonical_bytes_do_not_depend_on_field_order`.
- Changing any value in the body changes the hash: `the_version_hash_changes_on_any_body_value_change`.
- `as_of` and `coverage` are outside the hash: `as_of_and_coverage_leave_the_version_hash_alone`.
- A record whose hash or terms do not match its body is refused when read: `a_record_that_breaks_the_contract_is_refused_by_serde_and_the_json_schema`.
- The Rust reader and the JSON Schema agree on the cases in `serde_and_the_json_schema_agree_on_what_a_producer_writes`.
- After `mask`, no run of six or more digits is left: `masking_holds_on_random_strings` in `src/gate.rs`.

## What it does not do

- It does not check that a record is true. A hash shows that bytes did not change. It says nothing about where they came from.
- A SHA-256 of a name, an email address or a memo does not keep it secret. Anyone who can guess the text can hash the guess and compare. The hashes have no salt.
- The JSON Schema checks shape only. It cannot check that `version_hash` is the hash of the body, that `terms` fit the source system, that a link's `rel` fits its two kinds, or that a time is a real date. The Rust reader checks all four.
- `currency` is checked for shape, three upper-case letters, and not against the ISO 4217 list. The record does not say how many minor units make one unit of the currency.
- `terms` records the authors' reading of two providers' published terms. It is not legal advice.
- Masking has the limits listed above.

The full notes are in `docs/threat-model.md` at the root of the repository.

## License

Apache License 2.0. See `LICENSE` and `NOTICE`.
