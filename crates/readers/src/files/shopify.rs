// SPDX-License-Identifier: Apache-2.0
// Shopify Payments exports: the payout transactions, one row per balance movement with the payout that carried it,
// and the payouts, one row per payout with its totals by kind.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use time::Date;
use time::macros::format_description;

use super::processor::{Zone, gap, payout_record};
use super::seller::{self, Book, Export, Heads, Read, cell, some};
use crate::{Error, stripe};

const TRANSACTIONS: Export = Export::ShopifyTransactions;
const PAYOUTS: Export = Export::ShopifyPayouts;

struct Columns {
    date: usize,
    kind: usize,
    order: Option<usize>,
    checkout: Option<usize>,
    status: Option<usize>,
    paid_on: usize,
    payout: usize,
    amount: usize,
    fee: usize,
    net: usize,
    currency: usize,
}

impl Columns {
    fn new(h: &Heads) -> Result<Columns, Error> {
        Ok(Columns {
            date: h.need("Transaction Date")?,
            kind: h.need("Type")?,
            order: h.find("Order")?,
            checkout: h.find("Checkout")?,
            status: h.find("Payout Status")?,
            paid_on: h.need("Payout Date")?,
            payout: h.need("Payout ID")?,
            amount: h.need("Amount")?,
            fee: h.need("Fee")?,
            net: h.need("Net")?,
            currency: h.need("Currency")?,
        })
    }
}

// A payout as the rows it carried add it up, as Stripe's reconciliation report settles one.
struct Payout {
    id: String,
    at: usize,
    currency: String,
    day: Date,
    net: i64,
    status: Option<String>,
}

pub(super) fn transactions(bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    let rows = seller::rows(TRANSACTIONS, bytes, ',')?;
    let Some(((head_line, header), rows)) = rows.split_first() else {
        return Err(seller::plain(TRANSACTIONS, "it is empty"));
    };
    let h = Heads::new(TRANSACTIONS, *head_line, header);
    let c = Columns::new(&h)?;
    let mut book = Book::new(TRANSACTIONS);
    if c.checkout.is_none() && c.order.is_none() {
        book.not_proved.push(gap(
            "the charge each refund or chargeback returns",
            "the Checkout or Order column of this export",
        ));
    }
    let mut r = Reader {
        c,
        ids: HashSet::new(),
        payouts: Vec::new(),
        held: HashMap::new(),
    };
    for (line, row) in rows {
        h.whole(*line, row)?;
        r.row(&mut book, *line, row)?;
    }
    for p in r.payouts {
        let record = payout_record(&p.id, p.net, &p.currency, p.day, today, p.status.as_deref());
        book.push(p.at, record);
    }
    book.finish(zone, rows.is_empty())
}

struct Reader {
    c: Columns,
    // Every id given, so no two rows share one.
    ids: HashSet<String>,
    payouts: Vec<Payout>,
    held: HashMap<String, usize>,
}

impl Reader {
    // Shopify gives a row no id of its own, so it is known by its checkout and its time; a repeat takes a count.
    fn fresh(&mut self, base: &str) -> String {
        seller::fresh(&mut self.ids, base)
    }

    fn row(&mut self, book: &mut Book, line: usize, row: &[String]) -> Result<(), Error> {
        let c = &self.c;
        let Some(at) = seller::zoned(cell(row, c.date)) else {
            return Err(book.at(
                line,
                "the Transaction Date is not a time such as 2026-10-02 21:46:13 -0700",
            ));
        };
        let occurred =
            seller::rfc3339(at).ok_or_else(|| book.at(line, "the time is out of range"))?;
        let Some(currency) = seller::currency(cell(row, c.currency)) else {
            return Err(book.at(line, "the Currency is not a 3-letter ISO 4217 code"));
        };
        let money = |i: usize, what: &str| {
            seller::money(cell(row, i), '.', &currency).ok_or_else(|| {
                book.at(
                    line,
                    &format!("the {what} is not an amount Quarter can read"),
                )
            })
        };
        let (amount, fee, net) = (
            money(c.amount, "Amount")?,
            money(c.fee, "Fee")?,
            money(c.net, "Net")?,
        );
        // Shopify writes the fee as a positive charge.
        if amount.checked_sub(fee) != Some(net) {
            return Err(book.at(line, "Amount less Fee is not Net"));
        }
        let kind = cell(row, c.kind).to_lowercase();
        let charge = some(row, c.checkout)
            .or_else(|| some(row, c.order))
            .map(seller::id);
        let payout = match some(row, Some(c.payout)) {
            Some(raw) => Some(self.settle(book, line, row, raw, (&currency, net))?),
            None => None,
        };
        let stamp = at.unix_timestamp();
        let slug: String = kind
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
            .collect();
        let named = charge.as_deref().unwrap_or("none");
        let mut refs: Vec<(&str, &str)> = Vec::new();
        let id = if kind == "charge" {
            let id = self.fresh(&charge.clone().unwrap_or_else(|| format!("charge_{stamp}")));
            refs.extend(payout.as_deref().map(|p| ("payout", p)));
            book.push(
                line,
                seller::movement("payment", &id, &occurred, amount, &currency, &refs),
            );
            id
        } else if kind == "refund" {
            let id = self.fresh(&format!("refund_{named}_{stamp}"));
            let outflow = amount
                .checked_neg()
                .ok_or_else(|| book.at(line, "the Amount overflows"))?;
            refs.extend(charge.as_deref().map(|ch| ("payment", ch)));
            refs.extend(payout.as_deref().map(|p| ("payout", p)));
            book.push(
                line,
                seller::movement("refund", &id, &occurred, outflow, &currency, &refs),
            );
            id
        } else {
            let id = self.fresh(&format!("{slug}_{named}_{stamp}"));
            // A chargeback names its charge; an adjustment or a reserve names itself.
            let cited = if kind.starts_with("chargeback") || kind.contains("dispute") {
                ("payment", charge.as_deref().unwrap_or(&id))
            } else {
                book.adjusted(&kind);
                ("transfer", id.as_str())
            };
            let record = stripe::transfer(
                &id,
                &occurred,
                amount,
                &currency,
                Some(cited),
                payout.as_deref(),
            );
            book.transfer(line, record)?;
            id
        };
        let charged = fee
            .checked_neg()
            .ok_or_else(|| book.at(line, "the Fee overflows"))?;
        let fee_id = format!("fee_{id}");
        book.transfer(
            line,
            stripe::transfer(
                &fee_id,
                &occurred,
                charged,
                &currency,
                None,
                payout.as_deref(),
            ),
        )
    }

    // The payout the row names, its net summed from its rows; one payout has one currency and one day.
    fn settle(
        &mut self,
        book: &Book,
        line: usize,
        row: &[String],
        raw: &str,
        (currency, net): (&str, i64),
    ) -> Result<String, Error> {
        let id = seller::id(raw);
        let day = cell(row, self.c.paid_on);
        let Ok(day) = Date::parse(day, format_description!("[year]-[month]-[day]")) else {
            return Err(book.at(line, "the Payout Date is not a day such as 2026-10-07"));
        };
        let status = some(row, self.c.status).map(str::to_lowercase);
        let Some(&i) = self.held.get(&id) else {
            self.held.insert(id.clone(), self.payouts.len());
            self.payouts.push(Payout {
                id: id.clone(),
                at: line,
                currency: currency.to_owned(),
                day,
                net,
                status,
            });
            return Ok(id);
        };
        let p = &mut self.payouts[i];
        if p.currency != currency || p.day != day {
            return Err(book.at(
                line,
                &format!(
                    "the Payout ID has another currency or Payout Date on line {}",
                    p.at
                ),
            ));
        }
        p.net = p
            .net
            .checked_add(net)
            .ok_or_else(|| book.at(line, "the payout overflows"))?;
        Ok(id)
    }
}

// The kinds a payouts export totals, beside Charges, Refunds and Fees, each read as a movement citing itself.
const OTHERS: [(&str, &str); 5] = [
    ("Adjustments", "adjustments"),
    ("Marketplace Sales Tax", "marketplace_sales_tax"),
    ("Advances", "advances"),
    ("Reserved Funds", "reserved_funds"),
    ("Retried Amount", "retried_amount"),
];

pub(super) fn payouts(bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    let rows = seller::rows(PAYOUTS, bytes, ',')?;
    let Some(((head_line, header), rows)) = rows.split_first() else {
        return Err(seller::plain(PAYOUTS, "it is empty"));
    };
    let h = Heads::new(PAYOUTS, *head_line, header);
    let paid_on = h.need("Payout Date")?;
    let charges = h.need("Charges")?;
    let refunds = h.need("Refunds")?;
    let fees = h.need("Fees")?;
    let total = h.need("Total")?;
    let currency = h.need("Currency")?;
    let status = h.find("Status")?;
    let reference = h.find("Bank Reference")?;
    let mut others = Vec::new();
    for (name, key) in OTHERS {
        if let Some(i) = h.find(name)? {
            others.push((i, key));
        }
    }
    let mut book = Book::new(PAYOUTS);
    book.not_proved.push(gap(
        "each charge, refund and fee, which Shopify's payouts export only totals per payout",
        "the payout transactions export, read with quarter import shopify-payout-transactions",
    ));
    let mut ids: HashMap<String, usize> = HashMap::new();
    for (line, row) in rows {
        let line = *line;
        h.whole(line, row)?;
        let Ok(day) = Date::parse(
            cell(row, paid_on),
            format_description!("[year]-[month]-[day]"),
        ) else {
            return Err(book.at(line, "the Payout Date is not a day such as 2026-10-07"));
        };
        let Some(code) = seller::currency(cell(row, currency)) else {
            return Err(book.at(line, "the Currency is not a 3-letter ISO 4217 code"));
        };
        let money = |i: usize, what: &str| {
            let text = cell(row, i);
            if text.is_empty() && i != total {
                return Ok(0);
            }
            seller::money(text, '.', &code).ok_or_else(|| {
                book.at(
                    line,
                    &format!("the {what} is not an amount Quarter can read"),
                )
            })
        };
        let parts = [
            ("charges", money(charges, "Charges")?),
            ("refunds", money(refunds, "Refunds")?),
            ("fees", money(fees, "Fees")?),
        ];
        let mut rest = Vec::new();
        for &(i, key) in &others {
            rest.push((key, money(i, key)?));
        }
        let net = money(total, "Total")?;
        let sum = parts
            .iter()
            .chain(&rest)
            .try_fold(0_i64, |sum, (_, v)| sum.checked_add(*v));
        if sum != Some(net) {
            return Err(book.at(line, "the payout's columns do not add up to its Total"));
        }
        // An older export has no Bank Reference, so its payout is known by its day and currency.
        let id = match some(row, reference) {
            Some(r) => seller::id(r),
            None => format!("payout_{day}_{code}"),
        };
        if let Some(first) = ids.insert(id.clone(), line) {
            return Err(book.at(line, &format!("the payout repeats the one on line {first}")));
        }
        let state = some(row, status).map(str::to_lowercase);
        book.push(
            line,
            payout_record(&id, net, &code, day, today, state.as_deref()),
        );
        let occurred = day.to_string();
        let payout = [("payout", id.as_str())];
        for (key, amount) in parts.into_iter().chain(rest) {
            totaled(
                &mut book,
                line,
                (key, amount),
                (&id, &occurred, &code),
                &payout,
            )?;
        }
    }
    book.finish(zone, rows.is_empty())
}

// One kind's total in a payout, as the record Stripe's path writes for it: charges as a payment, refunds as a
// refund paid out, fees as a fee, the rest as movements citing themselves.
fn totaled(
    book: &mut Book,
    line: usize,
    (key, amount): (&str, i64),
    (payout, occurred, currency): (&str, &str, &str),
    refs: &[(&str, &str)],
) -> Result<(), Error> {
    if amount == 0 {
        return Ok(());
    }
    let id = format!("{key}_{payout}");
    let record: Value = match key {
        "charges" => seller::movement("payment", &id, occurred, amount, currency, refs),
        "refunds" => {
            let outflow = amount
                .checked_neg()
                .ok_or_else(|| book.at(line, "the Refunds overflow"))?;
            seller::movement("refund", &id, occurred, outflow, currency, refs)
        }
        "fees" => {
            return book.transfer(
                line,
                stripe::transfer(&id, occurred, amount, currency, None, Some(payout)),
            );
        }
        _ => {
            book.adjusted(key);
            return book.transfer(
                line,
                stripe::transfer(
                    &id,
                    occurred,
                    amount,
                    currency,
                    Some(("transfer", id.as_str())),
                    Some(payout),
                ),
            );
        }
    };
    book.push(line, record);
    Ok(())
}
