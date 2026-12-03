// SPDX-License-Identifier: Apache-2.0
// Amazon's settlement report, flat file V2: tab-separated, one settlement a file as Seller Central downloads it. Its
// first row after the header is the settlement's summary, what it paid and on what day; every row after it is one
// amount an order, a refund or another transaction moved, each carrying the settlement-id.

use std::collections::{HashMap, HashSet};

use time::{Date, OffsetDateTime};

use super::processor::{Zone, gap, payout_record};
use super::seller::{self, Book, Export, Heads, Read, cell, some};
use crate::{Error, csv, stripe};

const EXPORT: Export = Export::AmazonSettlement;

struct Columns {
    settlement: usize,
    deposit: usize,
    total: usize,
    currency: usize,
    kind: usize,
    order: Option<usize>,
    adjustment: Option<usize>,
    amount_type: usize,
    description: usize,
    amount: usize,
    posted: Option<usize>,
    posted_day: Option<usize>,
}

impl Columns {
    fn new(h: &Heads) -> Result<Columns, Error> {
        let posted = h.find("posted-date-time")?;
        // A row's time, else its day, is needed.
        let posted_day = if posted.is_some() {
            h.find("posted-date")?
        } else {
            Some(h.need("posted-date")?)
        };
        Ok(Columns {
            settlement: h.need("settlement-id")?,
            deposit: h.need("deposit-date")?,
            total: h.need("total-amount")?,
            currency: h.need("currency")?,
            kind: h.need("transaction-type")?,
            order: h.find("order-id")?,
            adjustment: h.find("adjustment-id")?,
            amount_type: h.need("amount-type")?,
            description: h.need("amount-description")?,
            amount: h.need("amount")?,
            posted,
            posted_day,
        })
    }
}

// What a settlement's summary row says it paid, and on what day.
struct Summary {
    line: usize,
    total: i64,
    currency: String,
    day: Date,
}

// What a settlement's other rows add up to, and the last day one was posted.
struct Rows {
    line: usize,
    net: i64,
    currency: String,
    last: Date,
}

// What a row is to the settlement, by its transaction-type, amount-type and amount-description.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sale,
    Refund,
    Fee,
    Dispute,
    // Another amount on an order, such as a promotion or a tax withheld, which cites the order.
    Order,
    Adjustment,
}

fn kind(transaction: &str, amount_type: &str, description: &str, amount: i64, order: bool) -> Kind {
    let transaction = transaction.to_lowercase();
    let amount_type = amount_type.to_lowercase();
    let description = description.to_lowercase();
    let says = |word: &str| transaction.contains(word) || description.contains(word);
    if amount_type == "itemfees" || description.contains("fee") {
        Kind::Fee
    } else if says("chargeback") || says("guarantee") {
        Kind::Dispute
    } else if amount_type == "itemprice" && transaction.contains("refund") && amount < 0 {
        Kind::Refund
    } else if amount_type == "itemprice" && transaction == "order" && amount > 0 {
        Kind::Sale
    } else if order {
        Kind::Order
    } else {
        Kind::Adjustment
    }
}

pub(super) fn read(bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    let rows = seller::rows(EXPORT, bytes, '\t')?;
    let Some(((head_line, header), rows)) = rows.split_first() else {
        return Err(seller::plain(EXPORT, "it is empty"));
    };
    let h = Heads::new(EXPORT, *head_line, header);
    let c = Columns::new(&h)?;
    let decimal = decimal(&c, rows);
    let mut book = Book::new(EXPORT);
    // Settlements in the order the file first names them.
    let mut order: Vec<String> = Vec::new();
    let mut summaries: HashMap<String, Summary> = HashMap::new();
    let mut sums: HashMap<String, Rows> = HashMap::new();
    let mut ids = HashSet::new();
    for (line, row) in rows {
        let line = *line;
        h.whole(line, row)?;
        let given = cell(row, c.settlement);
        if given.is_empty() {
            return Err(book.at(line, "it has no settlement-id"));
        }
        let settlement = seller::id(given);
        if !order.contains(&settlement) {
            order.push(settlement.clone());
        }
        if cell(row, c.kind).is_empty() {
            // A row with no transaction-type is the summary, or moves nothing.
            if cell(row, c.total).is_empty() {
                book.skipped += 1;
                continue;
            }
            let summary = summary(&book, &c, line, row, decimal)?;
            if summaries.insert(settlement, summary).is_some() {
                return Err(book.at(line, "a second summary row for the same settlement-id"));
            }
            continue;
        }
        let (currency, amount, day) = take(
            &mut book,
            &c,
            (line, row.as_slice()),
            &settlement,
            (decimal, zone, &mut ids),
        )?;
        let sum = sums.entry(settlement).or_insert_with(|| Rows {
            line,
            net: 0,
            currency: currency.clone(),
            last: day,
        });
        if sum.currency != currency {
            return Err(book.at(line, "the settlement's rows are in two currencies"));
        }
        sum.net = sum
            .net
            .checked_add(amount)
            .ok_or_else(|| book.at(line, "the settlement's amounts overflow"))?;
        sum.last = sum.last.max(day);
        sum.line = line;
    }
    let mut unsummed = false;
    for settlement in &order {
        let rows_of = sums.get(settlement);
        let (line, amount, currency, day) = match (summaries.get(settlement), rows_of) {
            (Some(s), rows_of) => {
                if let Some(r) = rows_of.filter(|r| r.currency != s.currency) {
                    return Err(book.at(
                        r.line,
                        "the row's currency is not the one its settlement's summary row names",
                    ));
                }
                let net = rows_of.map_or(0, |r| r.net);
                if net != s.total {
                    return Err(book.at(
                        s.line,
                        &format!(
                            "the amounts of the settlement's rows add up to {net} in minor units, not its \
                             total-amount of {}",
                            s.total
                        ),
                    ));
                }
                (s.line, s.total, s.currency.as_str(), s.day)
            }
            (None, Some(r)) => {
                unsummed = true;
                (r.line, r.net, r.currency.as_str(), r.last)
            }
            (None, None) => continue,
        };
        book.push(
            line,
            payout_record(settlement, amount, currency, day, today, None),
        );
    }
    if unsummed {
        book.not_proved.push(gap(
            "the total and deposit day of a settlement with no summary row, read here as the sum of its rows paid on \
             the last day one was posted",
            "the settlement report with its first summary row, as Seller Central downloads it",
        ));
    }
    book.finish(zone, rows.is_empty())
}

// Amazon writes amounts as its marketplace does, 95.00 or 95,00, and groups no thousands.
fn decimal(c: &Columns, rows: &[(usize, Vec<String>)]) -> char {
    let (mut comma, mut point) = (false, false);
    for (_, row) in rows {
        for text in [cell(row, c.amount), cell(row, c.total)] {
            comma |= text.contains(',');
            point |= text.contains('.');
        }
    }
    if comma && !point { ',' } else { '.' }
}

fn summary(
    book: &Book,
    c: &Columns,
    line: usize,
    row: &[String],
    decimal: char,
) -> Result<Summary, Error> {
    let Some(currency) = seller::currency(cell(row, c.currency)) else {
        return Err(book.at(line, "the currency is not a 3-letter ISO 4217 code"));
    };
    let total = seller::money(cell(row, c.total), decimal, &currency)
        .ok_or_else(|| book.at(line, "the total-amount is not an amount Quarter can read"))?;
    let written = cell(row, c.deposit);
    let day = seller::zoned(written)
        .map(OffsetDateTime::date)
        .or_else(|| csv::date(written, "%Y-%m-%d"))
        .ok_or_else(|| {
            book.at(
                line,
                "the deposit-date is not a time such as 2026-10-21T02:00:00+00:00",
            )
        })?;
    Ok(Summary {
        line,
        total,
        currency,
        day,
    })
}

// One row's record, citing the settlement that paid it; returns its currency, amount and day for the settlement's
// sum.
fn take(
    book: &mut Book,
    c: &Columns,
    (line, row): (usize, &[String]),
    payout: &str,
    (decimal, zone, ids): (char, &Zone, &mut HashSet<String>),
) -> Result<(String, i64, Date), Error> {
    let Some(currency) = seller::currency(cell(row, c.currency)) else {
        return Err(book.at(line, "the currency is not a 3-letter ISO 4217 code"));
    };
    let Some(amount) = seller::money(cell(row, c.amount), decimal, &currency) else {
        return Err(book.at(line, "the amount is not one Quarter can read"));
    };
    let (occurred, stamp, day) = posted(book, c, line, row, zone)?;
    if amount == 0 {
        book.skipped += 1;
        return Ok((currency, 0, day));
    }
    let order = some(row, c.order).map(seller::id);
    let transaction = cell(row, c.kind);
    let description = cell(row, c.description);
    let kind = kind(
        transaction,
        cell(row, c.amount_type),
        description,
        amount,
        order.is_some(),
    );
    // A row has no id of its own, so it is known by what it is, the refund or order it belongs to, and its time.
    let key = some(row, c.adjustment)
        .map(seller::id)
        .or_else(|| order.clone())
        .unwrap_or_else(|| payout.to_owned());
    let base = match (kind, &order) {
        (Kind::Sale, Some(o)) => o.clone(),
        _ => format!("{}-{}_{key}_{stamp}", slug(transaction), slug(description)),
    };
    let id = seller::fresh(ids, &base);
    match kind {
        Kind::Sale => {
            let refs = [("payout", payout)];
            book.push(
                line,
                seller::movement("payment", &id, &occurred, amount, &currency, &refs),
            );
        }
        Kind::Refund => {
            let returned = amount
                .checked_neg()
                .ok_or_else(|| book.at(line, "the amount overflows"))?;
            let mut refs: Vec<(&str, &str)> = Vec::new();
            refs.extend(order.as_deref().map(|o| ("payment", o)));
            refs.push(("payout", payout));
            book.push(
                line,
                seller::movement("refund", &id, &occurred, returned, &currency, &refs),
            );
        }
        Kind::Fee => {
            let r = stripe::transfer(&id, &occurred, amount, &currency, None, Some(payout));
            book.transfer(line, r)?;
        }
        Kind::Dispute | Kind::Order => {
            let cited = Some(("payment", order.as_deref().unwrap_or(&id)));
            let r = stripe::transfer(&id, &occurred, amount, &currency, cited, Some(payout));
            book.transfer(line, r)?;
        }
        Kind::Adjustment => {
            book.adjusted(description);
            let cited = Some(("transfer", id.as_str()));
            let r = stripe::transfer(&id, &occurred, amount, &currency, cited, Some(payout));
            book.transfer(line, r)?;
        }
    }
    Ok((currency, amount, day))
}

// When Amazon posted the row, by its posted-date-time, else its posted-date: as a record writes it, as seconds since
// 1970 for its id, and its day.
fn posted(
    book: &Book,
    c: &Columns,
    line: usize,
    row: &[String],
    zone: &Zone,
) -> Result<(String, i64, Date), Error> {
    if let Some(written) = some(row, c.posted) {
        let bad = || {
            book.at(
                line,
                "the posted-date-time is not a time such as 2026-10-02 15:14:17 UTC",
            )
        };
        let at = if let Some(at) = seller::zoned(written) {
            at
        } else {
            let naive = seller::naive(written).ok_or_else(bad)?;
            seller::placed(book, line, naive, None, zone)?
        };
        let text = seller::rfc3339(at).ok_or_else(bad)?;
        return Ok((text, at.unix_timestamp(), at.date()));
    }
    let day = some(row, c.posted_day)
        .and_then(|d| csv::date(d, "%Y-%m-%d"))
        .ok_or_else(|| book.at(line, "the posted-date is not a day such as 2026-10-02"))?;
    Ok((
        day.to_string(),
        day.midnight().assume_utc().unix_timestamp(),
        day,
    ))
}

// A name Amazon writes, as an id's part: ASCII letters and digits, anything else a dash.
fn slug(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}
