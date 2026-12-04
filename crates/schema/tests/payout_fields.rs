// SPDX-License-Identifier: Apache-2.0
// F2 "one reader": a payout record may carry two new optional fields, payout_status and
// expected_arrival. These tests pin that contract. They are written to fail until the schema crate
// gains the PayoutStatus enum and the two Body fields, then pass once the builder adds them.
use std::sync::LazyLock;

use jsonschema::Validator;
use schema::{Body, Origin, PayoutStatus, Record, State, System, json_schema};
use serde_json::{Map, Value, json};

static VALIDATOR: LazyLock<Validator> =
    LazyLock::new(|| jsonschema::validator_for(&json_schema()).unwrap());

fn sha256(text: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(text.as_bytes()))
}

// A record around a body, with the hash and terms a stripe source would carry.
fn wire(body: &Value) -> Value {
    let system = System::from_name(body["source"]["system"].as_str().unwrap()).unwrap();
    json!({
        "body": body,
        "version_hash": sha256(&serde_json::to_string(body).unwrap()),
        "as_of": "2026-11-08T00:00:00.000000Z",
        "coverage": {"state": "complete"},
        "terms": schema::terms(system),
    })
}

// A valid payout body with none of the new fields set.
fn payout_body() -> Value {
    json!({
        "kind": "payout",
        "source": {"system": "stripe", "account": "stripe", "id": "po_1Example"},
        "occurred_at": "2026-11-07T00:00:00.000000Z",
        "status": "posted",
        "amount": {"minor": 50_000, "currency": "USD"},
    })
}

#[test]
fn a_payout_round_trips_with_payout_status_and_expected_arrival() {
    let mut body = payout_body();
    body["payout_status"] = json!("in_transit");
    body["expected_arrival"] = json!("2026-11-09T00:00:00.000000Z");
    let w = wire(&body);
    assert!(VALIDATOR.is_valid(&w), "the json schema must admit both fields");

    let r: Record = serde_json::from_value(w).unwrap();
    assert_eq!(r.body().payout_status, Some(PayoutStatus::InTransit));
    assert_eq!(
        r.body().expected_arrival.as_ref().map(|t| t.as_str()),
        Some("2026-11-09T00:00:00.000000Z"),
    );

    // A serialize then deserialize leaves the canonical bytes alone.
    let back: Record = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
    assert_eq!(back.canonical(), r.canonical());

    // The fields come back out under their own names.
    let out = serde_json::to_value(r.body()).unwrap();
    assert_eq!(out["payout_status"], json!("in_transit"));
    assert_eq!(out["expected_arrival"], json!("2026-11-09T00:00:00.000000Z"));

    // Every spelling the file can write maps to a named variant.
    for (text, variant) in [
        ("paid", PayoutStatus::Paid),
        ("failed", PayoutStatus::Failed),
        ("canceled", PayoutStatus::Canceled),
        ("in_transit", PayoutStatus::InTransit),
        ("pending", PayoutStatus::Pending),
    ] {
        assert_eq!(PayoutStatus::from_name(text), Some(variant), "{text}");
        assert_eq!(variant.as_str(), text);
    }
}

#[test]
fn a_payout_without_the_new_fields_is_byte_identical_to_before() {
    let body = payout_body();
    let r: Record = serde_json::from_value(wire(&body)).unwrap();

    // Absent on the wire, absent in the body.
    assert_eq!(r.body().payout_status, None);
    assert!(r.body().expected_arrival.is_none());

    // Both are skipped when absent, so serializing the body adds no key: it is exactly the old shape.
    let out = serde_json::to_value(r.body()).unwrap();
    assert!(out.get("payout_status").is_none(), "{out}");
    assert!(out.get("expected_arrival").is_none(), "{out}");
    assert_eq!(out, body, "a body without the new fields keeps its exact bytes");

    // The version hash is the hash of a body with no new keys, so a record without them is unchanged.
    assert_eq!(r.version_hash(), sha256(&serde_json::to_string(&body).unwrap()));
}

#[test]
fn only_a_payout_may_carry_the_new_fields_in_from_graph() {
    let origin = Origin {
        source: "stripe",
        system: Some("stripe"),
        state: State::Fresh,
        as_of: "2026-11-08T00:00:00.000000Z",
    };
    let base = |kind: &str| {
        let mut m = Map::new();
        m.insert("type".into(), json!(kind));
        m.insert("external_id".into(), json!("po_1Example"));
        m.insert("occurred_at".into(), json!("2026-11-07T00:00:00.000000Z"));
        m.insert("amount_minor".into(), json!(50_000));
        m.insert("currency".into(), json!("USD"));
        m.insert("status".into(), json!("posted"));
        m
    };
    let value = |field: &str| {
        if field == "payout_status" {
            json!("paid")
        } else {
            json!("2026-11-09T00:00:00.000000Z")
        }
    };

    // A payout reads both fields back.
    let mut payout = base("payout");
    payout.insert("payout_status".into(), value("payout_status"));
    payout.insert("expected_arrival".into(), value("expected_arrival"));
    let r = Record::from_graph(&payout, &origin).unwrap();
    assert_eq!(r.body().payout_status, Some(PayoutStatus::Paid));
    assert_eq!(
        r.body().expected_arrival.as_ref().map(|t| t.as_str()),
        Some("2026-11-09T00:00:00.000000Z"),
    );

    // Any other kind carrying either field is refused.
    for kind in ["payment", "refund", "transfer", "bank_line"] {
        for field in ["payout_status", "expected_arrival"] {
            let mut bad = base(kind);
            bad.insert(field.into(), value(field));
            assert!(
                Record::from_graph(&bad, &origin).is_err(),
                "a {kind} carrying {field} must be refused",
            );
        }
    }
}

#[test]
fn serde_refuses_a_non_payout_body_that_carries_the_new_fields() {
    for field in ["payout_status", "expected_arrival"] {
        let mut body = payout_body();
        body["kind"] = json!("payment");
        body[field] = if field == "payout_status" {
            json!("paid")
        } else {
            json!("2026-11-09T00:00:00.000000Z")
        };
        assert!(
            serde_json::from_value::<Record>(wire(&body)).is_err(),
            "a payment carrying {field} must be refused",
        );
    }
}

// The payout_status field is the new PayoutStatus enum, not the record's existing posted/pending/void.
#[test]
fn payout_status_is_its_own_enum_separate_from_status() {
    let names: Vec<&str> = PayoutStatus::ALL.iter().map(|s| s.as_str()).collect();
    assert_eq!(names, ["paid", "failed", "canceled", "in_transit", "pending"]);
    assert_eq!(PayoutStatus::NAMES, names.as_slice());
    // An unknown status is refused, not silently dropped.
    let mut body = payout_body();
    body["payout_status"] = json!("reversed");
    assert!(serde_json::from_value::<Record>(wire(&body)).is_err());
}
