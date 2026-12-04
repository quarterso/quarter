// SPDX-License-Identifier: Apache-2.0
// QuickBooks and Xero report exports read into records and the accounts they name; local files, no network.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::Date;

use crate::csv::{MAX_FILE_BYTES, amount, at, date, footer, refuse, rows, shape};
use crate::{Error, mask, name, party, places};

mod quickbooks;
#[cfg(test)]
mod tests;
mod xero;

const HEADER_ROWS: usize = 10;
// The forms a spreadsheet writes a date cell in when it saves the sheet as CSV.
const SHEET_DATES: [&str; 8] = [
    "%m/%d/%Y", "%d/%m/%Y", "%Y-%m-%d", "%m/%d/%y", "%d/%m/%y", "%d-%b-%y", "%d-%b-%Y", "%d %b %Y",
];
const ADD_COLUMNS: &str = "add the Debit and Credit columns to the report and export it again (in QuickBooks \
     Online: open the report, choose Columns, tick Debit and Credit)";
const SUMMARY_ROWS: &[&str] = &[
    "total",
    "opening balance",
    "closing balance",
    "beginning balance",
];

// A total, opening or closing row.
fn summary(text: &str) -> bool {
    SUMMARY_ROWS.contains(&text.to_lowercase().as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    QuickBooks,
    Xero,
}

impl System {
    pub fn name(self) -> &'static str {
        match self {
            System::QuickBooks => "quickbooks",
            System::Xero => "xero",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    GeneralLedger,
    TransactionList,
    Journal,
    TrialBalance,
    AccountList,
}

impl Report {
    pub fn name(self) -> &'static str {
        match self {
            Report::GeneralLedger => "general_ledger",
            Report::TransactionList => "transaction_list",
            Report::Journal => "journal",
            Report::TrialBalance => "trial_balance",
            Report::AccountList => "account_list",
        }
    }
}

// The header names, date format and transaction types of one system's exports.
struct Dialect {
    system: System,
    // The product the file was read as, said in the answer.
    edition: &'static str,
    date_format: &'static str,
    date: &'static [&'static str],
    kind: &'static [&'static str],
    num: &'static [&'static str],
    party: &'static [&'static str],
    account: &'static [&'static str],
    // The other account of a transaction list row, or -Split- when it has several.
    split: &'static [&'static str],
    amount: &'static [&'static str],
    debit: &'static [&'static str],
    credit: &'static [&'static str],
    journal: &'static [&'static str],
    list_name: &'static [&'static str],
    list_type: &'static [&'static str],
    // How a trial balance's title names its day, as As of October 31, 2026.
    as_of: (&'static str, &'static str),
    // Whether reports add the account's code to its name, as Sales (200).
    coded: bool,
    // A transaction type, lower case, as the record type it is and its usual cash flow: 1 in, -1 out, 0 none.
    types: &'static [&'static [(&'static str, &'static str, i8)]],
    detect: fn(&Head) -> Option<Report>,
}

struct Head<'h> {
    cells: &'h [String],
    title: &'h str,
}

impl Head<'_> {
    fn find(&self, names: &[&str]) -> Option<usize> {
        names
            .iter()
            .find_map(|n| self.cells.iter().position(|h| h == n))
    }

    fn has(&self, names: &[&str]) -> bool {
        self.find(names).is_some()
    }
}

// One account line of a transaction, journal entries included: debits positive, credits negative.
pub struct Posting {
    pub entry: String,
    pub day: Date,
    pub account: String,
    pub amount_minor: i64,
}

// How a ledger's amounts were read, and why.
pub struct Amounts {
    pub reading: &'static str,
    pub why: String,
}

pub struct Account {
    pub name: String,
    pub kind: String,
    pub balance_minor: Option<i64>,
}

struct Entry {
    kind: &'static str,
    flow: i8,
    id: String,
    day: Date,
    party: Option<String>,
    // The id before its occurrence in the file, and whether the transaction has a number.
    base: String,
    numbered: bool,
    lines: BTreeMap<String, i64>,
}

pub struct Book {
    pub system: System,
    pub read_as: &'static str,
    pub report: Report,
    pub date_format: String,
    pub amounts: Option<Amounts>,
    pub currency: String,
    pub as_of: Option<Date>,
    pub accounts: Vec<Account>,
    // Transactions of a type no record kind fits, such as journal entries, counted by type.
    pub skipped: BTreeMap<String, usize>,
    pub postings: Vec<Posting>,
    // The first and last day of a ledger's transactions, voided ones included.
    pub span: Option<(Date, Date)>,
    // A transaction list with -Split- rows names one side of each entry, so it gives no ledger lines.
    pub one_side: bool,
    // Every account a ledger's rows name, in its account or Split column, with the first row naming it.
    pub named: BTreeMap<String, usize>,
    // The report's own closing rows, its total, basis and run time, never read as entries or accounts.
    pub footer_rows: usize,
    entries: Vec<Entry>,
}

impl Book {
    // Names each account as `to` says, so the account list's spelling is the one every line keeps.
    pub fn rename(&mut self, to: impl Fn(&str) -> Option<String>) {
        let mut names = self
            .accounts
            .iter()
            .map(|a| &a.name)
            .chain(self.named.keys());
        if !names.any(|a| to(a).is_some()) {
            return;
        }
        let to = |name: &mut String| {
            if let Some(n) = to(name) {
                *name = n;
            }
        };
        self.accounts.iter_mut().for_each(|a| to(&mut a.name));
        self.accounts.sort_by(|a, b| a.name.cmp(&b.name));
        self.accounts.dedup_by(|a, b| a.name == b.name);
        for e in &mut self.entries {
            let mut lines = BTreeMap::new();
            for (mut a, v) in std::mem::take(&mut e.lines) {
                to(&mut a);
                let sum: &mut i64 = lines.entry(a).or_default();
                *sum = sum.saturating_add(v);
            }
            e.lines = lines;
        }
        let mut at: HashMap<(String, String), usize> = HashMap::new();
        let mut postings: Vec<Posting> = Vec::with_capacity(self.postings.len());
        for mut p in std::mem::take(&mut self.postings) {
            to(&mut p.account);
            match at.entry((p.entry.clone(), p.account.clone())) {
                std::collections::hash_map::Entry::Occupied(o) => {
                    let sum = &mut postings[*o.get()].amount_minor;
                    *sum = sum.saturating_add(p.amount_minor);
                }
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(postings.len());
                    postings.push(p);
                }
            }
        }
        self.postings = postings;
    }

    // An entry's amount is what reaches or leaves a cash account, else its debits; cash against its usual flow reverses it.
    pub fn records(&self, cash: impl Fn(&str) -> bool) -> Vec<Value> {
        self.entries
            .iter()
            .map(|e| {
                let (mut debits, mut credits, mut cash_in, mut cash_out) = (0_i64, 0_i64, 0_i64, 0_i64);
                for (account, &v) in &e.lines {
                    if v > 0 {
                        debits = debits.saturating_add(v);
                    } else {
                        credits = credits.saturating_add(v.saturating_neg());
                    }
                    if cash(account) {
                        if v > 0 {
                            cash_in = cash_in.saturating_add(v);
                        } else {
                            cash_out = cash_out.saturating_add(v.saturating_neg());
                        }
                    }
                }
                let net = cash_in.saturating_sub(cash_out);
                // A transaction list row may name one side only, so its credits stand in for its debits.
                let total = [net.saturating_abs(), cash_in, debits.max(credits)]
                    .into_iter()
                    .find(|v| *v > 0)
                    .unwrap_or(0);
                // Only a payment is signed by its direction; every other kind names its own.
                let sign = if e.kind == "payment" { e.flow } else { 1 };
                let reversed = e.flow != 0 && net.signum() == -i64::from(e.flow);
                let amount = i64::from(sign) * if reversed { -total } else { total };
                let mut record = json!({"type": e.kind, "external_id": e.id,
                    "occurred_at": e.day.to_string(), "amount_minor": amount, "currency": self.currency});
                let named = e.party.as_deref().and_then(|p| name(Some(p)));
                let id = named.as_ref().and_then(Value::as_str).map(slug);
                if let Some(cp) = party(named, id) {
                    record["counterparty"] = cp;
                }
                record
            })
            .collect()
    }

    // A numbered entry's held id under its number: one from before ids carried the day, or the same number on
    // another day this file covers, which is the transaction re-dated; a day outside it is another period's.
    fn carried(&self, records: &[Value], held: &[Value]) -> HashMap<usize, String> {
        fn id(r: &Value) -> &str {
            r["external_id"].as_str().unwrap_or_default()
        }
        fn day(r: &Value) -> &str {
            r["occurred_at"]
                .as_str()
                .and_then(|t| t.get(..10))
                .unwrap_or_default()
        }
        let given: HashSet<&str> = records.iter().map(id).collect();
        let mut by: HashMap<&str, Vec<&Value>> = HashMap::new();
        for h in held.iter().filter(|h| !given.contains(id(h))) {
            for b in bases(id(h)) {
                by.entry(b).or_default().push(h);
            }
        }
        let days: Vec<String> = self.entries.iter().map(|e| e.day.to_string()).collect();
        let (first, last) = (days.iter().min(), days.iter().max());
        let covered = |d: &str| {
            first.is_some_and(|f| f.as_str() <= d) && last.is_some_and(|l| d <= l.as_str())
        };
        let (mut taken, mut out): (HashSet<&str>, HashMap<usize, String>) = Default::default();
        // The same day first, so a re-dated number never takes another entry's own record.
        for same in [true, false] {
            for (i, (e, r)) in self.entries.iter().zip(records).enumerate() {
                let old = e.base.strip_suffix(&format!("-{}", e.day));
                let Some(open) = old
                    .filter(|_| e.numbered && e.kind != "bill" && !out.contains_key(&i))
                    .and_then(|o| by.get(o))
                else {
                    continue;
                };
                let fits = |h: &&&Value| {
                    h["type"] == r["type"]
                        && !taken.contains(id(h))
                        && if same {
                            day(h) == day(r)
                        } else {
                            covered(day(h))
                        }
                };
                if let Some(h) = open.iter().find(fits) {
                    taken.insert(id(h));
                    out.insert(i, id(h).to_owned());
                }
            }
        }
        out
    }

    // Gives each record the id the store holds its transaction under, so a rename or a reused bill number never doubles it.
    pub fn settle(
        &mut self,
        records: &mut [Value],
        held: &[Value],
        first_names: &BTreeMap<String, String>,
    ) {
        let id = |r: &Value| r["external_id"].as_str().unwrap_or_default().to_owned();
        let vendor = |r: &Value| {
            let name = r["counterparty"]["name"].as_str()?;
            Some(
                first_names
                    .get(name)
                    .map_or(name, String::as_str)
                    .to_owned(),
            )
        };
        let day = |r: &Value| {
            r["occurred_at"]
                .as_str()
                .and_then(|t| t.get(..10))
                .map(str::to_owned)
        };
        let alike =
            |h: &Value, r: &Value| day(h) == day(r) && h["amount_minor"] == r["amount_minor"];
        let held_ids: HashSet<String> = held.iter().map(id).collect();
        let bill = |e: &Entry| e.numbered && e.kind == "bill";
        // Numbered ids name one transaction; one with no number held as given is that transaction too.
        let mut used: HashSet<String> = self
            .entries
            .iter()
            .zip(records.iter())
            .filter(|(e, r)| !bill(e) && (e.numbered || held_ids.contains(&id(r))))
            .map(|(_, r)| id(r))
            .collect();
        let kept = used.clone();
        let carried = self.carried(records, held);
        used.extend(carried.values().cloned());
        let mut renamed: HashMap<String, String> = HashMap::new();
        for (i, (e, r)) in self.entries.iter().zip(records.iter_mut()).enumerate() {
            let who = vendor(r);
            if let Some(v) = &who {
                r["counterparty"]["external_id"] = slug(v).into();
            }
            let given = id(r);
            if kept.contains(&given) {
                if let Some(settled) = carried.get(&i) {
                    r["external_id"] = settled.as_str().into();
                    renamed.insert(given, settled.clone());
                }
                continue;
            }
            let family = format!("{}-", e.base);
            let open = |h: &&Value| {
                let hid = id(h);
                h["type"] == r["type"]
                    && !used.contains(&hid)
                    && (!bill(e) || hid == e.base || hid.starts_with(&family))
            };
            let mine = |h: &Value| who.is_some() && vendor(h) == who;
            // A bill is its vendor's number, or the same number, day and amount under a new name.
            let found = if bill(e) {
                held.iter()
                    .filter(open)
                    .find(|h| mine(h))
                    .or_else(|| held.iter().filter(open).find(|h| alike(h, r)))
            } else {
                held.iter().filter(open).find(|h| mine(h) && alike(h, r))
            };
            let settled = match found {
                Some(h) => id(h),
                None if !bill(e) => given.clone(),
                None => {
                    let taken = |c: &String| used.contains(c) || held_ids.contains(c);
                    let named = format!("{}-{}", e.base, who.as_deref().map_or("2".into(), slug));
                    let mut c = e.base.clone();
                    let mut n = 1;
                    while taken(&c) {
                        n += 1;
                        c = if n == 2 {
                            named.clone()
                        } else {
                            format!("{named}-{n}")
                        };
                    }
                    c
                }
            };
            used.insert(settled.clone());
            if settled != given {
                r["external_id"] = settled.clone().into();
                renamed.insert(given, settled);
            }
        }
        for p in &mut self.postings {
            if let Some(n) = renamed.get(&p.entry) {
                p.entry.clone_from(n);
            }
        }
    }
}

// The ids a held id may have been made from: itself, and without its count in the file, its day, or both.
fn bases(id: &str) -> impl Iterator<Item = &str> {
    fn count(s: &str) -> Option<&str> {
        s.rsplit_once('-')
            .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .map(|(b, _)| b)
    }
    fn dated(s: &str) -> Option<&str> {
        let (b, d) = s.split_at_checked(s.len().checked_sub(11)?)?;
        let d = d.strip_prefix('-')?.as_bytes();
        let shaped = d.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
        shaped.then_some(b)
    }
    [Some(id), count(id), dated(id), count(id).and_then(dated)]
        .into_iter()
        .flatten()
}

// The counterparty id each name a vendor list gave takes: that of the vendor's first name.
pub fn party_ids(first_names: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    first_names
        .iter()
        .map(|(name, first)| (name.clone(), slug(first)))
        .collect()
}

// What comes with a file: its currency, the form of its dates, and each account's type the store holds.
pub struct Given<'g> {
    pub currency: &'g str,
    pub date_format: Option<&'g str>,
    pub kind: &'g dyn Fn(System, &str) -> Option<String>,
}

// Whether a file's first rows name a books report this reader knows, by the test read_given makes. The bank CSV
// reader refuses such a file, so a ledger or journal is never read as a bank statement.
pub(crate) fn is_report(text: &str) -> bool {
    let Ok(rows) = rows(text.strip_prefix('\u{feff}').unwrap_or(text)) else {
        return false;
    };
    let mut title = String::new();
    for (_, row) in rows.iter().take(HEADER_ROWS) {
        let cells: Vec<String> = row.iter().map(|c| c.trim().to_lowercase()).collect();
        let head = Head {
            cells: &cells,
            title: &title,
        };
        if [&quickbooks::DIALECT, &xero::DIALECT, &quickbooks::DESKTOP]
            .iter()
            .any(|d| (d.detect)(&head).is_some())
        {
            return true;
        }
        title.push_str(&cells.join(" "));
        title.push('\n');
    }
    false
}

pub fn read(bytes: &[u8], currency: &str) -> Result<Book, Error> {
    let given = Given {
        currency,
        date_format: None,
        kind: &|_, _| None,
    };
    read_given(bytes, &given)
}

pub fn read_given(bytes: &[u8], given: &Given) -> Result<Book, Error> {
    let currency = given.currency;
    if given.date_format.is_some_and(|f| {
        !(f.contains("%d")
            && ["%m", "%b", "%B"].iter().any(|m| f.contains(m))
            && f.contains("%Y") | f.contains("%y"))
    }) {
        return Err(refuse(
            "--date-format must name a day, a month and a year, such as %m/%d/%Y",
        ));
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(refuse(format!(
            "it is over {} MB; export a shorter period",
            MAX_FILE_BYTES >> 20
        )));
    }
    if !(currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_alphabetic())) {
        return Err(refuse("--currency must be a 3-letter ISO 4217 code"));
    }
    let text =
        crate::check::utf8(bytes, "it is not UTF-8 text; save it as UTF-8").map_err(Error::Csv)?;
    let rows = rows(text.strip_prefix('\u{feff}').unwrap_or(text))?;
    let mut title = String::new();
    for (i, (_, row)) in rows.iter().take(HEADER_ROWS).enumerate() {
        let cells: Vec<String> = row.iter().map(|c| c.trim().to_lowercase()).collect();
        let head = Head {
            cells: &cells,
            title: &title,
        };
        for d in [&quickbooks::DIALECT, &xero::DIALECT, &quickbooks::DESKTOP] {
            if let Some(report) = (d.detect)(&head) {
                let mut reader = Reader {
                    d,
                    head: &head,
                    currency: currency.to_ascii_uppercase(),
                    date_format: d.date_format.to_owned(),
                    kind: given.kind,
                };
                reader.date_format = reader.date_form(&rows[i + 1..], given.date_format)?;
                return reader.book(report, &rows[i + 1..]);
            }
        }
        title.push_str(&cells.join(" "));
        title.push('\n');
    }
    Err(refuse(format!(
        "no header in its first {HEADER_ROWS} rows is a QuickBooks Online, QuickBooks Desktop or Xero general ledger, \
         transaction list, journal, trial balance or account list; a ledger needs Date, Transaction Type (Type in \
         QuickBooks Desktop) and Split columns, so export the report again with them"
    )))
}

// The period a report's title states, as April 2026, January 1 - April 30, 2026, August 1-31, 2026 or 1 April 2026 to 30 April 2026.
fn stated(title: &str) -> Option<(Date, Date)> {
    let day = |t: &str| {
        ["%B %d, %Y", "%B %d %Y", "%d %B %Y"]
            .iter()
            .find_map(|f| date(t.trim(), f))
    };
    title.lines().find_map(|line| {
        let line = line.trim().trim_matches('"');
        let line = ["for the period ", "from "]
            .iter()
            .find_map(|p| line.strip_prefix(p))
            .unwrap_or(line);
        if let Some(first) = date(&format!("1 {line}"), "%d %B %Y") {
            let last = first.replace_day(first.month().length(first.year())).ok()?;
            return Some((first, last));
        }
        let (from, to) = [" - ", " \u{2013} ", " to ", "-", "\u{2013}"]
            .iter()
            .find_map(|s| line.split_once(s))?;
        let month = from.split_whitespace().next()?;
        let to = day(to).or_else(|| day(&format!("{month} {to}")))?;
        let year = to.year();
        let from = day(from)
            .or_else(|| day(&format!("{from}, {year}")))
            .or_else(|| day(&format!("{from} {year}")))?;
        (from <= to).then_some((from, to))
    })
}

struct Reader<'r> {
    d: &'r Dialect,
    head: &'r Head<'r>,
    currency: String,
    date_format: String,
    kind: &'r dyn Fn(System, &str) -> Option<String>,
}

type Rows = [(usize, Vec<String>)];
type Named = BTreeMap<String, usize>;

fn cell(row: &[String], i: Option<usize>) -> &str {
    i.and_then(|i| row.get(i)).map_or("", |c| c.trim())
}

// Masked and trimmed as every pushed name is.
fn named(text: &str) -> Option<String> {
    name(Some(text)).and_then(|v| v.as_str().map(str::to_owned))
}

// Lower-case ASCII words joined by dashes, so it is a valid id; a hash when nothing is left.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for w in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&w.to_ascii_lowercase());
    }
    out.truncate(60);
    if out.is_empty() { hash(&[text]) } else { out }
}

// Grouped by thousands, so an amount never reads as a run of digits to mask.
fn major(minor: u128, places: i32) -> String {
    let scale = 10_u128.pow(places.unsigned_abs());
    let whole = (minor / scale).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match usize::try_from(places).unwrap_or(0) {
        0 => grouped,
        p => format!("{grouped}.{:0p$}", minor % scale),
    }
}

fn hash(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part);
    }
    hex::encode(&h.finalize()[..8])
}

type Key = (Date, String, String, String);

// One transaction as its rows show it, before its type is known to fit a record.
struct Txn {
    at: usize,
    day: Date,
    kind: String,
    num: String,
    party: String,
    lines: BTreeMap<String, i64>,
}

impl Txn {
    fn add(&mut self, account: String, amount: i64, line: usize) -> Result<(), Error> {
        let sum = self.lines.entry(account).or_insert(0);
        *sum = sum
            .checked_add(amount)
            .ok_or_else(|| at(line, "the amount is too large"))?;
        Ok(())
    }

    fn open(at: usize, (day, kind, num, party): Key) -> Txn {
        Txn {
            at,
            day,
            kind,
            num,
            party,
            lines: BTreeMap::new(),
        }
    }
}

// One general ledger row: the side of a transaction it shows under its account's heading.
struct Side {
    line: usize,
    key: Key,
    account: String,
    split: Option<String>,
    amount: i64,
}

// Rows alike by day, type, number and name pair by their Split account, then by amount, then by position.
fn ledger_txns(rows: &[Side]) -> Result<Vec<Txn>, Error> {
    let mut keys: Vec<&Key> = Vec::new();
    let mut by: HashMap<&Key, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        by.entry(&r.key)
            .or_insert_with(|| {
                keys.push(&r.key);
                Vec::new()
            })
            .push(i);
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for key in keys {
        let alike = &by[key];
        let nth = by_amount(rows, alike).unwrap_or_else(|| positional(rows, alike));
        let balanced = nth.iter().all(|g| balances(rows, g));
        groups.extend(if balanced { nth } else { paired(rows, alike) });
    }
    groups.sort_by_key(|g| g.iter().map(|&i| rows[i].line).min());
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        let first = &rows[g[0]];
        let mut t = Txn::open(first.line, first.key.clone());
        for &i in &g {
            t.add(rows[i].account.clone(), rows[i].amount, rows[i].line)?;
        }
        out.push(t);
    }
    Ok(out)
}

fn balanced(t: &Txn) -> bool {
    t.lines.values().try_fold(0_i64, |n, v| n.checked_add(*v)) == Some(0)
}

// An account type's own sense: 1 where an increase is a debit, -1 where it is a credit.
fn sense(kind: &str) -> Option<i64> {
    let k = kind.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| k.contains(w));
    if has(&[
        "payable",
        "liabilit",
        "credit card",
        "equity",
        "income",
        "revenue",
        "sales",
    ]) {
        Some(-1)
    } else if has(&[
        "bank",
        "receivable",
        "asset",
        "expense",
        "cost of",
        "direct cost",
        "overhead",
        "depreciation",
        "inventory",
        "prepayment",
    ]) {
        Some(1)
    } else {
        None
    }
}

fn amount_in(amount: i64, sense: i64, line: usize) -> Result<i64, Error> {
    amount
        .checked_mul(sense)
        .ok_or_else(|| at(line, "the amount is too large"))
}

// Text holding a time of day and a year, as a report's run time does.
fn stamp(text: &str) -> bool {
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let time = (1..b.len()).any(|i| b[i] == b':' && digit(i - 1) && digit(i + 1) && digit(i + 2));
    let year = (0..b.len()).any(|i| {
        (i == 0 || !digit(i - 1))
            && (0..4).all(|k| digit(i + k))
            && !digit(i + 4)
            && matches!(&b[i..i + 2], b"19" | b"20")
    });
    time && year
}

// Advice for a date cell: the form a spreadsheet writes that reads it, else to correct it.
fn date_fix(cell: &str) -> String {
    match SHEET_DATES.iter().find(|f| date(cell, f).is_some()) {
        Some(f) => format!(
            "its cells are written {}, which --date-format {f} reads",
            shape(cell)
        ),
        None => format!(
            "its cells are written {}, which no date form Quarter knows reads; correct the cell in the books and \
             export again",
            shape(cell)
        ),
    }
}

fn balances(rows: &[Side], group: &[usize]) -> bool {
    group
        .iter()
        .try_fold(0_i64, |n, &i| n.checked_add(rows[i].amount))
        == Some(0)
}

// With no Split column, two same-day receipts from one contact are two transactions when each amount balances alone.
fn by_amount(rows: &[Side], alike: &[usize]) -> Option<Vec<Vec<usize>>> {
    if alike.iter().any(|&i| rows[i].split.is_some()) {
        return None;
    }
    let mut sizes: Vec<i64> = alike
        .iter()
        .map(|&i| rows[i].amount.saturating_abs())
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    if sizes.len() < 2 {
        return None;
    }
    let mut out = Vec::new();
    for size in sizes {
        let among: Vec<usize> = alike
            .iter()
            .copied()
            .filter(|&i| rows[i].amount.saturating_abs() == size)
            .collect();
        let nth = positional(rows, &among);
        if !nth.iter().all(|g| balances(rows, g)) {
            return None;
        }
        out.extend(nth);
    }
    Some(out)
}

// The nth row of each account among those given, as the nth transaction.
fn positional(rows: &[Side], among: &[usize]) -> Vec<Vec<usize>> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<Vec<usize>> = Vec::new();
    for &i in among {
        let n = seen.entry(rows[i].account.as_str()).or_insert(0);
        if out.len() <= *n {
            out.push(Vec::new());
        }
        out[*n].push(i);
        *n += 1;
    }
    out
}

fn root(at: &mut HashMap<usize, usize>, i: usize) -> usize {
    let up = at[&i];
    if up == i {
        return i;
    }
    let top = root(at, up);
    at.insert(i, top);
    top
}

fn join(at: &mut HashMap<usize, usize>, a: usize, b: usize) {
    let (a, b) = (root(at, a), root(at, b));
    at.insert(a.max(b), a.min(b));
}

fn paired(rows: &[Side], alike: &[usize]) -> Vec<Vec<usize>> {
    let mut at: HashMap<usize, usize> = alike.iter().map(|&i| (i, i)).collect();
    let mut taken = vec![false; rows.len()];
    // A row naming one other account sits under that account's heading with this one as its Split.
    for &i in alike {
        let Some(split) = rows[i].split.as_deref().filter(|_| !taken[i]) else {
            continue;
        };
        let other = |j: &&usize| {
            !taken[**j]
                && rows[**j].account == split
                && rows[**j].split.as_deref() == Some(&rows[i].account)
        };
        let pick = alike
            .iter()
            .filter(other)
            .find(|&&j| rows[j].amount == rows[i].amount.saturating_neg())
            .or_else(|| alike.iter().find(other));
        if let Some(&j) = pick {
            (taken[i], taken[j]) = (true, true);
            join(&mut at, i, j);
        }
    }
    // A row of several accounts is -Split-, and each of its other rows names its account.
    let mains: Vec<usize> = alike
        .iter()
        .copied()
        .filter(|&i| rows[i].split.is_none())
        .collect();
    let mut sums: HashMap<usize, i64> = mains.iter().map(|&m| (m, rows[m].amount)).collect();
    for &j in alike {
        if taken[j] {
            continue;
        }
        let Some(split) = rows[j].split.as_deref() else {
            continue;
        };
        let under = || mains.iter().filter(|&&m| rows[m].account == split);
        let towards = |m: &&usize| sums[*m].saturating_add(rows[j].amount).abs() < sums[*m].abs();
        if let Some(&m) = under().find(towards).or_else(|| under().next()) {
            *sums.get_mut(&m).expect("a main row has a sum") += rows[j].amount;
            (taken[j], taken[m]) = (true, true);
            join(&mut at, j, m);
        }
    }
    // A ledger without a Split column pairs two rows by their opposite amounts.
    for &i in alike {
        if taken[i] {
            continue;
        }
        let pick = alike.iter().copied().find(|&j| {
            !taken[j]
                && j != i
                && rows[j].account != rows[i].account
                && rows[j].amount == rows[i].amount.saturating_neg()
        });
        if let Some(j) = pick {
            (taken[i], taken[j]) = (true, true);
            join(&mut at, i, j);
        }
    }
    let rest: Vec<usize> = alike.iter().copied().filter(|&i| !taken[i]).collect();
    for g in positional(rows, &rest) {
        for w in g.windows(2) {
            join(&mut at, w[0], w[1]);
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &i in alike {
        out.entry(root(&mut at, i)).or_default().push(i);
    }
    out.into_values().collect()
}

impl Reader<'_> {
    fn col(&self, names: &[&str]) -> Option<usize> {
        self.head.find(names)
    }

    fn money(&self, row: &[String], line: usize) -> Result<i64, Error> {
        let places = places(&self.currency);
        let read = |i: Option<usize>, what: &str| -> Result<i64, Error> {
            let text = cell(row, i);
            if text.is_empty() {
                return Ok(0);
            }
            amount(text, Some(','), '.', places).ok_or_else(|| {
                at(
                    line,
                    &format!("the {what} is not an amount Quarter can read"),
                )
            })
        };
        if !self.sided() {
            return read(self.col(self.d.amount), "amount");
        }
        let (dr, cr) = (
            read(self.col(self.d.debit), "debit")?,
            read(self.col(self.d.credit), "credit")?,
        );
        dr.checked_sub(cr)
            .ok_or_else(|| at(line, "the amount is too large"))
    }

    // Debit and Credit columns say each side, also beside an Amount column.
    fn sided(&self) -> bool {
        self.col(self.d.debit).is_some() && self.col(self.d.credit).is_some()
    }

    // One form for every date cell: the system's own, else the one form a spreadsheet writes that reads them all.
    fn date_form(&self, rows: &Rows, given: Option<&str>) -> Result<String, Error> {
        let at = self.col(self.d.date);
        let own = self.d.date_format;
        let known = |c: &str| {
            SHEET_DATES
                .iter()
                .chain([&own])
                .any(|f| date(c, f).is_some())
        };
        let cells: Vec<(usize, &str)> = rows
            .iter()
            .map(|(line, row)| (*line, cell(row, at)))
            .filter(|(_, c)| known(c))
            .collect();
        let all = |f: &str| cells.iter().all(|(_, c)| date(c, f).is_some());
        if let Some(f) = given {
            if let Some((line, c)) = cells.iter().find(|(_, c)| date(c, f).is_none()) {
                let why = format!("the date does not read as {f}");
                return Err(self.refuse_cell(*line, &why, at, &date_fix(c)));
            }
            return Ok(f.to_owned());
        }
        if all(own) {
            return Ok(own.to_owned());
        }
        let fits: Vec<&str> = SHEET_DATES.iter().copied().filter(|f| all(f)).collect();
        let same = |a: &str, b: &str| cells.iter().all(|(_, c)| date(c, a) == date(c, b));
        match fits.as_slice() {
            [] => Ok(own.to_owned()),
            [first, rest @ ..] if rest.iter().all(|f| same(first, f)) => Ok((*first).to_owned()),
            [first, rest @ ..] => {
                let other = rest.iter().find(|f| !same(first, f)).unwrap_or(first);
                let form = cells.first().map_or_else(String::new, |(_, c)| shape(c));
                Err(refuse(format!(
                    "its dates are written {form}, which --date-format {first} and --date-format {other} both read, \
                     and no date in the file shows whether the day or the month comes first; give the one the \
                     file was saved with"
                )))
            }
        }
    }

    // The transaction named, the two sides found and their difference.
    fn unbalanced(&self, t: &Txn) -> String {
        let places = places(&self.currency);
        let side = |debit: bool| {
            let lines: Vec<(&String, i64)> = t
                .lines
                .iter()
                .filter(|(_, v)| (**v > 0) == debit && **v != 0)
                .map(|(a, v)| (a, *v))
                .collect();
            let sum = lines.iter().fold(0_i128, |n, (_, v)| n + i128::from(*v));
            let named: Vec<String> = lines.iter().map(|(a, _)| mask(a)).collect();
            (
                sum.unsigned_abs(),
                if named.is_empty() {
                    "no account".to_owned()
                } else {
                    named.join(", ")
                },
            )
        };
        let ((dr, dr_at), (cr, cr_at)) = (side(true), side(false));
        let mut what = format!("the {} of {}", mask(&t.kind), t.day);
        for (label, value) in [("number", &t.num), ("for", &t.party)] {
            if !value.is_empty() {
                let _ = write!(what, " {label} {}", mask(value));
            }
        }
        format!(
            "{what} does not balance: debits of {} to {dr_at} and credits of {} to {cr_at} are {} apart",
            major(dr, places),
            major(cr, places),
            major(dr.abs_diff(cr), places)
        )
    }

    fn account(&self, text: &str) -> Option<String> {
        let name = named(text)?;
        let code = name
            .strip_suffix(')')
            .and_then(|n| n.rsplit_once(" ("))
            .filter(|(_, c)| {
                self.d.coded && c.len() <= 10 && c.bytes().all(|b| b.is_ascii_alphanumeric())
            });
        Some(code.map_or(name.clone(), |(n, _)| n.to_owned()))
    }

    // Closes the open heading a general ledger's total row names, by its full or its sub-account name.
    fn closes(&self, text: &str, open: &mut Vec<((usize, usize), String)>) -> bool {
        let t = text.to_lowercase();
        let Some(rest) = ["total for ", "total "]
            .iter()
            .find_map(|p| t.strip_prefix(p))
        else {
            return false;
        };
        let Some(a) = self.account(rest.strip_suffix(" with sub-accounts").unwrap_or(rest)) else {
            return false;
        };
        let at = open.iter().position(|(_, s)| {
            s.eq_ignore_ascii_case(&a)
                || s.rsplit(':')
                    .next()
                    .is_some_and(|leaf| leaf.eq_ignore_ascii_case(&a))
        });
        at.inspect(|&k| open.truncate(k)).is_some()
    }

    fn book(&self, report: Report, rows: &Rows) -> Result<Book, Error> {
        let (rows, footer_rows) = footer(rows);
        let mut book = Book {
            system: self.d.system,
            read_as: self.d.edition,
            report,
            date_format: self.date_format.clone(),
            amounts: None,
            currency: self.currency.clone(),
            as_of: None,
            accounts: Vec::new(),
            skipped: BTreeMap::new(),
            postings: Vec::new(),
            span: None,
            one_side: false,
            named: BTreeMap::new(),
            footer_rows,
            entries: Vec::new(),
        };
        match report {
            Report::GeneralLedger | Report::Journal | Report::TransactionList => {
                let d = self.d;
                if self.col(d.amount).is_none()
                    && (self.col(d.debit).is_none() || self.col(d.credit).is_none())
                {
                    return Err(refuse(
                        "the header has no Amount column, nor Debit and Credit; add the Amount column to the \
                         report and export it again",
                    ));
                }
                let txns = self.read_txns(report, rows, &mut book)?;
                let listed = report == Report::TransactionList;
                let unbalanced = |t: &&Txn| !balanced(t);
                if !listed && let Some(t) = txns.iter().find(unbalanced) {
                    let why = self.unbalanced(t);
                    return Err(at(
                        t.at,
                        &format!(
                            "{why}; export the whole report for every account, or correct the transaction in the books"
                        ),
                    ));
                }
                let mut names: Vec<&String> = txns.iter().flat_map(|t| t.lines.keys()).collect();
                names.sort_unstable();
                names.dedup();
                book.accounts = names
                    .into_iter()
                    .map(|n| Account {
                        name: n.clone(),
                        kind: String::new(),
                        balance_minor: None,
                    })
                    .collect();
                book.one_side = txns.iter().any(|t| unbalanced(&t));
                let days = txns.iter().map(|t| t.day);
                book.span = days.clone().min().zip(days.max());
                if txns.is_empty() {
                    book.span = Some(stated(self.head.title).ok_or_else(|| {
                        refuse(
                            "it holds no entry and its title names no period, so the period with no activity is not \
                             known; export it again with the report period shown in its header",
                        )
                    })?);
                }
                let postings = (!book.one_side).then_some(&mut book.postings);
                book.entries = self.entries(txns, &mut book.skipped, postings);
            }
            Report::TrialBalance => {
                book.as_of = Some(self.as_of()?);
                (book.accounts, book.footer_rows) = self.balances(rows, footer_rows)?;
                let net = book
                    .accounts
                    .iter()
                    .try_fold(0_i64, |n, a| n.checked_add(a.balance_minor.unwrap_or(0)));
                if net != Some(0) {
                    return Err(refuse(
                        "the trial balance does not balance: its debits and credits differ",
                    ));
                }
            }
            Report::AccountList => (book.accounts, book.footer_rows) = self.list(rows, footer_rows),
        }
        if book.accounts.is_empty() && book.span.is_none() {
            return Err(refuse("no row after the header names an account"));
        }
        Ok(book)
    }

    // A heading indented under an open one, or named Parent:Child, is that account's sub-account.
    fn heading(
        &self,
        row: &[String],
        name: &str,
        open: &mut Vec<((usize, usize), String)>,
    ) -> Option<String> {
        let column = row.iter().position(|c| !c.trim().is_empty()).unwrap_or(0);
        let raw = row.get(column).map_or("", String::as_str);
        // QuickBooks Desktop indents a sub-account by a column, the others by spaces.
        let indent = (column, raw.len() - raw.trim_start().len());
        let named = self.account(name);
        match named.as_deref().and_then(|n| n.rsplit_once(':')) {
            Some((parent, _)) => {
                open.retain(|(_, s)| parent == s || parent.starts_with(&format!("{s}:")));
            }
            None => open.retain(|(at, _)| *at < indent),
        }
        let section = named.map(|name| match open.last() {
            Some((_, parent)) if !name.contains(':') => format!("{parent}:{name}"),
            _ => name,
        });
        if let Some(s) = &section {
            open.push((indent, s.clone()));
        }
        section
    }

    // A row's Split account, noting it and the row's own account as named at their first row.
    fn split(
        &self,
        row: &[String],
        at: Option<usize>,
        account: &str,
        line: usize,
        named: &mut Named,
    ) -> Option<String> {
        let split = self.account(cell(row, at)).filter(|s| s != "-Split-");
        for a in std::iter::once(account).chain(split.as_deref()) {
            named.entry(a.to_owned()).or_insert(line);
        }
        split
    }

    // A general ledger heads each account's rows with its name; a journal lists each transaction's lines together.
    #[allow(clippy::too_many_lines)]
    fn txns(
        &self,
        report: Report,
        rows: &Rows,
        named: &mut Named,
        sense: Option<&HashMap<String, i64>>,
    ) -> Result<Vec<Txn>, Error> {
        let d = self.d;
        let [date_at, kind_at, num_at, party_at, account_at, group_at] =
            [d.date, d.kind, d.num, d.party, d.account, d.journal].map(|names| self.col(names));
        let split_at = self.col(d.split);
        let mut out: Vec<Txn> = Vec::new();
        let mut ledger: Vec<Side> = Vec::new();
        let (mut section, mut group): (Option<String>, Option<String>) = (None, None);
        // Each open heading with its indent, a sub-account under its parent.
        let mut open = Vec::new();
        for (line, row) in rows {
            let filled: Vec<&str> = row
                .iter()
                .map(|c| c.trim())
                .filter(|c| !c.is_empty())
                .collect();
            let Some(first) = filled.first() else {
                continue;
            };
            if summary(first) {
                continue;
            }
            if self.closes(first, &mut open) {
                section = open.last().map(|(_, s)| s.clone());
                continue;
            }
            let shown = cell(row, date_at);
            let day = date(shown, &self.date_format);
            // The newer QuickBooks layout heads a section in its Distribution account column.
            let heading = filled.len() == 1
                && (account_at.is_none()
                    || (report == Report::GeneralLedger && cell(row, account_at) == *first));
            if day.is_none() && heading {
                section = self.heading(row, first, &mut open);
                continue;
            }
            if day.is_none() && !shown.is_empty() {
                let why = format!("the date does not read as {}", self.date_format);
                return Err(self.refuse_cell(*line, &why, date_at, &date_fix(shown)));
            }
            let Some(account) =
                self.row_account(report, row, *line, account_at, section.as_ref())?
            else {
                continue;
            };
            let amount = match sense {
                Some(s) => {
                    let sense = s
                        .get(&account)
                        .copied()
                        .ok_or_else(|| at(*line, "the account has no type in the account list"))?;
                    amount_in(self.money(row, *line)?, sense, *line)?
                }
                None => self.money(row, *line)?,
            };
            let split = self.split(row, split_at, &account, *line, named);
            let key: Option<Key> = day.map(|day| {
                (
                    day,
                    cell(row, kind_at).to_owned(),
                    cell(row, num_at).to_owned(),
                    cell(row, party_at).to_owned(),
                )
            });
            let index = match (report, key) {
                (Report::GeneralLedger, Some(key)) => {
                    ledger.push(Side {
                        line: *line,
                        key,
                        account,
                        split,
                        amount,
                    });
                    continue;
                }
                (Report::GeneralLedger | Report::TransactionList, None) => {
                    return Err(self.refuse_cell(
                        *line,
                        "the row has no date and is not an account heading",
                        date_at,
                        "export the report with a date on every transaction row",
                    ));
                }
                (Report::TransactionList, Some(key)) => {
                    out.push(Txn::open(*line, key));
                    out.len() - 1
                }
                (_, key) => {
                    let opened = group_at.map(|i| cell(row, Some(i)).to_owned());
                    let new = match &opened {
                        Some(g) => group.as_ref() != Some(g),
                        None => key.is_some(),
                    };
                    group = opened;
                    if new {
                        let Some(key) = key else {
                            return Err(at(*line, "the row opens a transaction but has no date"));
                        };
                        out.push(Txn::open(*line, key));
                    }
                    out.len()
                        .checked_sub(1)
                        .ok_or_else(|| at(*line, "the row continues no transaction"))?
                }
            };
            out[index].add(account, amount, *line)?;
            // A transaction list row posts the opposite amount to its Split account, unless it names several.
            if let Some(other) = split.filter(|_| report == Report::TransactionList) {
                out[index].add(other, amount.saturating_neg(), *line)?;
            }
        }
        if report == Report::GeneralLedger {
            out = ledger_txns(&ledger)?;
        }
        Ok(out)
    }

    // A lone Amount column is read as debits positive or in each account's own sense, whichever balances every transaction.
    fn read_txns(&self, report: Report, rows: &Rows, book: &mut Book) -> Result<Vec<Txn>, Error> {
        let plain = self.txns(report, rows, &mut book.named, None)?;
        let (reading, why) = if self.sided() {
            (
                "debit_and_credit_columns",
                "the Debit and Credit columns say each side".to_owned(),
            )
        } else if report != Report::GeneralLedger {
            (
                "debits_positive",
                "a list or journal Amount is read as debits positive".to_owned(),
            )
        } else {
            return self.sensed(report, rows, book, plain);
        };
        book.amounts = Some(Amounts { reading, why });
        Ok(plain)
    }

    fn sensed(
        &self,
        report: Report,
        rows: &Rows,
        book: &mut Book,
        plain: Vec<Txn>,
    ) -> Result<Vec<Txn>, Error> {
        fn lines(v: &[Txn]) -> Vec<&BTreeMap<String, i64>> {
            let mut l: Vec<&BTreeMap<String, i64>> = v.iter().map(|t| &t.lines).collect();
            l.sort();
            l
        }
        let open = plain.iter().filter(|t| !balanced(t)).count();
        let typed: Option<HashMap<String, i64>> = book
            .named
            .keys()
            .map(|a| Some((a.clone(), sense((self.kind)(self.d.system, a)?.as_str())?)))
            .collect();
        let natural = typed
            .map(|s| self.txns(report, rows, &mut Named::new(), Some(&s)))
            .transpose()?;
        let both = natural.as_ref().is_some_and(|n| n.iter().all(balanced));
        let differ =
            open == 0 && both && natural.as_ref().is_some_and(|n| lines(n) != lines(&plain));
        let (reading, why, txns) = match (open, both) {
            (0, true) if differ => {
                return Err(refuse(format!(
                    "every transaction balances both with debits positive and in each account's own sense, and \
                     the two read different lines; {ADD_COLUMNS}"
                )));
            }
            (0, _) => (
                "debits_positive",
                "every transaction balances with debits positive".to_owned(),
                plain,
            ),
            (_, true) => (
                "account_sense",
                format!(
                    "{open} of {} transactions do not balance with debits positive, and every one balances with \
                     each account's amounts in its own sense, by the type the account list gives it",
                    plain.len()
                ),
                natural.unwrap_or_default(),
            ),
            (_, false) => {
                // The reading nearer to balancing names the transaction that stops it.
                let near = natural
                    .as_deref()
                    .filter(|n| n.iter().filter(|t| !balanced(t)).count() < open)
                    .unwrap_or(&plain);
                let t = near
                    .iter()
                    .find(|t| !balanced(t))
                    .expect("one transaction is open");
                let fix = if natural.is_some() {
                    format!(
                        "it balances neither with debits positive nor in each account's own sense; {ADD_COLUMNS}"
                    )
                } else {
                    format!(
                        "export the whole report for every account, or correct the transaction in the books; if the \
                         Amount column is in each account's own sense, as QuickBooks Online writes it, import the \
                         account list first so each account's type is known, or {ADD_COLUMNS}"
                    )
                };
                return Err(at(t.at, &format!("{}; {fix}", self.unbalanced(t))));
            }
        };
        book.amounts = Some(Amounts { reading, why });
        Ok(txns)
    }

    // A ledger row's account, from its column or its section; None for a journal row that names none.
    fn row_account(
        &self,
        report: Report,
        row: &[String],
        line: usize,
        account_at: Option<usize>,
        section: Option<&String>,
    ) -> Result<Option<String>, Error> {
        let account = account_at
            .and_then(|i| self.account(cell(row, Some(i))))
            .or_else(|| section.filter(|_| report == Report::GeneralLedger).cloned());
        if account.is_some() || report == Report::Journal {
            return Ok(account);
        }
        let fix = if report == Report::TransactionList {
            "export the list with the Account column filled on every row"
        } else {
            "export the whole report, account headings included"
        };
        Err(self.refuse_cell(line, "no account heads this row", account_at, fix))
    }

    fn refuse_cell(&self, line: usize, why: &str, i: Option<usize>, fix: &str) -> Error {
        let column = i
            .and_then(|i| self.head.cells.get(i))
            .map_or("", String::as_str);
        at(line, &format!("{why} (column \"{column}\"); {fix}"))
    }

    fn entries(
        &self,
        txns: Vec<Txn>,
        skipped: &mut BTreeMap<String, usize>,
        mut postings: Option<&mut Vec<Posting>>,
    ) -> Vec<Entry> {
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut out = Vec::new();
        for mut t in txns {
            let lower = t.kind.to_lowercase();
            t.lines.retain(|_, v| *v != 0);
            let typed = self
                .d
                .types
                .iter()
                .flat_map(|t| t.iter())
                .find(|(k, ..)| *k == lower);
            // A bill's number is its vendor's; any other number is reused by a later period.
            let base = if t.num.is_empty() {
                format!(
                    "{}-{}",
                    slug(&t.kind),
                    hash(&[&t.day.to_string(), &lower, &t.party])
                )
            } else if typed.is_some_and(|(_, kind, _)| *kind == "bill") {
                format!("{}-{}", slug(&t.kind), slug(&t.num))
            } else {
                format!("{}-{}-{}", slug(&t.kind), slug(&t.num), t.day)
            };
            let n = seen.entry(base.clone()).or_insert(0);
            *n += 1;
            let id = if *n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            if let Some(postings) = postings.as_deref_mut() {
                postings.extend(t.lines.iter().map(|(account, &v)| Posting {
                    entry: id.clone(),
                    day: t.day,
                    account: account.clone(),
                    amount_minor: v,
                }));
            }
            let Some(&(_, kind, flow)) = typed else {
                *skipped
                    .entry(named(&t.kind).unwrap_or_default())
                    .or_insert(0) += 1;
                continue;
            };
            out.push(Entry {
                kind,
                flow,
                id,
                day: t.day,
                party: Some(t.party).filter(|p| !p.is_empty()),
                base,
                numbered: !t.num.is_empty(),
                lines: t.lines,
            });
        }
        out
    }

    fn as_of(&self) -> Result<Date, Error> {
        let (title, (p, format)) = (self.head.title, self.d.as_of);
        title
            .find(p)
            .and_then(|i| date(title[i + p.len()..].lines().next()?.trim(), format))
            .ok_or_else(|| {
                refuse("a trial balance names the day it stands at in its title, such as As of October 31, 2026")
            })
    }

    fn balances(
        &self,
        rows: &Rows,
        mut footer_rows: usize,
    ) -> Result<(Vec<Account>, usize), Error> {
        let name_at = self.col(self.d.account).or(Some(0));
        let mut out = Vec::new();
        for (line, row) in rows {
            let account = cell(row, name_at);
            if account.is_empty() || summary(account) {
                continue;
            }
            let row_amounts = [self.d.debit, self.d.credit]
                .iter()
                .any(|names| !cell(row, self.col(names)).is_empty());
            if !row_amounts {
                footer_rows += usize::from(stamp(account));
                continue;
            }
            out.push(Account {
                name: self.account(account).unwrap_or_default(),
                kind: String::new(),
                balance_minor: Some(self.money(row, *line)?),
            });
        }
        Ok((out, footer_rows))
    }

    // A list row with no type, or named as a date and time, is the report's run time: counted, never an account.
    fn list(&self, rows: &Rows, footer_rows: usize) -> (Vec<Account>, usize) {
        let (name_at, type_at) = (self.col(self.d.list_name), self.col(self.d.list_type));
        let mut out = Vec::new();
        let mut footed = footer_rows;
        for (_, row) in rows {
            let Some(account) = self.account(cell(row, name_at)) else {
                continue;
            };
            let kind = cell(row, type_at);
            if kind.is_empty() || stamp(&account) {
                footed += 1;
                continue;
            }
            out.push(Account {
                name: account,
                kind: kind.to_owned(),
                balance_minor: None,
            });
        }
        (out, footed)
    }
}
