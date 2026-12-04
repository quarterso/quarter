// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::{Date, Month};

use crate::{Error, minor, name, party, places};

pub const MAX_FILE_BYTES: usize = 10 << 20;
pub const MAX_ROW_BYTES: usize = 4096;
pub const DATE_FORMAT: &str = "%Y-%m-%d";
pub const THOUSANDS: char = ',';
pub const DECIMAL: char = '.';
pub const CURRENCY: &str = "USD";
const HEADER_ROWS: usize = 10;
// In the order tried; a file's separator splits its header and first rows into one number of cells.
const SEPARATORS: [(char, &str); 4] = [
    (',', "comma"),
    (';', "semicolon"),
    ('\t', "tab"),
    ('|', "pipe"),
];
// A ledger or journal export is books, never a bank statement, whatever its columns or dates.
const BOOKS_REPORT: &str = "it is a books report, a ledger or journal export, not a bank statement; read it with --as books";
const SAMPLE_ROWS: usize = 3;
// Keeps an id Quarter makes from ever reading as an account number or an IBAN.
pub const ROW_ID: &str = "row_";
const BALANCE_ROWS: &[&str] = &[
    "opening balance",
    "closing balance",
    "beginning balance",
    "ending balance",
];
const TOTALS: &[&str] = &["total", "totals", "grand total"];

// Header names banks export, each list in the order a match is preferred.
const DATES: &[&str] = &[
    "date",
    "posting date",
    "posted date",
    "post date",
    "booking date",
    "transaction date",
    "value date",
    "date (utc)",
];
const DESCRIPTIONS: &[&str] = &[
    "description",
    "transaction description",
    "merchant name",
    "merchant",
    "memo",
    "details",
    "payee",
    "narrative",
    "name",
    // Last, so a file that also has a description column keeps it: Odoo's statement import names it Label, and
    // hledger's sample Note.
    "label",
    "note",
];
// A column naming the party beside the description, which keeps the line's text, as a payout id in a memo.
const PARTIES: &[&str] = &["name", "payee name"];
const AMOUNTS: &[&str] = &["amount", "transaction amount"];
const CREDITS: &[&str] = &[
    "credit",
    "credits",
    "credit amount",
    "deposit",
    "deposits",
    "money in",
    "paid in",
    // A bank that writes the side in the header, as "Deposit (+)".
    "deposit (+)",
    "deposits (+)",
];
const DEBITS: &[&str] = &[
    "debit",
    "debits",
    "debit amount",
    "withdrawal",
    "withdrawals",
    "money out",
    "paid out",
    "withdrawal (-)",
    "withdrawals (-)",
];
const BALANCES: &[&str] = &[
    "balance",
    "running balance",
    "runningbalance",
    "running bal.",
    "running bal",
];
const STATUSES: &[&str] = &["status", "transaction status", "payment status", "state"];
// Words a bank marks a row with: it moved no money, it has not posted yet, or it posted.
const NOT_POSTED: &[&str] = &[
    "failed",
    "declined",
    "cancelled",
    "canceled",
    "reversed",
    "voided",
    "void",
    "rejected",
];
const PENDING: &[&str] = &[
    "pending",
    "processing",
    "progress",
    "scheduled",
    "hold",
    "held",
    "blocked",
];
const POSTED: &[&str] = &[
    "posted",
    "complete",
    "completed",
    "cleared",
    "settled",
    "booked",
    "paid",
    "processed",
    "sent",
    "success",
    "successful",
    "succeeded",
    "approved",
    "done",
];
const CURRENCIES: &[&str] = &["currency", "currency code", "ccy"];
// A column that says whether each line is a debit or a credit.
const INDICATORS: &[&str] = &[
    "debit/credit",
    "credit/debit",
    "dr/cr",
    "cr/dr",
    "d/c",
    "c/d",
    "debit or credit",
    "credit or debit",
    "debit/credit indicator",
    "credit/debit indicator",
    "debit credit indicator",
    "credit debit indicator",
    "dr/cr indicator",
    "cr/dr indicator",
];
// Read as the indicator only when every line's value is a debit or credit word, as US Bank's Transaction column.
const LOOSE_INDICATORS: &[&str] = &["transaction", "transaction type", "type"];
// Words in the header of a column a person edits in the bank's own app; such a column is never part of a line's identity.
const EDITED: &[&str] = &[
    "note",
    "notes",
    "category",
    "categories",
    "tag",
    "tags",
    "label",
    "labels",
    "gl",
    "attachment",
    "attachments",
    "receipt",
    "receipts",
    "memo",
    "memos",
    "comment",
    "comments",
];
// The bank's own reference for a line, which stays with it from pending to posted; a bare Reference is the payer's text.
const REFERENCES: &[&str] = &[
    "bank reference",
    "reference number",
    "ref number",
    "ref no",
    "transaction reference",
    "transaction id",
];
// Headers a card or spend export has and a bank statement does not.
const SPEND: &[&str] = &[
    "merchant",
    "merchant name",
    "card",
    "card last 4",
    "card last four",
    "card member",
    "card holder",
    "cardholder",
    "card number",
];
const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

const MERCURY: &str = "%m-%d-%Y";
// The date forms banks write, for advice only: a file is read in the format given.
const FORMATS: [&str; 16] = [
    "%Y-%m-%d",
    "%m/%d/%Y",
    "%d/%m/%Y",
    "%m-%d-%Y",
    "%d-%m-%Y",
    "%d.%m.%Y",
    "%Y/%m/%d",
    "%m/%d/%y",
    "%d/%m/%y",
    "%d %b %Y",
    "%b %d, %Y",
    "%d-%b-%Y",
    "%Y%m%d",
    "%Y-%m-%d %H:%M:%S",
    "%m/%d/%Y %H:%M:%S",
    "%d/%m/%Y %H:%M",
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

// A column left None is found by the header names above; id is used only when named.
pub struct Columns<'a> {
    pub date: Option<&'a str>,
    pub description: Option<&'a str>,
    pub amount: Option<&'a str>,
    pub credit: Option<&'a str>,
    pub debit: Option<&'a str>,
    pub id: Option<&'a str>,
    pub balance: Option<&'a str>,
    pub currency_column: Option<&'a str>,
    pub date_format: &'a str,
    // The date format was given by the caller and is the only one tried. When it was not, a date column the default
    // does not read may decide its own format, but only when every way of reading it gives the same days.
    pub date_format_given: bool,
    pub thousands: Option<char>,
    pub decimal: char,
    pub currency: &'a str,
    // The source the lines are read into, part of each id Quarter makes, so a line belongs to its account.
    pub source: &'a str,
    // A card or spend export's positive amounts are money in, as written.
    pub positive_is_money_in: bool,
    // The columns a line's id is made from beside those read; None leaves out only the columns a person edits.
    pub identity: Option<&'a [&'a str]>,
    // The mapping the source was first read by, whose columns win where the file has them.
    pub held: Option<&'a Value>,
    // The file has no header row, so the column options are column numbers, the first 1.
    pub headerless: bool,
}

pub struct Line {
    pub at: usize,
    pub record: Value,
}

pub struct Statement {
    pub lines: Vec<Line>,
    pub skipped: Vec<(usize, Skip)>,
    pub balance_minor: Option<i64>,
    // The header names each field was read from; an id of null means lines are keyed by a hash of their row.
    pub mapping: Value,
    pub header: Vec<String>,
    // Lines by the status they are stored with: posted, pending, or not_posted when the bank marks them failed.
    pub statuses: BTreeMap<&'static str, usize>,
    // Status words the reader does not know, by line count; their lines are read as posted.
    pub unread_statuses: BTreeMap<String, usize>,
    // Why a card or spend export was read as money out, and what it read so.
    pub card_spend: Option<Value>,
    pub separator: &'static str,
    // How the dates were read when the date column decided it, as "%m/%d/%Y (deduced from the column)".
    pub date_format: Option<String>,
    // Each line's running balance in minor units, by line, where the file gives one.
    pub balances: Vec<(usize, i64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Blank,
    Header,
    Total,
    Balance,
    NoAmount,
}

impl Skip {
    pub fn name(self) -> &'static str {
        match self {
            Skip::Blank => "blank",
            Skip::Header => "header",
            Skip::Total => "total",
            Skip::Balance => "balance",
            Skip::NoAmount => "no_amount",
        }
    }
}

enum Amount {
    Signed(usize),
    Split(usize, usize),
}

struct Map {
    date: usize,
    description: usize,
    party: Option<usize>,
    amount: Amount,
    id: Option<usize>,
    balance: Option<usize>,
    currency: Option<usize>,
    status: Option<usize>,
    reference: Option<usize>,
    indicator: Option<usize>,
}

pub(crate) fn refuse(text: impl Into<String>) -> Error {
    Error::Csv(text.into())
}

pub(crate) fn at(line: usize, why: &str) -> Error {
    refuse(format!("line {line}: {why}"))
}

pub fn read(bytes: &[u8], c: &Columns) -> Result<Statement, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(refuse(format!(
            "it is over {} MB; split it",
            MAX_FILE_BYTES >> 20
        )));
    }
    check(c)?;
    let text =
        crate::check::utf8(bytes, "it is not UTF-8 text; save it as UTF-8").map_err(Error::Csv)?;
    if crate::books::is_report(text) {
        return Err(refuse(BOOKS_REPORT));
    }
    let (rows, head, mut map, separator) =
        separated(text.strip_prefix('\u{feff}').unwrap_or(text), c)?;
    if map.indicator.is_none()
        && let Some(i) = rows[head]
            .1
            .iter()
            .position(|h| LOOSE_INDICATORS.contains(&h.trim().to_lowercase().as_str()))
    {
        let worded = |row: &Vec<String>| {
            row.get(i)
                .is_none_or(|v| v.trim().is_empty() || side(v).is_some())
        };
        map.indicator = rows[head + 1..]
            .iter()
            .all(|(_, row)| worded(row))
            .then_some(i);
    }
    let (date_format, deduced) = read_dates_as(c, &rows[head + 1..], &rows[head].1, map.date)?;
    let mut reader = Reader {
        c,
        date_format,
        deduced,
        rows: &rows[head + 1..],
        separator,
        header: &rows[head].1,
        currency: c.currency.to_ascii_uppercase(),
        filled: filled(&rows[head].1),
        keyed: keyed(&rows[head].1, &map, c.identity, c.held),
        map,
        hashes: HashMap::new(),
        ids: HashMap::new(),
        balances: Vec::new(),
        line_balances: Vec::new(),
        statuses: ["posted", "pending", "not_posted"].map(|k| (k, 0)).into(),
        unread: BTreeMap::new(),
    };
    reader.one_sign()?;
    let (mut lines, mut skipped) = (Vec::new(), Vec::new());
    for (line, row) in &rows[head + 1..] {
        let skip = if row.iter().all(|s| s.trim().is_empty()) {
            Some(Skip::Blank)
        } else if reader.header_again(row) {
            Some(Skip::Header)
        } else if let Some(skip) = reader.summary(row) {
            Some(skip)
        } else {
            match reader.line(*line, row)? {
                Some(record) => {
                    lines.push(Line { at: *line, record });
                    None
                }
                None => Some(Skip::NoAmount),
            }
        };
        if let Some(skip) = skip {
            skipped.push((*line, skip));
        }
    }
    // A file with only its header, totals or balances is a quiet period, as a month with no activity exports.
    if lines.is_empty() && skipped.iter().any(|(_, s)| matches!(s, Skip::NoAmount)) {
        return Err(refuse(
            "no row after the header has an amount; name the column that holds them with --amount, \
             or --credit and --debit",
        ));
    }
    let card_spend = reader.spend(&mut lines)?;
    let one_currency = lines
        .iter()
        .all(|l| l.record["currency"] == lines[0].record["currency"]);
    Ok(Statement {
        balance_minor: closing(&reader.balances).filter(|_| one_currency),
        mapping: reader.mapping(),
        header: reader.header.to_vec(),
        statuses: reader.statuses,
        unread_statuses: reader.unread,
        card_spend,
        separator,
        date_format: deduced.then(|| format!("{date_format} (deduced from the column)")),
        balances: reader.line_balances,
        lines,
        skipped,
    })
}

// The format a line's date is read in, and whether the date column decided it: the format given, Mercury's for its
// Date (UTC) column when the given one does not read it, or else the one the column decides (deduce).
fn read_dates_as<'f>(
    c: &Columns<'f>,
    rows: &[(usize, Vec<String>)],
    header: &[String],
    at: usize,
) -> Result<(&'f str, bool), Error> {
    let cells: Vec<&str> = rows
        .iter()
        .filter_map(|(_, row)| row.get(at).map(|d| d.trim()))
        .filter(|d| !d.is_empty() && d.starts_with(|ch: char| ch.is_ascii_digit()))
        .collect();
    let reads = |f: &str| cells.iter().all(|d| date(d, f).is_some());
    // Mercury writes its Date (UTC) column month first with dashes; a format given that reads the cells still wins.
    if header[at].trim().eq_ignore_ascii_case("date (utc)")
        && !reads(c.date_format)
        && reads(MERCURY)
    {
        return Ok((MERCURY, false));
    }
    if c.date_format_given || reads(c.date_format) {
        return Ok((c.date_format, false));
    }
    Ok(match deduce(&cells, &crate::mask(header[at].trim()))? {
        Some(f) => (f, true),
        None => (c.date_format, false),
    })
}

// The one date format every date cell reads in, where the formats that read them all give the same days. None
// when no format reads them all; a refusal when two read them all as different days (month first and day first
// on 03/04/2026), or when the cells are written in more than one way, so nothing is guessed.
fn deduce(cells: &[&str], column: &str) -> Result<Option<&'static str>, Error> {
    let Some(first_cell) = cells.first() else {
        return Ok(None);
    };
    let fits: Vec<&'static str> = FORMATS
        .iter()
        .copied()
        .filter(|f| cells.iter().all(|d| date(d, f).is_some()))
        .collect();
    let same = |a: &str, b: &str| cells.iter().all(|d| date(d, a) == date(d, b));
    match fits.as_slice() {
        [] if cells
            .iter()
            .all(|d| FORMATS.iter().any(|f| date(d, f).is_some())) =>
        {
            Err(refuse(format!(
                "the dates in column \"{column}\" are not written one way: each reads in some date format, \
                 but no one format reads them all, as when month first and day first are mixed; fix the cells"
            )))
        }
        [] => Ok(None),
        [first, rest @ ..] if rest.iter().all(|f| same(first, f)) => Ok(Some(first)),
        [first, rest @ ..] => {
            let other = rest.iter().find(|f| !same(first, f)).unwrap_or(first);
            Err(refuse(format!(
                "the dates in column \"{column}\" are written {}, which --date-format {first} and --date-format \
                 {other} both read as different days, and no date shows whether the day or the month comes \
                 first; give the one the bank writes with --date-format",
                shape(first_cell)
            )))
        }
    }
}

// What a header row does not name, each with the flags that name it.
type Missing = Vec<(&'static str, &'static str)>;

fn joined(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

// The refusal for the header row nearest to naming every column, naming only what it lacks.
fn unnamed(missing: &Missing) -> Error {
    let (what, flags): (Vec<&str>, Vec<&str>) = missing.iter().copied().unzip();
    let (columns, them) = if missing.len() == 1 {
        ("column", "it")
    } else {
        ("columns", "them")
    };
    refuse(format!(
        "no header in its first {HEADER_ROWS} rows names the {} {columns}; name {them} with {}",
        joined(&what),
        joined(&flags)
    ))
}

type Separated = (Vec<(usize, Vec<String>)>, usize, Map, &'static str);

// The first separator whose header reads and whose first rows have the header's cells, else the first whose header reads.
fn separated(text: &str, c: &Columns) -> Result<Separated, Error> {
    let (mut uneven, mut unread, mut least) = (None, None, None::<Missing>);
    for (sep, name) in SEPARATORS {
        let mut rows = match split(text, sep) {
            Ok(rows) => rows,
            Err(e) => {
                unread.get_or_insert(e);
                continue;
            }
        };
        let mut found = None;
        let scan = if c.headerless { 0 } else { HEADER_ROWS };
        for (i, (_, row)) in rows.iter().take(scan).enumerate() {
            let heads: Vec<String> = row.iter().map(|h| h.trim().to_lowercase()).collect();
            if let Some(name) = crate::files::processor::other(&heads) {
                return Err(refuse(format!(
                    "its header is a {name} export, not a bank statement; read it with its own quarter import \
                     command, and import the bank statement its payouts reach as well"
                )));
            }
            match resolve(row, c)? {
                Ok(map) => {
                    found = Some((i, map));
                    break;
                }
                Err(m) if least.as_ref().is_none_or(|l| m.len() < l.len()) => least = Some(m),
                Err(_) => {}
            }
        }
        if found.is_none()
            && let Some((names, map)) = numbered(&rows, c)?
        {
            rows.insert(0, (0, names));
            found = Some((0, map));
        }
        let Some((head, map)) = found else {
            continue;
        };
        let width = rows[head].1.len();
        let even = width > 1
            && rows[head + 1..]
                .iter()
                .filter(|(_, row)| row.iter().any(|s| !s.trim().is_empty()))
                .take(SAMPLE_ROWS)
                .all(|(_, row)| row.len() == width);
        if even {
            return Ok((rows, head, map, name));
        }
        uneven.get_or_insert((rows, head, map, name));
    }
    if let Some(u) = uneven {
        return Ok(u);
    }
    if let Some(e) = unread {
        return Err(e);
    }
    let missing = match least {
        Some(m) => m,
        None => resolve(&[], c)?.err().unwrap_or_default(),
    };
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let data = split(first, ',').is_ok_and(|rows| {
        rows.first().is_some_and(|(_, row)| {
            row.iter()
                .any(|cell| date(cell.trim(), c.date_format).is_some())
        })
    });
    match unnamed(&missing) {
        Error::Csv(why) if data => Err(refuse(format!(
            "{why}; its first row reads as a line, so if the file has no header row add --no-header and \
             give the columns by number, such as --date 1 --amount 2 --description 5"
        ))),
        e => Err(e),
    }
}

// Read by column numbers on --no-header, all-number options, or one bank's headerless five-column layout.
fn numbered(
    rows: &[(usize, Vec<String>)],
    c: &Columns,
) -> Result<Option<(Vec<String>, Map)>, Error> {
    let lines: Vec<&Vec<String>> = rows
        .iter()
        .map(|(_, row)| row)
        .filter(|row| row.iter().any(|s| !s.trim().is_empty()))
        .take(SAMPLE_ROWS)
        .collect();
    let width = lines.iter().map(|row| row.len()).max().unwrap_or(0);
    let names: Vec<String> = (1..=width).map(|n| n.to_string()).collect();
    let given: Vec<&str> = [c.date, c.description, c.amount, c.credit, c.debit]
        .into_iter()
        .flatten()
        .collect();
    let numbers = !given.is_empty()
        && given
            .iter()
            .all(|g| !g.trim().is_empty() && g.trim().bytes().all(|b| b.is_ascii_digit()));
    let starred = !lines.is_empty()
        && lines.iter().all(|row| {
            row.len() == 5
                && row[2].trim() == "*"
                && date(row[0].trim(), c.date_format).is_some()
                && amount(row[1].trim(), c.thousands, c.decimal, 2).is_some()
        });
    let columns = if c.headerless || numbers {
        Columns { ..*c }
    } else if starred && given.is_empty() {
        Columns {
            date: Some("1"),
            amount: Some("2"),
            description: Some("5"),
            ..*c
        }
    } else {
        return Ok(None);
    };
    match resolve(&names, &columns)? {
        Ok(map) => Ok(Some((names, map))),
        Err(_) if c.headerless => Err(refuse(
            "with --no-header, give the date, description and amount columns by number, the first 1, \
             such as --date 1 --amount 2 --description 5",
        )),
        Err(_) => Ok(None),
    }
}

fn filled(row: &[String]) -> usize {
    row.iter()
        .rposition(|s| !s.trim().is_empty())
        .map_or(0, |i| i + 1)
}

struct Reader<'a> {
    c: &'a Columns<'a>,
    date_format: &'a str,
    // The date column decided the format, so the mapping says so.
    deduced: bool,
    // The rows after the header, read again only to advise on a date that does not read.
    rows: &'a [(usize, Vec<String>)],
    map: Map,
    separator: &'static str,
    header: &'a [String],
    currency: String,
    // The header's cells up to its last filled one.
    filled: usize,
    // Each column's part in a line: its identity, an edit a person made, or neither, as a running balance.
    keyed: Vec<Part>,
    hashes: HashMap<String, usize>,
    ids: HashMap<String, usize>,
    balances: Vec<(Date, i64, Option<i64>)>,
    // Each line's own running balance, by line, for the Statement.
    line_balances: Vec<(usize, i64)>,
    statuses: BTreeMap<&'static str, usize>,
    unread: BTreeMap<String, usize>,
}

impl Reader<'_> {
    fn column(&self, i: usize) -> String {
        crate::mask(self.header.get(i).map_or("", |h| h.trim()))
    }

    // A DR or CR beside the number is its side; a minus with CR says two opposite things.
    // A split column says the side itself, so a marker for the other side disagrees with it.
    fn money(
        &self,
        (i, column): (usize, Option<i64>),
        cell: &str,
        line: usize,
        what: &str,
        places: i32,
    ) -> Result<i64, Error> {
        let (marked, number) = marker(cell);
        if marked.zip(column).is_some_and(|(m, c)| m != c) {
            return Err(self.disagrees_column(line, i));
        }
        let read = self.number(i, number, line, what, places)?;
        signed(read, marked).ok_or_else(|| self.disagrees_column(line, i))
    }

    fn number(
        &self,
        i: usize,
        cell: &str,
        line: usize,
        what: &str,
        places: i32,
    ) -> Result<i64, Error> {
        amount(cell, self.c.thousands, self.c.decimal, places).ok_or_else(|| {
            let fix = if self.c.decimal == '.' && amount(cell, Some('.'), ',', places).is_some() {
                "it has a decimal comma, so add --decimal , --thousands ."
            } else {
                "write it as -1234.56, 1,234.56-, (1,234.56) or 1,234.56 DR, or name the separators with --thousands \
                 and --decimal"
            };
            at(
                line,
                &format!(
                    "the {what} is not an amount Quarter can read (column \"{}\"); {fix}",
                    self.column(i)
                ),
            )
        })
    }

    // The form the date cells are written in, never a cell, and the format that reads them all.
    fn date_advice(&self, failed: &str) -> String {
        let form = shape(failed);
        let cells: Vec<&str> = self
            .rows
            .iter()
            .filter_map(|(_, row)| row.get(self.map.date).map(|d| d.trim()))
            .filter(|d| FORMATS.iter().any(|f| date(d, f).is_some()))
            .collect();
        let fits: Vec<&str> = FORMATS
            .iter()
            .copied()
            .filter(|f| *f != self.date_format && date(failed, f).is_some())
            .filter(|f| cells.iter().all(|d| date(d, f).is_some()))
            .collect();
        match fits.as_slice() {
            [] => format!(
                "its cells are written {form}, which no date format Quarter knows reads; fix the cells"
            ),
            [one] => format!("its cells are written {form}, which --date-format {one} reads"),
            [first, second, ..] => format!(
                "its cells are written {form}, which --date-format {first} and --date-format {second} both read; \
                 no cell shows which comes first, so give the one the bank writes"
            ),
        }
    }

    fn header_again(&self, row: &[String]) -> bool {
        filled(row) == self.filled
            && row
                .iter()
                .zip(&self.header[..self.filled])
                .all(|(c, h)| c.trim().eq_ignore_ascii_case(h.trim()))
    }

    // A totals or balance row: a label where the date or description goes, or no date and no description.
    fn summary(&self, row: &[String]) -> Option<Skip> {
        let label = |i| {
            Self::cell(row, i)
                .trim_end_matches(':')
                .trim()
                .to_lowercase()
        };
        let (day, text) = (label(self.map.date), label(self.map.description));
        if BALANCE_ROWS.contains(&day.as_str()) || BALANCE_ROWS.contains(&text.as_str()) {
            Some(Skip::Balance)
        } else if day.starts_with("total")
            || TOTALS.contains(&text.as_str())
            || day.is_empty() && text.is_empty()
        {
            Some(Skip::Total)
        } else {
            None
        }
    }

    // Most amounts positive under a card or spend export's header, with no balance column as a bank's has, are
    // charges: money out, its merchant the party, and its negative amounts refunds or payments, money in.
    fn spend(&mut self, lines: &mut [Line]) -> Result<Option<Value>, Error> {
        let Amount::Signed(column) = self.map.amount else {
            return Ok(None);
        };
        let signs = |above: bool| {
            lines
                .iter()
                .filter(|l| {
                    l.record["amount_minor"]
                        .as_i64()
                        .is_some_and(|a| if above { a > 0 } else { a < 0 })
                })
                .count()
        };
        let (charges, refunds) = (signs(true), signs(false));
        let named = |list: &[&str]| {
            self.header
                .iter()
                .position(|h| list.contains(&h.trim().to_lowercase().as_str()))
        };
        let shape = named(SPEND).filter(|_| {
            named(BALANCES).is_none() && charges > refunds && !self.c.positive_is_money_in
        });
        let Some(shape) = shape else {
            return Ok(None);
        };
        let mut by: BTreeMap<String, i64> = BTreeMap::new();
        let mut named = 0;
        for l in lines.iter_mut() {
            let out = l.record["amount_minor"]
                .as_i64()
                .and_then(i64::checked_neg)
                .ok_or_else(|| at(l.at, "the amount overflows"))?;
            l.record["amount_minor"] = out.into();
            let currency = l.record["currency"].as_str().unwrap_or_default().to_owned();
            let held = by.entry(currency).or_default();
            *held = held
                .checked_add(out)
                .ok_or_else(|| at(l.at, "the amounts overflow"))?;
            named += usize::from(l.record["counterparty"].is_object());
        }
        let why = format!(
            "{charges} of {} amounts in column \"{}\" are positive and the header has a \"{}\" column and no \
             balance column, as a card or spend export does, so a positive amount is a charge, money out, and a \
             negative one a refund or payment, money in, with column \"{}\" as the party; give \
             --positive-is-money-in if positive amounts are money in",
            lines.len(),
            self.column(column),
            self.column(shape),
            self.column(self.map.description)
        );
        Ok(Some(
            json!({"why": why, "lines": lines.len(), "named": named, "refunds": refunds, "amount_minor_by_currency": by}),
        ))
    }

    fn mapping(&self) -> Value {
        let named = |i: Option<usize>| i.map(|i| self.header[i].trim().to_owned());
        let identity: Vec<String> = (0..self.header.len())
            .filter(|&i| self.keyed[i] == Part::Identity)
            .map(|i| self.column(i))
            .collect();
        let dates = self
            .header
            .iter()
            .filter(|h| h.to_lowercase().contains("date"))
            .count();
        let mut m = json!({"date": named(Some(self.map.date)),
            "description": named(Some(self.map.description)), "id": named(self.map.id),
            "reference": named(self.map.reference), "identity": identity});
        if self.map.indicator.is_some() {
            m["indicator"] = named(self.map.indicator).into();
        }
        if self.map.party.is_some() {
            m["party"] = named(self.map.party).into();
        }
        let held = self.c.held.is_some_and(|h| h["date"] == m["date"]);
        let why = match (self.c.date.is_some(), held) {
            (true, _) => "a line is dated by the column named",
            (false, true) => {
                "a line is dated by the column the source was first read by, so its lines keep their \
                days and ids"
            }
            (false, false) => {
                "a line is dated by the day it posted to the account, so the balance it moved is the \
                one on that day"
            }
        };
        if dates > 1 {
            m["date_why"] = format!("the file has more than one date column; {why}").into();
        }
        if self.deduced {
            m["date_format"] = format!("{} (deduced from the column)", self.date_format).into();
        }
        match self.map.amount {
            Amount::Signed(i) => m["amount"] = named(Some(i)).into(),
            Amount::Split(cr, dr) => {
                m["credit"] = named(Some(cr)).into();
                m["debit"] = named(Some(dr)).into();
            }
        }
        m
    }

    fn cell(row: &[String], i: usize) -> &str {
        row.get(i).map_or("", |s| s.trim())
    }

    // None for a row with no amount.
    fn line(&mut self, line: usize, row: &[String]) -> Result<Option<Value>, Error> {
        let cell = |i| Self::cell(row, i);
        if row
            .get(self.header.len()..)
            .is_some_and(|extra| extra.iter().any(|s| !s.trim().is_empty()))
        {
            return Err(at(
                line,
                &format!(
                    "the row has more cells than the header; quote a cell that holds a {}",
                    self.separator
                ),
            ));
        }
        let currency = match self.map.currency.map(cell).filter(|c| !c.is_empty()) {
            None => self.currency.clone(),
            Some(code) if iso(code) => code.to_ascii_uppercase(),
            Some(_) => {
                return Err(at(
                    line,
                    &format!(
                        "the currency is not a 3-letter ISO 4217 code (column \"{}\"); write it as USD or EUR",
                        self.map.currency.map_or_default(|i| self.column(i))
                    ),
                ));
            }
        };
        let places = places(&currency);
        let Some(amount_minor) = self.amount(line, row, places)? else {
            return Ok(None);
        };
        let day = date(cell(self.map.date), self.date_format).ok_or_else(|| {
            at(
                line,
                &format!(
                    "the date does not read as {} (column \"{}\"); {}",
                    self.date_format,
                    self.column(self.map.date),
                    self.date_advice(cell(self.map.date))
                ),
            )
        })?;
        if self.map.balance.is_some() {
            let given = self.map.balance.map(cell).filter(|b| !b.is_empty());
            match given
                .zip(self.map.balance)
                .map(|(b, i)| self.money((i, None), b, line, "balance", places))
                .transpose()
            {
                Ok(balance) => {
                    self.balances.push((day, amount_minor, balance));
                    if let Some(b) = balance {
                        self.line_balances.push((line, b));
                    }
                }
                Err(e) if self.c.balance.is_some() => return Err(e),
                // A balance found only by its header is not worth refusing the file over.
                Err(_) => {
                    (self.map.balance, self.balances) = (None, Vec::new());
                    self.line_balances.clear();
                }
            }
        }
        let said = self.map.status.map_or("", |i| cell(i).trim());
        let words: Vec<String> = said
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
            .collect();
        let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
        let (status, counted) = if has(NOT_POSTED) {
            ("void", "not_posted")
        } else if has(PENDING) {
            ("pending", "pending")
        } else {
            if !said.is_empty() && !has(POSTED) {
                *self.unread.entry(said.to_owned()).or_default() += 1;
            }
            ("posted", "posted")
        };
        *self.statuses.entry(counted).or_default() += 1;
        let external_id = self.id(line, row, status == "void")?;
        let mut record = json!({"type": "bank_line", "external_id": external_id,
            "occurred_at": day.to_string(), "amount_minor": amount_minor, "currency": currency,
            "status": status});
        let text = [self.map.party.map_or("", cell), cell(self.map.description)]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(cp) = party(name(Some(&text)), None) {
            record["counterparty"] = cp;
        }
        if let Some(memo) = self.edits(row) {
            record["memo_sha256"] = memo.into();
        }
        // The bank's own reference for the line, masked like any reference, where it is a valid id.
        if let Some(r) = self.map.reference.map(cell).filter(|r| !r.is_empty()) {
            let r = crate::mask(r.trim());
            if schema::Id::try_from(r.clone()).is_ok() {
                record["references"] = json!([{"kind": "bank", "id": r}]);
            }
        }
        Ok(Some(record))
    }

    // What a person wrote on the line in the bank's app, as a digest, so an edit updates the line and no text is kept.
    fn edits(&self, row: &[String]) -> Option<String> {
        let mut h = Sha256::new();
        let mut any = false;
        for (i, part) in self.keyed.iter().enumerate() {
            let text = Self::cell(row, i);
            if *part != Part::Edited || text.is_empty() {
                continue;
            }
            any = true;
            for part in [self.header[i].trim(), text] {
                h.update((part.len() as u64).to_le_bytes());
                h.update(part);
            }
        }
        any.then(|| hex::encode(h.finalize()))
    }

    // The bank's own id when named, else a hash of the line's identity, with its place among identical lines.
    fn id(&mut self, line: usize, row: &[String], void: bool) -> Result<String, Error> {
        let cell = |i| Self::cell(row, i);
        if let Some(id) = self.map.id.map(cell).filter(|id| !id.is_empty()) {
            if let Some(first) = self.ids.insert(id.to_owned(), line) {
                return Err(at(
                    line,
                    &format!(
                        "the id repeats the one on line {first} (column \"{}\"); name a column of unique \
                         line ids with --id, or leave --id out",
                        self.map.id.map_or_default(|i| self.column(i))
                    ),
                ));
            }
            Ok(id.to_owned())
        } else {
            let reference = self.map.reference.map(cell).filter(|r| !r.is_empty());
            // A failed line never posts, so its retry on the same day is another line.
            let void = void.then_some("void");
            let base = match reference {
                Some(r) => digest([self.c.source, "reference", r].into_iter().chain(void)),
                None => digest(
                    std::iter::once(self.c.source)
                        .chain(cells(row, &self.keyed))
                        .chain(void),
                ),
            };
            let base = format!("{ROW_ID}{base}");
            let n = self.hashes.entry(base.clone()).or_insert(0);
            *n += 1;
            Ok(if *n == 1 { base } else { format!("{base}#{n}") })
        }
    }

    fn amount(&self, line: usize, row: &[String], places: i32) -> Result<Option<i64>, Error> {
        let given = |i: usize, column: Option<i64>, what: &str| {
            let text = Self::cell(row, i);
            (!text.is_empty())
                .then(|| self.money((i, column), text, line, what, places))
                .transpose()
        };
        let amount = match self.map.amount {
            Amount::Signed(i) => given(i, None, "amount")?,
            Amount::Split(cr_at, dr_at) => {
                match (
                    given(cr_at, Some(1), "credit")?,
                    given(dr_at, Some(-1), "debit")?,
                ) {
                    (None, None) => None,
                    (Some(cr), Some(dr)) if cr != 0 && dr != 0 => {
                        return Err(at(
                            line,
                            &format!(
                                "the row has an amount in both the credit and the debit column (columns \"{}\" \
                             and \"{}\"); leave one of them empty",
                                self.column(cr_at),
                                self.column(dr_at)
                            ),
                        ));
                    }
                    // The column says the side, so a minus some card exports write in it is not a second sign.
                    (cr, dr) => Some(cr.map_or(0, i64::abs) - dr.map_or(0, i64::abs)),
                }
            }
        };
        let Some(i) = self.map.indicator else {
            return Ok(amount);
        };
        let said = Self::cell(row, i);
        if said.is_empty() {
            return Ok(amount);
        }
        let side_ = side(said).ok_or_else(|| {
            at(
                line,
                &format!(
                    "the debit or credit column says \"{}\" (column \"{}\"); write Debit or Credit, DR or CR",
                    crate::mask(said),
                    self.column(i)
                ),
            )
        })?;
        let split = matches!(self.map.amount, Amount::Split(..));
        match amount {
            Some(a) if split && a != 0 && a.signum() != side_ => {
                Err(self.disagrees_column(line, i))
            }
            Some(a) => signed(a, Some(side_))
                .map(Some)
                .ok_or_else(|| self.disagrees_column(line, i)),
            None => Ok(None),
        }
    }

    // A column holding both signs may mean a line turned around, which a Debit or Credit column cannot show.
    fn one_sign(&self) -> Result<(), Error> {
        let Amount::Split(cr, dr) = self.map.amount else {
            return Ok(());
        };
        for i in [cr, dr] {
            let mut first: [Option<usize>; 2] = [None, None];
            for (line, row) in self.rows {
                if self.summary(row).is_some() || self.header_again(row) {
                    continue;
                }
                let (marked, number) = marker(Self::cell(row, i));
                let read = amount(
                    number,
                    self.c.thousands,
                    self.c.decimal,
                    places(&self.currency),
                )
                .filter(|_| marked.is_none());
                if let Some(v) = read.filter(|v| *v != 0) {
                    first[usize::from(v < 0)].get_or_insert(*line);
                }
            }
            if let [Some(a), Some(b)] = first {
                return Err(at(
                    a.max(b),
                    &format!(
                        "column \"{}\" holds both positive and negative amounts, so whether a minus in it turns the \
                         line the other way cannot be told from the file; export the file again with one signed \
                         amount column and name it with --amount",
                        self.column(i)
                    ),
                ));
            }
        }
        Ok(())
    }

    fn disagrees_column(&self, line: usize, i: usize) -> Error {
        at(
            line,
            &format!(
                "the amount's sign and the debit or credit it is marked with say opposite things (column \"{}\"); \
                 correct the line, or export the file again",
                self.column(i)
            ),
        )
    }
}

// Lines in file order as (day, amount, balance); the balance after the newest, from the last one given.
fn closing(lines: &[(Date, i64, Option<i64>)]) -> Option<i64> {
    let (first, last) = (lines.first()?.0, lines.last()?.0);
    let newest_first = if first != last || lines.len() == 1 {
        first > last
    } else {
        // All on one day: the order is the one the running balance follows.
        lines.windows(2).find_map(|w| {
            let ((_, a, x), (_, b, y)) = (w[0], w[1]);
            let (x, y) = (x?, y?);
            match (x.checked_add(b) == Some(y), y.checked_add(a) == Some(x)) {
                (true, false) => Some(false),
                (false, true) => Some(true),
                _ => None,
            }
        })?
    };
    let (k, newer) = if newest_first {
        let k = lines.iter().position(|l| l.2.is_some())?;
        (k, &lines[..k])
    } else {
        let k = lines.iter().rposition(|l| l.2.is_some())?;
        (k, &lines[k + 1..])
    };
    newer
        .iter()
        .try_fold(lines[k].2?, |b, l| b.checked_add(l.1))
}

fn iso(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic())
}

fn check(c: &Columns) -> Result<(), Error> {
    if c.amount.is_some() && (c.credit.is_some() || c.debit.is_some()) {
        return Err(refuse("give --amount, or --credit and --debit, not both"));
    }
    if c.credit.is_some() != c.debit.is_some() {
        return Err(refuse("give --credit and --debit together"));
    }
    if !iso(c.currency) {
        return Err(refuse("--currency must be a 3-letter ISO 4217 code"));
    }
    let specs: Option<Vec<char>> = c
        .date_format
        .split('%')
        .skip(1)
        .map(|s| s.chars().next())
        .collect();
    let dated = specs.is_some_and(|s| {
        let n = |set: &str| s.iter().filter(|c| set.contains(**c)).count();
        n("YymbBdHMS") == s.len()
            && [n("Yy"), n("mbB"), n("d")] == [1, 1, 1]
            && ["H", "M", "S"].iter().all(|k| n(k) <= 1)
    });
    if !dated {
        return Err(refuse(
            "--date-format must hold %Y or %y, %m or %b, and %d once each, and may hold %H, %M \
             and %S, such as %m/%d/%Y",
        ));
    }
    let separator = c
        .thousands
        .is_none_or(|t| matches!(t, ',' | '.' | ' ' | '\''));
    if !separator || !matches!(c.decimal, '.' | ',') || c.thousands == Some(c.decimal) {
        return Err(refuse(
            "--thousands must be , . ' or a space, and --decimal . or , unlike it",
        ));
    }
    Ok(())
}

// The header row's columns, or what it does not name.
fn resolve(row: &[String], c: &Columns) -> Result<Result<Map, Missing>, Error> {
    let heads: Vec<String> = row.iter().map(|h| h.trim().to_lowercase()).collect();
    // A source keeps the columns it was first read by where the file has them, so its lines keep their ids.
    let kept = |what: &str| {
        let name = c.held.and_then(|h| h[what].as_str())?.trim().to_lowercase();
        heads.contains(&name).then_some(name)
    };
    let find = |given: Option<&str>, names: &[&str], what: &str| -> Result<Option<usize>, Error> {
        let given = given
            .map(|g| g.trim().to_lowercase())
            .or_else(|| kept(what));
        let given = given.as_deref();
        let wanted = match &given {
            Some(g) => std::slice::from_ref(g),
            None => names,
        };
        for name in wanted {
            let mut hits = (0..heads.len()).filter(|&i| heads[i] == *name);
            if let Some(i) = hits.next() {
                if hits.next().is_some() {
                    return Err(refuse(format!(
                        "the header names the {what} column twice; rename one of them in the file"
                    )));
                }
                return Ok(Some(i));
            }
        }
        Ok(None)
    };
    let date = find(c.date, DATES, "date")?;
    let description = find(c.description, DESCRIPTIONS, "description")?;
    let party = find(None, PARTIES, "party")?.filter(|&i| Some(i) != description);
    let signed = if c.credit.is_some() {
        None
    } else {
        find(c.amount, AMOUNTS, "amount")?
    };
    let amount = match signed {
        Some(i) => Some(Amount::Signed(i)),
        None if c.amount.is_some() => None,
        None => {
            let credit = find(c.credit, CREDITS, "credit")?;
            match (credit, find(c.debit, DEBITS, "debit")?) {
                (Some(cr), Some(dr)) => Some(Amount::Split(cr, dr)),
                _ => None,
            }
        }
    };
    let id = c.id.map(|id| find(Some(id), &[], "id")).transpose()?;
    let balance = find(c.balance, BALANCES, "balance")?;
    let currency = find(c.currency_column, CURRENCIES, "currency")?;
    let status = find(None, STATUSES, "status")?;
    let reference = find(None, REFERENCES, "reference")?;
    let indicator = find(None, INDICATORS, "debit or credit")?;
    let unknown = c.identity.is_some_and(|given| {
        given
            .iter()
            .any(|g| !heads.contains(&g.trim().to_lowercase()))
    });
    let amount_flags = match (c.amount, c.credit) {
        (Some(_), _) => ("amount", "--amount"),
        (_, Some(_)) => ("credit and debit", "--credit and --debit"),
        _ => (
            "amount (or credit and debit)",
            "--amount, or --credit and --debit",
        ),
    };
    let missing: Missing = [
        (date.is_none(), ("date", "--date")),
        (description.is_none(), ("description", "--description")),
        (amount.is_none(), amount_flags),
        (id.is_some_and(|i| i.is_none()), ("id", "--id")),
        (unknown, ("identity", "--identity")),
        (
            c.balance.is_some() && balance.is_none(),
            ("balance", "--balance"),
        ),
        (
            c.currency_column.is_some() && currency.is_none(),
            ("currency", "--currency-column"),
        ),
    ]
    .into_iter()
    .filter_map(|(lacks, named)| lacks.then_some(named))
    .collect();
    let (Some(date), Some(description), Some(amount), true) =
        (date, description, amount, missing.is_empty())
    else {
        return Ok(Err(missing));
    };
    Ok(Ok(Map {
        date,
        description,
        party,
        amount,
        id: id.flatten(),
        balance,
        currency,
        status,
        reference,
        indicator,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Identity,
    Edited,
    Neither,
}

// A running balance moves when a line is added above it, and a status when it posts, so neither keys a line. A
// column the source's first read keyed keeps keying it, so a balance column named after that read changes no id.
fn keyed(header: &[String], map: &Map, given: Option<&[&str]>, held: Option<&Value>) -> Vec<Part> {
    let has = |h: &str, list: &[&str]| {
        h.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| list.contains(&w))
    };
    let first_read = |h: &str| {
        held.and_then(|m| m["identity"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|k| k.trim().eq_ignore_ascii_case(h.trim()))
    };
    let read = [
        Some(map.date),
        Some(map.description),
        map.currency,
        map.reference,
    ];
    let amounts = match map.amount {
        Amount::Signed(i) => [Some(i), None],
        Amount::Split(cr, dr) => [Some(cr), Some(dr)],
    };
    (0..header.len())
        .map(|i| {
            if (map.balance == Some(i)
                || map.status == Some(i)
                || has(&header[i], &["balance", "bal"]))
                && !first_read(&header[i])
            {
                Part::Neither
            } else if read.contains(&Some(i)) || amounts.contains(&Some(i)) {
                Part::Identity
            } else if let Some(given) = given {
                if given
                    .iter()
                    .any(|g| g.trim().eq_ignore_ascii_case(header[i].trim()))
                {
                    Part::Identity
                } else {
                    Part::Edited
                }
            } else if has(&header[i], EDITED) {
                Part::Edited
            } else {
                Part::Identity
            }
        })
        .collect()
}

// The rows a report ends with: blank lines, its total, its basis and the day and time it was run.
pub(crate) fn footer(rows: &[(usize, Vec<String>)]) -> (&[(usize, Vec<String>)], usize) {
    let footed = |row: &Vec<String>| {
        let filled: Vec<String> = row
            .iter()
            .map(|c| c.trim().to_lowercase())
            .filter(|c| !c.is_empty())
            .collect();
        let Some(first) = filled.first() else {
            return Some(false);
        };
        let run = |t: &str| {
            WEEKDAYS
                .iter()
                .any(|d| t.strip_prefix(d).is_some_and(|r| r.starts_with(", ")))
                && t.contains(':')
        };
        // Unquoted, the run time's commas split it over cells.
        let line = filled.join(", ");
        let basis = ["accrual basis", "cash basis"].iter().any(|b| {
            line.strip_prefix(b)
                .is_some_and(|r| r.is_empty() || run(r.trim()))
        });
        (first == "total" || basis || run(&line)).then_some(true)
    };
    let mut kept = rows.len();
    let mut counted = 0;
    while let Some(i) = kept.checked_sub(1) {
        let Some(shown) = footed(&rows[i].1) else {
            break;
        };
        counted += usize::from(shown);
        kept = i;
    }
    (&rows[..kept], counted)
}

pub(crate) fn rows(text: &str) -> Result<Vec<(usize, Vec<String>)>, Error> {
    split(text, ',')
}

// RFC 4180 rows with the line each starts on, read leniently as Python's csv does; cells are never evaluated.
pub(crate) fn split(text: &str, separator: char) -> Result<Vec<(usize, Vec<String>)>, Error> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    let (mut line, mut start_line, mut start) = (1, 1, 0);
    let (mut row, mut cell) = (Vec::new(), String::new());
    let (mut fresh, mut quoted) = (true, false);
    while let Some((i, ch)) = chars.next() {
        if i - start > MAX_ROW_BYTES {
            return Err(at(
                start_line,
                &format!("the row is over {MAX_ROW_BYTES} bytes; shorten its longest cell"),
            ));
        }
        if ch == '\r' {
            chars.next_if(|&(_, c)| c == '\n');
        }
        if quoted {
            match ch {
                '"' if chars.next_if(|&(_, c)| c == '"').is_some() => cell.push('"'),
                '"' => quoted = false,
                // One line break whatever the file's endings, so a row hashes the same.
                '\r' | '\n' => {
                    line += 1;
                    cell.push('\n');
                }
                _ => cell.push(ch),
            }
            continue;
        }
        match ch {
            _ if ch == separator => {
                row.push(std::mem::take(&mut cell));
                fresh = true;
            }
            '\r' | '\n' => {
                row.push(std::mem::take(&mut cell));
                out.push((start_line, std::mem::take(&mut row)));
                line += 1;
                (start_line, start) = (line, chars.peek().map_or(text.len(), |&(j, _)| j));
                fresh = true;
            }
            '"' if fresh => (fresh, quoted) = (false, true),
            _ => {
                fresh = false;
                cell.push(ch);
            }
        }
    }
    if quoted {
        return Err(at(
            start_line,
            "a quoted cell is never closed; end it with a double quote",
        ));
    }
    if !fresh || !row.is_empty() {
        row.push(cell);
        out.push((start_line, row));
    }
    Ok(out)
}

// Brackets mean negative but never around a signed number; a separator must group thousands.
pub(crate) fn amount(
    cell: &str,
    thousands: Option<char>,
    decimal: char,
    places: i32,
) -> Option<i64> {
    let t = cell.replace(['$', '€', '£'], "");
    let t = t.trim();
    let (negative, t) = match t.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        Some(inner) => (true, inner.trim()),
        None => (false, t),
    };
    let (sign, core) = match (t.strip_prefix(['+', '-']), t.strip_suffix('-')) {
        (Some(core), None) if !negative => (if t.starts_with('-') { "-" } else { "" }, core),
        (None, Some(core)) if !negative => ("-", core.trim_end()),
        (None, None) => ("", t),
        _ => return None,
    };
    let (whole, fraction) = core.split_once(decimal).unwrap_or((core, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let whole = match thousands.filter(|t| whole.contains(*t)) {
        Some(t) => {
            let groups: Vec<&str> = whole.split(t).collect();
            let grouped = (1..=3).contains(&groups[0].len())
                && groups[1..].iter().all(|g| g.len() == 3)
                && groups.iter().all(|g| digits(g));
            grouped.then(|| groups.concat())?
        }
        None => whole.to_owned(),
    };
    if whole.is_empty() && fraction.is_empty() || !digits(&whole) || !digits(fraction) {
        return None;
    }
    let whole = if whole.is_empty() { "0" } else { &whole };
    let cents = minor(&format!("{sign}{whole}.{fraction}"), places)?;
    if negative {
        cents.checked_neg()
    } else {
        Some(cents)
    }
}

// 1 for a credit word, -1 for a debit word.
fn side(word: &str) -> Option<i64> {
    match word.trim().trim_end_matches('.').to_lowercase().as_str() {
        "credit" | "cr" | "c" => Some(1),
        "debit" | "dr" | "db" | "d" => Some(-1),
        _ => None,
    }
}

// A DR or CR written before or after the number, and the number without it.
fn marker(cell: &str) -> (Option<i64>, &str) {
    let t = cell.trim();
    let word = |w: &str| side(w).filter(|_| w.len() == 2);
    if let Some((head, rest)) = t.split_at_checked(2)
        && let Some(s) = word(head)
        && rest.starts_with(|c: char| {
            c == ' ' || c.is_ascii_digit() || c == '$' || c == '(' || c == '-'
        })
    {
        return (Some(s), rest.trim());
    }
    if let Some(split) = t.len().checked_sub(2)
        && let Some((rest, tail)) = t.split_at_checked(split)
        && let Some(s) = word(tail)
        && rest.ends_with(|c: char| c == ' ' || c.is_ascii_digit() || c == ')' || c == '-')
    {
        return (Some(s), rest.trim());
    }
    (None, t)
}

// A number given a side: an unsigned one takes it, a negative one must be a debit.
fn signed(read: i64, side: Option<i64>) -> Option<i64> {
    match side {
        None => Some(read),
        Some(s) if read < 0 => (s < 0).then_some(read),
        Some(s) => read.checked_mul(s),
    }
}

// A cell's form with every digit a D and every letter an a, so advice never quotes the cell.
pub(crate) fn shape(cell: &str) -> String {
    cell.chars()
        .map(|ch| match ch {
            '0'..='9' => 'D',
            c if c.is_alphabetic() => 'a',
            c => c,
        })
        .collect()
}

pub(crate) fn date(cell: &str, format: &str) -> Option<Date> {
    let (mut s, mut f) = (cell, format.chars());
    let (mut year, mut month, mut day) = (None, None, None);
    while let Some(ch) = f.next() {
        if ch != '%' {
            s = s.strip_prefix(ch)?;
            continue;
        }
        let spec = f.next()?;
        if matches!(spec, 'b' | 'B') {
            let (number, len) = MONTHS.iter().zip(1u8..).find_map(|(m, n)| {
                [m.len(), 3]
                    .into_iter()
                    .find(|&len| {
                        s.get(..len)
                            .is_some_and(|p| p.eq_ignore_ascii_case(&m[..len]))
                    })
                    .map(|len| (n, len))
            })?;
            month = Some(Month::try_from(number).ok()?);
            s = &s[len..];
            continue;
        }
        let (least, most) = if matches!(spec, 'Y') {
            (4, 4)
        } else {
            (if spec == 'y' { 2 } else { 1 }, 2)
        };
        let n = s.bytes().take(most).take_while(u8::is_ascii_digit).count();
        if n < least {
            return None;
        }
        let v: u16 = s[..n].parse().ok()?;
        s = &s[n..];
        match spec {
            'Y' => year = Some(i32::from(v)),
            'y' => year = Some(2000 + i32::from(v)),
            'm' => month = Some(Month::try_from(u8::try_from(v).ok()?).ok()?),
            'd' => day = Some(u8::try_from(v).ok()?),
            'H' if v < 24 => {}
            'M' | 'S' if v < 60 => {}
            _ => return None,
        }
    }
    if !s.is_empty() {
        return None;
    }
    Date::from_calendar_date(year?, month?, day?).ok()
}

// Length-prefixed, so no two lines hash alike by moving a comma.
fn digest<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part);
    }
    hex::encode(&h.finalize()[..12])
}

// Every identity cell of the row, empty for the others, up to the last cell a person did not write.
fn cells<'a>(row: &'a [String], keyed: &'a [Part]) -> impl Iterator<Item = &'a str> {
    let end = (0..row.len())
        .rev()
        .find(|&i| !row[i].trim().is_empty() && keyed.get(i) != Some(&Part::Edited))
        .map_or(0, |i| i + 1);
    row[..end].iter().enumerate().map(|(i, cell)| {
        if keyed.get(i).is_some_and(|p| *p != Part::Identity) {
            ""
        } else {
            cell.trim()
        }
    })
}
