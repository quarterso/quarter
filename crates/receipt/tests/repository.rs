// SPDX-License-Identifier: Apache-2.0
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use receipt::{Log, Receipt, Signer, Statement, result_sha256};
use schema::Sha256;
use serde_json::{Value, json};

const DAY: &str = "2026-11-25";

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors")
}

fn verifier() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verifiers/python")
}

fn scratch(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("python-{name}"));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

// Isolated and writing no bytecode, so nothing outside the script changes what runs.
fn python() -> Option<Command> {
    let found = Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !found {
        eprintln!("python3 was not found, so the Python verifier did not run");
        return None;
    }
    let mut python = Command::new("python3");
    python.args(["-I", "-B"]);
    Some(python)
}

// One verdict for each receipt file, in the order given.
fn verdicts(dir: &Path, options: &[&str], files: &[String]) -> Vec<bool> {
    let out = python()
        .unwrap()
        .current_dir(dir)
        .arg(verifier().join("verify_receipt.py"))
        .args(options)
        .args(files)
        .output()
        .unwrap();
    let said: Vec<bool> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["valid"] == true)
        .collect();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(said.len(), files.len(), "{errors}");
    assert_eq!(out.status.success(), said.iter().all(|v| *v), "{errors}");
    said
}

fn rust(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Receipt>(bytes).is_ok_and(|r| r.verify(None, None).is_ok())
}

// A result with every JSON type, an escape and a letter outside ASCII.
fn result() -> Value {
    json!({
        "total": {"minor": -1250, "currency": "EUR"},
        "note": "caf\u{e9} \"quoted\" \\ \n",
        "rows": [1, 2, 3],
        "ok": true,
        "none": null,
    })
}

// The same result spelled another way, which must hash the same.
const RESPELLED: &str = r#"{ "rows": [1, 2, 3], "ok": true, "none": null,
  "note": "café \"quoted\" \\ \n", "total": {"minor": -1250, "currency": "EUR"} }"#;

fn issued(dir: &Path, signer: &Signer) -> Vec<Receipt> {
    let log = Log::new(dir.join("log"));
    let inputs: Vec<Sha256> = fs::read_to_string(vectors().join("inputs"))
        .unwrap()
        .lines()
        .map(|h| Sha256::try_from(h.to_owned()).unwrap())
        .collect();
    (0..17)
        .map(|n| {
            let statement = Statement::new(
                format!("check\"{n}\\~/").try_into().unwrap(),
                inputs[..n * 8].iter().cloned(),
                &result(),
                "0.1.0".to_owned().try_into().unwrap(),
                format!("{DAY}T12:{n:02}:00.000000Z").try_into().unwrap(),
            )
            .unwrap();
            let mut r = signer.sign(statement);
            r.log = Some(log.append(signer, &r).unwrap());
            r
        })
        .collect()
}

type Edit = fn(&mut Value);

// Each change to a receipt, and whether the receipt still verifies after it.
const EDITS: [(&str, Edit, bool); 21] = [
    ("nothing", |_| {}, true),
    (
        "no log",
        |r| drop(r.as_object_mut().unwrap().remove("log")),
        true,
    ),
    ("a null log", |r| r["log"] = Value::Null, true),
    (
        "another check",
        |r| r["statement"]["check"] = json!("check\"6\\~/"),
        false,
    ),
    (
        "another engine",
        |r| r["statement"]["engine"] = json!("0.1.1"),
        false,
    ),
    (
        "a later second",
        |r| r["statement"]["issued_at"] = json!("2026-11-25T12:05:01.000000Z"),
        false,
    ),
    (
        "a time that is not one",
        |r| r["statement"]["issued_at"] = json!("2026-02-30T12:05:00.000000Z"),
        false,
    ),
    (
        "another result hash",
        |r| r["statement"]["result_sha256"] = json!("0".repeat(64)),
        false,
    ),
    (
        "an input removed",
        |r| drop(r["statement"]["inputs"].as_array_mut().unwrap().pop()),
        false,
    ),
    (
        "inputs out of order",
        |r| r["statement"]["inputs"].as_array_mut().unwrap().swap(0, 1),
        false,
    ),
    (
        "an extra statement field",
        |r| r["statement"]["note"] = json!("x"),
        false,
    ),
    ("an extra field", |r| r["note"] = json!("x"), false),
    (
        "another key",
        |r| r["key"] = json!(Signer::from_seed([8; 32]).key()),
        false,
    ),
    (
        "a zero signature",
        |r| r["signature"] = json!("0".repeat(128)),
        false,
    ),
    (
        "an upper-case signature",
        |r| r["signature"] = json!(r["signature"].as_str().unwrap().to_uppercase()),
        false,
    ),
    ("a moved index", |r| r["log"]["index"] = json!(4), false),
    ("a larger tree", |r| r["log"]["size"] = json!(7), false),
    (
        "a size written as a fraction",
        |r| r["log"]["size"] = json!(6.0),
        false,
    ),
    (
        "a shorter path",
        |r| drop(r["log"]["path"].as_array_mut().unwrap().pop()),
        false,
    ),
    (
        "a zero head signature",
        |r| r["log"]["head_signature"] = json!("0".repeat(128)),
        false,
    ),
    (
        "an extra log field",
        |r| r["log"]["root"] = json!("0".repeat(64)),
        false,
    ),
];

#[test]
fn the_python_verifier_passes_its_own_tests() {
    let Some(mut python) = python() else { return };
    let out = python
        .args(["-m", "unittest", "discover", "-s"])
        .arg(verifier())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("Ran ") && !said.contains("Ran 0 tests"),
        "{said}"
    );
}

// The text of the first fenced block with this tag, and the text after it.
fn fenced<'a>(text: &'a str, tag: &str) -> (&'a str, &'a str) {
    let open = format!("```{tag}\n");
    let start = text.find(&open).unwrap() + open.len();
    let end = start + text[start..].find("```").unwrap();
    (&text[start..end], &text[end..])
}

#[test]
fn the_command_in_the_python_readme_prints_what_the_readme_shows() {
    let Some(mut python) = python() else { return };
    let readme = fs::read_to_string(verifier().join("README.md")).unwrap();
    let (command, rest) = fenced(&readme, "sh");
    let (shown, _) = fenced(rest, "json");
    let words: Vec<&str> = command.split_whitespace().filter(|w| *w != "\\").collect();
    assert_eq!(words[0], "python3");
    let out = python
        .current_dir(verifier())
        .args(&words[1..])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(printed, serde_json::from_str::<Value>(shown).unwrap());
}

#[test]
fn each_crate_carries_the_license_and_notice_of_the_repository() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["LICENSE", "NOTICE"] {
        let ours = fs::read(root.join(name)).unwrap();
        for krate in ["receipt", "schema"] {
            let theirs = fs::read(root.join("crates").join(krate).join(name)).unwrap();
            assert_eq!(theirs, ours, "{krate}/{name}");
        }
    }
}

#[test]
fn the_python_verifier_accepts_every_vector_and_refuses_another_key_or_result() {
    if python().is_none() {
        return;
    }
    let v = vectors();
    let key = fs::read_to_string(v.join("key.pub")).unwrap();
    let files: Vec<String> = (0..3).map(|i| format!("receipts/{i}.json")).collect();
    let pinned = [
        "--key",
        key.trim(),
        "--result",
        "result.json",
        "--log",
        "log",
    ];
    assert_eq!(verdicts(&v, &pinned, &files), [true; 3]);
    assert_eq!(verdicts(&v, &[], &files), [true; 3]);
    let other = Signer::from_seed([8; 32]).key().to_string();
    assert_eq!(verdicts(&v, &["--key", &other], &files), [false; 3]);
    assert_eq!(verdicts(&v, &["--result", "key.pub"], &files), [false; 3]);
    assert_eq!(verdicts(&v, &["--log", "receipts"], &files), [false; 3]);
}

#[test]
fn python_and_rust_agree_on_fresh_receipts_and_on_every_change_to_one() {
    if python().is_none() {
        return;
    }
    let dir = scratch("agree");
    let signer = Signer::from_seed([7; 32]);
    let receipts = issued(&dir, &signer);
    let key = signer.key().to_string();
    fs::write(dir.join("result.json"), RESPELLED).unwrap();
    fs::write(
        dir.join("changed.json"),
        RESPELLED.replace("-1250", "-1251"),
    )
    .unwrap();
    let respelled: Value = serde_json::from_str(RESPELLED).unwrap();
    let log = Log::new(dir.join("log"));
    let mut files = Vec::new();
    for (n, r) in receipts.iter().enumerate() {
        assert!(r.verify(Some(&signer.key()), Some(&log)).is_ok());
        assert_eq!(
            result_sha256(&respelled).unwrap(),
            r.statement.result_sha256
        );
        files.push(format!("{n}.json"));
        fs::write(dir.join(&files[n]), r.canonical()).unwrap();
    }
    let pinned = ["--key", &key, "--result", "result.json", "--log", "log"];
    assert_eq!(verdicts(&dir, &pinned, &files), [true; 17]);
    assert_eq!(
        verdicts(&dir, &["--result", "changed.json"], &files),
        [false; 17]
    );

    let (mut files, mut expected) = (Vec::new(), Vec::new());
    for (name, edit, valid) in EDITS {
        let mut changed = serde_json::to_value(&receipts[5]).unwrap();
        edit(&mut changed);
        let bytes = changed.to_string().into_bytes();
        assert_eq!(rust(&bytes), valid, "{name}");
        files.push(format!("edit-{}.json", files.len()));
        fs::write(dir.join(files.last().unwrap()), bytes).unwrap();
        expected.push(valid);
    }
    let bytes = receipts[5].canonical();
    for i in 0..bytes.len() {
        let mut forged = bytes.clone();
        forged[i] ^= 1;
        expected.push(rust(&forged));
        files.push(format!("flip-{i}.json"));
        fs::write(dir.join(files.last().unwrap()), forged).unwrap();
    }
    assert!(expected[EDITS.len()..].iter().all(|valid| !valid));
    assert_eq!(verdicts(&dir, &[], &files), expected);
}
