// SPDX-License-Identifier: Apache-2.0
// The key a bank file's account fingerprints are made with. It is kept in a file only its owner can read, so a bank
// file's record ids stay the same from run to run for one user, while nobody without the key can link them or work an
// account number back out of them. Losing or replacing the key changes every bank-file id from then on: outputs made
// before stay valid, they just no longer match ids made after. --ephemeral-key makes a fresh key for one run and keeps
// nothing on disk, as every run did before the key file.
use std::fs::{DirBuilder, OpenOptions};
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(clap::Args)]
pub struct KeyArgs {
    // Help text as a string, not a doc comment, so the variable name shows without markdown quotes.
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with = "ephemeral_key",
        help = "The key file bank-file account fingerprints are made with \
                [default: $XDG_CONFIG_HOME/quarter/ingest.key or ~/.config/quarter/ingest.key, \
                made on first use, readable by its owner only]"
    )]
    pub key_file: Option<PathBuf>,
    /// Make the fingerprints with a fresh key for this run only: nothing is kept on disk, and bank-file ids change on
    /// every run
    #[arg(long)]
    pub ephemeral_key: bool,
}

impl KeyArgs {
    pub fn key(&self) -> Result<[u8; 32], String> {
        if self.ephemeral_key {
            return random();
        }
        let path = match &self.key_file {
            Some(given) => absolute(given)?,
            None => default_path()?,
        };
        outside_git(&path)?;
        if !path.exists() {
            create(&path)?;
        }
        read(&path)
    }
}

fn default_path() -> Result<PathBuf, String> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = set("XDG_CONFIG_HOME")
        .or_else(|| set("HOME").map(|home| home.join(".config")))
        .ok_or("there is no XDG_CONFIG_HOME or HOME to keep the key in; give --key-file FILE or --ephemeral-key")?;
    Ok(base.join("quarter").join("ingest.key"))
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    std::env::current_dir()
        .map(|dir| dir.join(path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

// A key inside a git work tree is one `git add .` away from being published, so it must be covered by an ignore rule.
fn outside_git(path: &Path) -> Result<(), String> {
    let Some(tree) = path
        .ancestors()
        .skip(1)
        .find(|dir| dir.join(".git").exists())
    else {
        return Ok(());
    };
    let ignored = Command::new("git")
        .arg("-C")
        .arg(tree)
        .args(["check-ignore", "-q", "--"])
        .arg(path)
        .status()
        .is_ok_and(|s| s.success());
    if ignored {
        return Ok(());
    }
    Err(format!(
        "{} is inside the git work tree {}, and no ignore rule covers it; keep the key outside the repository, or \
         add an ignore rule for it, so it is never committed",
        path.display(),
        tree.display()
    ))
}

// The key's folder is made readable by its owner only, and the key is written once, never over an existing file.
fn create(path: &Path) -> Result<(), String> {
    let shown = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(shown)?;
    }
    let key = random()?;
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(mut file) => {
            writeln!(file, "{}", hex::encode(key)).map_err(shown)?;
            file.sync_all().map_err(shown)
        }
        // Another run made it first: read that one.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(shown(e)),
    }
}

// Refused when its group or others can read it, as the receipts key is.
fn read(path: &Path) -> Result<[u8; 32], String> {
    let text = schema::read_private(path).map_err(|e| match e {
        schema::Unreadable::Io(e) => format!("{}: {e}", path.display()),
        schema::Unreadable::Refused(why) => why,
    })?;
    hex::decode(text.trim_end_matches('\n'))
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or_else(|| {
            format!(
                "{} is not a Quarter Ingest key (64 hex digits); move it away to make a new one, which changes \
                 every bank-file id from then on",
                path.display()
            )
        })
}

fn random() -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut key))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(key)
}
