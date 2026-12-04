// SPDX-License-Identifier: Apache-2.0
// The record shapes the Stripe export readers share with Quarter's Stripe API client. The API client is not in this
// repository; these helpers write the same records from a file.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::name;

// What such a movement cites: a dispute its payment, a failed refund its refund, a fee nothing, any other itself.
pub(crate) fn cites(category: &str) -> Option<&'static str> {
    match category {
        "dispute" | "dispute_reversal" => Some("payment"),
        "refund_failure" => Some("refund"),
        "fee" | "tax" => None,
        _ => Some("transfer"),
    }
}

// A fee, tax on fees, a dispute, a failed refund or an adjustment, as the record a sync and a file both write.
pub(crate) fn transfer(
    id: &str,
    occurred: &str,
    amount: i64,
    currency: &str,
    cited: Option<(&str, &str)>,
    payout: Option<&str>,
) -> Value {
    let refs: Vec<Value> = cited
        .map(|(kind, id)| json!({"type": kind, "external_id": id}))
        .into_iter()
        .chain(payout.map(|po| json!({"type": "payout", "external_id": po})))
        .collect();
    let mut record = json!({"type": "transfer", "external_id": id, "occurred_at": occurred,
        "amount_minor": amount, "currency": currency, "status": "posted"});
    if !refs.is_empty() {
        record["refs"] = refs.into();
    }
    record
}

// A payout's stored status and its count; a failed or canceled one came back in its reversal, as a file keeps it.
pub(crate) fn payout_status(status: Option<&str>) -> (&'static str, &'static str) {
    match status {
        Some("paid") => ("posted", "payouts_paid"),
        Some("failed") => ("posted", "payouts_failed"),
        Some("canceled") => ("posted", "payouts_canceled"),
        _ => ("pending", "payouts_pending"),
    }
}

// A payout record's own processor status and expected arrival day (midnight UTC), each only when the source gives it.
// A status outside the schema's five names is left out rather than guessed.
pub(crate) fn payout_extras(record: &mut Value, status: Option<&str>, arrival: Option<&str>) {
    if let Some(s) = status
        .map(str::trim)
        .and_then(schema::PayoutStatus::from_name)
    {
        record["payout_status"] = s.as_str().into();
    }
    if let Some(day) = arrival.map(str::trim).filter(|d| !d.is_empty()) {
        record["expected_arrival"] = format!("{day}T00:00:00.000000Z").into();
    }
}

pub(crate) fn counterparty(customer: &Value) -> Option<Value> {
    let id = customer.as_str().or_else(|| customer["id"].as_str())?;
    let mut cp = json!({"external_id": id});
    if let Some(name) = name(customer["name"].as_str()) {
        cp["name"] = name;
    }
    if let Some(email) = customer["email"]
        .as_str()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        cp["email_sha256"] = hex::encode(Sha256::digest(email.to_lowercase())).into();
    }
    Some(cp)
}
