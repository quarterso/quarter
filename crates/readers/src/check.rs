// SPDX-License-Identifier: Apache-2.0
// What a file is, which import command reads it, and every problem in it at once. It only reads: nothing is stored.
// A reader stops at the first line it cannot read. Here that line is set aside and the file read again, so one check
// lists what a person would otherwise meet one refusal at a time, and says how much of the file reads without them.

use serde_json::{Value, json};
use time::Date;

use crate::files::{processor, seller};
use crate::{Error, Fingerprints, books, csv, files, vendors};

// The check stops after this many problems.
pub const MAX_PROBLEMS: usize = 50;
// Lines shown for one kind of problem.
const SHOWN: usize = 10;

// What the first bytes say a file is, when it is not text an export writes.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    let head = bytes.trim_ascii_start();
    let opens = |tag: &[u8]| {
        head.get(..tag.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(tag))
    };
    if bytes.starts_with(b"PK\x03\x04") {
        Some("an Excel workbook (.xlsx) or another zipped file; open it and save it as CSV (UTF-8)")
    } else if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        Some("an older Excel workbook (.xls); open it and save it as CSV (UTF-8)")
    } else if bytes.starts_with(b"%PDF") {
        Some("a PDF; export the same report as CSV instead")
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        Some("UTF-16 text; save it as CSV (UTF-8)")
    } else if opens(b"<!doctype html") || opens(b"<html") {
        Some("a web page, not an export; download the report itself")
    } else {
        None
    }
}

// A file's text, or why it is not text: the kind its first bytes name, else the reader's own words.
pub(crate) fn utf8<'a>(bytes: &'a [u8], plain: &str) -> Result<&'a str, String> {
    std::str::from_utf8(bytes)
        .map_err(|_| sniff(bytes).map_or_else(|| plain.to_owned(), |kind| format!("it is {kind}")))
}

// A known export format Quarter Ingest has no reader for: its stable id and a refusal that names
// it and points at CSV. Checked only once no reader reads the file whole, so a format a reader
// already handles (camt.053) is never shadowed here.
fn detect(bytes: &[u8]) -> Option<(&'static str, String)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let starts = |tag: &str| text.lines().any(|l| l.starts_with(tag));
    let refusal = |desc: &str, name: &str| {
        format!(
            "this looks like {desc}; Quarter Ingest has no {name} reader yet, so export it as CSV (UTF-8) and import that instead"
        )
    };

    // ISO 20022 XML messages name their type in the Document namespace.
    for (ns, id, desc, name) in [
        (
            "urn:iso:std:iso:20022:tech:xsd:camt.052",
            "camt.052",
            "a camt.052 bank report (ISO 20022)",
            "camt.052",
        ),
        (
            "urn:iso:std:iso:20022:tech:xsd:camt.054",
            "camt.054",
            "a camt.054 bank notification (ISO 20022)",
            "camt.054",
        ),
        (
            "urn:iso:std:iso:20022:tech:xsd:pain.001",
            "pain.001",
            "a pain.001 credit-transfer file (ISO 20022)",
            "pain.001",
        ),
        (
            "urn:iso:std:iso:20022:tech:xsd:pain.002",
            "pain.002",
            "a pain.002 payment-status report (ISO 20022)",
            "pain.002",
        ),
        (
            "urn:iso:std:iso:20022:tech:xsd:pain.008",
            "pain.008",
            "a pain.008 direct-debit file (ISO 20022)",
            "pain.008",
        ),
    ] {
        if text.contains(ns) {
            return Some((id, refusal(desc, name)));
        }
    }

    // SWIFT MT940 statements carry a transaction-reference tag and an opening-balance tag.
    if starts(":20:") && starts(":60F:") {
        return Some(("mt940", refusal("an MT940 bank statement", "MT940")));
    }
    // QuickBooks IIF files open with a list header.
    if starts("!TRNS") || starts("!ACCNT") {
        return Some(("iif", refusal("a QuickBooks IIF export", "IIF")));
    }
    // Quicken QIF files declare their list type first.
    if starts("!Type:") {
        return Some(("qif", refusal("a Quicken QIF register", "QIF")));
    }

    // Line-oriented bank exports that identify themselves in their first line.
    let header = text.lines().next().unwrap_or_default();
    if header.to_ascii_lowercase().contains("multicash") {
        return Some((
            "sap-multicash",
            refusal("a SAP MultiCash export", "SAP MultiCash"),
        ));
    }
    if header.starts_with("BRS") {
        return Some(("brs", refusal("a BRS bank reconciliation statement", "BRS")));
    }

    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    BankFile,
    BankCsv,
    Books,
    Vendors,
    Stripe,
    StripeEvents,
    EventsLog,
    Export(seller::Export),
}

// The names `quarter-ingest check --as` takes, each naming the reader for one kind.
pub const NAMES: [&str; 13] = [
    "bank-file",
    "stripe",
    "paypal-activity",
    "shopify-payout-transactions",
    "shopify-payouts",
    "adyen-settlement-details",
    "amazon-settlement",
    "paypal-settlement",
    "books",
    "vendors",
    "stripe-events",
    "events-log",
    "csv",
];

impl Kind {
    // In the order tried: formats a file names by its header first, the bank CSV, which reads the most layouts, last.
    pub const ALL: [Kind; 13] = [
        Kind::BankFile,
        Kind::Stripe,
        Kind::Export(seller::Export::PaypalActivity),
        Kind::Export(seller::Export::ShopifyTransactions),
        Kind::Export(seller::Export::ShopifyPayouts),
        Kind::Export(seller::Export::AdyenSettlement),
        Kind::Export(seller::Export::AmazonSettlement),
        Kind::Export(seller::Export::PaypalSettlement),
        Kind::Books,
        Kind::Vendors,
        Kind::StripeEvents,
        Kind::EventsLog,
        Kind::BankCsv,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::BankFile => "bank-file",
            Kind::BankCsv => "csv",
            Kind::Books => "books",
            Kind::Vendors => "vendors",
            Kind::Stripe => "stripe",
            Kind::StripeEvents => "stripe-events",
            Kind::EventsLog => "events-log",
            Kind::Export(seller::Export::PaypalActivity) => "paypal-activity",
            Kind::Export(seller::Export::ShopifyTransactions) => "shopify-payout-transactions",
            Kind::Export(seller::Export::ShopifyPayouts) => "shopify-payouts",
            Kind::Export(seller::Export::AdyenSettlement) => "adyen-settlement-details",
            Kind::Export(seller::Export::AmazonSettlement) => "amazon-settlement",
            Kind::Export(seller::Export::PaypalSettlement) => "paypal-settlement",
        }
    }

    pub fn named(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    // The import command that reads it.
    pub fn command(self) -> String {
        match self {
            Kind::BankFile => "quarter import".into(),
            kind => format!("quarter import {}", kind.name()),
        }
    }

    // A bank file's lines tie to its own controls, so one cannot be set aside to read past it.
    fn rows(self) -> bool {
        self != Kind::BankFile
    }

    // Reads the file as this kind, with each reader's defaults, and counts the records it gives.
    pub fn read(self, bytes: &[u8], today: Date) -> Result<usize, Error> {
        match self {
            Kind::BankFile => {
                files::read(bytes, &Fingerprints::new(&[0; 32])).map(|f| f.lines.len())
            }
            Kind::BankCsv => csv::read(bytes, &COLUMNS).map(|s| s.lines.len()),
            Kind::Books => books::read(bytes, csv::CURRENCY).map(|b| b.postings.len()),
            Kind::Vendors => vendors::read(bytes, &VENDORS).map(|l| l.vendors.len()),
            Kind::Stripe => {
                processor::read(bytes, today, &processor::Zone::named(None)?).map(|r| r.lines.len())
            }
            Kind::StripeEvents => crate::events::events(bytes).map(|l| l.len()),
            Kind::EventsLog => crate::events::log(bytes).map(|l| l.len()),
            Kind::Export(export) => {
                seller::read(export, bytes, today, &processor::Zone::named(None)?)
                    .map(|r| r.lines.len())
            }
        }
    }
}

const COLUMNS: csv::Columns<'static> = csv::Columns {
    date: None,
    description: None,
    amount: None,
    credit: None,
    debit: None,
    id: None,
    balance: None,
    currency_column: None,
    date_format: csv::DATE_FORMAT,
    date_format_given: false,
    thousands: Some(csv::THOUSANDS),
    decimal: csv::DECIMAL,
    currency: csv::CURRENCY,
    source: "check",
    positive_is_money_in: false,
    identity: None,
    held: None,
    headerless: false,
};

const VENDORS: vendors::Columns<'static> = vendors::Columns {
    system: "other",
    id: None,
    name: None,
    account: None,
    routing: None,
    tax_id: None,
};

pub struct Problem {
    pub why: String,
    // The lines it was found on, in the file as given.
    pub lines: Vec<usize>,
}

pub struct Diagnosis {
    pub problems: Vec<Problem>,
    // Lines set aside to read past each problem.
    pub set_aside: usize,
    // The records the file gives without the lines set aside; None while it still does not read.
    pub reads: Option<usize>,
    // Why the check could not read past the last problem.
    pub stopped: Option<&'static str>,
}

// Where a refusal names its line: the first "line N" in it, with where N sits.
fn line_of(why: &str) -> Option<(std::ops::Range<usize>, usize)> {
    why.match_indices("line ").find_map(|(i, _)| {
        let word = why[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let from = i + "line ".len();
        let to = from + why[from..].bytes().take_while(u8::is_ascii_digit).count();
        let n = why[from..to].parse().ok().filter(|_| word)?;
        Some((from..to, n))
    })
}

// A refusal with its numbers left out, so the same problem on many lines is one kind.
fn shape(why: &str) -> String {
    let mut out = String::with_capacity(why.len());
    for c in why.chars() {
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(c);
        }
    }
    out
}

// The byte each line starts at; a final line break starts no line.
fn starts(text: &[u8]) -> Vec<usize> {
    let mut at = vec![0];
    at.extend(
        text.iter()
            .enumerate()
            .filter(|&(i, &b)| b == b'\n' && i + 1 < text.len())
            .map(|(i, _)| i + 1),
    );
    at
}

// How many lines the row starting on line n takes, so a quoted cell's line breaks go with it.
fn row_lines(text: &[u8], n: usize) -> usize {
    std::str::from_utf8(text)
        .ok()
        .and_then(|t| csv::split(t, ',').ok())
        .and_then(|rows| rows.iter().map(|r| r.0).find(|&l| l > n))
        .map_or(1, |next| next - n)
}

// The first line that holds text: the header, or the row that decides how the others read.
fn first_text(text: &[u8]) -> usize {
    text.split(|&b| b == b'\n')
        .position(|l| !l.trim_ascii().is_empty())
        .map_or(1, |i| i + 1)
}

fn add(found: &mut Vec<(String, Problem)>, why: String, line: Option<usize>) {
    let key = shape(&why);
    if let Some((_, p)) = found.iter_mut().find(|(k, _)| *k == key) {
        p.lines.extend(line);
    } else {
        found.push((
            key,
            Problem {
                why,
                lines: line.into_iter().collect(),
            },
        ));
    }
}

// Reads the file, and each time a line is refused, notes it, sets that row aside and reads again.
pub fn diagnose(
    bytes: &[u8],
    rows: bool,
    read: &dyn Fn(&[u8]) -> Result<usize, Error>,
) -> Diagnosis {
    let mut text = bytes.to_vec();
    let mut kept: Vec<usize> = (1..=starts(&text).len()).collect();
    let mut found: Vec<(String, Problem)> = Vec::new();
    let (mut set_aside, mut seen) = (0, 0);
    let stopped = loop {
        let why = match read(&text) {
            Ok(n) => {
                return Diagnosis {
                    problems: found.into_iter().map(|(_, p)| p).collect(),
                    set_aside,
                    reads: Some(n),
                    stopped: None,
                };
            }
            Err(e) => e.to_string(),
        };
        seen += 1;
        let Some((at, n)) = line_of(&why).filter(|&(_, n)| (1..=kept.len()).contains(&n)) else {
            add(&mut found, why, None);
            break "the problem is with the whole file, not one line, so the check cannot read past it";
        };
        // The line as numbered in the file given, not in the file with lines set aside.
        let line = kept[n - 1];
        let why = format!("{}{line}{}", &why[..at.start], &why[at.end..]);
        add(&mut found, why, Some(line));
        if !rows {
            break "a bank file's lines tie to its own controls, so the check cannot read past one";
        }
        if n <= first_text(&text) {
            break "the file's first line decides how the rest reads, so the check cannot read past it";
        }
        if seen >= MAX_PROBLEMS {
            break "the check stops after 50 problems";
        }
        let at = starts(&text);
        let lines = row_lines(&text, n).min(kept.len() - (n - 1));
        let to = at.get(n - 1 + lines).copied().unwrap_or(text.len());
        text.drain(at[n - 1]..to);
        kept.drain(n - 1..n - 1 + lines);
        set_aside += lines;
    };
    Diagnosis {
        problems: found.into_iter().map(|(_, p)| p).collect(),
        set_aside,
        reads: None,
        stopped: Some(stopped),
    }
}

fn problems(d: &Diagnosis) -> Value {
    d.problems
        .iter()
        .map(|p| {
            json!({"why": p.why, "count": p.lines.len().max(1),
                   "lines": p.lines.iter().take(SHOWN).collect::<Vec<_>>()})
        })
        .collect()
}

// Every kind that reads the file whole; when none does, every problem in it as the kind that read furthest sees them.
pub fn file(bytes: &[u8], given: Option<Kind>, today: Date) -> Value {
    if let Some(kind) = sniff(bytes) {
        return json!({"bytes": bytes.len(), "reads_as": [], "refused_by": [],
            "problems": [{"why": format!("it is {kind}"), "count": 1, "lines": []}],
            "stopped": "the file is not text an export writes"});
    }
    let kinds = given.map_or_else(|| Kind::ALL.to_vec(), |k| vec![k]);
    let tried: Vec<(Kind, Result<usize, String>)> = kinds
        .into_iter()
        .map(|k| (k, k.read(bytes, today).map_err(|e| e.to_string())))
        .collect();
    let reads: Vec<Value> = tried
        .iter()
        .filter_map(|(k, r)| {
            r.as_ref()
                .ok()
                .map(|n| json!({"kind": k.name(), "command": k.command(), "records": n}))
        })
        .collect();
    let refused: Vec<Value> = tried
        .iter()
        .filter_map(|(k, r)| {
            r.as_ref()
                .err()
                .map(|why| json!({"kind": k.name(), "why": why}))
        })
        .collect();
    let any = !reads.is_empty();
    let mut out =
        json!({"bytes": bytes.len(), "reads_as": reads, "refused_by": refused, "problems": []});
    if any {
        return out;
    }
    // Before blaming the closest reader, name the format outright when the file plainly is one we
    // have no reader for. A bare unknown file falls through to the closest-reader fallback below.
    if let Some((id, why)) = detect(bytes) {
        out["detected"] = id.into();
        out["problems"] = json!([{"why": why, "count": 1, "lines": []}]);
        out["stopped"] = json!("this format has no reader yet; import it as CSV instead");
        return out;
    }
    // The kind whose refusal names the latest line read furthest; a tie goes to the kind tried first.
    let mut closest: Option<(usize, Kind)> = None;
    for (kind, r) in &tried {
        let n = r
            .as_ref()
            .err()
            .map(String::as_str)
            .and_then(line_of)
            .map_or(0, |(_, n)| n);
        if closest.is_none_or(|(best, _)| n > best) {
            closest = Some((n, *kind));
        }
    }
    let Some((_, kind)) = closest else {
        return out;
    };
    let d = diagnose(bytes, kind.rows(), &|b| kind.read(b, today));
    out["closest"] = json!({"kind": kind.name(), "command": kind.command()});
    out["problems"] = problems(&d);
    out["set_aside"] = d.set_aside.into();
    out["reads_without_them"] = d.reads.into();
    out["stopped"] = d.stopped.into();
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::macros::date;

    use super::{Kind, MAX_PROBLEMS, NAMES, diagnose, file, line_of, shape, sniff};
    use crate::{Error, csv};

    // A stand-in reader: the header must be "head", and a row holding "bad" or "worse" is refused on its line.
    fn stand_in(b: &[u8]) -> Result<usize, Error> {
        let text = std::str::from_utf8(b).map_err(|_| csv::refuse("it is not UTF-8 text"))?;
        let rows = csv::split(text, ',')?;
        let rows: Vec<_> = rows
            .iter()
            .filter(|r| r.1.iter().any(|c| !c.is_empty()))
            .collect();
        if rows.first().is_none_or(|r| r.1.join(",") != "head") {
            return Err(csv::at(1, "the header is not head"));
        }
        for (line, row) in &rows[1..] {
            for word in ["bad", "worse"] {
                if row.iter().any(|c| c.contains(word)) {
                    return Err(csv::at(*line, &format!("the cell is {word}")));
                }
            }
        }
        Ok(rows.len() - 1)
    }

    #[test]
    fn every_refused_line_is_listed_by_its_own_line_and_the_rest_reads() {
        let text = "head\nok\nbad one\nok\n\"bad\nquoted\"\nworse\nok\nbad two\n";
        let d = diagnose(text.as_bytes(), true, &stand_in);
        let got: Vec<(&str, &[usize])> = d
            .problems
            .iter()
            .map(|p| (p.why.as_str(), p.lines.as_slice()))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "refusing this CSV file: line 3: the cell is bad",
                    &[3, 5, 9][..]
                ),
                (
                    "refusing this CSV file: line 7: the cell is worse",
                    &[7][..]
                ),
            ]
        );
        // The quoted cell's second line went with its row.
        assert_eq!(d.set_aside, 5);
        assert_eq!(d.reads, Some(3));
        assert_eq!(d.stopped, None);
    }

    #[test]
    fn a_file_that_reads_has_no_problems() {
        let d = diagnose(b"head\nok\nok\n", true, &stand_in);
        assert_eq!(d.problems.len(), 0);
        assert_eq!((d.set_aside, d.reads, d.stopped), (0, Some(2), None));
    }

    #[test]
    fn the_check_stops_at_the_header_the_whole_file_a_bank_file_and_the_cap() {
        let header = diagnose(b"\nnothead\nbad\n", true, &stand_in);
        assert_eq!(header.problems.len(), 1);
        assert!(header.stopped.unwrap().contains("first line"));
        assert_eq!(header.reads, None);
        let whole = diagnose(b"head\n\xff\n", true, &stand_in);
        assert_eq!(whole.problems[0].lines, Vec::<usize>::new());
        assert!(whole.stopped.unwrap().contains("whole file"));
        let bank = diagnose(b"head\nbad\nbad\n", false, &stand_in);
        assert_eq!(bank.problems[0].lines, [2]);
        assert!(bank.stopped.unwrap().contains("bank file"));
        let many = format!("head\n{}", "bad\n".repeat(MAX_PROBLEMS + 5));
        let capped = diagnose(many.as_bytes(), true, &stand_in);
        assert_eq!(capped.problems[0].lines.len(), MAX_PROBLEMS);
        assert_eq!(capped.problems[0].lines[MAX_PROBLEMS - 1], MAX_PROBLEMS + 1);
        assert!(capped.stopped.unwrap().contains("50"));
    }

    #[test]
    fn a_refusal_names_its_line_once_and_its_numbers_do_not_split_a_kind() {
        assert_eq!(
            line_of("refusing this CSV file: line 12: x").map(|(_, n)| n),
            Some(12)
        );
        assert_eq!(
            line_of("the deadline 4 passed on line 9").map(|(_, n)| n),
            Some(9)
        );
        assert_eq!(line_of("the file ends early").map(|(_, n)| n), None);
        assert_eq!(shape("line 12: 2026-13-40"), shape("line 3: 2026-14-41"));
        assert_ne!(
            shape("line 3: the cell is bad"),
            shape("line 3: the cell is worse")
        );
    }

    #[test]
    fn an_excel_pdf_or_utf16_file_is_named_by_what_it_is_in_the_check_and_the_readers() {
        let xlsx = b"PK\x03\x04\x14\x00\x06\x00\xff\xfe\x00";
        assert!(sniff(xlsx).unwrap().starts_with("an Excel workbook"));
        assert!(sniff(b"%PDF-1.7\n").unwrap().starts_with("a PDF"));
        assert!(sniff(b"\xff\xfeD\x00a\x00").unwrap().starts_with("UTF-16"));
        assert!(
            sniff(b"  <!DOCTYPE html><html>")
                .unwrap()
                .starts_with("a web page")
        );
        assert_eq!(sniff(b"Date,Description,Amount\n"), None);
        let checked = file(xlsx, None, date!(2026 - 12 - 02));
        assert_eq!(checked["reads_as"], json!([]));
        assert!(
            checked["problems"][0]["why"]
                .as_str()
                .unwrap()
                .starts_with("it is an Excel workbook")
        );
        for kind in [Kind::BankCsv, Kind::Books, Kind::Vendors, Kind::Stripe] {
            let e = kind
                .read(xlsx, date!(2026 - 12 - 02))
                .unwrap_err()
                .to_string();
            assert!(e.contains("Excel workbook"), "{kind:?}: {e}");
        }
        let e = Kind::BankCsv
            .read(b"Date,Amount\n\xe9\n", date!(2026 - 12 - 02))
            .unwrap_err();
        assert!(e.to_string().contains("not UTF-8"), "{e}");
    }

    #[test]
    fn a_bank_csv_lists_every_problem_and_how_many_lines_read_without_them() {
        let text = "Date,Description,Amount\n\
                    2026-11-02,Brightwater Coffee,-4.50\n\
                    soon,Larkspur Freight,-9.00\n\
                    2026-11-03,Fenwick Packaging,-12.00\n\
                    soon,Oakfield Supply,-3.00\n\
                    2026-11-04,Parkway Garage,-6.00,extra\n\
                    2026-11-05,Quillfern Fonts,-2.00\n";
        let checked = file(text.as_bytes(), Some(Kind::BankCsv), date!(2026 - 12 - 02));
        assert_eq!(checked["closest"]["command"], "quarter import csv");
        let problems = checked["problems"].as_array().unwrap();
        assert_eq!(problems.len(), 2, "{checked}");
        assert_eq!(problems[0]["lines"], json!([3, 5]));
        assert_eq!(problems[0]["count"], 2);
        assert!(
            problems[0]["why"]
                .as_str()
                .unwrap()
                .contains("line 3: the date")
        );
        assert_eq!(problems[1]["lines"], json!([6]));
        assert_eq!(checked["set_aside"], 3);
        assert_eq!(checked["reads_without_them"], 3);
        let clean = file(
            "Date,Description,Amount\n2026-11-02,Brightwater Coffee,-4.50\n".as_bytes(),
            None,
            date!(2026 - 12 - 02),
        );
        assert!(
            clean["reads_as"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["command"] == "quarter import csv" && r["records"] == 1),
            "{clean}"
        );
        assert_eq!(clean["problems"], json!([]));
    }

    #[test]
    fn every_kind_has_one_name_and_its_import_command() {
        assert_eq!(Kind::ALL.map(Kind::name), NAMES);
        for kind in Kind::ALL {
            assert_eq!(Kind::named(kind.name()), Some(kind));
            assert!(kind.command().starts_with("quarter import"));
        }
    }
}
