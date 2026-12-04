// SPDX-License-Identifier: Apache-2.0
// A file read into records of the one record shape, each citing the line it came from.
use readers::check::Kind;
use readers::csv::{self, Columns};
use readers::files::{self, processor, seller};
use readers::{Error, Fingerprints, books};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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

// Each record with its line; a books posting carries no line, as the books reader keeps none.
pub fn records(kind: Kind, bytes: &[u8], today: Date, key: &[u8; 32]) -> Result<Vec<Value>, Error> {
    records_dated(kind, bytes, today, key, None)
}

// As `records`, with a bank CSV's dates read in the format given. Where none is given and the date column decided
// its own, each line says so beside its record ("date_format"), outside the record shape.
pub fn records_dated(
    kind: Kind,
    bytes: &[u8],
    today: Date,
    key: &[u8; 32],
    date_format: Option<&str>,
) -> Result<Vec<Value>, Error> {
    let lines = match kind {
        Kind::BankFile => {
            let f = files::read(bytes, &Fingerprints::new(key))?;
            let defaulted = f.defaulted_currency;
            // A currency the file never names rides beside the record, outside the record shape.
            return Ok(f
                .lines
                .into_iter()
                .map(|l| {
                    let mut v = json!({"line": l.at, "record": l.record});
                    if defaulted.contains(&l.at) {
                        v["currency"] = files::BAI2_DEFAULT_CURRENCY.into();
                    }
                    v
                })
                .collect());
        }
        Kind::BankCsv => {
            let columns = Columns {
                date_format: date_format.unwrap_or(csv::DATE_FORMAT),
                date_format_given: date_format.is_some(),
                ..COLUMNS
            };
            let s = csv::read(bytes, &columns)?;
            let read_as = s.date_format;
            return Ok(s
                .lines
                .into_iter()
                .map(|l| {
                    let mut v = json!({"line": l.at, "record": l.record});
                    if let Some(f) = &read_as {
                        v["date_format"] = f.clone().into();
                    }
                    v
                })
                .collect());
        }
        Kind::Stripe => processor::read(bytes, today, &processor::Zone::named(None)?)?.lines,
        Kind::Export(export) => {
            seller::read(export, bytes, today, &processor::Zone::named(None)?)?.lines
        }
        Kind::Books => {
            let book = books::read(bytes, csv::CURRENCY)?;
            return Ok(book
                .postings
                .into_iter()
                .map(|p| {
                    json!({"line": null, "record": {"type": "ledger_line", "entry": p.entry, "day": p.day.to_string(),
                        "account": p.account, "amount_minor": p.amount_minor, "currency": book.currency}})
                })
                .collect());
        }
        Kind::Vendors => {
            return Err(Error::File {
                format: "vendor list",
                why: "a vendor list holds bank details, so `read` does not print it; `check` reads it".into(),
            });
        }
    };
    Ok(lines
        .into_iter()
        .map(|l| json!({"line": l.at, "record": l.record}))
        .collect())
}

// Every string masked as Quarter masks text a model sees: long digit runs keep their last four.
pub fn masked(v: &mut Value) {
    match v {
        Value::String(s) => {
            let m = schema::mask(s).into_owned();
            *s = m;
        }
        Value::Array(items) => items.iter_mut().for_each(masked),
        Value::Object(map) => map.values_mut().for_each(masked),
        _ => {}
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

// A key for this run's account fingerprints: they match within one run and cannot be looked up across runs.
pub fn run_key() -> std::io::Result<[u8; 32]> {
    use std::io::Read;
    let mut key = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut key)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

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
