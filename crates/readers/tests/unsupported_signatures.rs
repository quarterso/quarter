// SPDX-License-Identifier: Apache-2.0
// Blind test-first spec for Lane G2 (honest refusals).
//
// Today, when no reader recognises a file, `check`/`read` report the CLOSEST reader's complaint
// (e.g. PayPal's "no Date column"), which misleads. The fix adds a signature check BEFORE the
// closest-reader fallback that NAMES the format when the file plainly is one, and `check` gains a
// field `detected` beside `reads_as`. Files with NO signature keep today's behaviour: the old
// closest-reader message and no `detected`.
//
// These tests read `detected` out of the check JSON so they FAIL on its absence (feature unbuilt),
// not on compile. They reference only the existing `readers::check::file` API.

use readers::check::file;
use serde_json::Value;
use time::macros::date;

// A fixed "today" so nothing in these tests depends on the clock.
fn today() -> time::Date {
    date!(2026 - 12 - 04)
}

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../fixtures/unsupported/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading fixture {path}: {e}"))
}

fn check(name: &str) -> Value {
    file(&fixture(name), None, today())
}

// Each signature: the fixture file, the `detected` id the engine must set, and a token the human
// name in the refusal message must contain (lower-cased).
const SIGNATURES: [(&str, &str, &str); 10] = [
    ("statement.mt940", "mt940", "mt940"),
    ("accounts.iif", "iif", "iif"),
    ("register.qif", "qif", "qif"),
    ("report.camt.052.xml", "camt.052", "camt.052"),
    ("notification.camt.054.xml", "camt.054", "camt.054"),
    ("credit-transfer.pain.001.xml", "pain.001", "pain.001"),
    ("payment-status.pain.002.xml", "pain.002", "pain.002"),
    ("direct-debit.pain.008.xml", "pain.008", "pain.008"),
    ("export.multicash.txt", "sap-multicash", "multicash"),
    ("reconciliation.brs.txt", "brs", "brs"),
];

// The whole check JSON, lower-cased, so the assertion finds the refusal wording wherever the engine
// places it (a dedicated field, or a `problems[].why`).
fn blob(checked: &Value) -> String {
    checked.to_string().to_lowercase()
}

#[test]
fn every_signature_file_is_named_and_refused_with_detected_set() {
    for (name, detected, name_token) in SIGNATURES {
        let checked = check(name);

        // No reader recognises these synthetic files, so the detection path must be the one taken.
        assert_eq!(
            checked["reads_as"],
            serde_json::json!([]),
            "{name}: expected no reader to read this file whole, got {checked}"
        );

        // `check` gains `detected` beside `reads_as`, set to the format's id.
        assert_eq!(
            checked["detected"].as_str(),
            Some(detected),
            "{name}: expected detected == {detected:?}, got {checked}"
        );

        // The refusal names the format and says there is no reader for it yet.
        let blob = blob(&checked);
        assert!(
            blob.contains(name_token),
            "{name}: refusal should name the format ({name_token:?}): {checked}"
        );
        assert!(
            blob.contains("reader yet"),
            "{name}: refusal should say there is no reader yet: {checked}"
        );

        // Integration wording, not a security warning: the file is unsupported, not an attack.
        for scary in ["malicious", "attack", "suspicious", "malware", "exploit"] {
            assert!(
                !blob.contains(scary),
                "{name}: refusal must not read as a security warning ({scary:?}): {checked}"
            );
        }
    }
}

#[test]
fn a_file_with_no_signature_keeps_the_old_closest_reader_message_and_no_detected() {
    let checked = check("plain-unknown.csv");

    // Nothing reads it whole, and it matches no signature.
    assert_eq!(checked["reads_as"], serde_json::json!([]), "{checked}");

    // No `detected` field is added for a file with no recognisable signature.
    assert!(
        checked.get("detected").is_none_or(Value::is_null),
        "a file with no signature must not get a detected field: {checked}"
    );

    // Old behaviour: the closest reader is still named and its problems are still reported.
    assert!(
        checked.get("closest").is_some(),
        "a file with no signature must still fall back to the closest reader: {checked}"
    );
    assert!(
        checked["problems"]
            .as_array()
            .is_some_and(|p| !p.is_empty()),
        "the closest reader's problems must still be listed: {checked}"
    );

    // And none of it claims to have detected a named format.
    assert!(
        !blob(&checked).contains("reader yet"),
        "a file with no signature must not say a format has no reader yet: {checked}"
    );
}
