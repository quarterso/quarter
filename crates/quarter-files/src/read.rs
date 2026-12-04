// SPDX-License-Identifier: Apache-2.0
// A file read into records of the one record shape, each citing the line it came from.
use readers::check::Kind;
use readers::csv::{self, Columns};
use readers::files::{self, processor, seller};
use readers::{Error, Fingerprints, books};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use time::Date;

// The bank CSV read with every column found from its header, as `check` reads it.
const COLUMNS: Columns<'static> = Columns {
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
    source: "file",
    positive_is_money_in: false,
    identity: None,
    held: None,
    headerless: false,
};

// The kind given, or the first kind that reads the whole file, in the order `check` tries them.
pub fn kind_of(bytes: &[u8], given: Option<Kind>, today: Date) -> Result<Kind, String> {
    if let Some(kind) = given {
        return Ok(kind);
    }
    Kind::ALL
        .into_iter()
        .find(|k| k.read(bytes, today).is_ok())
        .ok_or_else(|| {
            "no reader reads this file whole; run `quarter-ingest check` to see every problem"
                .into()
        })
}

// What a person says about a bank CSV: the format of its dates and the columns to read, each left out to let the
// reader find it. Any of them reads the file as a bank CSV.
#[derive(clap::Args, Default)]
pub struct CsvArgs {
    /// Read a bank CSV's dates in this format, such as %m/%d/%Y. Without it, a date column that is not
    /// year-month-day may decide its own format when every way of reading it gives the same days, and each
    /// line then names the format beside its record
    #[arg(long)]
    pub date_format: Option<String>,
    /// A bank CSV's date column, by its header
    #[arg(long, value_name = "COLUMN")]
    pub date: Option<String>,
    /// A bank CSV's description column, by its header
    #[arg(long, value_name = "COLUMN")]
    pub description: Option<String>,
    /// A bank CSV's signed amount column, by its header
    #[arg(long, value_name = "COLUMN")]
    pub amount: Option<String>,
    /// A bank CSV's money-in column, by its header (with --debit)
    #[arg(long, value_name = "COLUMN")]
    pub credit: Option<String>,
    /// A bank CSV's money-out column, by its header (with --credit)
    #[arg(long, value_name = "COLUMN")]
    pub debit: Option<String>,
    /// A bank CSV's running balance column, by its header
    #[arg(long, value_name = "COLUMN")]
    pub balance: Option<String>,
    /// A bank CSV's line id column, by its header
    #[arg(long, value_name = "COLUMN")]
    pub id: Option<String>,
    /// A bank CSV's currency column, by its header
    #[arg(long, value_name = "COLUMN")]
    pub currency_column: Option<String>,
    /// A bank CSV's currency where no column names one, a 3-letter ISO 4217 code [default: USD]
    #[arg(long, value_name = "CODE")]
    pub currency: Option<String>,
}

impl CsvArgs {
    pub fn given(&self) -> bool {
        [
            &self.date_format,
            &self.date,
            &self.description,
            &self.amount,
            &self.credit,
            &self.debit,
            &self.balance,
            &self.id,
            &self.currency_column,
            &self.currency,
        ]
        .iter()
        .any(|v| v.is_some())
    }
}

// A file's records, each with its line, and the statements a bank file holds: each account with its currency and
// closing balance (null when the file gives none), an account with no activity included.
pub struct Read {
    pub lines: Vec<Value>,
    pub statements: Vec<Value>,
}

// Each record with its line; a books posting carries no line, as the books reader keeps none.
pub fn records(kind: Kind, bytes: &[u8], today: Date, key: &[u8; 32]) -> Result<Vec<Value>, Error> {
    read_file(kind, bytes, today, key, &CsvArgs::default()).map(|r| r.lines)
}

// As `records`, with the statements and a bank CSV read as the person said. What the record shape has no place for
// rides beside it in the line: a deduced date format ("date_format"), a CSV line's running balance ("balance_minor"),
// and a currency only BAI2's default gives ("currency").
// The event reader kinds carry no statements and keep no bank-file balances, so each line is just its record.
fn rows_only(lines: Vec<readers::csv::Line>) -> Read {
    Read {
        lines: lines
            .into_iter()
            .map(|l| json!({"line": l.at, "record": l.record}))
            .collect(),
        statements: Vec::new(),
    }
}

pub fn read_file(
    kind: Kind,
    bytes: &[u8],
    today: Date,
    key: &[u8; 32],
    given: &CsvArgs,
) -> Result<Read, Error> {
    let lines = match kind {
        Kind::BankFile => {
            let f = files::read(bytes, &Fingerprints::new(key))?;
            let defaulted = f.defaulted_currency;
            let statements = f
                .accounts
                .iter()
                .map(|a| json!({"account": a.account, "currency": a.currency, "closing_minor": a.closing_minor}))
                .collect();
            let lines = f
                .lines
                .into_iter()
                .map(|l| {
                    let mut v = json!({"line": l.at, "record": l.record});
                    if defaulted.contains(&l.at) {
                        v["currency"] = files::BAI2_DEFAULT_CURRENCY.into();
                    }
                    v
                })
                .collect();
            return Ok(Read { lines, statements });
        }
        Kind::BankCsv => {
            let currency = given.currency.as_deref().map(str::to_ascii_uppercase);
            let columns = Columns {
                date: given.date.as_deref(),
                description: given.description.as_deref(),
                amount: given.amount.as_deref(),
                credit: given.credit.as_deref(),
                debit: given.debit.as_deref(),
                id: given.id.as_deref(),
                balance: given.balance.as_deref(),
                currency_column: given.currency_column.as_deref(),
                date_format: given.date_format.as_deref().unwrap_or(csv::DATE_FORMAT),
                date_format_given: given.date_format.is_some(),
                currency: currency.as_deref().unwrap_or(csv::CURRENCY),
                ..COLUMNS
            };
            let s = csv::read(bytes, &columns)?;
            let balances: std::collections::HashMap<usize, i64> =
                s.balances.iter().copied().collect();
            let read_as = s.date_format;
            let lines = s
                .lines
                .into_iter()
                .map(|l| {
                    let mut v = json!({"line": l.at, "record": l.record});
                    if let Some(f) = &read_as {
                        v["date_format"] = f.clone().into();
                    }
                    if let Some(b) = balances.get(&l.at) {
                        v["balance_minor"] = (*b).into();
                    }
                    v
                })
                .collect();
            return Ok(Read {
                lines,
                statements: Vec::new(),
            });
        }
        Kind::Stripe => processor::read(bytes, today, &processor::Zone::named(None)?)?.lines,
        Kind::Export(export) => {
            seller::read(export, bytes, today, &processor::Zone::named(None)?)?.lines
        }
        Kind::Books => {
            let book = books::read(bytes, csv::CURRENCY)?;
            let lines = book
                .postings
                .into_iter()
                .map(|p| {
                    json!({"line": null, "record": {"type": "ledger_line", "entry": p.entry, "day": p.day.to_string(),
                        "account": p.account, "amount_minor": p.amount_minor, "currency": book.currency}})
                })
                .collect();
            return Ok(Read {
                lines,
                statements: Vec::new(),
            });
        }
        Kind::StripeEvents => return Ok(rows_only(readers::events::events(bytes)?)),
        Kind::EventsLog => return Ok(rows_only(readers::events::log(bytes)?)),
        Kind::Vendors => {
            return Err(Error::File {
                format: "vendor list",
                why: "a vendor list holds bank details, so `read` does not print it; `check` reads it".into(),
            });
        }
    };
    Ok(Read {
        lines: lines
            .into_iter()
            .map(|l| json!({"line": l.at, "record": l.record}))
            .collect(),
        statements: Vec::new(),
    })
}

// Every string masked as Quarter masks text a model sees: `schema::mask` first (long digit runs and card numbers),
// then email addresses. This is the display path only (`read --mask` and every MCP read); it never touches receipts
// or record bytes. Names are not masked.
pub fn masked(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Cow::Owned(m) = schema::mask(s) {
                *s = m;
            }
            if let Cow::Owned(m) = mask_emails(s) {
                *s = m;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(masked),
        Value::Object(map) => map.values_mut().for_each(masked),
        _ => {}
    }
}

// Mask email addresses, keeping the local part's first character and the whole domain: `jane.doe@example.com`
// becomes `j***@example.com`. An email is a local part of `[A-Za-z0-9._%+-]+`, an `@`, and a domain of
// dot-separated `[A-Za-z0-9-]+` labels with a dot between two non-empty labels and a last label of at least two
// ASCII letters. `@handle`, `a@b` (no dot), `10@12.50` (numeric last label), amounts and dates are left
// alone, and a second pass changes nothing, because `j***@` has no local part before the `@`. The scanner only ever
// cuts on these ASCII bytes, so it never splits a multi-byte character.
fn mask_emails(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let is_local =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-');
    let is_label = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    // From `start`, the end of a domain of `is_label` labels joined by single dots. A domain needs a dot between two
    // non-empty labels and a last label of at least two ASCII letters, so a numeric last label (`12.50`) and a
    // trailing dot (`example.`) are not domains. A sentence period after a real domain is excluded from `end`.
    let domain_end = |start: usize| {
        let (mut i, mut end) = (start, start);
        let (mut between_dot, mut last_start, mut last_end) = (false, start, start);
        loop {
            let label = i;
            while i < bytes.len() && is_label(bytes[i]) {
                i += 1;
            }
            if i == label {
                break;
            }
            if end > start {
                between_dot = true;
            }
            (last_start, last_end, end) = (label, i, i);
            if bytes.get(i) == Some(&b'.') {
                i += 1;
            } else {
                break;
            }
        }
        let last_label_is_tld = last_end - last_start >= 2
            && bytes[last_start..last_end]
                .iter()
                .all(u8::is_ascii_alphabetic);
        (between_dot && last_label_is_tld).then_some(end)
    };
    let mut out: Option<String> = None;
    let (mut i, mut local_start, mut flushed) = (0, 0, 0);
    while i < bytes.len() {
        let b = bytes[i];
        if is_local(b) {
            if i == 0 || !is_local(bytes[i - 1]) {
                local_start = i;
            }
            i += 1;
            continue;
        }
        if b == b'@'
            && i > local_start
            && is_local(bytes[i - 1])
            && let Some(end) = domain_end(i + 1)
        {
            let out = out.get_or_insert_with(|| String::with_capacity(text.len()));
            out.push_str(&text[flushed..local_start]);
            out.push(bytes[local_start] as char);
            out.push_str("***@");
            out.push_str(&text[i + 1..end]);
            (flushed, i, local_start) = (end, end, end);
            continue;
        }
        i += 1;
    }
    match out {
        Some(mut out) => {
            out.push_str(&text[flushed..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(text),
    }
}

// The references a bank file gave that no record keeps, each with its line, kind and why (never the value).
pub fn dropped(kind: Kind, bytes: &[u8]) -> Vec<Value> {
    if kind != Kind::BankFile {
        return Vec::new();
    }
    files::read(bytes, &Fingerprints::new(&[0; 32])).map_or_else(|_| Vec::new(), |f| f.dropped)
}

// `check`'s answer, with each command named as this tool runs it, and any reference a bank file gave that no
// record could keep.
pub fn checked(bytes: &[u8], given: Option<Kind>, today: Date) -> Value {
    let mut out = readers::check::file(bytes, given, today);
    if let Ok(Kind::BankFile) = kind_of(bytes, given, today) {
        out["dropped_references"] = dropped(Kind::BankFile, bytes).into();
    }
    let ours = |v: &mut Value| {
        if let Some(kind) = v["kind"].as_str().map(str::to_owned) {
            v["command"] = format!("quarter-ingest read --as {kind}").into();
        }
    };
    for r in out["reads_as"].as_array_mut().into_iter().flatten() {
        ours(r);
    }
    if out.get("closest").is_some() {
        ours(&mut out["closest"]);
    }
    out
}

// The record contract `read --schema-version` prints first: the line shape's name, this tool's version, the
// schema's version and a SHA-256 of its JSON Schema. A caller refuses a contract it does not know, so a changed
// record shape fails loudly instead of being read wrong.
pub const CONTRACT: &str = "quarter-files-read/1";

pub fn contract() -> Value {
    let schema = serde_json::to_string(&schema::json_schema()).unwrap_or_default();
    json!({"contract": CONTRACT, "tool_version": env!("CARGO_PKG_VERSION"), "schema_version": schema::VERSION,
        "schema_sha256": hex::encode(Sha256::digest(schema.as_bytes()))})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked_str(s: &str) -> String {
        let mut v = Value::String(s.to_owned());
        masked(&mut v);
        v.as_str().unwrap().to_owned()
    }

    #[test]
    fn an_email_in_a_bank_csv_description_cell_is_masked() {
        let mut v = json!({"line": 2, "record":
            {"type": "bank_line", "counterparty": {"name": "PAYMENT FROM jane.doe@example.com"}}});
        masked(&mut v);
        assert_eq!(
            v["record"]["counterparty"]["name"],
            "PAYMENT FROM j***@example.com"
        );
    }

    #[test]
    fn an_email_in_a_bank_file_memo_is_masked() {
        let mut v =
            json!({"line": 5, "record": {"type": "bank_line", "memo": "REF noreply@bank.example"}});
        masked(&mut v);
        assert_eq!(v["record"]["memo"], "REF n***@bank.example");
    }

    #[test]
    fn an_email_in_counterparty_name_is_masked() {
        let mut v = json!({"counterparty": {"name": "Contact a.b+tag@mail.example"}});
        masked(&mut v);
        assert_eq!(v["counterparty"]["name"], "Contact a***@mail.example");
    }

    #[test]
    fn two_emails_in_one_string_are_both_masked() {
        assert_eq!(
            masked_str("from a@example.com to bob@example.net"),
            "from a***@example.com to b***@example.net"
        );
    }

    #[test]
    fn an_email_in_angle_brackets_or_quotes_is_masked() {
        assert_eq!(masked_str("<jane@example.com>"), "<j***@example.com>");
        assert_eq!(masked_str("\"bob@example.org\""), "\"b***@example.org\"");
    }

    #[test]
    fn masking_an_email_twice_changes_nothing() {
        let once = masked_str("jane.doe@example.com");
        assert_eq!(once, "j***@example.com");
        assert_eq!(masked_str(&once), once);
    }

    #[test]
    fn a_handle_a_dotless_host_an_amount_and_a_date_are_left_alone() {
        for s in [
            "@handle",
            "a@b",
            "ping @team now",
            "reach me at user@localhost",
            "balance 4321",
            "2026-11-02",
        ] {
            assert_eq!(masked_str(s), s, "{s}");
        }
    }

    #[test]
    fn a_quantity_at_price_memo_is_left_alone() {
        // A numeric last label (12.50, 1.25) is a price, not a domain, so nothing is masked.
        for s in ["BUY 10@12.50", "3@1.25 ea"] {
            assert_eq!(masked_str(s), s, "{s}");
        }
    }

    #[test]
    fn a_trailing_dot_domain_is_left_alone() {
        // No dot between two non-empty labels: the dot after `example` has an empty last label.
        assert_eq!(masked_str("jane@example."), "jane@example.");
    }

    #[test]
    fn a_sentence_period_after_an_email_is_kept_as_text() {
        assert_eq!(
            masked_str("Email me at jane@example.com."),
            "Email me at j***@example.com."
        );
    }

    #[test]
    fn a_multi_label_domain_is_masked() {
        assert_eq!(
            masked_str("jane@shop.mail.example"),
            "j***@shop.mail.example"
        );
    }

    #[test]
    fn a_non_ascii_local_part_is_left_alone() {
        assert_eq!(masked_str("jos\u{e9}@example.com"), "jos\u{e9}@example.com");
    }

    #[test]
    fn the_contract_names_itself_and_is_stable() {
        let a = contract();
        assert_eq!(a, contract());
        assert_eq!(a["contract"], CONTRACT);
        assert_eq!(a["schema_version"], schema::VERSION);
        let hash = a["schema_sha256"].as_str().unwrap();
        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}
