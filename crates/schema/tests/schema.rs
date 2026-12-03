// SPDX-License-Identifier: Apache-2.0
use std::sync::LazyLock;

use jsonschema::Validator;
use schema::{
    Body, Coverage, Kind, MAX_LINKS, MAX_MINOR, MAX_REFERENCES, Record, Rel, Status, System,
    Target, json_schema,
};
use serde_json::{Value, json};

static VALIDATOR: LazyLock<Validator> =
    LazyLock::new(|| jsonschema::validator_for(&json_schema()).unwrap());

fn sha256(text: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(text.as_bytes()))
}

fn sample() -> Record {
    serde_json::from_value(wire(&json!({
        "kind": "payment",
        "source": {"system": "stripe", "account": "stripe", "id": "ch_1"},
        "occurred_at": "2026-08-02T13:21:21.000000Z",
        "utc_offset": -18_000,
        "status": "posted",
        "amount": {"minor": 49_900, "currency": "USD"},
        "counterparty": {"external_id": "cus_1", "name_sha256": sha256("Harrowview"), "email_sha256": sha256("e")},
        "links": [{"rel": "payout_of", "kind": "payout", "account": "stripe", "id": "po_1"}],
        "memo_sha256": sha256("memo"),
    })))
    .unwrap()
}

fn wire(body: &Value) -> Value {
    let system = System::from_name(body["source"]["system"].as_str().unwrap()).unwrap();
    json!({
        "body": body,
        "version_hash": sha256(&serde_json::to_string(body).unwrap()),
        "as_of": "2026-08-03T00:00:00.000000Z",
        "coverage": {"state": "complete"},
        "terms": schema::terms(system),
    })
}

fn edited(v: &Value, pointer: &str, value: Value) -> Value {
    let mut v = v.clone();
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    v.pointer_mut(parent)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert(key.into(), value);
    v
}

fn reversed(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let fields: Vec<String> = m
                .iter()
                .rev()
                .map(|(k, x)| format!("{} : {}", Value::from(k.as_str()), reversed(x)))
                .collect();
            format!("{{ {} }}", fields.join(" , "))
        }
        Value::Array(a) => {
            let items: Vec<String> = a.iter().map(reversed).collect();
            format!("[ {} ]", items.join(" , "))
        }
        leaf => leaf.to_string(),
    }
}

#[test]
fn canonical_bytes_do_not_depend_on_field_order() {
    let r = sample();
    let text = reversed(&serde_json::to_value(&r).unwrap());
    let first_key = text.split('"').nth(1).unwrap();
    assert_eq!(first_key, "version_hash");
    let back: Record = serde_json::from_str(&text).unwrap();
    assert_eq!(back.canonical(), r.canonical());
    assert!(r.canonical().starts_with(b"{\"as_of\":"));
}

fn walk(v: &Value, path: Vec<String>, out: &mut Vec<Vec<String>>) {
    match v {
        Value::Object(m) => m.iter().for_each(|(k, x)| {
            walk(x, [path.clone(), vec![k.clone()]].concat(), out);
        }),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| {
            walk(x, [path.clone(), vec![i.to_string()]].concat(), out);
        }),
        _ => out.push(path),
    }
}

#[test]
fn the_version_hash_changes_on_any_body_value_change() {
    let r = sample();
    let body = serde_json::to_value(r.body()).unwrap();
    let mut leaves = Vec::new();
    walk(&body, Vec::new(), &mut leaves);
    assert_eq!(leaves.len(), 17);
    let names: Vec<&str> = [Kind::NAMES, Status::NAMES, System::NAMES, Rel::NAMES]
        .concat()
        .into_iter()
        .chain([Target::Account.as_str()])
        .collect();
    // A link's rel follows from the two kinds, so it is recomputed rather than changed alone.
    for path in leaves
        .into_iter()
        .filter(|p| p.last().is_none_or(|k| k != "rel"))
    {
        let pointer = format!("/{}", path.join("/"));
        let old = body.pointer(&pointer).unwrap().clone();
        let candidates: Vec<Value> = match &old {
            Value::Number(n) => vec![(n.as_i64().unwrap() + 1).into()],
            Value::String(s) => {
                let mut bumped = s.clone().into_bytes();
                let i = bumped.iter().position(u8::is_ascii_alphanumeric).unwrap();
                bumped[i] = if bumped[i] == b'9' || bumped[i] == b'z' || bumped[i] == b'Z' {
                    bumped[i] - 1
                } else {
                    bumped[i] + 1
                };
                std::iter::once(String::from_utf8(bumped).unwrap().into())
                    .chain(names.iter().map(|n| Value::from(*n)))
                    .collect()
            }
            other => panic!("unexpected leaf {other}"),
        };
        let changed = candidates.into_iter().filter(|c| *c != old).find_map(|c| {
            let mut b = body.clone();
            *b.pointer_mut(&pointer).unwrap() = c;
            let mut parsed: Body = serde_json::from_value(b).ok()?;
            for l in &mut parsed.links {
                l.rel = Rel::of(parsed.kind, l.kind);
            }
            serde_json::from_value::<Record>(wire(&serde_json::to_value(&parsed).unwrap())).ok()?;
            Some(parsed)
        });
        let changed = changed.unwrap_or_else(|| panic!("no valid change for {pointer}"));
        assert_ne!(changed.version_hash(), r.version_hash(), "{pointer}");
    }
}

#[test]
fn as_of_and_coverage_leave_the_version_hash_alone() {
    let r = sample();
    let mut later = r.clone();
    later.as_of = serde_json::from_value(json!("2026-09-01T00:00:00.000000Z")).unwrap();
    later.coverage = Coverage::Capped { cap: 500 };
    assert_eq!(later.version_hash(), r.version_hash());
    assert_ne!(later.canonical(), r.canonical());
}

#[test]
fn a_record_that_breaks_the_contract_is_refused_by_serde_and_the_json_schema() {
    let good = serde_json::to_value(sample()).unwrap();
    let edits: [(&str, Value); 13] = [
        ("/body/utc_offset", json!(0)),
        ("/version_hash", json!(sha256("other"))),
        ("/terms", json!(["no_pooling"])),
        ("/body/extra", json!(1)),
        ("/body/amount/minor", json!(1.5)),
        ("/body/amount/currency", json!("usd")),
        ("/body/kind", json!("charge")),
        ("/body/occurred_at", json!("2026-08-02T13:21:21Z")),
        ("/body/source/system", json!("netsuite")),
        ("/body/links/0/kind", json!("ledger")),
        ("/body/counterparty", json!({})),
        ("/coverage", json!({"state": "complete", "cap": 1})),
        ("/coverage", json!({"state": "capped"})),
    ];
    for (pointer, value) in edits {
        let bad = edited(&good, pointer, value);
        assert!(
            serde_json::from_value::<Record>(bad.clone()).is_err(),
            "{pointer} {bad}"
        );
        if !matches!(pointer, "/version_hash" | "/terms") {
            assert!(!VALIDATOR.is_valid(&bad), "{pointer}");
        }
    }
}

#[test]
fn a_link_with_the_wrong_relation_or_too_many_links_is_refused() {
    let mut body = serde_json::to_value(sample().body()).unwrap();
    body["links"][0]["rel"] = json!("pays");
    let err = serde_json::from_value::<Record>(wire(&body)).unwrap_err();
    assert!(err.to_string().contains("is payout_of, not pays"), "{err}");
    let link = json!({"rel": "payout_of", "kind": "payout", "account": "stripe", "id": "po_1"});
    body["links"] = Value::from(vec![link; MAX_LINKS + 1]);
    let err = serde_json::from_value::<Record>(wire(&body)).unwrap_err();
    assert!(err.to_string().contains("at most"), "{err}");
}

#[test]
fn references_are_one_to_four_ids_of_a_known_kind_and_serde_and_the_schema_agree() {
    let mut body = serde_json::to_value(sample().body()).unwrap();
    body["references"] =
        json!([{"kind": "bank", "id": "BR0918001"}, {"kind": "customer", "id": "CHK1042"}]);
    let w = wire(&body);
    let read = serde_json::from_value::<Record>(w.clone()).unwrap();
    assert_eq!(read.body().references.len(), 2);
    assert!(VALIDATOR.is_valid(&w));
    for bad in [
        json!([]),
        Value::Null,
        json!([{"kind": "memo", "id": "x"}]),
        json!([{"kind": "bank", "id": "has space"}]),
        json!([{"kind": "bank", "id": "a", "extra": 1}]),
        Value::from(vec![json!({"kind": "bank", "id": "a"}); MAX_REFERENCES + 1]),
    ] {
        let w = wire(&edited(&body, "/references", bad.clone()));
        assert!(
            serde_json::from_value::<Record>(w.clone()).is_err(),
            "{bad}"
        );
        assert!(!VALIDATOR.is_valid(&w), "{bad}");
    }
}

#[test]
fn serde_and_the_json_schema_agree_on_what_a_producer_writes() {
    let body = serde_json::to_value(sample().body()).unwrap();
    let edits = [
        ("/links", json!([])),
        ("/utc_offset", Value::Null),
        ("/counterparty", Value::Null),
        ("/memo_sha256", Value::Null),
        ("/counterparty/name_sha256", Value::Null),
        ("/amount/minor", json!(MAX_MINOR + 2)),
        ("/amount/minor", json!(i64::MIN)),
        ("/amount/minor", json!(i64::MAX)),
        ("/amount/minor", json!(MAX_MINOR)),
        ("/amount/minor", json!(-MAX_MINOR)),
    ];
    for (pointer, value) in edits {
        let w = wire(&edited(&body, pointer, value));
        let read = serde_json::from_value::<Record>(w.clone());
        assert_eq!(read.is_ok(), VALIDATOR.is_valid(&w), "{pointer} {read:?}");
    }
}

#[test]
fn a_record_cannot_be_built_around_a_body_its_reader_refuses() {
    let r = sample();
    let link = r.body().links[0].clone();
    let edits: [fn(&mut Body); 3] = [
        |b| b.utc_offset = Some(0),
        |b| b.amount.minor = MAX_MINOR + 1,
        |b| b.links[0].rel = Rel::Pays,
    ];
    for edit in edits {
        let mut body = r.body().clone();
        edit(&mut body);
        assert!(Record::new(body, r.as_of.clone(), Coverage::Complete {}).is_err());
    }
    let mut body = r.body().clone();
    body.links = vec![link; MAX_LINKS + 1];
    assert!(Record::new(body, r.as_of.clone(), Coverage::Complete {}).is_err());
}
