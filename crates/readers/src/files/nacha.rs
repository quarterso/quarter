// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use super::{Entry, Id, Out, digits, hash, processor, yymmdd};
use crate::Error;

const RECORD: usize = 94;

#[derive(Default)]
struct Totals {
    entries: u64,
    hash: u64,
    debit: u64,
    credit: u64,
}

impl Totals {
    fn add(&mut self, t: &Totals) {
        self.entries += t.entries;
        self.hash += t.hash;
        self.debit += t.debit;
        self.credit += t.credit;
    }
}

struct Batch {
    at: usize,
    class: String,
    sec: String,
    number: String,
    // None when the effective entry date is zero or blank: its entries wait for the batch control.
    day: Option<time::Date>,
    held: Vec<Held>,
    totals: Totals,
    entry: bool,
}

// An entry as read, before its day is known.
struct Held {
    rec: String,
    line: usize,
    credit: bool,
    amount: u64,
    // A return addenda (type 99) follows it.
    returned: bool,
}

// Each trace already keyed in the file, by day and trace, with its batch number and line.
type Traces = HashMap<String, (String, usize)>;

// Positions are the 1-based, inclusive columns of the NACHA record layouts.
fn field(rec: &str, from: usize, to: usize) -> &str {
    &rec[from - 1..to]
}

fn records(text: &str, out: &Out) -> Result<Vec<String>, Error> {
    if !text.is_ascii() {
        return Err(out.refuse("it holds characters outside ASCII"));
    }
    let text = text.trim_end_matches(['\r', '\n']);
    if !text.contains('\n') {
        if !text.len().is_multiple_of(RECORD) {
            return Err(out.refuse("it is not a run of 94-character records"));
        }
        return Ok(text
            .as_bytes()
            .chunks(RECORD)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect());
    }
    text.split('\n')
        .enumerate()
        .map(|(i, l)| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            if l.len() > RECORD {
                return Err(out.at(i + 1, "the record is longer than 94 characters"));
            }
            // Trailing blanks are often trimmed by the tool that wrote the file.
            Ok(format!("{l:<RECORD$}"))
        })
        .collect()
}

fn aba(routing: &str) -> bool {
    let d: Vec<u32> = routing.chars().filter_map(|c| c.to_digit(10)).collect();
    d.len() == 9
        && (3 * (d[0] + d[3] + d[6]) + 7 * (d[1] + d[4] + d[7]) + d[2] + d[5] + d[8])
            .is_multiple_of(10)
}

fn number(
    rec: &str,
    (from, to): (usize, usize),
    line: usize,
    what: &str,
    out: &Out,
) -> Result<u64, Error> {
    let f = field(rec, from, to).trim_start();
    f.parse::<u64>()
        .ok()
        .filter(|_| digits(f))
        .ok_or_else(|| out.at(line, &format!("the {what} is not a number")))
}

// Debit, credit, count and hash fields, at their columns in a batch or file control record.
fn tied(
    rec: &str,
    cols: [(usize, usize); 4],
    t: &Totals,
    line: usize,
    out: &Out,
) -> Result<bool, Error> {
    Ok(number(rec, cols[0], line, "entry count", out)? == t.entries
        && number(rec, cols[1], line, "entry hash", out)? == t.hash % 10_000_000_000
        && number(rec, cols[2], line, "debit total", out)? == t.debit
        && number(rec, cols[3], line, "credit total", out)? == t.credit)
}

fn entry(rec: &str, b: &mut Batch, line: usize, out: &Out) -> Result<(bool, u64), Error> {
    let credit = match number(rec, (2, 3), line, "transaction code", out)? % 10 {
        1..=4 => true,
        5..=9 => false,
        _ => return Err(out.at(line, "the transaction code is not a credit or debit")),
    };
    if !aba(field(rec, 4, 12)) {
        return Err(out.at(line, "the receiving routing number fails its check digit"));
    }
    let amount = number(rec, (30, 39), line, "amount", out)?;
    if !digits(field(rec, 80, 94)) {
        return Err(out.at(line, "the trace number is not 15 digits"));
    }
    b.totals.entries += 1;
    b.totals.hash += number(rec, (4, 11), line, "routing number", out)?;
    if credit {
        b.totals.credit += amount;
    } else {
        b.totals.debit += amount;
    }
    b.entry = true;
    Ok((credit, amount))
}

// Trace numbers restart in every file, so the effective date scopes them. A trace is unique within its batch,
// not across the batches of a file (Federal Reserve Bank of Atlanta, "ACH: No Trace Left Behind", 2017), so a
// trace that a later batch repeats is keyed by its batch number too. A file read before this rule had no
// repeated trace, so it keeps every id it had.
fn trace(
    rec: &str,
    day: time::Date,
    batch: &str,
    line: usize,
    seen: &mut Traces,
    out: &Out,
) -> Result<String, Error> {
    let key = format!("{day},{}", field(rec, 80, 94));
    match seen.get(&key) {
        None => {
            seen.insert(key.clone(), (batch.to_owned(), line));
            Ok(hash(&key))
        }
        Some((first_batch, first)) if first_batch == batch => Err(out.at(
            line,
            &format!("the trace number repeats the one on line {first} in the same batch"),
        )),
        Some(_) => Ok(hash(&format!("{day},{batch},{}", field(rec, 80, 94)))),
    }
}

fn push(
    own: &str,
    day: time::Date,
    batch: &str,
    held: &Held,
    seen: &mut Traces,
    out: &mut Out,
) -> Result<(), Error> {
    let (rec, line) = (held.rec.as_str(), held.line);
    if held.amount == 0 {
        out.skipped += 1;
        return Ok(());
    }
    let amount = i64::try_from(held.amount).map_err(|_| out.at(line, "the amount is too large"))?;
    let paid_to = out.account(field(rec, 4, 12), field(rec, 13, 29).trim(), line)?;
    let trace = trace(rec, day, batch, line, seen, out)?;
    let e = Entry {
        at: line,
        id: Id::Bank(&trace),
        day,
        // The originator's view: a credit entry pays the receiver.
        amount_minor: if held.credit { -amount } else { amount },
        currency: "USD",
        name: Some(field(rec, 55, 76)),
        party_id: None,
        payout: None,
        paid_to: Some(paid_to),
        status: None,
        references: Vec::new(),
    };
    out.push(own, e)
}

// A return, a notification of change (COR) or an enrollment (ENR) batch may leave its effective entry date zero
// or blank, and such a batch reads as of the file creation date. Every other batch must date its entries.
fn undated(
    b: &Batch,
    own: &str,
    created: Option<time::Date>,
    seen: &mut Traces,
    out: &mut Out,
) -> Result<(), Error> {
    let returns = !b.held.is_empty() && b.held.iter().all(|e| e.returned);
    if !(returns || b.sec == "COR" || b.sec == "ENR") {
        return Err(out.at(b.at, "the effective entry date is not a YYMMDD date"));
    }
    let why = format!(
        "the batch on line {} has no effective entry date, and the file creation date is not a YYMMDD date",
        b.at
    );
    let day = created.ok_or_else(|| out.at(1, &why))?;
    if out.not_proved.is_empty() {
        out.not_proved.push(processor::gap(
            "the day of each entry in a return, COR or ENR batch with a zero or blank effective entry date, \
             read as the file creation date; for returns this rests on one search summary of a Nacha rule-change \
             document (an ACH Operator may replace an invalid effective date on a return), not on the Nacha \
             Operating Rules text",
            "the settlement date the bank shows for each entry on its statement",
        ));
    }
    for e in &b.held {
        push(own, day, &b.number, e, seen, out)?;
    }
    Ok(())
}

// An entry is pushed at once in a dated batch, and waits for the batch control in an undated one.
fn add(
    rec: &str,
    line: usize,
    b: &mut Batch,
    own: &str,
    seen: &mut Traces,
    out: &mut Out,
) -> Result<(), Error> {
    let (credit, amount) = entry(rec, b, line, out)?;
    let read = Held {
        rec: rec.to_owned(),
        line,
        credit,
        amount,
        returned: false,
    };
    if let Some(day) = b.day {
        push(own, day, &b.number, &read, seen, out)
    } else {
        b.held.push(read);
        Ok(())
    }
}

fn open(rec: &str, line: usize, out: &Out) -> Result<Batch, Error> {
    let date = field(rec, 70, 75);
    let day = match yymmdd(date) {
        Some(day) => Some(day),
        // Only a return, COR or ENR batch may; the batch control decides.
        None if date == "000000" || date.trim().is_empty() => None,
        None => return Err(out.at(line, "the effective entry date is not a YYMMDD date")),
    };
    Ok(Batch {
        at: line,
        class: field(rec, 2, 4).into(),
        sec: field(rec, 51, 53).into(),
        number: field(rec, 88, 94).into(),
        day,
        held: Vec::new(),
        totals: Totals::default(),
        entry: false,
    })
}

pub(super) fn read(text: &str, out: &mut Out) -> Result<(), Error> {
    let recs = records(text, out)?;
    let head = recs.first().map_or("", String::as_str);
    if !head.starts_with('1') {
        return Err(out.at(1, "the file does not open with a file header record"));
    }
    if field(head, 35, 37) != "094" || field(head, 38, 39) != "10" || field(head, 40, 40) != "1" {
        return Err(out.at(
            1,
            "the file header does not give 94-character records in blocks of 10",
        ));
    }
    // The immediate destination and origin, so a resent file keeps its ids.
    let own = out.account(field(head, 4, 13).trim(), field(head, 14, 23).trim(), 1)?;
    let created = yymmdd(field(head, 24, 29));
    let mut seen = Traces::new();
    let (mut batch, mut file, mut batches) = (None::<Batch>, Totals::default(), 0u64);
    let mut control = None;
    for (i, rec) in recs.iter().enumerate().skip(1) {
        let line = i + 1;
        if control.is_some() {
            if rec.bytes().any(|b| b != b'9') {
                return Err(out.at(
                    line,
                    "only block padding of nines may follow the file control record",
                ));
            }
            continue;
        }
        match (rec.as_bytes()[0], batch.as_mut()) {
            (b'5', None) => batch = Some(open(rec, line, out)?),
            (b'6', Some(b)) => add(rec, line, b, &own, &mut seen, out)?,
            (b'7', Some(b)) if b.entry => {
                b.totals.entries += 1;
                if field(rec, 2, 3) == "99"
                    && let Some(e) = b.held.last_mut()
                {
                    e.returned = true;
                }
            }
            (b'8', Some(b)) => {
                let same = field(rec, 2, 4) == b.class && field(rec, 88, 94) == b.number;
                if !same
                    || !tied(
                        rec,
                        [(5, 10), (11, 20), (21, 32), (33, 44)],
                        &b.totals,
                        line,
                        out,
                    )?
                {
                    let why = format!(
                        "the batch control does not tie to the batch opened on line {}",
                        b.at
                    );
                    return Err(out.at(line, &why));
                }
                if b.day.is_none() {
                    undated(b, &own, created, &mut seen, out)?;
                }
                file.add(&b.totals);
                batches += 1;
                batch = None;
            }
            (b'9', None) => {
                let count = number(rec, (2, 7), line, "batch count", out)?;
                if count != batches
                    || !tied(
                        rec,
                        [(14, 21), (22, 31), (32, 43), (44, 55)],
                        &file,
                        line,
                        out,
                    )?
                {
                    return Err(out.at(line, "the file control does not tie to its batches"));
                }
                control = Some((line, number(rec, (8, 13), line, "block count", out)?));
            }
            (b'5' | b'6' | b'7' | b'8' | b'9', _) => {
                return Err(out.at(line, "the record is out of order"));
            }
            _ => return Err(out.at(line, "the record type is not 1, 5, 6, 7, 8 or 9")),
        }
    }
    let Some((at, blocks)) = control else {
        return Err(out.refuse("the file ends before its file control record"));
    };
    if blocks != recs.len().div_ceil(10) as u64 {
        return Err(out.at(at, "the block count does not match the records in the file"));
    }
    Ok(())
}
