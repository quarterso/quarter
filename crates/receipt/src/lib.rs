// SPDX-License-Identifier: Apache-2.0
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

mod log;
mod merkle;

pub use log::{Inclusion, Log, Proof};

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::str::FromStr;

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use schema::{Id, MAX_MINOR, Sha256, Timestamp, mask};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};
use sha2::Digest;

const MAX_INPUTS: usize = 100_000;
// Error text is masked, so the limit is written where no six digits run together.
const _: () = assert!(MAX_MINOR == (1 << 53) - 1);
// Each signed message names what it is, so a log head can never pass as a statement.
const STATEMENT: &[u8] = b"open-finance-receipt/1 statement\n";
const HEAD: &[u8] = b"open-finance-receipt/1 log head\n";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("the signature does not verify under the receipt's key")]
    Signature,
    #[error("the receipt is not signed by the expected key")]
    WrongKey,
    #[error("{0}")]
    Log(String),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hex<const N: usize>(pub [u8; N]);

impl<const N: usize> std::fmt::Display for Hex<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

// Lower case only, so each value has one spelling and one receipt hash.
impl<const N: usize> FromStr for Hex<N> {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        let mut out = [0; N];
        if s.bytes().any(|b| b.is_ascii_uppercase()) || hex::decode_to_slice(s, &mut out).is_err() {
            return Err(Error::Invalid(format!(
                "expected {} lower-case hex characters",
                2 * N
            )));
        }
        Ok(Hex(out))
    }
}

impl<const N: usize> Serialize for Hex<N> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(self.0))
    }
}

impl<'de, const N: usize> Deserialize<'de> for Hex<N> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub check: Id,
    #[serde(deserialize_with = "sorted")]
    inputs: Vec<Sha256>,
    pub result_sha256: Sha256,
    pub engine: Id,
    pub issued_at: Timestamp,
}

// A planted link, device or pipe is refused before it is read, waited on or written through.
fn open(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    let file = options
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    Ok(file)
}

fn read(file: &mut File, cap: usize, what: impl FnOnce() -> String) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err(Error::Invalid(format!("{} is over its size limit", what())));
    }
    Ok(bytes)
}

pub fn read_file(path: &Path, cap: usize) -> Result<Vec<u8>> {
    read(&mut open(path, OpenOptions::new().read(true))?, cap, || {
        path.display().to_string()
    })
}

fn sorted<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<Sha256>, D::Error> {
    cited(Vec::deserialize(d)?).map_err(de::Error::custom)
}

// A set of version hashes has one order, so the same inputs always sign the same bytes.
fn cited(inputs: Vec<Sha256>) -> std::result::Result<Vec<Sha256>, String> {
    bounded(&inputs)?;
    if inputs.windows(2).any(|w| w[0].as_str() >= w[1].as_str()) {
        return Err("inputs are version hashes in ascending order, each once".into());
    }
    Ok(inputs)
}

fn bounded(inputs: &[Sha256]) -> std::result::Result<(), String> {
    if inputs.len() > MAX_INPUTS {
        return Err(format!(
            "a statement cites at most {}k inputs",
            MAX_INPUTS / 1000
        ));
    }
    Ok(())
}

impl Statement {
    pub fn new(
        check: Id,
        inputs: impl IntoIterator<Item = Sha256>,
        result: &Value,
        engine: Id,
        issued_at: Timestamp,
    ) -> Result<Statement> {
        // Signed bytes cannot be masked later, so a long digit run never enters them.
        if [&check, &engine]
            .iter()
            .any(|id| mask(id.as_str()) != id.as_str())
        {
            return Err(Error::Invalid(
                "a check or engine name holds no run of six or more digits".into(),
            ));
        }
        let mut inputs: Vec<Sha256> = inputs.into_iter().collect();
        inputs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        inputs.dedup();
        bounded(&inputs).map_err(Error::Invalid)?;
        Ok(Statement {
            check,
            inputs,
            result_sha256: result_sha256(result)?,
            engine,
            issued_at,
        })
    }

    pub fn inputs(&self) -> &[Sha256] {
        &self.inputs
    }

    pub fn day(&self) -> &str {
        &self.issued_at.as_str()[..10]
    }
}

pub fn result_sha256(result: &Value) -> Result<Sha256> {
    exact(result)?;
    Ok(Sha256::try_from(hex::encode(digest(&canonical(result)))).expect("a SHA-256 in hex"))
}

// What RFC 8785 writes the same in every implementation: integers a double holds exactly, ASCII keys.
fn exact(v: &Value) -> Result<()> {
    match v {
        Value::Number(n)
            if n.as_i64()
                .is_none_or(|n| !(-MAX_MINOR..=MAX_MINOR).contains(&n)) =>
        {
            Err(Error::Invalid(
                "result numbers are integers from -(2^53 - 1) to 2^53 - 1, \
                 with no fraction, exponent or minus zero"
                    .into(),
            ))
        }
        Value::Array(items) => items.iter().try_for_each(exact),
        Value::Object(fields) => {
            if fields.keys().any(|k| !k.is_ascii()) {
                return Err(Error::Invalid("result keys are ASCII".into()));
            }
            fields.values().try_for_each(exact)
        }
        _ => Ok(()),
    }
}

// RFC 8785 takes I-JSON, so a key given twice is refused rather than read one way.
pub struct Strict(pub Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(Strict(Value::Null))
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Strict;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, v: bool) -> std::result::Result<Strict, E> {
        Ok(Strict(v.into()))
    }

    fn visit_i64<E>(self, v: i64) -> std::result::Result<Strict, E> {
        Ok(Strict(v.into()))
    }

    fn visit_u64<E>(self, v: u64) -> std::result::Result<Strict, E> {
        Ok(Strict(v.into()))
    }

    fn visit_f64<E>(self, v: f64) -> std::result::Result<Strict, E> {
        Ok(Strict(v.into()))
    }

    fn visit_str<E>(self, v: &str) -> std::result::Result<Strict, E> {
        Ok(Strict(v.into()))
    }

    fn visit_unit<E>(self) -> std::result::Result<Strict, E> {
        Ok(Strict(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Strict, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Strict(items.into()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Strict, A::Error> {
        let mut fields = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            let Strict(v) = map.next_value()?;
            if fields.insert(k, v).is_some() {
                return Err(de::Error::custom("a key appears twice"));
            }
        }
        Ok(Strict(fields.into()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub statement: Statement,
    pub key: Hex<32>,
    pub signature: Hex<64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<Proof>,
}

#[derive(Serialize)]
struct Signed<'a> {
    statement: &'a Statement,
    key: &'a Hex<32>,
    signature: &'a Hex<64>,
}

impl Receipt {
    // What the log holds: the signed receipt, without the proof that is added after it.
    pub fn sha256(&self) -> [u8; 32] {
        digest(&canonical(&Signed {
            statement: &self.statement,
            key: &self.key,
            signature: &self.signature,
        }))
    }

    pub fn canonical(&self) -> Vec<u8> {
        canonical(self)
    }

    pub fn verify(&self, pinned: Option<&Hex<32>>, log: Option<&Log>) -> Result<Option<Inclusion>> {
        if pinned.is_some_and(|k| *k != self.key) {
            return Err(Error::WrongKey);
        }
        if !verifies(&self.key, STATEMENT, &self.statement, &self.signature) {
            return Err(Error::Signature);
        }
        let hash = self.sha256();
        let proved = self
            .log
            .as_ref()
            .map(|p| p.check(self.statement.day(), &self.key, hash))
            .transpose()?;
        log.map(|l| l.check(self, hash, proved)).transpose()
    }
}

pub struct Signer(SigningKey);

impl Signer {
    pub fn generate(path: &Path) -> Result<Signer> {
        let key = SigningKey::from_bytes(&rand::random());
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        writeln!(file, "{}", Hex(key.to_bytes()))?;
        file.sync_all()?;
        Ok(Signer(key))
    }

    pub fn open(path: &Path) -> Result<Signer> {
        // Whoever can write the seed or point a link at another can sign under the published key.
        if open(path, OpenOptions::new().read(true))?
            .metadata()?
            .permissions()
            .mode()
            & 0o022
            != 0
        {
            return Err(Error::Invalid(format!(
                "{} is writable by group or others; chmod 600 it",
                path.display()
            )));
        }
        let text = schema::read_private(path).map_err(|e| match e {
            schema::Unreadable::Io(e) => Error::Io(e),
            schema::Unreadable::Refused(m) => Error::Invalid(m),
        })?;
        let seed: Hex<32> = text.trim_end_matches('\n').parse()?;
        Ok(Signer(SigningKey::from_bytes(&seed.0)))
    }

    pub fn from_seed(seed: [u8; 32]) -> Signer {
        Signer(SigningKey::from_bytes(&seed))
    }

    pub fn key(&self) -> Hex<32> {
        Hex(self.0.verifying_key().to_bytes())
    }

    pub fn sign(&self, statement: Statement) -> Receipt {
        Receipt {
            signature: self.signature(STATEMENT, &statement),
            key: self.key(),
            statement,
            log: None,
        }
    }

    fn signature(&self, domain: &[u8], body: &impl Serialize) -> Hex<64> {
        Hex(self.0.sign(&[domain, &canonical(body)].concat()).to_bytes())
    }
}

fn verifies(key: &Hex<32>, domain: &[u8], body: &impl Serialize, signature: &Hex<64>) -> bool {
    VerifyingKey::from_bytes(&key.0).is_ok_and(|k| {
        k.verify_strict(
            &[domain, &canonical(body)].concat(),
            &Signature::from_bytes(&signature.0),
        )
        .is_ok()
    })
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    sha2::Sha256::digest(bytes).into()
}

// RFC 8785 for receipts: serde_json's Map is a BTreeMap, so keys come out sorted.
fn canonical(v: &impl Serialize) -> Vec<u8> {
    let v = serde_json::to_value(v).expect("receipt types serialize to JSON");
    serde_json::to_vec(&v).expect("a Value serializes")
}
