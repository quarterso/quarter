// SPDX-License-Identifier: Apache-2.0
// The contract other programs rely on when they read through this binary (the Quarter platform does, over a
// subprocess): with --schema-version the first line names the contract, then one JSON record per line, each citing
// its line; a refusal goes to stderr with exit status 1 and nothing on stdout.
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/bankfiles")
        .join(name)
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_quarter-ingest"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn the_first_line_is_the_contract_then_records_citing_lines() {
    let file = fixture("operating.bai");
    let (code, out, err) = run(&[
        "read",
        "--format",
        "jsonl",
        "--schema-version",
        file.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let mut lines = out.lines();
    let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(head["contract"], "quarter-files-read/1");
    assert_eq!(head["schema_sha256"].as_str().unwrap().len(), 64);
    let records: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_ne!(records.len(), 0);
    for r in &records {
        assert!(r["line"].as_u64().is_some(), "{r}");
        assert_eq!(r["kind"], "bank-file");
        assert_eq!(r["file"], "operating.bai");
        assert!(r["record"]["amount_minor"].is_i64(), "{r}");
    }
}

#[test]
fn without_the_flag_the_output_is_unchanged() {
    let file = fixture("operating.bai");
    let (_, with, _) = run(&["read", "--schema-version", file.to_str().unwrap()]);
    let (code, without, _) = run(&["read", file.to_str().unwrap()]);
    assert_eq!(code, 0);
    // Same records, one line fewer. Account fingerprints differ per run, so compare lines, kinds and amounts.
    let shape = |text: &str| -> Vec<(Value, Value, Value)> {
        text.lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|v| v.get("contract").is_none())
            .map(|v| {
                (
                    v["line"].clone(),
                    v["kind"].clone(),
                    v["record"]["amount_minor"].clone(),
                )
            })
            .collect()
    };
    assert_eq!(with.lines().count(), without.lines().count() + 1);
    assert_eq!(shape(&with), shape(&without));
}

#[test]
fn a_refusal_prints_nothing_to_stdout_and_exits_1() {
    let dir = std::env::temp_dir().join(format!("qf-contract-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello\nthis is not an export\n").unwrap();
    let (code, out, err) = run(&["read", "--schema-version", file.to_str().unwrap()]);
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.starts_with("quarter-ingest: "), "{err}");
}

#[test]
fn only_jsonl_is_a_format() {
    let file = fixture("operating.bai");
    let (code, _, err) = run(&["read", "--format", "csv", file.to_str().unwrap()]);
    assert_eq!(code, 2, "{err}");
}

// F2.1: a bank CSV whose date column decides its own format says so on each line, beside its record; a format
// given always wins, and is for a bank CSV only.
#[test]
fn a_deduced_date_format_rides_on_each_line_and_a_given_one_wins() {
    let file = fixture("variants/csv-month-first.csv");
    let path = file.to_str().unwrap();
    let (code, out, err) = run(&["read", path]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    for l in &lines {
        assert_eq!(l["kind"], "csv");
        assert_eq!(l["date_format"], "%m/%d/%Y (deduced from the column)");
        assert!(l["record"].get("date_format").is_none(), "{l}");
    }
    assert_eq!(lines[1]["record"]["occurred_at"], "2026-11-14");
    let (code, out, _) = run(&["read", "--date-format", "%m/%d/%Y", path]);
    assert_eq!(code, 0);
    assert!(!out.contains("date_format"), "{out}");
    let (code, out, err) = run(&["read", "--date-format", "%d/%m/%Y", path]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("the date does not read as %d/%m/%Y"), "{err}");
    let bai = fixture("operating.bai");
    let (code, _, err) = run(&[
        "read",
        "--date-format",
        "%m/%d/%Y",
        "--as",
        "bank-file",
        bai.to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("--date-format reads a bank CSV only"), "{err}");
}

// F2.1: a BAI2 line whose currency is the format's default, because the file names none, says so beside its record.
#[test]
fn a_bai2_default_currency_rides_on_each_line_it_applies_to() {
    let file = fixture("variants/bai2-no-currency.bai");
    let (code, out, err) = run(&["read", file.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0]["currency"],
        "USD (BAI2 default: no currency in 02 or 03)"
    );
    assert_eq!(lines[0]["record"]["currency"], "USD");
    let named = fixture("operating.bai");
    let (_, out, _) = run(&["read", named.to_str().unwrap()]);
    for l in out.lines() {
        let v: Value = serde_json::from_str(l).unwrap();
        assert!(v.get("currency").is_none(), "{v}");
    }
}
