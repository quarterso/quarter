// SPDX-License-Identifier: Apache-2.0
// quarter-ingest: check and read finance export files on this machine, and serve them to an AI assistant over MCP.
// It reads files only. It opens no network connection and stores nothing.
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use readers::check::{Kind, NAMES};
use time::OffsetDateTime;

mod clean;
mod key;
mod mcp;
mod read;

// Larger than any reader takes, so a reader's own size refusal is the one a person sees.
pub const MAX_READ: u64 = 64 << 20;

#[derive(Parser)]
#[command(
    name = "quarter-ingest",
    version,
    about = "Check and read finance export files. Reads only; no network."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Say what a file is, which reader reads it, and every problem in it at once
    Check {
        file: PathBuf,
        /// Read it as this kind only
        #[arg(long = "as", value_parser = NAMES)]
        kind: Option<String>,
    },
    /// Print the file's records as JSON lines, each with the line it came from
    Read {
        file: PathBuf,
        /// Read it as this kind; without it, the first kind that reads the whole file
        #[arg(long = "as", value_parser = NAMES)]
        kind: Option<String>,
        /// What the MCP server always does: long digit runs, card numbers and email addresses are masked; names are not
        #[arg(long)]
        mask: bool,
        /// The output format; JSON lines is the only one
        #[arg(long, value_parser = ["jsonl"], default_value = "jsonl")]
        format: String,
        /// Print a first line naming the record contract, so a caller can refuse one it does not know; for a bank
        /// file it also lists each account's closing balance
        #[arg(long)]
        schema_version: bool,
        // Boxed: ten column options would make every Command as large as this one.
        #[command(flatten)]
        csv: Box<read::CsvArgs>,
        #[command(flatten)]
        key: key::KeyArgs,
    },
    /// Write the file's records as a typed CSV and JSON lines, with a report of its kind, columns and problems
    Clean {
        file: PathBuf,
        /// A new folder for records.csv, records.jsonl and report.json; an existing one is refused
        #[arg(long)]
        out: PathBuf,
        /// Read it as this kind; without it, the first kind that reads the whole file
        #[arg(long = "as", value_parser = NAMES)]
        kind: Option<String>,
        /// What the MCP server always does: long digit runs, card numbers and email addresses are masked; names are not
        #[arg(long)]
        mask: bool,
        #[command(flatten)]
        key: key::KeyArgs,
    },
    /// Serve MCP on stdio: an assistant may list, check and read files under this folder, and nothing else
    Mcp {
        /// The folder the assistant may read; nothing outside it is opened
        #[arg(long)]
        root: PathBuf,
        #[command(flatten)]
        key: key::KeyArgs,
    },
}

pub fn bytes_of(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_READ)
        .read_to_end(&mut out)?;
    Ok(out)
}

// The fingerprint key, read or made only for a bank file, whose account fingerprints it keys: reading any other kind
// keeps nothing on disk.
fn key_for(kind: Kind, key: &key::KeyArgs) -> Result<[u8; 32], String> {
    if kind == Kind::BankFile {
        key.key()
    } else {
        Ok([0; 32])
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let today = OffsetDateTime::now_utc().date();
    let kind = |k: &Option<String>| k.as_deref().and_then(Kind::named);
    match cli.command {
        Command::Check { file, kind: k } => {
            let bytes = bytes_of(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let out = read::checked(&bytes, kind(&k), today);
            println!(
                "{}",
                serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        Command::Read {
            file,
            kind: k,
            mask,
            format: _,
            schema_version,
            csv,
            key,
        } => {
            let bytes = bytes_of(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let given = match (csv.given(), kind(&k)) {
                (false, given) => given,
                (true, None | Some(Kind::BankCsv)) => Some(Kind::BankCsv),
                (true, Some(other)) => {
                    return Err(format!(
                        "--date-format and the column options read a bank CSV only, not {}",
                        other.name()
                    ));
                }
            };
            let found = read::kind_of(&bytes, given, today)?;
            let key = key_for(found, &key)?;
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned());
            let got =
                read::read_file(found, &bytes, today, &key, &csv).map_err(|e| e.to_string())?;
            // The contract first, then the records: a file that is refused prints nothing on stdout.
            if schema_version {
                let mut head = read::contract();
                if !got.statements.is_empty() {
                    head["statements"] = got.statements.into();
                }
                println!("{head}");
            }
            for mut r in got.lines {
                r["file"] = name.clone().into();
                r["kind"] = found.name().into();
                if mask {
                    read::masked(&mut r);
                }
                println!("{r}");
            }
            Ok(())
        }
        Command::Clean {
            file,
            out,
            kind: k,
            mask,
            key,
        } => {
            let bytes = bytes_of(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let key = key_for(read::kind_of(&bytes, kind(&k), today)?, &key)?;
            let name = file
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let cleaned = clean::clean(&name, &bytes, kind(&k), today, &key, mask)?;
            clean::write(&out, &cleaned).map_err(|e| format!("{}: {e}", out.display()))?;
            eprintln!(
                "{} records as {} into {}: {}",
                cleaned.report["records"],
                cleaned.report["kind"].as_str().unwrap_or("?"),
                out.display(),
                clean::OUTPUTS.join(", ")
            );
            Ok(())
        }
        Command::Mcp { root, key } => {
            mcp::serve(&root, today, key.key()?).map_err(|e| e.to_string())
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("quarter-ingest: {e}");
            ExitCode::FAILURE
        }
    }
}
