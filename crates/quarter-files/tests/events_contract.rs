// SPDX-License-Identifier: Apache-2.0
// The two F3 reader kinds, written from the spec before the code (Quarter Proofs webhooks): `stripe-events`, a
// processor's event export with one JSON event per line, and `events-log`, an app's processed-event log (CSV with
// event_id and processed_at). Each fixture reads to the records written by hand beside it, with nothing from an
// event's payload or the log's other columns; each file in fixtures/events/refused is refused, naming its line.
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn events(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/events")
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

fn jsonl(text: &str) -> Vec<Value> {
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn read_as(file: &str, kind: &str) -> Vec<Value> {
    let path = events(file);
    let (code, out, err) = run(&[
        "read",
        "--format",
        "jsonl",
        "--schema-version",
        "--as",
        kind,
        path.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let mut records = jsonl(&out);
    let head = records.remove(0);
    assert_eq!(head["contract"], "quarter-files-read/1");
    records
}

fn expected(file: &str) -> Vec<Value> {
    jsonl(&std::fs::read_to_string(events(file)).unwrap())
}

#[test]
fn an_event_export_reads_to_one_record_per_line_as_written_by_hand() {
    assert_eq!(
        read_as("stripe-events.jsonl", "stripe-events"),
        expected("stripe-events.expected.jsonl")
    );
}

#[test]
fn a_processed_event_log_reads_to_one_record_per_row_in_utc() {
    assert_eq!(
        read_as("processed-events.csv", "events-log"),
        expected("processed-events.expected.jsonl")
    );
}

#[test]
fn each_kind_is_found_without_as() {
    for (file, kind) in [
        ("stripe-events.jsonl", "stripe-events"),
        ("processed-events.csv", "events-log"),
    ] {
        let (code, out, err) = run(&["read", events(file).to_str().unwrap()]);
        assert_eq!(code, 0, "{file}: {err}");
        let first: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
        assert_eq!(first["kind"], kind, "{file}");
    }
}

#[test]
fn nothing_from_a_payload_or_another_column_is_printed() {
    let (_, events_out, _) = run(&[
        "read",
        "--as",
        "stripe-events",
        events("stripe-events.jsonl").to_str().unwrap(),
    ]);
    let (_, log_out, _) = run(&[
        "read",
        "--as",
        "events-log",
        events("processed-events.csv").to_str().unwrap(),
    ]);
    for text in [
        "rosalind@example.com",
        "Featherstone",
        "amount",
        "req_Q",
        "clover",
    ] {
        assert!(!events_out.contains(text), "{text}");
    }
    for text in [
        "rosalind",
        "welcome email",
        "subscriptions.sync",
        "backfill",
    ] {
        assert!(!log_out.contains(text), "{text}");
    }
}

#[test]
fn each_refused_file_names_its_line() {
    let table: Value =
        serde_json::from_str(&std::fs::read_to_string(events("refused/refusals.json")).unwrap())
            .unwrap();
    let rows = table["refusals"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    for r in rows {
        let file = events(&format!("refused/{}", r["file"].as_str().unwrap()));
        let (code, out, err) = run(&[
            "read",
            "--as",
            r["as"].as_str().unwrap(),
            file.to_str().unwrap(),
        ]);
        assert_eq!(code, 1, "{}: {err}", file.display());
        assert!(out.is_empty(), "{}: {out}", file.display());
        assert!(
            err.contains(&format!("line {}", r["line"])),
            "{}: {err}",
            file.display()
        );
        for word in r["has"].as_array().unwrap() {
            assert!(
                err.contains(word.as_str().unwrap()),
                "{}: {err}",
                file.display()
            );
        }
    }
}
