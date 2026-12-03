// SPDX-License-Identifier: Apache-2.0
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use receipt::{
    Error, Hex, Log, Receipt, Result, Signer, Statement, Strict, read_file, result_sha256,
};
use schema::mask;
use serde_json::{Value, json};
use time::OffsetDateTime;

const MAX_FILE: usize = 16 << 20;

#[derive(Parser)]
#[command(
    name = "quarter-receipt",
    about = "Sign receipts and verify them offline"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write a new signing key readable by its owner only, and print its public key
    Keygen { file: PathBuf },
    /// Sign a result and print its receipt, appended to the day's log when one is given
    Issue {
        #[arg(long, value_name = "FILE")]
        key: PathBuf,
        #[arg(long)]
        check: String,
        #[arg(long, value_name = "FILE")]
        result: PathBuf,
        /// The version hash of a record the result rests on
        #[arg(long = "input", value_name = "SHA256")]
        inputs: Vec<String>,
        #[arg(long, value_name = "DIR")]
        log: Option<PathBuf>,
    },
    /// Check a receipt with no network and no engine store
    Verify {
        receipt: PathBuf,
        /// The public key the receipt must be signed by: without it any key's receipt verifies
        #[arg(long, value_name = "HEX")]
        key: Option<String>,
        /// The result the receipt was issued for
        #[arg(long, value_name = "FILE")]
        result: Option<PathBuf>,
        #[arg(long, value_name = "DIR")]
        log: Option<PathBuf>,
    },
}

fn json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&read_file(path, MAX_FILE)?)
        .map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))
}

fn text<T: TryFrom<String, Error = String>>(s: String) -> Result<T> {
    T::try_from(s).map_err(Error::Invalid)
}

fn issue(
    key: &Path,
    check: String,
    result: &Path,
    inputs: Vec<String>,
    log: Option<PathBuf>,
) -> Result<Value> {
    let signer = Signer::open(key)?;
    let now = schema::iso(OffsetDateTime::now_utc()).map_err(|e| Error::Invalid(e.to_string()))?;
    let statement = Statement::new(
        text(check)?,
        inputs.into_iter().map(text).collect::<Result<Vec<_>>>()?,
        &json::<Strict>(result)?.0,
        text(env!("CARGO_PKG_VERSION").to_owned())?,
        text(now)?,
    )?;
    let mut receipt = signer.sign(statement);
    if let Some(dir) = log {
        receipt.log = Some(Log::new(dir).append(&signer, &receipt)?);
    }
    Ok(serde_json::to_value(&receipt).expect("a receipt serializes"))
}

fn verify(
    path: &Path,
    key: Option<&str>,
    result: Option<&Path>,
    log: Option<&Path>,
) -> Result<Value> {
    let receipt: Receipt = json(path)?;
    let pinned = key.map(str::parse::<Hex<32>>).transpose()?;
    let logged = receipt.verify(pinned.as_ref(), log.map(Log::new).as_ref())?;
    if let Some(result) = result
        && result_sha256(&json::<Strict>(result)?.0)? != receipt.statement.result_sha256
    {
        return Err(Error::Invalid(
            "the result does not hash to the receipt's result_sha256".into(),
        ));
    }
    let s = &receipt.statement;
    Ok(json!({
        "valid": true,
        "check": mask(s.check.as_str()),
        "issued_at": s.issued_at.as_str(),
        "key": receipt.key,
        "key_pinned": pinned.is_some(),
        "result_checked": result.is_some(),
        "proof_checked": receipt.log.is_some(),
        "logged": logged.map(|l| json!({
            "day": s.day(),
            "index": l.index,
            "size": l.size,
            "root": l.root,
        })),
    }))
}

fn main() -> ExitCode {
    let command = Cli::parse().command;
    let verifying = matches!(command, Command::Verify { .. });
    let answer = match command {
        Command::Keygen { file } => Signer::generate(&file).map(|s| json!({"key": s.key()})),
        Command::Issue {
            key,
            check,
            result,
            inputs,
            log,
        } => issue(&key, check, &result, inputs, log),
        Command::Verify {
            receipt,
            key,
            result,
            log,
        } => verify(&receipt, key.as_deref(), result.as_deref(), log.as_deref()),
    };
    match answer {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            let error = mask(&e.to_string()).into_owned();
            if verifying {
                println!("{}", json!({"valid": false, "error": error}));
            } else {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}
