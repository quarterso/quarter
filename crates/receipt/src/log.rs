// SPDX-License-Identifier: Apache-2.0
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use schema::Timestamp;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{Error, HEAD, Hex, Receipt, Result, Signer, canonical, merkle, open, read, verifies};

// 64 hex characters and a newline, so a cut or edited entry shows by length alone.
const ENTRY: usize = 65;
const MAX_ENTRIES: usize = 1 << 20;
const MAX_HEAD: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub index: u64,
    pub size: u64,
    pub path: Vec<Hex<32>>,
    pub head_signature: Hex<64>,
}

#[derive(Serialize)]
struct Tree<'a> {
    day: &'a str,
    root: Hex<32>,
    size: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    size: u64,
    root: Hex<32>,
    signature: Hex<64>,
}

pub struct Inclusion {
    pub index: u64,
    pub size: u64,
    pub root: Hex<32>,
}

impl Proof {
    pub(crate) fn check(&self, day: &str, key: &Hex<32>, hash: [u8; 32]) -> Result<[u8; 32]> {
        let root =
            merkle::root_from_path(self.index, self.size, &hash, self.path.iter().map(|h| &h.0))
                .ok_or_else(|| Error::Log("the inclusion proof fits no tree of its size".into()))?;
        let tree = Tree {
            day,
            root: Hex(root),
            size: self.size,
        };
        if !verifies(key, HEAD, &tree, &self.head_signature) {
            return Err(Error::Log(
                "the inclusion proof's head signature does not verify".into(),
            ));
        }
        Ok(root)
    }
}

pub struct Log {
    dir: PathBuf,
}

fn moved_on(later: &str, day: &str) -> Error {
    Error::Log(format!(
        "the log has moved on to {later}, so {day} takes no more receipts"
    ))
}

impl Log {
    pub fn new(dir: impl Into<PathBuf>) -> Log {
        Log { dir: dir.into() }
    }

    fn file(&self, day: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{day}.{ext}"))
    }

    fn head(&self, day: &str) -> Result<Option<Head>> {
        let mut file = match open(&self.file(day, "head"), OpenOptions::new().read(true)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        serde_json::from_slice(&read(&mut file, MAX_HEAD, || {
            format!("the head for {day}")
        })?)
        .map(Some)
        .map_err(|_| Error::Log(format!("the head for {day} is not a log head")))
    }

    fn leaves(file: &mut File, day: &str) -> Result<Vec<u8>> {
        read(file, (MAX_ENTRIES + 1) * ENTRY, || {
            format!("the log for {day}")
        })
    }

    // Up to one entry past the head is an append cut off before signing; the next append drops it.
    fn entries(
        day: &str,
        bytes: &[u8],
        head: Option<&Head>,
        key: &Hex<32>,
    ) -> Result<Vec<[u8; 32]>> {
        let size = head.map_or(0, |h| h.size);
        let signed = usize::try_from(size)
            .ok()
            .and_then(|n| n.checked_mul(ENTRY))
            .filter(|n| *n <= bytes.len())
            .ok_or_else(|| {
                Error::Log(format!(
                    "the log for {day} holds fewer entries than its head signs"
                ))
            })?;
        if bytes.len() - signed > ENTRY {
            return Err(Error::Log(format!(
                "the log for {day} holds entries its head does not sign"
            )));
        }
        let leaves = bytes[..signed]
            .chunks(ENTRY)
            .enumerate()
            .map(|(i, e)| {
                e.strip_suffix(b"\n")
                    .and_then(|h| std::str::from_utf8(h).ok()?.parse::<Hex<32>>().ok())
                    .map(|h| h.0)
                    .ok_or_else(|| {
                        Error::Log(format!(
                            "entry {i} of the log for {day} is not a receipt hash"
                        ))
                    })
            })
            .collect::<Result<Vec<_>>>()?;
        let Some(head) = head else {
            return Ok(leaves);
        };
        let tree = Tree {
            day,
            root: head.root,
            size: head.size,
        };
        if Hex(merkle::root(&leaves)) != head.root || !verifies(key, HEAD, &tree, &head.signature) {
            return Err(Error::Log(format!(
                "the log for {day} does not match its signed head"
            )));
        }
        Ok(leaves)
    }

    // Only a file named for a real day closes the days before it.
    fn closed(&self, day: &str) -> Result<()> {
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name();
            if let Some(later) = name
                .to_str()
                .and_then(|n| n.strip_suffix(".leaves"))
                .filter(|d| *d > day)
                .filter(|d| Timestamp::try_from(format!("{d}T00:00:00.000000Z")).is_ok())
            {
                return Err(moved_on(later, day));
            }
        }
        Ok(())
    }

    // Idempotent: a receipt already in the log gets its proof at the current head.
    pub fn append(&self, signer: &Signer, receipt: &Receipt) -> Result<Proof> {
        let key = signer.key();
        if receipt.key != key {
            return Err(Error::WrongKey);
        }
        let day = receipt.statement.day();
        let today =
            schema::iso(OffsetDateTime::now_utc()).map_err(|e| Error::Log(e.to_string()))?;
        if day > &today[..10] {
            return Err(Error::Log(format!(
                "a receipt issued on {day} is from a day still to come"
            )));
        }
        fs::create_dir_all(&self.dir)?;
        let path = self.file(day, "leaves");
        let mut options = OpenOptions::new();
        options.read(true).append(true);
        let (mut file, created) = match open(&path, &mut options) {
            Ok(file) => (file, false),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                self.closed(day)?;
                (open(&path, options.create(true))?, true)
            }
            Err(e) => return Err(e.into()),
        };
        file.lock()?;
        let bytes = Self::leaves(&mut file, day)?;
        let head = self.head(day)?;
        let mut leaves = Self::entries(day, &bytes, head.as_ref(), &key)?;
        let kept = (leaves.len() * ENTRY) as u64;
        if bytes.len() as u64 > kept {
            file.set_len(kept)?;
        }
        let hash = receipt.sha256();
        let (index, head) =
            if let (Some(index), Some(head)) = (leaves.iter().position(|h| *h == hash), head) {
                (index, head)
            } else {
                if !created {
                    self.closed(day)?;
                }
                let head = self.add(signer, &mut file, day, &mut leaves, hash)?;
                (leaves.len() - 1, head)
            };
        Ok(Proof {
            index: index as u64,
            size: head.size,
            path: merkle::path(index, &leaves).into_iter().map(Hex).collect(),
            head_signature: head.signature,
        })
    }

    fn add(
        &self,
        signer: &Signer,
        file: &mut File,
        day: &str,
        leaves: &mut Vec<[u8; 32]>,
        hash: [u8; 32],
    ) -> Result<Head> {
        if leaves.len() >= MAX_ENTRIES {
            return Err(Error::Log(format!("the log for {day} is full")));
        }
        file.write_all(format!("{}\n", Hex(hash)).as_bytes())?;
        file.sync_all()?;
        leaves.push(hash);
        let tree = Tree {
            day,
            root: Hex(merkle::root(leaves)),
            size: leaves.len() as u64,
        };
        let head = Head {
            size: tree.size,
            root: tree.root,
            signature: signer.signature(HEAD, &tree),
        };
        let staged = self.dir.join(format!(".{day}.head"));
        if let Err(e) = fs::remove_file(&staged)
            && e.kind() != ErrorKind::NotFound
        {
            return Err(e.into());
        }
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        out.write_all(&canonical(&head))?;
        out.sync_all()?;
        fs::rename(staged, self.file(day, "head"))?;
        Ok(head)
    }

    pub(crate) fn check(
        &self,
        receipt: &Receipt,
        hash: [u8; 32],
        proved: Option<[u8; 32]>,
    ) -> Result<Inclusion> {
        let day = receipt.statement.day();
        let mut file = match open(&self.file(day, "leaves"), OpenOptions::new().read(true)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(Error::Log(format!("the log holds no receipts for {day}")));
            }
            Err(e) => return Err(e.into()),
        };
        // An append writes its entry before its head, so the pair is read under its lock.
        file.lock_shared()?;
        let bytes = Self::leaves(&mut file, day)?;
        let head = self.head(day)?;
        let leaves = Self::entries(day, &bytes, head.as_ref(), &receipt.key)?;
        let index = leaves
            .iter()
            .position(|h| *h == hash)
            .ok_or_else(|| Error::Log(format!("the receipt is not in the log for {day}")))?;
        if let (Some(p), Some(root)) = (&receipt.log, proved) {
            let then = usize::try_from(p.size).ok().and_then(|n| leaves.get(..n));
            if p.index != index as u64 || then.is_none_or(|t| merkle::root(t) != root) {
                return Err(Error::Log(format!(
                    "the log for {day} is not the log the receipt's proof was signed over"
                )));
            }
        }
        let head = head.expect("a log with entries has a head");
        Ok(Inclusion {
            index: index as u64,
            size: head.size,
            root: head.root,
        })
    }
}
