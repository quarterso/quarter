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
