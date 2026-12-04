// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::{Date, Month};

use crate::csv::{Line, MAX_FILE_BYTES};
use crate::{Error, Fingerprints, keyed, mask, name, party};

mod adyen;
mod amazon;
mod bai2;
mod camt;
mod nacha;
mod ofx;
mod paypal;
pub mod processor;
#[cfg(test)]
mod processor_tests;
pub mod seller;
#[cfg(test)]
mod seller_tests;
mod shopify;
mod stl;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ofx,
    Bai2,
    Camt053,
    Nacha,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Ofx => "OFX",
            Format::Bai2 => "BAI2",
            Format::Camt053 => "camt.053",
            Format::Nacha => "NACHA",
        }
    }
}

pub struct Account {
    pub account: String,
    pub currency: String,
    pub closing_minor: Option<i64>,
}

pub struct File {
    pub format: Format,
    pub lines: Vec<Line>,
    pub accounts: Vec<Account>,
    pub skipped: usize,
    // The ids a batch entry had when it was read as one line, now read as its transactions.
    pub split: Vec<String>,
    // Facts the file cannot prove, each with what would prove it.
    pub not_proved: Vec<Value>,
    // References the file gave that are not schema ids, so no record keeps them: line, kind and why, never the value.
    pub dropped: Vec<Value>,
    // The lines whose currency is the BAI2 default, USD, because neither the group (02) nor the account (03) names one.
    pub defaulted_currency: Vec<usize>,
}

// What a read line says beside its record when its currency is the BAI2 default.
pub const BAI2_DEFAULT_CURRENCY: &str = "USD (BAI2 default: no currency in 02 or 03)";

pub fn detect(bytes: &[u8]) -> Option<Format> {
    let head = &bytes[..bytes.len().min(4096)];
    let head = String::from_utf8_lossy(head);
    let text = head.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with("OFXHEADER:") || text.contains("<?OFX") || text.contains("<OFX>") {
        Some(Format::Ofx)
    } else if text.starts_with("01,") {
        Some(Format::Bai2)
    } else if text.starts_with('<') && text.contains("camt.053.001.") {
        Some(Format::Camt053)
    } else if text.starts_with("101") && text.get(34..40) == Some("094101") {
        Some(Format::Nacha)
    } else {
        None
    }
}

pub fn read(bytes: &[u8], fingerprints: &Fingerprints) -> Result<File, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(refuse(
            "bank",
            &format!("it is over {} MB; split it", MAX_FILE_BYTES >> 20),
        ));
    }
    let format = detect(bytes).ok_or_else(|| {
        refuse(
            "bank",
            "it is not OFX, BAI2, camt.053 or NACHA; read a CSV statement with `quarter import csv`",
        )
    })?;
    let mut out = Out::new(format, fingerprints);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) if format == Format::Ofx && ofx::charset_1252(bytes) => {
            ofx::decode_1252(bytes).into()
        }
        Err(_) => return Err(out.refuse("it is not UTF-8 text")),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match format {
        Format::Ofx => ofx::read(text, &mut out)?,
        Format::Bai2 => bai2::read(text, &mut out)?,
        Format::Camt053 => camt::read(text, &mut out)?,
        Format::Nacha => nacha::read(text, &mut out)?,
    }
    Ok(File {
        format,
        lines: out.lines,
        accounts: out.accounts,
        skipped: out.skipped,
        split: out.split,
        not_proved: out.not_proved,
        dropped: out.dropped,
        defaulted_currency: out.defaulted_currency,
    })
}

fn refuse(format: &'static str, why: &str) -> Error {
    Error::File {
        format,
        why: why.into(),
    }
}

enum Id<'a> {
    // The bank's own id for the entry, unique in its account.
    Bank(&'a str),
    // No unique id, so the entry is keyed by a hash of its text.
    Text(&'a str),
}

/// The first word in these texts that names a Stripe payout: `po_` and then letters and digits. A bank memo or
/// reference that carries the payout id lets the bank line cite the payout it settles.
pub(crate) fn payout_in<'a>(texts: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    texts
        .into_iter()
        .flatten()
        .flat_map(str::split_whitespace)
        .find(|w| {
            w.len() > 3 && w.starts_with("po_") && w[3..].bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// Why a reference is not a schema id (1 to 255 printable ASCII characters), in words that never repeat it.
fn not_an_id(r: &str) -> &'static str {
    if r.len() > 255 {
        "it is longer than 255 characters"
    } else if r.contains(' ') {
        "it contains a space"
    } else if !r.is_ascii() {
        "it holds characters outside ASCII"
    } else {
        "it holds a control character"
    }
}

struct Entry<'a> {
    at: usize,
    id: Id<'a>,
    day: Date,
    amount_minor: i64,
    currency: &'a str,
    name: Option<&'a str>,
    // The payer's or payee's own id, as an ISO 20022 statement gives it.
    party_id: Option<&'a str>,
    // A Stripe payout the bank's memo names.
    payout: Option<&'a str>,
    paid_to: Option<String>,
    status: Option<&'static str>,
    // The references the file gives the line, by kind (schema ReferenceKind): bank, customer, end_to_end, check.
    references: Vec<(&'static str, &'a str)>,
}

struct Out<'a> {
    format: Format,
    fingerprints: &'a Fingerprints,
    lines: Vec<Line>,
    accounts: Vec<Account>,
    skipped: usize,
    split: Vec<String>,
    not_proved: Vec<Value>,
    dropped: Vec<Value>,
    defaulted_currency: Vec<usize>,
    ids: HashMap<String, usize>,
    hashes: HashMap<String, usize>,
}

impl<'a> Out<'a> {
    fn new(format: Format, fingerprints: &'a Fingerprints) -> Self {
        Out {
            format,
            fingerprints,
            lines: Vec::new(),
            accounts: Vec::new(),
            skipped: 0,
            split: Vec::new(),
            not_proved: Vec::new(),
            dropped: Vec::new(),
            defaulted_currency: Vec::new(),
            ids: HashMap::new(),
            hashes: HashMap::new(),
        }
    }

    fn refuse(&self, why: &str) -> Error {
        refuse(self.format.name(), why)
    }

    fn at(&self, line: usize, why: &str) -> Error {
        self.refuse(&format!("line {line}: {why}"))
    }

    // A keyed fingerprint, so an id never carries the number it names.
    fn account(&self, routing: &str, account: &str, line: usize) -> Result<String, Error> {
        self.fingerprints
            .account(routing, account)
            .ok_or_else(|| self.at(line, "the account number is empty"))
    }

    fn statement(&mut self, account: &str, currency: &str, closing_minor: Option<i64>) {
        self.accounts.push(Account {
            account: shown(account),
            currency: currency.into(),
            closing_minor,
        });
    }

    fn push(&mut self, own: &str, e: Entry) -> Result<(), Error> {
        let external_id = match e.id {
            Id::Bank(id) => {
                let id = format!("{own}:{id}");
                if let Some(first) = self.ids.insert(id.clone(), e.at) {
                    return Err(self.at(e.at, &format!("the id repeats the one on line {first}")));
                }
                id
            }
            Id::Text(text) => {
                let base = format!("{own}:{}", hash(text));
                let n = self.hashes.entry(base.clone()).or_insert(0);
                *n += 1;
                if *n == 1 { base } else { format!("{base}#{n}") }
            }
        };
        // A NACHA entry is the originator's own instruction, not a posted line: a payment sent or a collection.
        let (kind, amount) = match self.format {
            Format::Nacha if e.amount_minor < 0 => ("bill_payment", -e.amount_minor),
            Format::Nacha => ("payment", e.amount_minor),
            _ => ("bank_line", e.amount_minor),
        };
        let mut record = json!({"type": kind, "external_id": external_id,
            "occurred_at": e.day.to_string(), "amount_minor": amount, "currency": e.currency});
        let name = name(e.name);
        let id = e.party_id.map(mask).or_else(|| {
            name.as_ref()
                .and_then(Value::as_str)
                .filter(|_| self.format == Format::Nacha)
                .and_then(|n| keyed("ach_", n))
        });
        if let Some(cp) = party(name, id) {
            record["counterparty"] = cp;
        }
        let mut refs = Vec::new();
        if let Some(fp) = e.paid_to {
            refs.push(json!({"type": "account", "external_id": fp}));
        }
        if let Some(po) = e.payout {
            refs.push(json!({"type": "payout", "source": "stripe", "external_id": po}));
        }
        if !refs.is_empty() {
            record["refs"] = refs.into();
        }
        if let Some(status) = e.status {
            record["status"] = status.into();
        }
        // Each reference masked like a party id and kept only if it is a valid schema id. One that is not is never
        // dropped silently: `dropped` names its line, kind and why, without its value.
        let mut references: Vec<Value> = Vec::new();
        for (kind, r) in &e.references {
            let r = mask(r.trim());
            if r.is_empty() {
                continue; // an empty field is no reference at all
            }
            if schema::Id::try_from(r.clone()).is_err() {
                self.dropped
                    .push(json!({"line": e.at, "kind": kind, "why": not_an_id(&r)}));
            } else if references.len() == schema::MAX_REFERENCES {
                self.dropped.push(json!({"line": e.at, "kind": kind,
                    "why": format!("a record keeps at most {} references", schema::MAX_REFERENCES)}));
            } else {
                references.push(json!({"kind": kind, "id": r}));
            }
        }
        if !references.is_empty() {
            record["references"] = references.into();
        }
        self.lines.push(Line { at: e.at, record });
        Ok(())
    }
}

fn shown(account: &str) -> String {
    let kept: Vec<char> = account
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let last: String = kept[kept.len().saturating_sub(4)..].iter().collect();
    format!("****{last}")
}

fn hash(text: &str) -> String {
    hex::encode(&Sha256::digest(text.as_bytes())[..12])
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn yymmdd(text: &str) -> Option<Date> {
    if text.len() != 6 || !digits(text) {
        return None;
    }
    let n = |i: usize| text[i..i + 2].parse::<u8>().ok();
    let month = Month::try_from(n(2)?).ok()?;
    Date::from_calendar_date(2000 + i32::from(n(0)?), month, n(4)?).ok()
}

fn iso_currency(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}
