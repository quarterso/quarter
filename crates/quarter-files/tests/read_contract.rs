// SPDX-License-Identifier: Apache-2.0
// The contract other programs rely on when they read through this binary (the Quarter platform does, over a
// subprocess): with --schema-version the first line names the contract, then one JSON record per line, each citing
// its line; a refusal goes to stderr with exit status 1 and nothing on stdout.
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/bankfiles")
        .join(name)
}

// A config folder of the test's own, so a bank-file read never makes a key in the home folder of whoever runs the tests.
fn config() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quarter-ingest-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> (i32, String, String) {
    run_in(&config(), args)
}

fn run_in(config: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_quarter-ingest"))
        .args(args)
        .env("XDG_CONFIG_HOME", config)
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
    assert!(err.contains("read a bank CSV only"), "{err}");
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

// F2.2: a bank file's ids are stable across runs for one key file; the key is the user's alone.
fn ids(out: &str) -> Vec<String> {
    out.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["record"]["external_id"].to_string())
        .collect()
}

fn fresh(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quarter-ingest-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn bank_file_ids_are_stable_across_runs_with_a_key_made_on_first_use() {
    let config = fresh("stable");
    let bai = fixture("operating.bai");
    let path = bai.to_str().unwrap();
    let (code, first, err) = run_in(&config, &["read", path]);
    assert_eq!(code, 0, "{err}");
    let key = config.join("quarter").join("ingest.key");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&key), 0o600);
    assert_eq!(mode(&config.join("quarter")), 0o700);
    let (_, second, _) = run_in(&config, &["read", path]);
    assert_eq!(ids(&first), ids(&second));
    // The key itself is never printed.
    let hex = std::fs::read_to_string(&key).unwrap();
    assert!(!first.contains(hex.trim()));
    // --ephemeral-key keeps nothing and changes the ids; another key file gives other ids.
    let (_, eph, _) = run_in(&config, &["read", "--ephemeral-key", path]);
    assert_ne!(ids(&eph), ids(&first));
    let other = fresh("other").join("my.key");
    let (code, mine, err) = run_in(
        &config,
        &["read", "--key-file", other.to_str().unwrap(), path],
    );
    assert_eq!(code, 0, "{err}");
    assert_ne!(ids(&mine), ids(&first));
    // Reading a CSV makes no key.
    let empty = fresh("nokey");
    let (code, _, err) = run_in(
        &empty,
        &[
            "read",
            fixture("variants/csv-month-first.csv").to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(!empty.join("quarter").exists());
}

#[test]
fn a_key_others_can_read_or_one_inside_a_git_work_tree_is_refused() {
    let config = fresh("open");
    let bai = fixture("operating.bai");
    let path = bai.to_str().unwrap();
    assert_eq!(run_in(&config, &["read", path]).0, 0);
    let key = config.join("quarter").join("ingest.key");
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (code, out, err) = run_in(&config, &["read", path]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("readable by group or others"), "{err}");
    // fixtures/ is tracked, so a key there is refused before anything is written.
    let inside = fixture("variants").join("refused.key");
    let (code, _, err) = run_in(
        &config,
        &["read", "--key-file", inside.to_str().unwrap(), path],
    );
    assert_eq!(code, 1);
    assert!(err.contains("inside the git work tree"), "{err}");
    assert!(!inside.exists());
    // Both kinds of key at once are refused by the parser.
    let (code, _, _) = run_in(
        &config,
        &["read", "--ephemeral-key", "--key-file", "k", path],
    );
    assert_eq!(code, 2);
}

#[test]
fn the_head_line_lists_each_accounts_closing_balance() {
    let (code, out, err) = run(&[
        "read",
        "--schema-version",
        fixture("operating.bai").to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let head: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(head["contract"], "quarter-files-read/1");
    assert_eq!(
        head["statements"],
        serde_json::json!([
            {"account": "****2345", "currency": "USD", "closing_minor": 5_985_215},
            {"account": "****1111", "currency": "USD", "closing_minor": 1_000_000}
        ])
    );
    // A CSV has no statements line in its head.
    let (_, out, _) = run(&[
        "read",
        "--schema-version",
        fixture("variants/csv-month-first.csv").to_str().unwrap(),
    ]);
    let head: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert!(head.get("statements").is_none(), "{head}");
}

#[test]
fn a_csv_line_carries_its_running_balance_and_its_bank_reference() {
    let dir = fresh("csvbal");
    let file = dir.join("bank.csv");
    std::fs::write(
        &file,
        "Date,Description,Amount,Balance,Transaction ID\n\
         2026-11-02,PAYMENT PROCESSOR TRANSFER,1748.60,2748.60,EX-1001\n\
         2026-11-03,Coffee,-4.50,2744.10,EX-1002\n",
    )
    .unwrap();
    let (code, out, err) = run(&["read", file.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["balance_minor"], 274_860);
    assert_eq!(lines[1]["balance_minor"], 274_410);
    assert_eq!(
        lines[0]["record"]["references"],
        serde_json::json!([{"kind": "bank", "id": "EX-1001"}])
    );
    assert!(lines[0]["record"].get("balance_minor").is_none());
}

// The display path: `read --mask` masks the email and the account-like digit run in a description cell, and leaves
// the personal name. Names are never masked. (All values here are synthetic.)
#[test]
fn read_mask_masks_the_email_and_digits_in_a_description_but_not_the_name() {
    let dir = fresh("janedoe");
    let file = dir.join("bank.csv");
    std::fs::write(
        &file,
        "Date,Description,Amount\n\
         2026-11-02,PAYMENT FROM Jane Doe jane@example.com ACCT 123459012,1748.60\n",
    )
    .unwrap();
    let (code, out, err) = run(&["read", "--mask", file.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("PAYMENT FROM Jane Doe j***@example.com ACCT ****9012"),
        "{out}"
    );
    // Without --mask the email passes through, proving the email mask is on the display path only.
    let (_, plain, _) = run(&["read", file.to_str().unwrap()]);
    assert!(plain.contains("jane@example.com"), "{plain}");
}

#[test]
fn column_options_read_a_csv_whose_headers_the_reader_would_not_find() {
    let dir = fresh("cols");
    let file = dir.join("odd.csv");
    std::fs::write(&file, "When,What,Value\n2026-11-02,Coffee,-4.50\n").unwrap();
    let path = file.to_str().unwrap();
    let (code, _, err) = run(&["read", path]);
    assert_eq!(code, 1, "{err}");
    let (code, out, err) = run(&[
        "read",
        "--date",
        "When",
        "--description",
        "What",
        "--amount",
        "Value",
        path,
    ]);
    assert_eq!(code, 0, "{err}");
    let line: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(line["record"]["amount_minor"], -450);
    let (code, _, err) = run(&[
        "read",
        "--date",
        "Missing",
        "--description",
        "What",
        "--amount",
        "Value",
        path,
    ]);
    // A named column the header lacks is refused, naming the column's part (the date).
    assert_eq!(code, 1);
    assert!(err.contains("date"), "{err}");
    let bai = fixture("operating.bai");
    let (code, _, err) = run(&[
        "read",
        "--amount",
        "Value",
        "--as",
        "bank-file",
        bai.to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("read a bank CSV only"), "{err}");
}
