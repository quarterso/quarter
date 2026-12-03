// SPDX-License-Identifier: Apache-2.0
// Payout exports of processors other than Stripe, each read into the records Stripe's report path writes: a sale
// as a payment, a refund, a payout, and every other movement as a transfer, a fee or fee credit citing nothing.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime, UtcOffset};

use super::iso_currency;
use super::processor::Zone;
use crate::csv::{self, Line, MAX_FILE_BYTES};
use crate::{Error, places};

// A provider id made only of digits and dashes reads as an account number, so it is pushed with this prefix.
const NUMERIC: &str = "id_";
// The zone abbreviations a processor writes beside a time, as whole hours from UTC.
const ABBREVIATIONS: [(&str, i8); 21] = [
    ("UTC", 0),
    ("GMT", 0),
    ("WET", 0),
    ("BST", 1),
    ("CET", 1),
    ("CEST", 2),
    ("EET", 2),
    ("EEST", 3),
    ("JST", 9),
    ("AEST", 10),
    ("AEDT", 11),
    ("HST", -10),
    ("AKST", -9),
    ("AKDT", -8),
    ("PST", -8),
    ("PDT", -7),
    ("MST", -7),
    ("MDT", -6),
    ("CST", -6),
    ("CDT", -5),
    ("EST", -5),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
    PaypalActivity,
    ShopifyTransactions,
    ShopifyPayouts,
    AdyenSettlement,
    AmazonSettlement,
    PaypalSettlement,
}

impl Export {
    pub fn name(self) -> &'static str {
        match self {
            Export::PaypalActivity => "PayPal activity download",
            Export::ShopifyTransactions => "Shopify Payments transactions",
            Export::ShopifyPayouts => "Shopify Payments payouts",
            Export::AdyenSettlement => "Adyen settlement details",
            Export::AmazonSettlement => "Amazon settlement report",
            Export::PaypalSettlement => "PayPal settlement report",
        }
    }

    // The source its records are pushed under.
    pub fn source(self) -> &'static str {
        match self {
            // Both PayPal exports read the same balance and name its movements by the same transaction ids.
            Export::PaypalActivity | Export::PaypalSettlement => "paypal",
            Export::ShopifyTransactions => "shopify",
            // Its payouts are known by their bank reference, not by the payout id the transactions name.
            Export::ShopifyPayouts => "shopify-payouts",
            Export::AdyenSettlement => "adyen",
            Export::AmazonSettlement => "amazon",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Export::PaypalActivity => "PayPal payments, refunds, fees, disputes and withdrawals",
            Export::ShopifyTransactions => {
                "Shopify Payments charges, refunds, fees, chargebacks and payouts"
            }
            Export::ShopifyPayouts => "Shopify Payments payouts, each with its totals by kind",
            Export::AdyenSettlement => {
                "Adyen settled payments, refunds, fees, chargebacks and payouts"
            }
            Export::AmazonSettlement => {
                "Amazon seller settlements: orders, refunds, fees, chargebacks, reserves and each deposit"
            }
            Export::PaypalSettlement => {
                "PayPal settled payments, refunds, fees, disputes and withdrawals, from the daily STL report"
            }
        }
    }

    // Whether the file lists each payout with what it carried and nothing after the last one, as a payout
    // reconciliation report does; otherwise it is the balance's whole activity.
    pub fn payouts_only(self) -> bool {
        match self {
            Export::PaypalActivity
            | Export::PaypalSettlement
            | Export::ShopifyTransactions
            | Export::AdyenSettlement => false,
            // A settlement file holds the settlement and nothing after it.
            Export::ShopifyPayouts | Export::AmazonSettlement => true,
        }
    }

    // Where the processor's dashboard downloads it.
    fn found(self) -> &'static str {
        match self {
            Export::PaypalActivity => {
                "in PayPal open Activity, then Statements, then Activity download, and download it as a CSV \
                 with every field"
            }
            Export::ShopifyTransactions => {
                "in Shopify admin open the Shopify Payments payouts page, choose Export, and export the payout \
                 transactions as CSV"
            }
            Export::ShopifyPayouts => {
                "in Shopify admin open the Shopify Payments payouts page, choose Export, and export the payouts \
                 as CSV"
            }
            Export::AdyenSettlement => {
                "in the Adyen Customer Area open Reports, choose Settlement details, and download the batch's \
                 report as CSV"
            }
            Export::AmazonSettlement => {
                "in Seller Central open Reports, then Payments, then All Statements, and download the settlement's \
                 flat file V2"
            }
            Export::PaypalSettlement => {
                "take the day's STL file from PayPal's secure FTP reports server, or download the settlement \
                 report from PayPal's Reports page, as CSV"
            }
        }
    }
}

pub struct Read {
    pub export: Export,
    // The zone the file's times were read in, where a row does not state its own.
    pub zone: String,
    // What this file cannot prove, each with what would.
    pub not_proved: Vec<Value>,
    pub lines: Vec<Line>,
    pub skipped: usize,
    // Rows read as an adjustment to the balance, by the file's name for them.
    pub adjustments: BTreeMap<String, usize>,
    // Fees charged and fee credits, each as the records carry them, by currency.
    pub fees: BTreeMap<String, i64>,
    pub fee_credits: BTreeMap<String, i64>,
}

pub fn read(export: Export, bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    match export {
        Export::PaypalActivity => super::paypal::read(bytes, today, zone),
        Export::ShopifyTransactions => super::shopify::transactions(bytes, today, zone),
        Export::ShopifyPayouts => super::shopify::payouts(bytes, today, zone),
        Export::AdyenSettlement => super::adyen::read(bytes, today, zone),
        Export::AmazonSettlement => super::amazon::read(bytes, today, zone),
        Export::PaypalSettlement => super::stl::read(bytes, today, zone),
    }
}

// The id the provider wrote, as a payout reading shows it.
pub fn given_id(external_id: &str) -> &str {
    match external_id.strip_prefix(NUMERIC) {
        Some(rest) if numeric(rest) => rest,
        _ => external_id,
    }
}

// A provider id as a record carries it.
pub(super) fn id(text: &str) -> String {
    if numeric(text) {
        format!("{NUMERIC}{text}")
    } else {
        text.to_owned()
    }
}

fn numeric(text: &str) -> bool {
    text.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && text.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

// The records a file gives, and what it counts beside them.
pub(super) struct Book {
    export: Export,
    pub(super) lines: Vec<Line>,
    pub(super) skipped: usize,
    pub(super) not_proved: Vec<Value>,
    adjustments: BTreeMap<String, usize>,
    fees: BTreeMap<String, i64>,
    fee_credits: BTreeMap<String, i64>,
}

impl Book {
    pub(super) fn new(export: Export) -> Book {
        Book {
            export,
            lines: Vec::new(),
            skipped: 0,
            not_proved: Vec::new(),
            adjustments: BTreeMap::new(),
            fees: BTreeMap::new(),
            fee_credits: BTreeMap::new(),
        }
    }

    pub(super) fn at(&self, line: usize, why: &str) -> Error {
        refusal(self.export, line, why)
    }

    pub(super) fn push(&mut self, line: usize, record: Value) {
        self.lines.push(Line { at: line, record });
    }

    // A movement that is no sale, refund or payout, as Stripe's report path writes it; one citing nothing is a fee.
    pub(super) fn transfer(&mut self, line: usize, record: Value) -> Result<(), Error> {
        let amount = record["amount_minor"].as_i64().unwrap_or_default();
        if amount == 0 {
            return Ok(());
        }
        let cited = record["refs"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["type"] != "payout");
        if !cited {
            let currency = record["currency"].as_str().unwrap_or_default().to_owned();
            let (total, by) = if amount < 0 {
                (&mut self.fees, amount.checked_neg())
            } else {
                (&mut self.fee_credits, Some(amount))
            };
            let held = total.entry(currency).or_default();
            match by.and_then(|by| held.checked_add(by)) {
                Some(sum) => *held = sum,
                None => return Err(refusal(self.export, line, "the fees overflow")),
            }
        }
        self.push(line, record);
        Ok(())
    }

    // A row read as an adjustment to the balance, counted under the file's name for it.
    pub(super) fn adjusted(&mut self, category: &str) {
        *self.adjustments.entry(category.to_owned()).or_default() += 1;
    }

    // A header and no row is a period with no activity; rows that move nothing are not.
    pub(super) fn finish(self, zone: &Zone, quiet: bool) -> Result<Read, Error> {
        if self.lines.is_empty() && !quiet {
            return Err(plain(
                self.export,
                "no row after the header moves the balance",
            ));
        }
        Ok(Read {
            export: self.export,
            zone: zone.name().to_owned(),
            not_proved: self.not_proved,
            lines: self.lines,
            skipped: self.skipped,
            adjustments: self.adjustments,
            fees: self.fees,
            fee_credits: self.fee_credits,
        })
    }
}

pub(super) fn plain(export: Export, why: &str) -> Error {
    Error::File {
        format: export.name(),
        why: why.into(),
    }
}

pub(super) fn refusal(export: Export, line: usize, why: &str) -> Error {
    Error::File {
        format: export.name(),
        why: format!("line {line}: {why}"),
    }
}

// The file's rows that hold a cell, each with the line it starts on, as Stripe's reader takes them.
pub(super) fn rows(
    export: Export,
    bytes: &[u8],
    separator: char,
) -> Result<Vec<(usize, Vec<String>)>, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(plain(
            export,
            &format!("it is over {} MB; split it", MAX_FILE_BYTES >> 20),
        ));
    }
    let text =
        crate::check::utf8(bytes, "it is not UTF-8 text").map_err(|why| plain(export, &why))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rows = csv::split(text, separator).map_err(|e| match e {
        Error::Csv(why) => plain(export, &why),
        e @ Error::File { .. } => e,
    })?;
    Ok(rows
        .into_iter()
        .filter(|(_, row)| row.iter().any(|c| !c.trim().is_empty()))
        .collect())
}

// A header's columns, found by the names their publisher gives them, whatever their case.
pub(super) struct Heads {
    export: Export,
    line: usize,
    names: Vec<String>,
}

impl Heads {
    pub(super) fn new(export: Export, line: usize, header: &[String]) -> Heads {
        let names = header.iter().map(|h| h.trim().to_lowercase()).collect();
        Heads {
            export,
            line,
            names,
        }
    }

    // Unused on readers-six; kept for the pipeline11 and fix-payee10 branches.
    #[allow(dead_code)]
    pub(super) fn width(&self) -> usize {
        self.names.len()
    }

    pub(super) fn find(&self, name: &str) -> Result<Option<usize>, Error> {
        let want = name.to_lowercase();
        let mut hits = (0..self.names.len()).filter(|&i| self.names[i] == want);
        match (hits.next(), hits.next()) {
            (Some(_), Some(_)) => Err(refusal(
                self.export,
                self.line,
                &format!("the header names {name} twice"),
            )),
            (i, _) => Ok(i),
        }
    }

    // The first of a column's names that the header holds.
    pub(super) fn either(&self, names: &[&str]) -> Result<Option<usize>, Error> {
        for name in names {
            if let Some(i) = self.find(name)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    pub(super) fn need(&self, name: &str) -> Result<usize, Error> {
        self.find(name)?.ok_or_else(|| {
            refusal(
                self.export,
                self.line,
                &format!(
                    "it has no {name} column; {}, keep the {name} column and import it again",
                    self.export.found()
                ),
            )
        })
    }

    // A row with as many cells as the header, cells past it blank.
    pub(super) fn whole(&self, line: usize, row: &[String]) -> Result<(), Error> {
        if row.len() < self.names.len() {
            return Err(refusal(
                self.export,
                line,
                "the row has fewer cells than the header",
            ));
        }
        if row[self.names.len()..].iter().any(|s| !s.trim().is_empty()) {
            return Err(refusal(
                self.export,
                line,
                "the row has more cells than the header",
            ));
        }
        Ok(())
    }
}

pub(super) fn cell(row: &[String], i: usize) -> &str {
    row.get(i).map_or("", |s| s.trim())
}

// An optional column's cell, None when the column is absent or the cell blank.
pub(super) fn some(row: &[String], i: Option<usize>) -> Option<&str> {
    i.map(|i| cell(row, i)).filter(|c| !c.is_empty())
}

pub(super) fn currency(text: &str) -> Option<String> {
    let code = text.trim().to_ascii_uppercase();
    iso_currency(&code).then_some(code)
}

// An amount in major units, the other mark grouping thousands.
pub(super) fn money(text: &str, decimal: char, currency: &str) -> Option<i64> {
    let thousands = if decimal == ',' { '.' } else { ',' };
    csv::amount(text, Some(thousands), decimal, places(currency))
}

// The offset a zone abbreviation names.
pub(super) fn abbreviated(name: &str) -> Option<UtcOffset> {
    let name = name.trim().to_ascii_uppercase();
    let (_, hours) = ABBREVIATIONS.iter().find(|(n, _)| *n == name)?;
    UtcOffset::from_hms(*hours, 0, 0).ok()
}

// A time with the offset written after it, as 2026-10-02 21:46:13 -0700, 2026/10/07 02:00:00 -07:00 or
// 2026-10-02 15:14:17 UTC, or an RFC 3339 time.
pub(super) fn zoned(text: &str) -> Option<OffsetDateTime> {
    let text = text.trim();
    if let Ok(t) = OffsetDateTime::parse(text, &Rfc3339) {
        return Some(t);
    }
    let (day, rest) = text.split_at_checked(10)?;
    let text = format!("{}{rest}", day.replace('/', "-"));
    let (clock, zone) = text.rsplit_once(' ')?;
    let written = PrimitiveDateTime::parse(
        clock,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .ok()?;
    if let Some(offset) = abbreviated(zone) {
        return Some(written.assume_offset(offset));
    }
    let (sign, digits) = match zone.split_at_checked(1)? {
        ("+", d) => (1, d),
        ("-", d) => (-1, d),
        _ => return None,
    };
    let digits = digits.replace(':', "");
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i8 = digits[..2].parse().ok()?;
    let minutes: i8 = digits[2..].parse().ok()?;
    let offset = UtcOffset::from_hms(sign * hours, sign * minutes, 0).ok()?;
    Some(written.assume_offset(offset))
}

// A time written without an offset, as 2026-10-02 09:17:45.
pub(super) fn naive(text: &str) -> Option<PrimitiveDateTime> {
    PrimitiveDateTime::parse(
        text.trim(),
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .ok()
}

// A time written without an offset, placed in the zone its row names, else in the zone given.
pub(super) fn placed(
    book: &Book,
    line: usize,
    written: PrimitiveDateTime,
    named: Option<&str>,
    zone: &Zone,
) -> Result<OffsetDateTime, Error> {
    let bad = || book.at(line, "the time does not fall in its zone");
    let Some(name) = named else {
        return zone.local(written).ok_or_else(bad);
    };
    if let Some(offset) = abbreviated(name) {
        return Ok(written.assume_offset(offset));
    }
    match Zone::named(Some(name)) {
        Ok(own) => own.local(written).ok_or_else(bad),
        Err(_) if zone.given() => zone.local(written).ok_or_else(bad),
        Err(_) => Err(book.at(
            line,
            &format!(
                "the time zone {} is not one Quarter knows; give --timezone, the zone the account is set to",
                crate::mask(name)
            ),
        )),
    }
}

// An id no other row has taken; a repeat takes a count, in the file's order.
pub(super) fn fresh(ids: &mut HashSet<String>, base: &str) -> String {
    let mut id = base.to_owned();
    let mut n = 1;
    while ids.contains(&id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    ids.insert(id.clone());
    id
}

pub(super) fn rfc3339(t: OffsetDateTime) -> Option<String> {
    t.format(&Rfc3339).ok()
}

// A customer by name and email, the name masked as Stripe's path masks it and the email only as its hash.
pub(super) fn customer(name: Option<&str>, email: Option<&str>) -> Option<Value> {
    let mut cp = crate::party(crate::name(name), None).unwrap_or_else(|| json!({}));
    if let Some(email) = email.map(str::trim).filter(|e| !e.is_empty()) {
        cp["email_sha256"] = hex::encode(Sha256::digest(email.to_lowercase())).into();
    }
    let blank = cp.as_object().is_none_or(serde_json::Map::is_empty);
    (!blank).then_some(cp)
}

// A sale or a refund as Stripe's report path writes it, citing what it returns and the payout that carried it.
pub(super) fn movement(
    kind: &str,
    id: &str,
    occurred: &str,
    amount: i64,
    currency: &str,
    refs: &[(&str, &str)],
) -> Value {
    let mut r = json!({"type": kind, "external_id": id, "occurred_at": occurred,
                       "amount_minor": amount, "currency": currency, "status": "posted"});
    if !refs.is_empty() {
        let refs: Vec<Value> = refs
            .iter()
            .map(|(kind, id)| json!({"type": kind, "external_id": id}))
            .collect();
        r["refs"] = refs.into();
    }
    r
}
