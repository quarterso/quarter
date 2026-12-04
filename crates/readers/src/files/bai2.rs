// SPDX-License-Identifier: Apache-2.0
use time::Date;

use super::{Entry, Id, Out, digits, iso_currency, yymmdd};
use crate::{Error, SAMPLE, spoken};

const OPENING_LEDGER: u32 = 10;
const CLOSING_LEDGER: u32 = 15;

// Fields end at a comma, and the record ends at the first slash.
struct Fields<'a>(Option<&'a str>);

impl<'a> Fields<'a> {
    fn next(&mut self) -> &'a str {
        let Some(rest) = self.0 else { return "" };
        let (field, more) = rest
            .split_once(',')
            .map_or((rest, None), |(f, m)| (f, Some(m)));
        if let Some((field, _)) = field.split_once('/') {
            self.0 = None;
            field
        } else {
            self.0 = more;
            field
        }
    }

    fn done(&self) -> bool {
        self.0
            .is_none_or(|r| r.trim().is_empty() || r.starts_with('/'))
    }

    // A detail's text runs to the end of the record.
    fn text(&self) -> &'a str {
        let text = self.0.unwrap_or("");
        text.strip_suffix('/').unwrap_or(text)
    }
}

struct Rec {
    at: usize,
    physical: u64,
    code: String,
    body: String,
    // A detail whose text ran on, as first keyed with each continuation joined by a comma.
    keyed: Option<String>,
}

fn records(text: &str, out: &Out) -> Result<Vec<Rec>, Error> {
    let mut recs: Vec<Rec> = Vec::new();
    for (i, line) in text.lines().enumerate().flat_map(|(i, l)| {
        let l = l.trim_end();
        let parts = if l.is_empty() {
            Vec::new()
        } else {
            on_one_line(l)
        };
        parts.into_iter().map(move |p| (i, p))
    }) {
        let (code, body) = line
            .split_once(',')
            .unwrap_or((line.trim_end_matches('/'), ""));
        if code == "88" {
            let last = recs
                .last_mut()
                .ok_or_else(|| out.at(i + 1, "a continuation record continues nothing"))?;
            // A detail's text runs on into its continuation; any other field ends where its record does.
            let text = last.code == "16" && in_text(&last.body, out);
            if text && last.keyed.is_none() {
                last.keyed = Some(last.body.clone());
            }
            if let Some(keyed) = &mut last.keyed {
                join(keyed, body, true);
            }
            join(&mut last.body, body, !text);
            last.physical += 1;
        } else {
            recs.push(Rec {
                at: i + 1,
                physical: 1,
                code: code.into(),
                body: body.into(),
                keyed: None,
            });
        }
    }
    Ok(recs)
}

// Some writers put several records on one line, each ended by its slash. A slash, then blanks, then a record
// code and its comma starts the next record. A detail's text holding that same run would be split there too.
fn on_one_line(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (k, _) in line.match_indices('/') {
        let after = &line[k + 1..];
        let next = after.trim_start_matches([' ', '\t']);
        let opens = matches!(
            next.get(..3),
            Some("01," | "02," | "03," | "16," | "49," | "88," | "98," | "99,")
        );
        if opens && next.len() < after.len() {
            parts.push(&line[start..=k]);
            start = line.len() - next.len();
        }
    }
    parts.push(&line[start..]);
    parts
}

fn join(joined: &mut String, body: &str, comma: bool) {
    let kept = joined.strip_suffix('/').unwrap_or(joined).len();
    joined.truncate(kept);
    if comma {
        joined.push(',');
    }
    joined.push_str(body);
}

// Whether a detail's record has reached its text field, which no slash ends.
fn in_text(body: &str, out: &Out) -> bool {
    let mut f = Fields(Some(body));
    f.next();
    f.next();
    funds(&mut f, 0, out).is_ok() && {
        f.next();
        f.0.is_some_and(|rest| rest.contains(',') && !rest.ends_with('/'))
    }
}

fn signed(text: &str) -> Option<i64> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !digits(unsigned) {
        return None;
    }
    let n: i64 = unsigned.parse().ok()?;
    Some(if text.starts_with('-') { -n } else { n })
}

struct Account {
    at: usize,
    key: String,
    number: String,
    currency: String,
    // Neither the group nor the account names a currency, so it is the BAI2 default.
    defaulted: bool,
    records: u64,
    control: i64,
    opening: Option<i64>,
    closing: Option<i64>,
    net: i64,
}

struct Group {
    at: usize,
    originator: String,
    day: Date,
    currency: String,
    defaulted: bool,
    records: u64,
    control: i64,
    accounts: u64,
}

#[derive(Default)]
struct Reader {
    group: Option<Group>,
    account: Option<Account>,
    records: u64,
    control: i64,
    groups: u64,
    closed: bool,
}

fn whole(text: &str, what: &str, line: usize, out: &Out) -> Result<i64, Error> {
    signed(text).ok_or_else(|| out.at(line, &format!("the {what} is not a whole number")))
}

fn add(total: i64, value: i64, line: usize, out: &Out) -> Result<i64, Error> {
    total
        .checked_add(value)
        .ok_or_else(|| out.at(line, "the amounts overflow"))
}

fn count(text: &str, what: &str, line: usize, out: &Out) -> Result<u64, Error> {
    u64::try_from(whole(text, what, line, out)?)
        .map_err(|_| out.at(line, &format!("the {what} is negative")))
}

pub(super) fn read(text: &str, out: &mut Out) -> Result<(), Error> {
    let mut r = Reader::default();
    for (n, rec) in records(text, out)?.iter().enumerate() {
        let line = rec.at;
        if r.closed {
            return Err(out.at(line, "a record follows the file trailer"));
        }
        if (n == 0) != (rec.code == "01") {
            return Err(out.at(line, "the file does not open with its one file header"));
        }
        r.records += rec.physical;
        if let Some(g) = r.group.as_mut() {
            g.records += rec.physical;
        }
        if let Some(a) = r.account.as_mut() {
            a.records += rec.physical;
        }
        let mut f = Fields(Some(&rec.body));
        match (rec.code.as_str(), r.group.is_some(), r.account.is_some()) {
            ("01", _, _) => {
                for _ in 0..7 {
                    f.next();
                }
                if f.next() != "2" {
                    return Err(out.at(line, "the file header is not BAI version 2"));
                }
            }
            ("02", false, _) => r.group = Some(group(&mut f, rec, out)?),
            ("03", true, false) => r.account = Some(r.open_account(&mut f, rec, out)?),
            ("16", _, true) => {
                r.detail(&mut f, rec.keyed.as_deref().unwrap_or(&rec.body), line, out)?;
            }
            ("49", _, true) => r.close_account(&mut f, line, out)?,
            ("98", true, false) => r.close_group(&mut f, line, out)?,
            ("99", false, _) => r.close_file(&mut f, line, out)?,
            ("02" | "03" | "16" | "49" | "98" | "99", _, _) => {
                return Err(out.at(line, "the record is out of order"));
            }
            _ => return Err(out.at(line, "the record code is not one BAI2 defines")),
        }
    }
    if !r.closed {
        return Err(out.refuse("the file ends before its file trailer"));
    }
    Ok(())
}

fn currency(code: &str, default: &str, line: usize, out: &Out) -> Result<String, Error> {
    match code {
        "" => Ok(default.into()),
        c if iso_currency(c) => Ok(c.into()),
        _ => Err(out.at(line, "the currency is not a 3-letter ISO 4217 code")),
    }
}

fn group(f: &mut Fields, rec: &Rec, out: &Out) -> Result<Group, Error> {
    let line = rec.at;
    let (_, originator, _, day) = (f.next(), f.next(), f.next(), f.next());
    let day = yymmdd(day).ok_or_else(|| out.at(line, "the as-of date is not a YYMMDD date"))?;
    f.next();
    let code = f.next();
    Ok(Group {
        at: line,
        originator: originator.into(),
        day,
        // BAI2's default where the group names no currency.
        currency: currency(code, "USD", line, out)?,
        defaulted: code.is_empty(),
        records: rec.physical,
        control: 0,
        accounts: 0,
    })
}

impl Reader {
    fn open_account(&self, f: &mut Fields, rec: &Rec, out: &Out) -> Result<Account, Error> {
        let line = rec.at;
        let g = self.group.as_ref().expect("matched with a group");
        let number = f.next();
        let code = f.next();
        let mut a = Account {
            at: line,
            key: out.account(&g.originator, number, line)?,
            number: number.into(),
            currency: currency(code, &g.currency, line, out)?,
            defaulted: code.is_empty() && g.defaulted,
            records: rec.physical,
            control: 0,
            opening: None,
            closing: None,
            net: 0,
        };
        while !f.done() {
            let (code, given) = (f.next(), f.next());
            f.next();
            funds(f, line, out)?;
            // Some writers end the account record with blank fields where a summary would be: no summary at all.
            if code.is_empty() {
                if given.is_empty() {
                    continue;
                }
                return Err(out.at(line, "an amount has no type code"));
            }
            let code: u32 = code
                .parse()
                .ok()
                .filter(|_| digits(code))
                .ok_or_else(|| out.at(line, "a type code is not a number"))?;
            if given.is_empty() {
                continue;
            }
            let value = whole(given, "amount", line, out)?;
            a.control = add(a.control, value, line, out)?;
            match code {
                OPENING_LEDGER => a.opening = Some(value),
                CLOSING_LEDGER => a.closing = Some(value),
                _ => {}
            }
        }
        Ok(a)
    }

    fn detail(
        &mut self,
        f: &mut Fields,
        body: &str,
        line: usize,
        out: &mut Out,
    ) -> Result<(), Error> {
        let day = self.group.as_ref().expect("matched with a group").day;
        let a = self.account.as_mut().expect("matched with an account");
        let code: u32 = f.next().parse().unwrap_or(0);
        let given = f.next();
        let value: i64 = given
            .parse()
            .ok()
            .filter(|_| digits(given))
            .ok_or_else(|| out.at(line, "the amount is not a whole number"))?;
        funds(f, line, out)?;
        let (bank_ref, customer_ref) = (f.next(), f.next());
        let text = f.text();
        // A Stripe deposit's payout id rides in the customer or bank reference, or in the text.
        let payout = super::payout_in([Some(customer_ref), Some(bank_ref), Some(text)]);
        let credit = match code {
            100..=399 => true,
            400..=699 => false,
            890 => {
                out.skipped += 1;
                return Ok(());
            }
            _ => return Err(out.at(line, "the type code is not a credit or debit")),
        };
        a.control = add(a.control, value, line, out)?;
        let amount_minor = if credit { value } else { -value };
        a.net = add(a.net, amount_minor, line, out)?;
        // A detail carries no date of its own, so the group's as-of date keys it.
        let keyed = format!("{day},{body}");
        let e = Entry {
            at: line,
            id: Id::Text(&keyed),
            day,
            amount_minor,
            currency: &a.currency,
            name: Some(text).filter(|t| !t.trim().is_empty()),
            party_id: None,
            payout,
            paid_to: None,
            status: None,
            references: vec![("bank", bank_ref), ("customer", customer_ref)],
        };
        if a.defaulted {
            out.defaulted_currency.push(line);
        }
        out.push(&a.key, e)
    }

    fn close_account(&mut self, f: &mut Fields, line: usize, out: &mut Out) -> Result<(), Error> {
        let a = self.account.take().expect("matched with an account");
        let control = whole(f.next(), "account control total", line, out)?;
        if control != a.control || count(f.next(), "record count", line, out)? != a.records {
            return Err(out.at(
                line,
                &format!(
                    "the account trailer does not tie to the account opened on line {}",
                    a.at
                ),
            ));
        }
        if let (Some(open), Some(close)) = (a.opening, a.closing)
            && open.checked_add(a.net) != Some(close)
        {
            let gap = i128::from(close) - i128::from(open) - i128::from(a.net);
            return Err(out.at(
                line,
                &format!(
                    "the opening balance plus the entries does not equal the closing balance (difference {}): {SAMPLE}",
                    spoken(gap, &a.currency)
                ),
            ));
        }
        let g = self.group.as_mut().expect("matched with a group");
        g.control = add(g.control, a.control, line, out)?;
        g.accounts += 1;
        out.statement(&a.number, &a.currency, a.closing);
        Ok(())
    }

    fn close_group(&mut self, f: &mut Fields, line: usize, out: &Out) -> Result<(), Error> {
        let g = self.group.take().expect("matched with a group");
        let tied = whole(f.next(), "group control total", line, out)? == g.control
            && count(f.next(), "account count", line, out)? == g.accounts
            && count(f.next(), "record count", line, out)? == g.records;
        if !tied {
            return Err(out.at(
                line,
                &format!(
                    "the group trailer does not tie to the group opened on line {}",
                    g.at
                ),
            ));
        }
        self.control = add(self.control, g.control, line, out)?;
        self.groups += 1;
        Ok(())
    }

    fn close_file(&mut self, f: &mut Fields, line: usize, out: &Out) -> Result<(), Error> {
        let tied = whole(f.next(), "file control total", line, out)? == self.control
            && count(f.next(), "group count", line, out)? == self.groups
            && count(f.next(), "record count", line, out)? == self.records;
        if !tied {
            return Err(out.at(line, "the file trailer does not tie to its groups"));
        }
        self.closed = true;
        Ok(())
    }
}

// The funds type's own fields follow it: value dates, an availability split or a distribution.
fn funds(f: &mut Fields, line: usize, out: &Out) -> Result<(), Error> {
    let extra = match f.next() {
        "" | "Z" | "0" | "1" | "2" => 0,
        "V" => 2,
        "S" => 3,
        "D" => {
            let n = f.next();
            n.parse::<usize>()
                .ok()
                .filter(|&count| digits(n) && count <= 64)
                .map(|count| count * 2)
                .ok_or_else(|| out.at(line, "the distribution count is not a small number"))?
        }
        _ => return Err(out.at(line, "the funds type is not one BAI2 defines")),
    };
    for _ in 0..extra {
        f.next();
    }
    Ok(())
}
