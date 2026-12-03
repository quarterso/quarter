// SPDX-License-Identifier: Apache-2.0
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{LazyLock, mpsc};
use std::time::Duration;

use receipt::{Error, Log, Receipt, Signer, Statement};
use schema::Sha256;
use serde_json::{Value, json};
use time::OffsetDateTime;

const BIN: &str = env!("CARGO_BIN_EXE_quarter-receipt");
const DAY: &str = "2026-11-25";

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors")
}

fn scratch(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("receipt-{name}"));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn private(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn seed(dir: &Path) -> PathBuf {
    let path = dir.join("seed");
    private(
        &path,
        &fs::read_to_string(vectors().join("test-seed")).unwrap(),
    );
    path
}

fn vector_signer(dir: &Path) -> Signer {
    Signer::open(&seed(dir)).unwrap()
}

fn other_signer(dir: &Path) -> Signer {
    Signer::generate(&dir.join("other")).unwrap()
}

static STRIPE: LazyLock<Vec<Sha256>> = LazyLock::new(|| {
    fs::read_to_string(vectors().join("inputs"))
        .unwrap()
        .lines()
        .map(|h| Sha256::try_from(h.to_owned()).unwrap())
        .collect()
});

fn result() -> Value {
    json!({"verdict": "ties", "difference": {"minor": 0, "currency": "USD"}, "records": 3})
}

fn stated(check: &str, inputs: &[Sha256], at: &str) -> Statement {
    Statement::new(
        check.to_owned().try_into().unwrap(),
        inputs.iter().cloned(),
        &result(),
        "0.1.0".to_owned().try_into().unwrap(),
        at.to_owned().try_into().unwrap(),
    )
    .unwrap()
}

fn statement(check: &str, n: usize) -> Statement {
    stated(
        check,
        &STRIPE[3 * n..3 * n + 3],
        &format!("{DAY}T12:{n:02}:00.000000Z"),
    )
}

fn issue(signer: &Signer, log: &Log, n: usize) -> Receipt {
    let mut r = signer.sign(statement("payout_ties", n));
    r.log = Some(log.append(signer, &r).unwrap());
    r
}

fn logged(dir: &Path, n: usize) -> (Signer, Log, Vec<Receipt>) {
    let signer = vector_signer(dir);
    let log = Log::new(dir.join("log"));
    let receipts = (0..n).map(|i| issue(&signer, &log, i)).collect();
    (signer, log, receipts)
}

fn parse(bytes: &[u8]) -> Result<Receipt, serde_json::Error> {
    serde_json::from_slice(bytes)
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

// A pipe given as an input file must be refused, not waited on.
fn run_or_hang(args: &[&str]) -> Option<Output> {
    let child = Command::new(BIN)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let id = child.id();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output().unwrap()).unwrap());
    let out = rx.recv_timeout(Duration::from_secs(10)).ok();
    if out.is_none() {
        Command::new("kill")
            .arg("-9")
            .arg(id.to_string())
            .status()
            .unwrap();
    }
    out
}

fn answer(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

const VECTOR_FILES: [&str; 7] = [
    "key.pub",
    "result.json",
    "receipts/0.json",
    "receipts/1.json",
    "receipts/2.json",
    "log/2026-11-25.leaves",
    "log/2026-11-25.head",
];

#[test]
fn the_vectors_are_reproduced_byte_for_byte_from_the_seed_and_the_inputs() {
    let dir = scratch("vectors");
    let (signer, _, receipts) = logged(&dir, 3);
    fs::create_dir_all(dir.join("receipts")).unwrap();
    fs::write(dir.join("key.pub"), format!("{}\n", signer.key())).unwrap();
    fs::write(dir.join("result.json"), result().to_string()).unwrap();
    for (i, r) in receipts.iter().enumerate() {
        fs::write(dir.join(format!("receipts/{i}.json")), r.canonical()).unwrap();
    }
    for f in VECTOR_FILES {
        assert_eq!(
            fs::read(dir.join(f)).unwrap(),
            fs::read(vectors().join(f)).unwrap(),
            "{f}"
        );
    }
}

#[test]
fn the_vectors_verify_offline_under_the_pinned_key_with_their_result_and_log() {
    let v = vectors();
    let key = fs::read_to_string(v.join("key.pub")).unwrap();
    let path = |f: &str| v.join(f).to_str().unwrap().to_owned();
    let head: Value =
        serde_json::from_slice(&fs::read(v.join("log/2026-11-25.head")).unwrap()).unwrap();
    let out = run(&[
        "verify",
        &path("receipts/1.json"),
        "--key",
        key.trim(),
        "--result",
        &path("result.json"),
        "--log",
        &path("log"),
    ]);
    assert!(out.status.success(), "{out:?}");
    let fields: Vec<&String> = head.as_object().unwrap().keys().collect();
    assert_eq!(fields, ["root", "signature", "size"]);
    assert_eq!(
        answer(&out),
        json!({
            "valid": true,
            "check": "payout_ties",
            "issued_at": "2026-11-25T12:01:00.000000Z",
            "key": key.trim(),
            "key_pinned": true,
            "result_checked": true,
            "proof_checked": true,
            "logged": {
                "day": DAY,
                "index": 1,
                "size": 3,
                "root": head["root"],
            },
        })
    );
    let alone = answer(&run(&["verify", &path("receipts/1.json")]));
    assert_eq!(
        (
            &alone["valid"],
            &alone["key_pinned"],
            &alone["proof_checked"],
            &alone["logged"]
        ),
        (&json!(true), &json!(false), &json!(true), &Value::Null)
    );
}

#[test]
fn every_one_byte_change_to_a_receipt_fails() {
    let bytes = fs::read(vectors().join("receipts/1.json")).unwrap();
    assert!(parse(&bytes).unwrap().verify(None, None).is_ok());
    for i in 0..bytes.len() {
        let mut forged = bytes.clone();
        forged[i] ^= 1;
        if let Ok(r) = parse(&forged) {
            assert!(r.verify(None, None).is_err(), "byte {i}");
        }
    }
}

#[test]
fn a_truncated_receipt_fails() {
    let bytes = fs::read(vectors().join("receipts/1.json")).unwrap();
    let mut v: Value = serde_json::from_slice(&bytes).unwrap();
    v["statement"]["inputs"].as_array_mut().unwrap().pop();
    let r: Receipt = serde_json::from_value(v.clone()).unwrap();
    assert!(matches!(r.verify(None, None), Err(Error::Signature)));
    v["log"]["path"].as_array_mut().unwrap().pop();
    v["statement"] = serde_json::to_value(parse(&bytes).unwrap().statement).unwrap();
    let r: Receipt = serde_json::from_value(v).unwrap();
    assert!(matches!(r.verify(None, None), Err(Error::Log(_))));
}

#[test]
fn reordered_inputs_fail_and_reordered_fields_still_verify() {
    let bytes = fs::read(vectors().join("receipts/1.json")).unwrap();
    let mut v: Value = serde_json::from_slice(&bytes).unwrap();
    v["statement"]["inputs"].as_array_mut().unwrap().swap(0, 2);
    assert!(serde_json::from_value::<Receipt>(v).is_err());
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    let statement_last = format!(
        "{{\"signature\":{},\"log\":{},\"key\":{},\"statement\":{}}}",
        v["signature"], v["log"], v["key"], v["statement"],
    );
    let r = parse(statement_last.as_bytes()).unwrap();
    assert_eq!(r.canonical(), bytes);
    assert!(r.verify(None, None).is_ok());
}

#[test]
fn a_receipt_under_another_key_fails() {
    let dir = scratch("wrong-key");
    let (signer, log, receipts) = logged(&dir, 2);
    let other = other_signer(&dir);
    let r = &receipts[1];
    assert!(matches!(
        r.verify(Some(&other.key()), None),
        Err(Error::WrongKey)
    ));
    let swapped = Receipt {
        key: other.key(),
        ..r.clone()
    };
    assert!(matches!(swapped.verify(None, None), Err(Error::Signature)));
    let theirs = other.sign(r.statement.clone());
    assert!(theirs.verify(None, None).is_ok());
    assert!(matches!(
        theirs.verify(Some(&signer.key()), None),
        Err(Error::WrongKey)
    ));
    assert!(matches!(
        theirs.verify(None, Some(&log)),
        Err(Error::Log(_))
    ));
    assert!(matches!(log.append(&other, &theirs), Err(Error::Log(_))));
    assert!(matches!(log.append(&signer, &theirs), Err(Error::WrongKey)));
}

#[test]
fn inclusion_proofs_verify_at_every_size_and_against_the_final_log() {
    let dir = scratch("inclusion");
    let (_, log, receipts) = logged(&dir, 17);
    for (i, r) in receipts.iter().enumerate() {
        let p = r.log.as_ref().unwrap();
        assert_eq!((p.index, p.size), (i as u64, i as u64 + 1));
        let l = r.verify(None, Some(&log)).unwrap().unwrap();
        assert_eq!((l.index, l.size), (i as u64, 17));
        let mut moved = r.clone();
        moved.log.as_mut().unwrap().index ^= 1;
        assert!(matches!(moved.verify(None, None), Err(Error::Log(_))));
    }
}

type Tamper = fn(&Path);

fn leaves(dir: &Path) -> PathBuf {
    dir.join(format!("log/{DAY}.leaves"))
}

fn head(dir: &Path) -> PathBuf {
    dir.join(format!("log/{DAY}.head"))
}

fn lines(dir: &Path) -> Vec<String> {
    fs::read_to_string(leaves(dir))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn write(dir: &Path, lines: &[String]) {
    fs::write(leaves(dir), lines.join("\n") + "\n").unwrap();
}

#[test]
fn log_tampering_is_detected_and_refused_by_the_next_append() {
    let cases: [(&str, Tamper); 8] = [
        ("an edited entry", |d| {
            let mut l = lines(d);
            l[1] = "0".repeat(64);
            write(d, &l);
        }),
        ("a removed entry", |d| {
            let mut l = lines(d);
            l.remove(1);
            write(d, &l);
        }),
        ("two entries swapped", |d| {
            let mut l = lines(d);
            l.swap(1, 2);
            write(d, &l);
        }),
        ("two entries added past the head", |d| {
            let mut l = lines(d);
            l.extend(["e".repeat(64), "f".repeat(64)]);
            write(d, &l);
        }),
        ("an entry cut short", |d| {
            let b = fs::read(leaves(d)).unwrap();
            fs::write(leaves(d), &b[..b.len() - 3]).unwrap();
        }),
        ("an edited head root", |d| {
            let mut h: Value = serde_json::from_slice(&fs::read(head(d)).unwrap()).unwrap();
            h["root"] = json!("0".repeat(64));
            fs::write(head(d), h.to_string()).unwrap();
        }),
        ("a removed head", |d| fs::remove_file(head(d)).unwrap()),
        ("a head re-signed by another key", |d| {
            let other = other_signer(d);
            let r = other.sign(statement("payout_ties", 0));
            let forged = Log::new(d.join("forged"));
            forged.append(&other, &r).unwrap();
            fs::copy(d.join(format!("forged/{DAY}.head")), head(d)).unwrap();
        }),
    ];
    for (name, tamper) in cases {
        let dir = scratch("tamper");
        let (signer, log, receipts) = logged(&dir, 4);
        tamper(&dir);
        assert!(
            receipts
                .iter()
                .any(|r| matches!(r.verify(None, Some(&log)), Err(Error::Log(_)))),
            "{name}"
        );
        assert!(
            matches!(
                log.append(&signer, &signer.sign(statement("payout_ties", 9))),
                Err(Error::Log(_))
            ),
            "{name}"
        );
    }
}

#[test]
fn a_rolled_back_log_misses_the_later_receipts_and_keeps_the_earlier() {
    let dir = scratch("rollback");
    let signer = vector_signer(&dir);
    let log = Log::new(dir.join("log"));
    let early: Vec<Receipt> = (0..2).map(|i| issue(&signer, &log, i)).collect();
    let saved = scratch("rollback-saved");
    let files = [leaves(&dir), head(&dir)];
    for (i, f) in files.iter().enumerate() {
        fs::copy(f, saved.join(i.to_string())).unwrap();
    }
    let late = issue(&signer, &log, 2);
    for (i, f) in files.iter().enumerate() {
        fs::copy(saved.join(i.to_string()), f).unwrap();
    }
    assert!(early.iter().all(|r| r.verify(None, Some(&log)).is_ok()));
    let missing = late.verify(None, Some(&log));
    assert!(
        matches!(&missing, Err(Error::Log(m)) if m.contains("not in the log")),
        "{:?}",
        missing.err()
    );
}

#[test]
fn an_interrupted_append_is_dropped_and_the_day_keeps_its_receipts() {
    let tails: [(&str, Tamper); 3] = [
        ("an entry with no head", |d| {
            let mut l = lines(d);
            l.push("e".repeat(64));
            write(d, &l);
        }),
        ("a short write", |d| {
            let mut b = fs::read(leaves(d)).unwrap();
            b.extend_from_slice(b"eeee");
            fs::write(leaves(d), b).unwrap();
        }),
        ("an entry on a new day with no head yet", |d| {
            fs::remove_file(head(d)).unwrap();
            fs::write(leaves(d), "e".repeat(64) + "\n").unwrap();
        }),
    ];
    for (name, tail) in tails {
        let dir = scratch("interrupted");
        let (signer, log, mut receipts) = logged(&dir, 2);
        tail(&dir);
        if name.contains("new day") {
            receipts.clear();
        }
        assert!(
            receipts.iter().all(|r| r.verify(None, Some(&log)).is_ok()),
            "{name}"
        );
        let next = issue(&signer, &log, 2).log.unwrap();
        assert_eq!(next.index, receipts.len() as u64, "{name}");
        assert_eq!(lines(&dir).len(), receipts.len() + 1, "{name}");
        assert!(
            receipts.iter().all(|r| r.verify(None, Some(&log)).is_ok()),
            "{name}"
        );
    }
}

#[test]
fn appends_are_idempotent_and_a_later_day_closes_the_earlier_ones() {
    let dir = scratch("days");
    let (signer, log, receipts) = logged(&dir, 2);
    let again = log.append(&signer, &receipts[0]).unwrap();
    assert_eq!((again.index, again.size), (0, 2));
    assert_eq!(lines(&dir).len(), 2);
    for stray in [format!("{DAY} copy"), "zzz".into()] {
        fs::write(dir.join(format!("log/{stray}.leaves")), "").unwrap();
    }
    let logged = issue(&signer, &log, 2).log.unwrap();
    assert_eq!((logged.index, logged.size), (2, 3));
    let at = |stamp: &str| signer.sign(stated("payout_ties", &[], stamp));
    let future = at("9999-12-31T01:00:00.000000Z");
    assert!(matches!(log.append(&signer, &future), Err(Error::Log(_))));
    assert_eq!(
        log.append(&signer, &at("2026-11-26T00:00:00.000000Z"))
            .unwrap()
            .index,
        0
    );
    let late = signer.sign(statement("payout_ties", 5));
    assert!(matches!(log.append(&signer, &late), Err(Error::Log(_))));
    let early = at("2026-11-20T00:00:00.000000Z");
    assert!(matches!(log.append(&signer, &early), Err(Error::Log(_))));
    assert!(!dir.join("log/2026-11-20.leaves").exists());
    let again = log.append(&signer, &receipts[0]).unwrap();
    assert_eq!((again.index, again.size), (0, 3));
    let now = schema::iso(OffsetDateTime::now_utc()).unwrap();
    assert!(log.append(&signer, &at(&now)).is_ok());
    assert!(receipts.iter().all(|r| r.verify(None, Some(&log)).is_ok()));
}

#[test]
fn a_log_verifies_while_it_is_appended_to() {
    let dir = scratch("live");
    let (signer, log, receipts) = logged(&dir, 1);
    std::thread::scope(|s| {
        let writer = s.spawn(|| {
            for i in 0..200 {
                let r = signer.sign(stated(
                    &format!("c{i}"),
                    &[],
                    &format!("{DAY}T13:00:00.000000Z"),
                ));
                log.append(&signer, &r).unwrap();
            }
        });
        while !writer.is_finished() {
            receipts[0].verify(None, Some(&log)).unwrap();
        }
    });
}

#[test]
fn a_hostile_log_is_refused_without_reading_it_whole_or_waiting_on_it() {
    let dir = scratch("hostile");
    let (_, _, receipts) = logged(&dir, 1);
    let cases: [(&str, Tamper); 3] = [
        ("a pipe", |p| {
            assert!(Command::new("mkfifo").arg(p).status().unwrap().success());
        }),
        ("a sparse file over the day's limit", |p| {
            fs::File::create(p).unwrap().set_len(65 << 21).unwrap();
        }),
        ("a link to a device", |p| symlink("/dev/zero", p).unwrap()),
    ];
    for (name, plant) in cases {
        for f in [leaves(&dir), head(&dir)] {
            let _ = fs::remove_file(&f);
            plant(&f);
            let (tx, rx) = mpsc::channel();
            let (r, log) = (receipts[0].clone(), Log::new(dir.join("log")));
            std::thread::spawn(move || tx.send(r.verify(None, Some(&log)).is_err()).unwrap());
            assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true), "{name}");
        }
    }
}

#[test]
fn planted_links_in_the_log_are_never_written_through() {
    let dir = scratch("links");
    let signer = vector_signer(&dir);
    let log = Log::new(dir.join("log"));
    fs::create_dir_all(dir.join("log")).unwrap();
    let victim = dir.join("victim");
    fs::write(&victim, "precious").unwrap();
    symlink(&victim, dir.join(format!("log/.{DAY}.head"))).unwrap();
    let r = issue(&signer, &log, 0);
    assert_eq!(fs::read_to_string(&victim).unwrap(), "precious");
    assert!(r.verify(None, Some(&log)).is_ok());
    let elsewhere = dir.join("elsewhere");
    let other = Log::new(dir.join("other"));
    fs::create_dir_all(dir.join("other")).unwrap();
    symlink(&elsewhere, dir.join(format!("other/{DAY}.leaves"))).unwrap();
    assert!(other.append(&signer, &r).is_err());
    assert!(!elsewhere.exists());
}

#[test]
fn keys_are_owner_only_never_overwritten_and_refused_when_others_can_read_or_write() {
    let dir = scratch("keys");
    let path = dir.join("key");
    let signer = Signer::generate(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(Signer::open(&path).unwrap().key(), signer.key());
    assert!(matches!(Signer::generate(&path), Err(Error::Io(_))));
    assert_eq!(Signer::open(&path).unwrap().key(), signer.key());
    for mode in [0o644, 0o620, 0o602] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert!(
            matches!(Signer::open(&path), Err(Error::Invalid(_))),
            "{mode:o}"
        );
    }
    assert_ne!(other_signer(&dir).key(), signer.key());
}

fn named(check: &str, result: &Value) -> receipt::Result<Statement> {
    Statement::new(
        check.to_owned().try_into().unwrap(),
        [],
        result,
        "0.1.0".to_owned().try_into().unwrap(),
        format!("{DAY}T00:00:00.000000Z").try_into().unwrap(),
    )
}

#[test]
fn results_must_hash_exactly_and_match_their_receipt() {
    for bad in [
        json!({"rate": 0.5}),
        json!([9_007_199_254_740_992_i64]),
        json!({"é": 1}),
    ] {
        assert!(
            matches!(named("payout_ties", &bad), Err(Error::Invalid(_))),
            "{bad}"
        );
    }
    assert!(matches!(
        named("acct-4111111111111111", &result()),
        Err(Error::Invalid(_))
    ));
    let dir = scratch("result");
    let other = dir.join("other.json");
    fs::write(&other, json!({"verdict": "differs"}).to_string()).unwrap();
    let path = vectors().join("receipts/0.json");
    let out = run(&[
        "verify",
        path.to_str().unwrap(),
        "--result",
        other.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert_eq!(answer(&out)["valid"], false);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn result_files_are_read_strictly_and_errors_keep_their_limits_readable() {
    let dir = scratch("strict");
    let p = |f: &str| dir.join(f).to_str().unwrap().to_owned();
    seed(&dir);
    let receipt = vectors().join("receipts/0.json");
    let twice = r#"{"verdict":"breaks","difference":{"currency":"USD","minor":0},"records":3,"verdict":"ties"}"#;
    fs::write(dir.join("twice.json"), twice).unwrap();
    let out = run(&[
        "verify",
        receipt.to_str().unwrap(),
        "--result",
        &p("twice.json"),
    ]);
    assert!(!out.status.success());
    assert_eq!(answer(&out)["valid"], false);
    let refused = |result: &str, check: &str| {
        fs::write(dir.join("result.json"), result).unwrap();
        // Relative paths, so a digit run in the checkout path is never masked into the error.
        let out = Command::new(BIN)
            .current_dir(&dir)
            .args([
                "issue",
                "--key",
                "seed",
                "--check",
                check,
                "--result",
                "result.json",
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{result}");
        let e = String::from_utf8(out.stderr).unwrap();
        assert!(!e.contains("****"), "{e}");
        e
    };
    refused(twice, "payout_ties");
    assert!(refused(r#"{"minor":-9007199254740992}"#, "payout_ties").contains("2^53 - 1"));
    assert!(refused(r#"{"records":-0}"#, "payout_ties").contains("minus zero"));
    assert!(!refused(&result().to_string(), "acct-4111111111111111").contains("4111"));
    let mut many: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    many["statement"]["inputs"] = (0..100_001).map(|i| format!("{i:064x}")).collect();
    fs::write(dir.join("many.json"), many.to_string()).unwrap();
    let out = run(&["verify", &p("many.json")]);
    let error = answer(&out)["error"].as_str().unwrap().to_owned();
    assert!(error.contains("at most 100k inputs"), "{error}");
}

#[test]
fn pipes_given_as_the_receipt_or_the_result_are_refused_without_waiting() {
    let dir = scratch("pipes");
    let pipe = dir.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let receipt = vectors().join("receipts/0.json");
    let (pipe, receipt) = (pipe.to_str().unwrap(), receipt.to_str().unwrap());
    for args in [
        vec!["verify", pipe],
        vec!["verify", receipt, "--result", pipe],
    ] {
        let out = run_or_hang(&args).expect("verify waited on a pipe");
        assert_eq!(answer(&out)["valid"], false);
    }
}

#[test]
fn the_bin_makes_a_key_issues_into_a_log_and_verifies_the_receipt() {
    let dir = scratch("bin");
    let p = |f: &str| dir.join(f).to_str().unwrap().to_owned();
    let made = run(&["keygen", &p("key")]);
    assert!(made.status.success(), "{made:?}");
    let key = answer(&made)["key"].as_str().unwrap().to_owned();
    fs::write(dir.join("result.json"), result().to_string()).unwrap();
    let issued = run(&[
        "issue",
        "--key",
        &p("key"),
        "--check",
        "payout_ties",
        "--result",
        &p("result.json"),
        "--input",
        STRIPE[1].as_str(),
        "--input",
        STRIPE[0].as_str(),
        "--log",
        &p("log"),
    ]);
    assert!(issued.status.success(), "{issued:?}");
    let receipt = answer(&issued);
    let mut sorted = [STRIPE[0].as_str(), STRIPE[1].as_str()];
    sorted.sort_unstable();
    assert_eq!(receipt["statement"]["inputs"], json!(sorted));
    fs::write(dir.join("receipt.json"), receipt.to_string()).unwrap();
    let out = run(&[
        "verify",
        &p("receipt.json"),
        "--key",
        &key,
        "--result",
        &p("result.json"),
        "--log",
        &p("log"),
    ]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(answer(&out)["logged"]["index"], 0);
    let stranger = run(&["verify", &p("receipt.json"), "--key", &"0".repeat(64)]);
    assert!(!stranger.status.success());
    assert_eq!(
        answer(&stranger)["error"],
        "the receipt is not signed by the expected key"
    );
}
