// SPDX-License-Identifier: Apache-2.0
use serde_json::{Value, json};

use crate::{
    Kind, MAX_LINKS, MAX_MINOR, MAX_REFERENCES, MAX_UTC_OFFSET, PayoutStatus, Reason,
    ReferenceKind, Rel, Status, System, Target, Term, VERSION,
};

fn refs(name: &str) -> Value {
    json!({"$ref": format!("#/$defs/{name}")})
}

pub fn json_schema() -> Value {
    let targets: Vec<&str> = Kind::NAMES
        .iter()
        .copied()
        .chain([Target::Account.as_str()])
        .collect();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": format!("urn:open-finance-record:{VERSION}"),
        "title": "Open finance record",
        "type": "object",
        "additionalProperties": false,
        "required": ["body", "version_hash", "as_of", "coverage", "terms"],
        "properties": {
            "body": refs("body"),
            "version_hash": refs("sha256"),
            "as_of": refs("timestamp"),
            "coverage": refs("coverage"),
            "terms": {"type": "array", "uniqueItems": true, "items": {"enum": Term::NAMES}},
        },
        "$defs": {
            "id": {"type": "string", "pattern": "^[!-~]{1,255}$"},
            "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
            "timestamp": {
                "type": "string",
                "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\\.[0-9]{6}Z$",
            },
            "day": {
                "type": "string",
                "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$",
            },
            "body": body(),
            "source": {
                "type": "object",
                "additionalProperties": false,
                "required": ["system", "account", "id"],
                "properties": {
                    "system": {"enum": System::NAMES},
                    "account": refs("id"),
                    "id": refs("id"),
                },
            },
            "money": {
                "type": "object",
                "additionalProperties": false,
                "required": ["minor", "currency"],
                "properties": {
                    "minor": {"type": "integer", "minimum": -MAX_MINOR, "maximum": MAX_MINOR},
                    "currency": {"type": "string", "pattern": "^[A-Z]{3}$"},
                },
            },
            "counterparty": {
                "type": "object",
                "additionalProperties": false,
                "minProperties": 1,
                "properties": {
                    "external_id": refs("id"),
                    "name_sha256": refs("sha256"),
                    "email_sha256": refs("sha256"),
                },
            },
            "link": {
                "type": "object",
                "additionalProperties": false,
                "required": ["rel", "kind", "account", "id"],
                "properties": {
                    "rel": {"enum": Rel::NAMES},
                    "kind": {"enum": targets},
                    "account": refs("id"),
                    "id": refs("id"),
                },
            },
            "reference": {
                "type": "object",
                "additionalProperties": false,
                "required": ["kind", "id"],
                "properties": {
                    "kind": {"enum": ReferenceKind::NAMES},
                    "id": refs("id"),
                },
            },
            "coverage": coverage(),
        },
    })
}

fn body() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["kind", "source", "occurred_at", "status", "amount"],
        "properties": {
            "kind": {"enum": Kind::NAMES},
            "source": refs("source"),
            "occurred_at": refs("timestamp"),
            "utc_offset": {
                "type": "integer",
                "minimum": -MAX_UTC_OFFSET,
                "maximum": MAX_UTC_OFFSET,
                "not": {"const": 0},
            },
            "status": {"enum": Status::NAMES},
            "amount": refs("money"),
            "counterparty": refs("counterparty"),
            "links": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_LINKS,
                "items": refs("link"),
            },
            "references": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_REFERENCES,
                "items": refs("reference"),
            },
            "memo_sha256": refs("sha256"),
            "payout_status": {"enum": PayoutStatus::NAMES},
            "expected_arrival": refs("day"),
        },
    })
}

fn coverage() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["state"],
                "properties": {"state": {"const": "complete"}},
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["state", "cap"],
                "properties": {
                    "state": {"const": "capped"},
                    "cap": {"type": "integer", "minimum": 0, "maximum": u32::MAX},
                },
            },
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["state", "reason"],
                "properties": {
                    "state": {"const": "stale"},
                    "reason": {"enum": Reason::NAMES},
                },
            },
        ],
    })
}
