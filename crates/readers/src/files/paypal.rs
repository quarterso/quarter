// SPDX-License-Identifier: Apache-2.0
// PayPal's activity download from a business account: one row per balance movement, each in the zone it names.

use std::collections::HashMap;

use time::macros::format_description;
use time::{Date, PrimitiveDateTime, Time};

use super::processor::{Zone, gap, payout_record};
use super::seller::{self, Book, Export, Heads, Read, cell, some};
use crate::{Error, csv, stripe};

const EXPORT: Export = Export::PaypalActivity;

struct Columns {
    date: usize,
    time: usize,
    zone: Option<usize>,
    name: Option<usize>,
    kind: usize,
    status: usize,
    currency: usize,
    gross: usize,
    fee: usize,
    net: usize,
    id: usize,
    reference: Option<usize>,
    impact: Option<usize>,
    from: Option<usize>,
    to: Option<usize>,
}

impl Columns {
    fn new(h: &Heads) -> Result<Columns, Error> {
        Ok(Columns {
            date: h.need("Date")?,
            time: h.need("Time")?,
            zone: h.either(&["TimeZone", "Time Zone"])?,
            name: h.find("Name")?,
            kind: h.need("Type")?,
            status: h.need("Status")?,
            currency: h.need("Currency")?,
            gross: h.need("Gross")?,
            fee: h.need("Fee")?,
            net: h.need("Net")?,
            id: h.need("Transaction ID")?,
            reference: h.find("Reference Txn ID")?,
            impact: h.find("Balance Impact")?,
            from: h.find("From Email Address")?,
            to: h.find("To Email Address")?,
        })
    }
}

// What a row is to the balance, by its Type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Payment,
    Refund,
    Withdrawal,
    Fee,
    Dispute,
    Adjustment,
}

// PayPal names its types in words that vary by account and by year, so a type is known by the words it holds.
fn kind(name: &str, gross: i64) -> Kind {
    let name = name.to_lowercase();
    let has = |word: &str| name.contains(word);
    if has("withdrawal") {
        Kind::Withdrawal
    } else if has("fee") {
        Kind::Fee
    } else if has("chargeback") || has("dispute") || has("payment reversal") {
        Kind::Dispute
    } else if has("refund") {
        Kind::Refund
    } else if has("payment") && gross > 0 {
        Kind::Payment
    } else {
        Kind::Adjustment
    }
}

pub(super) fn read(bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    let rows = seller::rows(EXPORT, bytes, ',')?;
    let Some(((head_line, header), rows)) = rows.split_first() else {
        return Err(seller::plain(EXPORT, "it is empty"));
    };
    let h = Heads::new(EXPORT, *head_line, header);
    let c = Columns::new(&h)?;
    let mut book = Book::new(EXPORT);
    book.not_proved.push(gap(
        "the payments each withdrawal paid out, which PayPal's activity download never names",
        "nothing PayPal exports; each withdrawal is tied to its bank deposit by its own amount",
    ));
    if c.reference.is_none() {
        book.not_proved.push(gap(
            "the payment each refund or dispute returns",
            "the Reference Txn ID column of this download",
        ));
    }
    let mut ids: HashMap<&str, usize> = HashMap::new();
    for (line, row) in rows {
        h.whole(*line, row)?;
        let id = cell(row, c.id);
        if id.is_empty() {
            return Err(book.at(*line, "it has no Transaction ID"));
        }
        if let Some(first) = ids.insert(id, *line) {
            return Err(book.at(
                *line,
                &format!("the Transaction ID repeats the one on line {first}"),
            ));
        }
        take(&mut book, &c, *line, row, (today, zone))?;
    }
    book.finish(zone, rows.is_empty())
}

// One row's records: the movement itself, then its fee as a transfer citing nothing, as Stripe's path writes a fee.
fn take(
    book: &mut Book,
    c: &Columns,
    line: usize,
    row: &[String],
    (today, zone): (Date, &Zone),
) -> Result<(), Error> {
    let status = cell(row, c.status).to_lowercase();
    // A memo row moves no balance, and a payment still pending or denied has not moved it.
    let memo = some(row, c.impact).is_some_and(|i| i.eq_ignore_ascii_case("memo"));
    if memo
        || matches!(
            status.as_str(),
            "pending" | "denied" | "failed" | "canceled" | "cancelled"
        )
    {
        book.skipped += 1;
        return Ok(());
    }
    let Some(currency) = seller::currency(cell(row, c.currency)) else {
        return Err(book.at(line, "the Currency is not a 3-letter ISO 4217 code"));
    };
    let money = |i: usize, what: &str| {
        let text = cell(row, i);
        // A blank fee is no fee.
        if text.is_empty() && i == c.fee {
            return Ok(0);
        }
        seller::money(text, '.', &currency).ok_or_else(|| {
            book.at(
                line,
                &format!("the {what} is not an amount Quarter can read"),
            )
        })
    };
    let (gross, fee, net) = (
        money(c.gross, "Gross")?,
        money(c.fee, "Fee")?,
        money(c.net, "Net")?,
    );
    if gross.checked_add(fee) != Some(net) {
        return Err(book.at(line, "Gross and Fee do not add up to Net"));
    }
    let (occurred, day) = occurred(book, c, line, row, zone)?;
    let raw = cell(row, c.id);
    let id = seller::id(raw);
    let returns = some(row, c.reference).map(seller::id);
    let type_name = cell(row, c.kind);
    let outflow = || {
        gross
            .checked_neg()
            .ok_or_else(|| book.at(line, "the Gross overflows"))
    };
    match kind(type_name, gross) {
        Kind::Payment => {
            let mut r = seller::movement("payment", &id, &occurred, gross, &currency, &[]);
            if let Some(cp) = seller::customer(some(row, c.name), some(row, c.from)) {
                r["counterparty"] = cp;
            }
            book.push(line, r);
        }
        Kind::Refund => {
            let amount = outflow()?;
            let refs: Vec<(&str, &str)> = returns.iter().map(|p| ("payment", p.as_str())).collect();
            let mut r = seller::movement("refund", &id, &occurred, amount, &currency, &refs);
            if let Some(cp) = seller::customer(some(row, c.name), some(row, c.to)) {
                r["counterparty"] = cp;
            }
            book.push(line, r);
        }
        Kind::Withdrawal => {
            let amount = outflow()?;
            book.push(
                line,
                payout_record(&id, amount, &currency, day, today, None),
            );
        }
        Kind::Fee => {
            book.transfer(
                line,
                stripe::transfer(&id, &occurred, gross, &currency, None, None),
            )?;
        }
        Kind::Dispute => {
            let cited = Some(("payment", returns.as_deref().unwrap_or(&id)));
            book.transfer(
                line,
                stripe::transfer(&id, &occurred, gross, &currency, cited, None),
            )?;
        }
        Kind::Adjustment => {
            if gross != 0 {
                book.adjusted(type_name);
            }
            let cited = Some(("transfer", id.as_str()));
            book.transfer(
                line,
                stripe::transfer(&id, &occurred, gross, &currency, cited, None),
            )?;
        }
    }
    let fee_id = format!("fee_{raw}");
    book.transfer(
        line,
        stripe::transfer(&fee_id, &occurred, fee, &currency, None, None),
    )
}

// The row's time in the zone it names, else in the zone given, and the day it was written on.
fn occurred(
    book: &Book,
    c: &Columns,
    line: usize,
    row: &[String],
    zone: &Zone,
) -> Result<(String, Date), Error> {
    let bad = || {
        book.at(
            line,
            "the Date and Time are not a day and time such as 10/01/2026 and 15:43:04",
        )
    };
    let day = csv::date(cell(row, c.date), "%m/%d/%Y").ok_or_else(bad)?;
    let clock = Time::parse(
        cell(row, c.time),
        format_description!("[hour]:[minute]:[second]"),
    )
    .map_err(|_| bad())?;
    let written = PrimitiveDateTime::new(day, clock);
    let at = match some(row, c.zone) {
        Some(name) => match seller::abbreviated(name) {
            Some(offset) => written.assume_offset(offset),
            None if zone.given() => zone.local(written).ok_or_else(bad)?,
            None => {
                return Err(book.at(
                    line,
                    &format!(
                        "the TimeZone {} is not one Quarter knows; give --timezone, the zone the PayPal \
                         account is set to",
                        crate::mask(name)
                    ),
                ));
            }
        },
        None => zone.local(written).ok_or_else(bad)?,
    };
    let text = seller::rfc3339(at).ok_or_else(bad)?;
    Ok((text, day))
}
