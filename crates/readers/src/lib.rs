// SPDX-License-Identifier: Apache-2.0
#![forbid(unsafe_code)]

use schema::mask_grouped as mask;
pub use schema::places;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use time::Date;
use time::macros::format_description;

pub mod books;
pub mod check;
pub mod csv;
pub mod events;
pub mod files;
mod stripe;
pub mod vendors;

// Messages name a path or format, never a body or a customer.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("refusing this CSV file: {0}")]
    Csv(String),
    #[error("refusing this {format} file: {why}")]
    File { format: &'static str, why: String },
}

fn day(text: &str) -> Option<Date> {
    Date::parse(text.get(..10)?, format_description!("[year]-[month]-[day]")).ok()
}

fn name(text: Option<&str>) -> Option<Value> {
    let name = text.map(str::trim).filter(|n| !n.is_empty())?;
    Some(mask(name).chars().take(200).collect::<String>().into())
}

// A counterparty with no id Quarter reads is keyed by its name.
fn keyed(prefix: &str, name: &str) -> Option<String> {
    let key = name.chars().filter(char::is_ascii_alphanumeric);
    let key: String = key.map(|c| c.to_ascii_lowercase()).take(20).collect();
    (!key.is_empty()).then(|| format!("{prefix}{key}"))
}

fn party(name: Option<Value>, id: Option<String>) -> Option<Value> {
    let mut cp = Map::new();
    if let Some(name) = name {
        cp.insert("name".into(), name);
    }
    if let Some(id) = id {
        cp.insert("external_id".into(), id.into());
    }
    (!cp.is_empty()).then(|| cp.into())
}

// A JSON number's text in exact minor units, since a provider may print an exact amount with an exponent.
fn minor(text: &str, places: i32) -> Option<i64> {
    let (negative, number) = text.strip_prefix('-').map_or((false, text), |d| (true, d));
    let (number, exponent) = number.split_once(['e', 'E']).unwrap_or((number, "0"));
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let decimal = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !decimal(whole) || !decimal(fraction) {
        return None;
    }
    let shift = exponent
        .parse::<i32>()
        .ok()?
        .checked_add(places)?
        .checked_sub(i32::try_from(fraction.len()).ok()?)?;
    let digits = format!("{whole}{fraction}");
    let cut = digits
        .len()
        .saturating_sub(shift.min(0).unsigned_abs() as usize);
    let (kept, dropped) = digits.split_at(cut);
    if dropped.bytes().any(|b| b != b'0') {
        return None;
    }
    let cents = match kept {
        "" => 0,
        kept => kept.parse::<i64>().ok()?,
    }
    .checked_mul(10_i64.checked_pow(shift.max(0).unsigned_abs())?)?;
    Some(if negative { -cents } else { cents })
}

// An amount in minor units as a person reads it, for a refusal that names a difference: "-0.02 USD".
fn spoken(minor: i128, currency: &str) -> String {
    let places = places(currency).max(0).unsigned_abs();
    let (sign, n) = (if minor < 0 { "-" } else { "" }, minor.unsigned_abs());
    match 10_u128.checked_pow(places) {
        Some(scale) if places > 0 => format!(
            "{sign}{}.{:0width$} {currency}",
            n / scale,
            n % scale,
            width = usize::try_from(places).unwrap_or(0)
        ),
        _ => format!("{sign}{n} {currency}"),
    }
}

// Why a file whose balances or totals do not add up is refused rather than read.
const SAMPLE: &str = "the file may be incomplete or a sample";

// Payee account fingerprints keyed as Quarter's engine keys remittance hashes, so no number can be guessed back.
pub struct Fingerprints([u8; 32]);

impl Fingerprints {
    pub fn new(seal_key: &[u8; 32]) -> Fingerprints {
        Fingerprints(hmac(seal_key, &[b"quarter vendor remittance hashes v1"]))
    }

    pub fn account(&self, routing: &str, account: &str) -> Option<String> {
        let (routing, account) = bank_details(routing, account)?;
        let mac = hmac(
            &self.0,
            &[
                b"bank_account\x1f",
                routing.as_bytes(),
                b":",
                account.as_bytes(),
            ],
        );
        Some(format!("bafp_{}", hex::encode(&mac[..12])))
    }
}

// Routing digits and the account without separators or leading zeros, as Quarter's engine compares them.
pub fn bank_details(routing: &str, account: &str) -> Option<(String, String)> {
    let routing: String = routing.chars().filter(char::is_ascii_digit).collect();
    let account: String = account
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '.' | '/' | '-'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let trimmed = account.trim_start_matches('0');
    let account = if trimmed.is_empty() {
        account.get(..1)?
    } else {
        trimmed
    };
    Some((routing, account.to_owned()))
}

fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(key);
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::{mask, minor};

    #[test]
    fn digit_groups_of_six_or_more_keep_only_their_last_four() {
        for (text, want) in [
            ("Parkway Garage 4410028871", "Parkway Garage ****8871"),
            ("acct 12 34 56 78 90", "acct ****7890"),
            ("1234-5678-9 x", "****6789 x"),
            ("Gate 123456", "Gate ****3456"),
            ("Store 12345", "Store 12345"),
            ("Route 66 - Exit 4", "Route 66 - Exit 4"),
            ("127.0.0.1/v1/users", "127.0.0.1/v1/users"),
        ] {
            assert_eq!(mask(text), want, "{text}");
        }
    }

    #[test]
    fn a_json_number_becomes_exact_cents_whatever_its_form() {
        for (text, want) in [
            ("0.1", 10),
            ("-0.01", -1),
            ("1234.56", 123_456),
            ("10000000.00", 1_000_000_000),
            ("-0.5", -50),
            ("12", 1200),
            ("0", 0),
            ("-7470.65", -747_065),
            ("1.000", 100),
            ("5.0e-2", 5),
            ("1.0e-2", 1),
            ("1.0e7", 1_000_000_000),
            ("1e3", 100_000),
            ("1.5E2", 15_000),
            ("-2.5E+1", -2500),
            ("0.0e-9", 0),
        ] {
            assert_eq!(minor(text, 2), Some(want), "{text}");
        }
        for text in [
            "1.005",
            "-0.001",
            "1e-3",
            "1.5e-3",
            "1e400",
            "\"12.00\"",
            "92233720368547758.08",
            "null",
        ] {
            assert_eq!(minor(text, 2), None, "{text}");
        }
    }
}
