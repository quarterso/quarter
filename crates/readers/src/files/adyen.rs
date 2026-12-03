// SPDX-License-Identifier: Apache-2.0
// Adyen's settlement details report: one row per settled movement of a batch, and the batch's MerchantPayout row,
// all in the net currency the batch pays out in.

use std::collections::{HashMap, HashSet};

use time::{Date, OffsetDateTime};

use super::processor::{Zone, gap, payout_record};
use super::seller::{self, Book, Export, Heads, Read, cell, some};
use crate::{Error, stripe};

const EXPORT: Export = Export::AdyenSettlement;
// The fee columns of a row, in its net currency.
const FEES: [&str; 4] = [
    "Commission (NC)",
    "Markup (NC)",
    "Scheme Fees (NC)",
    "Interchange (NC)",
];

struct Columns {
    psp: usize,
    created: usize,
    zone: Option<usize>,
    kind: usize,
    modification: usize,
    gross_currency: usize,
    gross_debit: usize,
    gross_credit: usize,
    net_currency: usize,
    net_debit: usize,
    net_credit: usize,
    batch: usize,
    fees: Vec<usize>,
}

impl Columns {
    fn new(h: &Heads) -> Result<Columns, Error> {
        let mut fees = Vec::new();
        for name in FEES {
            fees.extend(h.find(name)?);
        }
        Ok(Columns {
            psp: h.need("Psp Reference")?,
            created: h.need("Creation Date")?,
            zone: h.either(&["TimeZone", "Time Zone"])?,
            kind: h.need("Type")?,
            modification: h.need("Modification Reference")?,
            gross_currency: h.need("Gross Currency")?,
            gross_debit: h.need("Gross Debit (GC)")?,
            gross_credit: h.need("Gross Credit (GC)")?,
            net_currency: h.need("Net Currency")?,
            net_debit: h.need("Net Debit (NC)")?,
            net_credit: h.need("Net Credit (NC)")?,
            batch: h.need("Batch Number")?,
            fees,
        })
    }
}

// The bank statement names an Adyen payout by the TX...XT reference its MerchantPayout row begins with.
fn payout_id(modification: &str, batch: &str, currency: &str) -> String {
    modification
        .split(|c: char| c.is_whitespace() || c == ',')
        .find(|w| w.len() > 4 && w.starts_with("TX") && w.ends_with("XT"))
        .map_or_else(|| format!("batch_{batch}_{currency}"), str::to_owned)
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
        "the batches still open when the report was run, whose rows cite no payout yet",
        "the settlement details report of a later batch, imported beside this file",
    ));
    // A batch pays out once per net currency, so its rows find their payout before any is read.
    let mut payouts: HashMap<(&str, String), String> = HashMap::new();
    for (line, row) in rows {
        h.whole(*line, row)?;
        if cell(row, c.kind).eq_ignore_ascii_case("MerchantPayout") {
            let currency = cell(row, c.net_currency).to_ascii_uppercase();
            let batch = cell(row, c.batch);
            let id = payout_id(cell(row, c.modification), batch, &currency);
            if payouts.insert((batch, currency), id).is_some() {
                return Err(book.at(
                    *line,
                    "a second MerchantPayout row for the same Batch Number and Net Currency",
                ));
            }
        }
    }
    let mut ids = HashSet::new();
    for (line, row) in rows {
        let currency = cell(row, c.net_currency).to_ascii_uppercase();
        let payout = payouts
            .get(&(cell(row, c.batch), currency))
            .map(String::as_str);
        take(
            &mut book,
            &c,
            (*line, row.as_slice()),
            payout,
            (today, zone, &mut ids),
        )?;
    }
    book.finish(zone, rows.is_empty())
}

#[allow(clippy::too_many_lines)]
fn take(
    book: &mut Book,
    c: &Columns,
    (line, row): (usize, &[String]),
    payout: Option<&str>,
    (today, zone, ids): (Date, &Zone, &mut HashSet<String>),
) -> Result<(), Error> {
    let Some(currency) = seller::currency(cell(row, c.net_currency)) else {
        return Err(book.at(line, "the Net Currency is not a 3-letter ISO 4217 code"));
    };
    let at = created(book, c, line, row, zone)?;
    let occurred = seller::rfc3339(at).ok_or_else(|| book.at(line, "the time is out of range"))?;
    let money = |i: usize, code: &str| -> Result<i64, Error> {
        let text = cell(row, i);
        if text.is_empty() {
            return Ok(0);
        }
        seller::money(text, '.', code)
            .ok_or_else(|| book.at(line, "an amount is not one Quarter can read"))
    };
    // What the row moves in the net currency, credit less debit.
    let net = money(c.net_credit, &currency)?
        .checked_sub(money(c.net_debit, &currency)?)
        .ok_or_else(|| book.at(line, "the net overflows"))?;
    let kind = cell(row, c.kind);
    let psp = some(row, Some(c.psp)).map(seller::id);
    // A row is known by its modification's PSP reference, 16 letters and digits; one with words there instead,
    // such as Reserve or Chargeback fee, by its type, batch and time.
    let own = |ids: &mut HashSet<String>| {
        let modification = cell(row, c.modification);
        let usable =
            modification.len() >= 16 && modification.bytes().all(|b| b.is_ascii_alphanumeric());
        let base = if usable {
            seller::id(modification)
        } else {
            format!(
                "{}_{}_{}",
                kind.to_ascii_lowercase(),
                cell(row, c.batch),
                at.unix_timestamp()
            )
        };
        seller::fresh(ids, &base)
    };
    let mut refs: Vec<(&str, &str)> = Vec::new();
    match kind {
        "MerchantPayout" => {
            let Some(id) = payout else {
                return Err(book.at(line, "the MerchantPayout row has no Batch Number"));
            };
            let amount = net
                .checked_neg()
                .ok_or_else(|| book.at(line, "the payout overflows"))?;
            book.push(
                line,
                payout_record(id, amount, &currency, at.date(), today, None),
            );
        }
        "Settled" => {
            let gross = sold(c, row, &currency, net, &money)?;
            let id = seller::fresh(
                ids,
                &psp.clone()
                    .unwrap_or_else(|| format!("settled_{}", at.unix_timestamp())),
            );
            refs.extend(payout.map(|p| ("payout", p)));
            book.push(
                line,
                seller::movement("payment", &id, &occurred, gross, &currency, &refs),
            );
            let fee = net
                .checked_sub(gross)
                .ok_or_else(|| book.at(line, "the fee overflows"))?;
            let fee_id = format!("fee_{id}");
            book.transfer(
                line,
                stripe::transfer(&fee_id, &occurred, fee, &currency, None, payout),
            )?;
        }
        "Refunded" | "RefundedExternally" => {
            let id = own(ids);
            let returned = if same_currency(c, row, &currency) {
                money(c.gross_debit, &currency)?.checked_sub(money(c.gross_credit, &currency)?)
            } else {
                net.checked_neg()
            }
            .ok_or_else(|| book.at(line, "the refund overflows"))?;
            refs.extend(psp.as_deref().map(|p| ("payment", p)));
            refs.extend(payout.map(|p| ("payout", p)));
            book.push(
                line,
                seller::movement("refund", &id, &occurred, returned, &currency, &refs),
            );
            // A refund that costs more than it returns carries a fee.
            let fee = net
                .checked_add(returned)
                .ok_or_else(|| book.at(line, "the fee overflows"))?;
            let fee_id = format!("fee_{id}");
            book.transfer(
                line,
                stripe::transfer(&fee_id, &occurred, fee, &currency, None, payout),
            )?;
        }
        "Chargeback" | "ChargebackReversed" | "SecondChargeback" => {
            let id = own(ids);
            let cited = ("payment", psp.as_deref().unwrap_or(&id));
            book.transfer(
                line,
                stripe::transfer(&id, &occurred, net, &currency, Some(cited), payout),
            )?;
        }
        "Fee" | "InvoiceDeduction" => {
            let id = own(ids);
            book.transfer(
                line,
                stripe::transfer(&id, &occurred, net, &currency, None, payout),
            )?;
        }
        _ => {
            let id = own(ids);
            if net != 0 {
                book.adjusted(kind);
            }
            let cited = Some(("transfer", id.as_str()));
            book.transfer(
                line,
                stripe::transfer(&id, &occurred, net, &currency, cited, payout),
            )?;
        }
    }
    Ok(())
}

fn same_currency(c: &Columns, row: &[String], net_currency: &str) -> bool {
    cell(row, c.gross_currency).eq_ignore_ascii_case(net_currency)
}

// A sale's gross in the net currency: its gross credit when no currency was converted, else its net and fees.
fn sold(
    c: &Columns,
    row: &[String],
    currency: &str,
    net: i64,
    money: &dyn Fn(usize, &str) -> Result<i64, Error>,
) -> Result<i64, Error> {
    if same_currency(c, row, currency) {
        return money(c.gross_credit, currency);
    }
    let mut gross = net;
    for &i in &c.fees {
        gross = gross.saturating_add(money(i, currency)?);
    }
    Ok(gross)
}

// The row's Creation Date in the zone its row names, else the zone given.
fn created(
    book: &Book,
    c: &Columns,
    line: usize,
    row: &[String],
    zone: &Zone,
) -> Result<OffsetDateTime, Error> {
    let Some(written) = seller::naive(cell(row, c.created)) else {
        return Err(book.at(
            line,
            "the Creation Date is not a time such as 2026-10-02 09:17:45",
        ));
    };
    seller::placed(book, line, written, some(row, c.zone), zone)
}
