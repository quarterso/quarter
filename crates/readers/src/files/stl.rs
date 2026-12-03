// SPDX-License-Identifier: Apache-2.0
// PayPal's settlement report (STL): comma-separated rows, each typed by its first cell, one file a day. RH opens the
// report and FH the file, SH a section, CH names the section's columns, and each SB row is one balance movement; SF,
// SC, RF, RC and FF close what they opened. Report version 001 writes no FH, SC, RF or RC rows.

use std::collections::HashMap;

use time::{Date, OffsetDateTime};

use super::processor::{Zone, gap, payout_record};
use super::seller::{self, Book, Export, Heads, Read, cell, some};
use crate::{Error, stripe};

const EXPORT: Export = Export::PaypalSettlement;
// The rows a report holds besides its CH and SB rows, read for nothing but their place.
const FRAME: [&str; 8] = ["RH", "FH", "SH", "SF", "SC", "RF", "RC", "FF"];

struct Columns {
    id: usize,
    reference: Option<usize>,
    reference_type: Option<usize>,
    code: usize,
    initiated: usize,
    direction: usize,
    gross: usize,
    currency: usize,
    fee_direction: usize,
    fee: usize,
    fee_currency: Option<usize>,
}

impl Columns {
    fn new(h: &Heads) -> Result<Columns, Error> {
        Ok(Columns {
            id: h.need("transaction_id")?,
            reference: h.find("paypal_reference_id")?,
            reference_type: h.find("paypal_reference_id_type")?,
            code: h.need("transaction_event_code")?,
            initiated: h.need("transaction_initiation_date")?,
            direction: h.need("transaction_debit_or_credit")?,
            gross: h.need("gross_transaction_amount")?,
            currency: h.need("gross_transaction_currency")?,
            fee_direction: h.need("fee_debit_or_credit")?,
            fee: h.need("fee_amount")?,
            fee_currency: h.find("fee_currency")?,
        })
    }
}

// What a row is to the balance.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Payment,
    Refund,
    Withdrawal,
    Fee,
    Dispute,
    Adjustment,
}

// PayPal's T-codes come in families: T00 payments, T01 fees, T04 withdrawals to a bank, T11 reversals and T12
// chargebacks. T1107 is a refund and T1108 a fee returned; every other code moves the balance as an adjustment.
fn kind(code: &str, credit: bool) -> Kind {
    let family = code.get(..3).unwrap_or_default();
    match (family, code, credit) {
        ("T04", _, false) => Kind::Withdrawal,
        ("T00", _, true) => Kind::Payment,
        ("T01", _, _) | (_, "T1108", _) => Kind::Fee,
        (_, "T1107", false) => Kind::Refund,
        ("T11" | "T12", _, _) => Kind::Dispute,
        _ => Kind::Adjustment,
    }
}

pub(super) fn read(bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    let rows = seller::rows(EXPORT, bytes, ',')?;
    let Some((_, first)) = rows.first() else {
        return Err(seller::plain(EXPORT, "it is empty"));
    };
    if !cell(first, 0).eq_ignore_ascii_case("RH") {
        return Err(seller::plain(
            EXPORT,
            "its first row is not an RH report header, so it is not a PayPal settlement report",
        ));
    }
    let mut book = Book::new(EXPORT);
    book.not_proved.push(gap(
        "the payments each withdrawal paid out, which PayPal's settlement report never names",
        "nothing PayPal exports; each withdrawal is tied to its bank deposit by its own amount",
    ));
    // The columns the last CH row named.
    let mut section: Option<(Heads, Columns)> = None;
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut movements = 0_usize;
    for (line, row) in &rows {
        let line = *line;
        let record = cell(row, 0).to_ascii_uppercase();
        match record.as_str() {
            "CH" => {
                let h = Heads::new(EXPORT, line, row);
                let c = Columns::new(&h)?;
                section = Some((h, c));
            }
            "SB" => {
                let Some((h, c)) = &section else {
                    return Err(book.at(
                        line,
                        "an SB row comes before the CH row that names its columns",
                    ));
                };
                h.whole(line, row)?;
                let id = cell(row, c.id);
                if id.is_empty() {
                    return Err(book.at(line, "it has no transaction_id"));
                }
                if let Some(first) = ids.insert(id, line) {
                    return Err(book.at(
                        line,
                        &format!("the transaction_id repeats the one on line {first}"),
                    ));
                }
                movements += 1;
                take(&mut book, c, line, row, (today, zone))?;
            }
            other if FRAME.contains(&other) => {}
            _ => {
                return Err(book.at(
                    line,
                    "its first cell is not a record type a settlement report writes, such as SB",
                ));
            }
        }
    }
    book.finish(zone, movements == 0)
}

// One SB row's records: the movement itself, then its fee as a transfer citing nothing, as Stripe's path writes a fee.
fn take(
    book: &mut Book,
    c: &Columns,
    line: usize,
    row: &[String],
    (today, zone): (Date, &Zone),
) -> Result<(), Error> {
    let Some(currency) = seller::currency(cell(row, c.currency)) else {
        return Err(book.at(
            line,
            "the gross_transaction_currency is not a 3-letter ISO 4217 code",
        ));
    };
    let gross = signed(
        book,
        line,
        cell(row, c.gross),
        cell(row, c.direction),
        "gross_transaction_amount",
    )?;
    let fee = match cell(row, c.fee) {
        "" | "0" => 0,
        text => signed(book, line, text, cell(row, c.fee_direction), "fee_amount")?,
    };
    let foreign = some(row, c.fee_currency).filter(|f| !f.eq_ignore_ascii_case(&currency));
    if fee != 0 && foreign.is_some() {
        return Err(book.at(
            line,
            "the fee_currency is not the gross_transaction_currency",
        ));
    }
    let at = initiated(book, c, line, row, zone)?;
    let occurred = seller::rfc3339(at).ok_or_else(|| book.at(line, "the time is out of range"))?;
    let raw = cell(row, c.id);
    let id = seller::id(raw);
    // The transaction a refund or a dispute returns, when the reference names one.
    let returns = some(row, c.reference)
        .filter(|_| some(row, c.reference_type).is_none_or(|t| t.eq_ignore_ascii_case("TXN")))
        .map(seller::id);
    let code = cell(row, c.code).to_ascii_uppercase();
    let outflow = || {
        gross
            .checked_neg()
            .ok_or_else(|| book.at(line, "the gross_transaction_amount overflows"))
    };
    match kind(&code, gross > 0) {
        Kind::Payment => {
            book.push(
                line,
                seller::movement("payment", &id, &occurred, gross, &currency, &[]),
            );
        }
        Kind::Refund => {
            let amount = outflow()?;
            let refs: Vec<(&str, &str)> = returns.iter().map(|p| ("payment", p.as_str())).collect();
            book.push(
                line,
                seller::movement("refund", &id, &occurred, amount, &currency, &refs),
            );
        }
        Kind::Withdrawal => {
            let amount = outflow()?;
            book.push(
                line,
                payout_record(&id, amount, &currency, at.date(), today, None),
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
                book.adjusted(&code);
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

// An amount the report writes unsigned, in the currency's smallest unit, with CR or DR beside it.
fn signed(
    book: &Book,
    line: usize,
    amount: &str,
    direction: &str,
    name: &str,
) -> Result<i64, Error> {
    let bad = || {
        book.at(
            line,
            &format!("the {name} is not a whole number of the currency's smallest unit"),
        )
    };
    if amount.is_empty() || !amount.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let value: i64 = amount.parse().map_err(|_| bad())?;
    match direction.to_ascii_uppercase().as_str() {
        "CR" => Ok(value),
        "DR" => Ok(-value),
        _ => Err(book.at(line, &format!("the {name} is marked neither CR nor DR"))),
    }
}

// The row's initiation time, with the offset it is written with, else in the zone given.
fn initiated(
    book: &Book,
    c: &Columns,
    line: usize,
    row: &[String],
    zone: &Zone,
) -> Result<OffsetDateTime, Error> {
    let written = cell(row, c.initiated);
    if let Some(at) = seller::zoned(written) {
        return Ok(at);
    }
    let Some(naive) = seller::naive(&written.replace('/', "-")) else {
        return Err(book.at(
            line,
            "the transaction_initiation_date is not a time such as 2026/10/07 02:00:00 -0700",
        ));
    };
    seller::placed(book, line, naive, None, zone)
}
