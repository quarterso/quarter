// SPDX-License-Identifier: Apache-2.0
// `clean`: one file in, three files out. The records as a typed CSV and as JSON lines, each citing its line, and a
// report that says what the file is, what each column holds, and every problem `check` found. Nothing is guessed: a
// file no reader reads whole is refused, as `read` refuses it.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use readers::check::Kind;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use time::Date;

use crate::read;

pub const OUTPUTS: [&str; 3] = ["records.csv", "records.jsonl", "report.json"];

pub struct Cleaned {
    pub csv: String,
    pub jsonl: String,
    pub report: Value,
}

// A column's type over the values it holds. Money stays in minor units, so amounts are integers, never floats.
fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "empty",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(s) if is_date(s) => "date",
        Value::String(s)
            if s.get(..10).is_some_and(is_date) && s.as_bytes().get(10) == Some(&b'T') =>
        {
            "datetime"
        }
        Value::String(_) => "text",
        Value::Array(_) | Value::Object(_) => "json",
    }
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

// The type every filled value agrees on; "mixed" when they differ, "empty" when none is filled.
fn column_type(values: &[&Value]) -> &'static str {
    let mut seen: Option<&'static str> = None;
    for v in values {
        let t = type_of(v);
        if t == "empty" {
            continue;
        }
        match seen {
            None => seen = Some(t),
            Some(s) if s == t => {}
            Some("date") if t == "datetime" => seen = Some("datetime"),
            Some("datetime") if t == "date" => {}
            Some(_) => return "mixed",
        }
    }
    seen.unwrap_or("empty")
}

// One CSV cell. Text a spreadsheet would run as a formula gets a leading apostrophe; the report counts them.
fn cell(v: &Value, guarded: &mut usize) -> String {
    let raw = match v {
        Value::Null => return String::new(),
        Value::String(s) => {
            if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
                *guarded += 1;
                format!("'{s}")
            } else {
                s.clone()
            }
        }
        other => other.to_string(),
    };
    if raw.contains([',', '"', '\n', '\r']) || raw.starts_with(' ') || raw.ends_with(' ') {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw
    }
}

// Each record's fields after its line. A nested object becomes dotted columns (`counterparty.name`), so every
// cell holds one value and the formula guard sees each text; an array stays whole, as JSON in its cell.
fn flat(r: &Value) -> Map<String, Value> {
    fn put(row: &mut Map<String, Value>, prefix: &str, v: &Value) {
        match v {
            Value::Object(fields) if !fields.is_empty() => {
                for (k, v) in fields {
                    put(row, &format!("{prefix}.{k}"), v);
                }
            }
            other => {
                row.insert(prefix.to_owned(), other.clone());
            }
        }
    }
    let mut row = Map::new();
    row.insert("line".into(), r["line"].clone());
    if let Value::Object(fields) = &r["record"] {
        for (k, v) in fields {
            put(&mut row, k, v);
        }
    }
    row
}

pub fn clean(
    file_name: &str,
    bytes: &[u8],
    given: Option<Kind>,
    today: Date,
    key: &[u8; 32],
    mask: bool,
) -> Result<Cleaned, String> {
    let kind = read::kind_of(bytes, given, today)?;
    if matches!(kind, Kind::StripeEvents | Kind::EventsLog) {
        return Err(format!(
            "a {} file is read with `quarter-ingest read --as {}`, not cleaned",
            kind.name(),
            kind.name()
        ));
    }
    let mut records = read::records(kind, bytes, today, key).map_err(|e| e.to_string())?;
    if mask {
        records.iter_mut().for_each(read::masked);
    }
    let rows: Vec<Map<String, Value>> = records.iter().map(flat).collect();
    // A reference no record could keep is listed in the check, and counted here, never dropped in silence.
    let dropped = read::dropped(kind, bytes);

    // Columns in the order they first appear, so the CSV reads like the file.
    let mut columns: Vec<String> = Vec::new();
    for row in &rows {
        for k in row.keys() {
            if !columns.contains(k) {
                columns.push(k.clone());
            }
        }
    }
    // serde_json's map is sorted; put `line` first and `type` second, as a person reads them.
    columns.sort_by_key(|c| match c.as_str() {
        "line" => 0,
        "type" => 1,
        _ => 2,
    });

    let mut csv = String::new();
    let mut guarded = 0usize;
    let header: Vec<String> = columns
        .iter()
        .map(|c| cell(&Value::String(c.clone()), &mut 0))
        .collect();
    csv.push_str(&header.join(","));
    csv.push('\n');
    for row in &rows {
        let cells: Vec<String> = columns
            .iter()
            .map(|c| cell(row.get(c).unwrap_or(&Value::Null), &mut guarded))
            .collect();
        csv.push_str(&cells.join(","));
        csv.push('\n');
    }

    let mut jsonl = String::new();
    for r in &records {
        let mut r = r.clone();
        r["file"] = file_name.into();
        r["kind"] = kind.name().into();
        let _ = writeln!(jsonl, "{r}");
    }

    let column_report: Vec<Value> = columns
        .iter()
        .map(|c| {
            let values: Vec<&Value> = rows.iter().map(|r| r.get(c).unwrap_or(&Value::Null)).collect();
            let filled = values.iter().filter(|v| !v.is_null()).count();
            json!({"name": c, "type": column_type(&values), "filled": filled, "empty": values.len() - filled})
        })
        .collect();
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    for row in &rows {
        if let Some(t) = row.get("type").and_then(Value::as_str) {
            *types.entry(t.to_owned()).or_default() += 1;
        }
    }

    let report = json!({
        "tool": "quarter-ingest clean",
        "version": env!("CARGO_PKG_VERSION"),
        "file": file_name,
        "bytes": bytes.len(),
        "sha256": hex::encode(Sha256::digest(bytes)),
        "kind": kind.name(),
        "records": rows.len(),
        "record_types": types,
        "columns": column_report,
        "masked": mask,
        "formula_cells_guarded": guarded,
        "dropped_references": dropped.len(),
        "outputs": OUTPUTS,
        "check": read::checked(bytes, Some(kind), today),
        "notes": [
            "Amounts are integers in minor units (cents for USD), never floats.",
            "Each record cites the line of the file it came from; a books posting has no line.",
            "Text a spreadsheet would run as a formula starts with an apostrophe in records.csv only.",
            "Account numbers in a bank file are fingerprints made with your key file: the same account and line keep their ids from run to run while the key stays the same, and nobody without the key can link them or work a number back out (with --ephemeral-key they match within this run only)."
        ],
    });
    Ok(Cleaned { csv, jsonl, report })
}

// Writes the three files into a new folder. An existing folder is refused, so nothing is overwritten.
pub fn write(out: &Path, cleaned: &Cleaned) -> std::io::Result<()> {
    std::fs::create_dir(out)?;
    std::fs::write(out.join("records.csv"), &cleaned.csv)?;
    std::fs::write(out.join("records.jsonl"), &cleaned.jsonl)?;
    let mut report =
        serde_json::to_string_pretty(&cleaned.report).map_err(std::io::Error::other)?;
    report.push('\n');
    std::fs::write(out.join("report.json"), report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    const BAI: &[u8] = include_bytes!("../../../fixtures/bankfiles/operating.bai");
    const KEY: [u8; 32] = [7; 32];
    const TODAY: Date = date!(2026 - 12 - 03);
    const BANK_CSV: &[u8] = b"Date,Description,Amount\n2026-11-02,STRIPE TRANSFER,1748.60\n2026-11-03,=SUM(A1:A9),-12.50\n2026-11-04,\"Rent, November\",-2400.00\n";

    #[test]
    fn a_bank_file_cleans_to_rows_that_cite_their_lines() {
        let c = clean("operating.bai", BAI, None, TODAY, &KEY, false).unwrap();
        assert_eq!(c.report["kind"], "bank-file");
        let n = c.report["records"].as_u64().unwrap();
        assert!(n > 0);
        // One header and one row per record, in both outputs.
        assert_eq!(c.csv.lines().count() as u64, n + 1);
        assert_eq!(c.jsonl.lines().count() as u64, n);
        assert!(c.csv.starts_with("line,type,"));
        for l in c.jsonl.lines() {
            let v: Value = serde_json::from_str(l).unwrap();
            assert!(v["line"].as_u64().is_some(), "{l}");
            assert_eq!(v["file"], "operating.bai");
        }
        assert_eq!(c.report["sha256"].as_str().unwrap().len(), 64);
    }

    #[test]
    fn a_bank_csv_keeps_minor_units_quotes_commas_and_guards_formulas() {
        let c = clean(
            "bank.csv",
            BANK_CSV,
            Some(Kind::BankCsv),
            TODAY,
            &KEY,
            false,
        )
        .unwrap();
        assert_eq!(c.report["kind"], "csv");
        assert_eq!(c.report["records"], 3);
        // The comma in a description is quoted, not split.
        assert!(c.csv.contains("\"Rent, November\""), "{}", c.csv);
        // A formula is defused in the CSV only, and counted.
        assert!(c.csv.contains("'=SUM(A1:A9)"), "{}", c.csv);
        assert!(c.jsonl.contains("\"=SUM(A1:A9)"));
        assert_eq!(c.report["formula_cells_guarded"], 1);
        // Nested fields are their own columns, so the guarded text sits in one plain cell.
        assert!(
            c.csv.lines().next().unwrap().contains("counterparty.name"),
            "{}",
            c.csv
        );
        // Every amount column is integer minor units.
        for col in c.report["columns"].as_array().unwrap() {
            if col["name"].as_str().unwrap().contains("amount") {
                assert_eq!(col["type"], "integer", "{col}");
            }
        }
        assert!(c.jsonl.contains("174860"), "{}", c.jsonl);
    }

    #[test]
    fn a_reference_no_record_can_keep_is_counted_and_listed_never_silent() {
        let text = String::from_utf8(BAI.to_vec())
            .unwrap()
            .replace("BR0918002,CHK1042", "BR0918002,CHK 1042");
        let c = clean("operating.bai", text.as_bytes(), None, TODAY, &KEY, false).unwrap();
        assert_eq!(c.report["dropped_references"], 1);
        assert_eq!(
            c.report["check"]["dropped_references"],
            json!([{"line": 5, "kind": "customer", "why": "it contains a space"}])
        );
        let clean_file = clean("operating.bai", BAI, None, TODAY, &KEY, false).unwrap();
        assert_eq!(clean_file.report["dropped_references"], 0);
    }

    #[test]
    fn the_same_csv_cleans_to_the_same_bytes() {
        let a = clean(
            "bank.csv",
            BANK_CSV,
            Some(Kind::BankCsv),
            TODAY,
            &KEY,
            false,
        )
        .unwrap();
        let b = clean(
            "bank.csv",
            BANK_CSV,
            Some(Kind::BankCsv),
            TODAY,
            &KEY,
            false,
        )
        .unwrap();
        assert_eq!(a.csv, b.csv);
        assert_eq!(a.jsonl, b.jsonl);
        assert_eq!(a.report, b.report);
    }

    #[test]
    fn a_file_no_reader_reads_whole_is_refused() {
        let err = clean(
            "notes.txt",
            b"hello\nthis is not an export\n",
            None,
            TODAY,
            &KEY,
            false,
        )
        .err()
        .unwrap();
        assert!(err.contains("quarter-ingest check"), "{err}");
    }

    #[test]
    fn a_vendor_list_is_refused_as_read_refuses_it() {
        let vendors = include_bytes!("../../../fixtures/bankfiles/vendors.ach");
        // Whatever kind reads it, clean never prints bank details a vendor list holds.
        if let Ok(c) = clean(
            "vendors.ach",
            vendors,
            Some(Kind::Vendors),
            TODAY,
            &KEY,
            false,
        ) {
            panic!("a vendor list was cleaned: {}", c.report);
        }
    }

    #[test]
    fn types_and_cells() {
        assert_eq!(
            column_type(&[&json!(1), &Value::Null, &json!(-3)]),
            "integer"
        );
        assert_eq!(
            column_type(&[&json!("2026-11-02"), &json!("2026-11-02T08:00:00Z")]),
            "datetime"
        );
        assert_eq!(column_type(&[&json!("2026-11-02"), &json!("x")]), "mixed");
        assert_eq!(column_type(&[&Value::Null]), "empty");
        let mut g = 0;
        assert_eq!(cell(&json!("a \"b\""), &mut g), "\"a \"\"b\"\"\"");
        assert_eq!(cell(&json!("+1 555"), &mut g), "'+1 555");
        assert_eq!(cell(&json!(-1250), &mut g), "-1250");
        assert_eq!(g, 1);
    }

    #[test]
    fn writing_refuses_an_existing_folder() {
        let dir = std::env::temp_dir().join(format!("qf-clean-test-{}", std::process::id()));
        let c = clean(
            "bank.csv",
            BANK_CSV,
            Some(Kind::BankCsv),
            TODAY,
            &KEY,
            false,
        )
        .unwrap();
        write(&dir, &c).unwrap();
        for f in OUTPUTS {
            assert!(dir.join(f).is_file(), "{f}");
        }
        assert!(write(&dir, &c).is_err());
        for f in OUTPUTS {
            std::fs::remove_file(dir.join(f)).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }
}
