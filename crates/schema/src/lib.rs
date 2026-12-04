// SPDX-License-Identifier: Apache-2.0
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

mod fdx;
mod gate;
mod json;
mod private;
mod stamp;

pub use fdx::{FDX_STATUS, FDX_TRANSACTION, FdxRule};
pub use gate::{
    BOOKS, GATED, LEDGER, account_within, as_read, books_source, cards, gated, holds_account, luhn,
    mask, mask_grouped, record_system,
};
pub use json::json_schema;
pub use private::{Unreadable, read_private};
pub use stamp::{OutOfRange, Parsed, iso, parse_time, parse_utc};

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};
use sha2::Digest;
use time::{Duration, OffsetDateTime};

pub const VERSION: &str = "0.1.0";
pub const MAX_LINKS: usize = 20;
pub const MAX_REFERENCES: usize = 4;
pub const MAX_UTC_OFFSET: i32 = 93_599;
// The integers a JSON number holds exactly, so canonical bytes match RFC 8785.
pub const MAX_MINOR: i64 = (1 << 53) - 1;

macro_rules! named {
    ($name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];
            pub const NAMES: &[&str] = &[$($text),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == name)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let name = String::deserialize(d)?;
                Self::from_name(&name).ok_or_else(|| de::Error::unknown_variant(&name, Self::NAMES))
            }
        }
    };
}

named!(Kind {
    Payment = "payment",
    Refund = "refund",
    Payout = "payout",
    BankLine = "bank_line",
    Invoice = "invoice",
    Bill = "bill",
    BillPayment = "bill_payment",
    Transfer = "transfer",
});

named!(Status {
    Posted = "posted",
    Pending = "pending",
    Void = "void",
});

named!(System {
    Stripe = "stripe",
    Mercury = "mercury",
    Ramp = "ramp",
    Plaid = "plaid",
    Quickbooks = "quickbooks",
    Xero = "xero",
    BankCsv = "bank_csv",
    Other = "other",
});

named!(Rel {
    PayoutOf = "payout_of",
    Contains = "contains",
    Pays = "pays",
    Refunds = "refunds",
    Credits = "credits",
    RecordedAs = "recorded_as",
    Clears = "clears",
    CounterpartyAccount = "counterparty_account",
    Cites = "cites",
});

// A payout's own state at its processor, as the processor names it; only a payout carries one.
named!(PayoutStatus {
    Paid = "paid",
    Failed = "failed",
    Canceled = "canceled",
    InTransit = "in_transit",
    Pending = "pending",
});

named!(Term {
    DeleteOnDisconnect30d = "delete_on_disconnect_30d",
    NoModelTraining = "no_model_training",
    NoPooling = "no_pooling",
});

named!(Reason {
    SourceLate = "source_late",
    SourceStale = "source_stale",
    SourceUnknown = "source_unknown",
});

named!(ReferenceKind {
    Bank = "bank",
    Customer = "customer",
    EndToEnd = "end_to_end",
    Check = "check",
});

pub const TERMS: &[(System, &[Term])] = &[
    // Intuit terms 3.1(e) and 8.2(f).
    (
        System::Quickbooks,
        &[
            Term::DeleteOnDisconnect30d,
            Term::NoModelTraining,
            Term::NoPooling,
        ],
    ),
    // Ramp's platform agreement.
    (System::Ramp, &[Term::NoModelTraining]),
];

// Stripe's currency lists, as Quarter's engine reads them; every other currency has two places.
pub const ZERO_DECIMAL: &[&str] = &[
    "BIF", "CLP", "DJF", "GNF", "JPY", "KMF", "KRW", "MGA", "PYG", "RWF", "UGX", "VND", "VUV",
    "XAF", "XOF", "XPF",
];
pub const THREE_DECIMAL: &[&str] = &["BHD", "JOD", "KWD", "OMR", "TND"];

pub fn places(currency: &str) -> i32 {
    if ZERO_DECIMAL.contains(&currency) {
        0
    } else if THREE_DECIMAL.contains(&currency) {
        3
    } else {
        2
    }
}

pub fn terms(system: System) -> &'static [Term] {
    TERMS
        .iter()
        .find(|(s, _)| *s == system)
        .map_or(&[], |(_, t)| t)
}

macro_rules! text {
    ($name:ident, $what:literal, $check:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl TryFrom<String> for $name {
            type Error = String;

            fn try_from(s: String) -> Result<Self, String> {
                let ok: fn(&str) -> bool = $check;
                if ok(&s) {
                    Ok($name(s))
                } else {
                    Err(format!("{} must be {}", stringify!($name), $what))
                }
            }
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

text!(Id, "1 to 255 printable ASCII characters", |s| (1..=255)
    .contains(&s.len())
    && s.bytes().all(|b| (0x21..=0x7e).contains(&b)));
text!(Currency, "a 3-letter upper-case ISO 4217 code", |s| s.len()
    == 3
    && s.bytes().all(|b| b.is_ascii_uppercase()));
text!(Sha256, "64 lower-case hex characters", |s| s.len() == 64
    && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
// One spelling per instant, so equal times hash equal.
text!(
    Timestamp,
    "a UTC time as YYYY-MM-DDTHH:MM:SS.ffffffZ",
    |s| parse_utc(s).and_then(|t| iso(t).ok()).as_deref() == Some(s)
);

// A calendar day as YYYY-MM-DD, a real date on the proleptic Gregorian calendar. A payout's
// expected arrival is a day, not an instant, so it is kept as the date the source gives.
text!(Day, "a date as YYYY-MM-DD", is_day);

fn is_day(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    match (
        s[..4].parse::<i32>(),
        s[5..7].parse::<u8>(),
        s[8..].parse::<u8>(),
    ) {
        (Ok(year), Ok(month), Ok(day)) => time::Month::try_from(month)
            .ok()
            .and_then(|mon| time::Date::from_calendar_date(year, mon, day).ok())
            .is_some(),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Record(Kind),
    Account,
}

impl Target {
    pub fn as_str(self) -> &'static str {
        match self {
            Target::Record(k) => k.as_str(),
            Target::Account => "account",
        }
    }
}

impl Serialize for Target {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Target {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        match Kind::from_name(&name) {
            Some(k) => Ok(Target::Record(k)),
            None if name == Target::Account.as_str() => Ok(Target::Account),
            None => Err(de::Error::custom(format!(
                "link kind must be a record kind or account, not {name}"
            ))),
        }
    }
}

impl Rel {
    pub fn of(from: Kind, to: Target) -> Rel {
        use Kind::{BankLine, Bill, BillPayment, Invoice, Payment, Payout, Refund};
        let Target::Record(to) = to else {
            return Rel::CounterpartyAccount;
        };
        match (from, to) {
            (BankLine, Payout | Payment | Invoice) => Rel::Clears,
            (Payment | BillPayment | Refund, Payout) => Rel::PayoutOf,
            (Payout, Payment | BillPayment | Refund) => Rel::Contains,
            (Payment | BillPayment, Invoice | Bill) => Rel::Pays,
            (Refund, Payment | BillPayment) => Rel::Refunds,
            (Refund, Invoice) => Rel::Credits,
            (Payment | BillPayment, Payment | BillPayment) | (Refund, Refund) => Rel::RecordedAs,
            _ => Rel::Cites,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub system: System,
    pub account: Id,
    pub id: Id,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Money {
    pub minor: i64,
    pub currency: Currency,
}

// Ids and hashes only: a name travels as its SHA-256, never as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counterparty {
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<Id>,
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_sha256: Option<Sha256>,
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email_sha256: Option<Sha256>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub rel: Rel,
    pub kind: Target,
    pub account: Id,
    pub id: Id,
}

// A reference the source gave the record: the bank's or the customer's reference, an end-to-end id or a check
// number. An id, never free text, so it stays inside the ids-and-hashes rule above.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub kind: ReferenceKind,
    pub id: Id,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    pub kind: Kind,
    pub source: Source,
    pub occurred_at: Timestamp,
    // Seconds east of UTC the source gave the time in, which fixes its local day; absent for UTC.
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utc_offset: Option<i32>,
    pub status: Status,
    pub amount: Money,
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterparty: Option<Counterparty>,
    #[serde(default, deserialize_with = "listed")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(default, deserialize_with = "referenced")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Reference>,
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo_sha256: Option<Sha256>,
    // A payout's status at its processor, and the day it is expected to arrive; payouts only.
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payout_status: Option<PayoutStatus>,
    #[serde(default, deserialize_with = "present")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_arrival: Option<Day>,
}

impl Body {
    pub fn version_hash(&self) -> String {
        sha256_hex(&canonical(self))
    }

    fn check(&self) -> Result<(), String> {
        if self.links.len() > MAX_LINKS {
            return Err(format!("a record has at most {MAX_LINKS} links"));
        }
        if self.references.len() > MAX_REFERENCES {
            return Err(format!("a record has at most {MAX_REFERENCES} references"));
        }
        if self
            .utc_offset
            .is_some_and(|o| o == 0 || o.abs() > MAX_UTC_OFFSET)
        {
            return Err(format!(
                "utc_offset is 1 to {MAX_UTC_OFFSET} seconds either side of UTC, or absent"
            ));
        }
        if !(-MAX_MINOR..=MAX_MINOR).contains(&self.amount.minor) {
            return Err(format!(
                "amount.minor is at most {MAX_MINOR} either side of zero"
            ));
        }
        for l in &self.links {
            let rel = Rel::of(self.kind, l.kind);
            if l.rel != rel {
                return Err(format!(
                    "a {} citing a {} is {}, not {}",
                    self.kind.as_str(),
                    l.kind.as_str(),
                    rel.as_str(),
                    l.rel.as_str()
                ));
            }
        }
        if self.kind != Kind::Payout
            && (self.payout_status.is_some() || self.expected_arrival.is_some())
        {
            return Err(format!(
                "only a payout carries payout_status or expected_arrival, not a {}",
                self.kind.as_str()
            ));
        }
        if self.counterparty.as_ref().is_some_and(|c| {
            c.external_id.is_none() && c.name_sha256.is_none() && c.email_sha256.is_none()
        }) {
            return Err("a counterparty names at least one id or hash".into());
        }
        Ok(())
    }
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// One spelling per body, so a producer hashing what it wrote gets the reader's hash.
fn listed<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Link>, D::Error> {
    let links = Vec::deserialize(d)?;
    if links.is_empty() {
        return Err(de::Error::custom(
            "links is absent or holds at least one link",
        ));
    }
    Ok(links)
}

fn referenced<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Reference>, D::Error> {
    let references = Vec::deserialize(d)?;
    if references.is_empty() {
        return Err(de::Error::custom(
            "references is absent or holds at least one reference",
        ));
    }
    Ok(references)
}

// Fresh within the interval, late within twice it, stale beyond or never pushed, unknown without contract.
// Unknown must stay lowest so the max of several is never unknown while one is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Unknown,
    Fresh,
    Late,
    Stale,
}

impl State {
    pub fn at(every: Option<i64>, last: Option<OffsetDateTime>, now: OffsetDateTime) -> State {
        let Some(every) = every else {
            return State::Unknown;
        };
        let Some(last) = last else {
            return State::Stale;
        };
        let age = now - last;
        if age <= Duration::seconds(every) {
            State::Fresh
        } else if age <= Duration::seconds(every.saturating_mul(2)) {
            State::Late
        } else {
            State::Stale
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::Unknown => "unknown",
            State::Fresh => "fresh",
            State::Late => "late",
            State::Stale => "stale",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Coverage {
    // A struct variant, so a stray field next to the tag is refused.
    Complete {},
    Capped { cap: u32 },
    Stale { reason: Reason },
}

impl Coverage {
    pub fn of(state: State) -> Coverage {
        match state {
            State::Fresh => Coverage::Complete {},
            State::Late => Coverage::Stale {
                reason: Reason::SourceLate,
            },
            State::Stale => Coverage::Stale {
                reason: Reason::SourceStale,
            },
            State::Unknown => Coverage::Stale {
                reason: Reason::SourceUnknown,
            },
        }
    }
}

// The hash and the terms are written from the body, so a record can never carry stale ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub struct Record {
    body: Body,
    version_hash: Sha256,
    pub as_of: Timestamp,
    pub coverage: Coverage,
    terms: &'static [Term],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    body: Body,
    version_hash: Sha256,
    as_of: Timestamp,
    coverage: Coverage,
    terms: Vec<Term>,
}

impl TryFrom<Wire> for Record {
    type Error = String;

    fn try_from(w: Wire) -> Result<Record, String> {
        let r = Record::new(w.body, w.as_of, w.coverage)?;
        if w.version_hash != r.version_hash {
            return Err("version_hash is not the hash of the body".into());
        }
        if w.terms != r.terms {
            return Err(format!(
                "terms must be the {} system's: {:?}",
                r.body.source.system.as_str(),
                r.terms
            ));
        }
        Ok(r)
    }
}

// The fields records::validate writes; any other would be dropped, so it is refused.
const GRAPH_FIELDS: &[&str] = &[
    "type",
    "external_id",
    "occurred_at",
    "utc_offset",
    "amount_minor",
    "currency",
    "status",
    "counterparty",
    "refs",
    "references",
    "memo_sha256",
    "payout_status",
    "expected_arrival",
];

const REF_FIELDS: &[&str] = &["type", "external_id", "source"];

pub struct Origin<'a> {
    pub source: &'a str,
    pub system: Option<&'a str>,
    pub state: State,
    pub as_of: &'a str,
}

impl Record {
    pub fn new(body: Body, as_of: Timestamp, coverage: Coverage) -> Result<Record, String> {
        body.check()?;
        Ok(Record {
            version_hash: Sha256(body.version_hash()),
            terms: terms(body.source.system),
            body,
            as_of,
            coverage,
        })
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    pub fn version_hash(&self) -> &str {
        self.version_hash.as_str()
    }

    pub fn terms(&self) -> &'static [Term] {
        self.terms
    }

    pub fn canonical(&self) -> Vec<u8> {
        canonical(self)
    }

    // A record body as records::validate writes it and the store keeps it, before any answer masks it.
    pub fn from_graph(
        body: &Map<String, Value>,
        origin: &Origin<'_>,
    ) -> serde_json::Result<Record> {
        if let Some(k) = body.keys().find(|k| !GRAPH_FIELDS.contains(&k.as_str())) {
            return Err(de::Error::custom(format!("unknown graph record field {k}")));
        }
        let field = |name: &str| body.get(name).unwrap_or(&Value::Null);
        // A source named for a books system is that system whatever its contract says, as the gate reads it.
        let system = Some(origin.source)
            .filter(|s| gated(s) && System::from_name(s).is_some())
            .or(origin.system)
            .unwrap_or("other");
        let system = System::from_name(system)
            .ok_or_else(|| de::Error::unknown_variant(system, System::NAMES))?;
        let account = Id::try_from(origin.source.to_owned()).map_err(de::Error::custom)?;
        let kind = Kind::deserialize(field("type"))?;
        let links = match body.get("refs") {
            None => Vec::new(),
            Some(Value::Array(refs)) => refs
                .iter()
                .map(|r| link(kind, &account, r))
                .collect::<serde_json::Result<_>>()?,
            Some(_) => return Err(de::Error::custom("graph refs must be a list")),
        };
        let counterparty = body
            .get("counterparty")
            .map(|cp| {
                let mut cp = cp.clone();
                if let Some(c) = cp.as_object_mut()
                    && let Some(name) = c.remove("name")
                {
                    let hashed = match name {
                        Value::String(n) => sha256_hex(n.as_bytes()).into(),
                        other => other,
                    };
                    c.insert("name_sha256".into(), hashed);
                }
                Counterparty::deserialize(cp)
            })
            .transpose()?;
        let body = Body {
            kind,
            source: Source {
                system,
                account,
                id: Id::deserialize(field("external_id"))?,
            },
            occurred_at: Timestamp::deserialize(field("occurred_at"))?,
            utc_offset: body.get("utc_offset").map(i32::deserialize).transpose()?,
            status: Status::deserialize(field("status"))?,
            amount: Money {
                minor: i64::deserialize(field("amount_minor"))?,
                currency: Currency::deserialize(field("currency"))?,
            },
            counterparty,
            links,
            references: body
                .get("references")
                .map(referenced)
                .transpose()?
                .unwrap_or_default(),
            memo_sha256: body
                .get("memo_sha256")
                .map(Sha256::deserialize)
                .transpose()?,
            payout_status: body
                .get("payout_status")
                .map(PayoutStatus::deserialize)
                .transpose()?,
            expected_arrival: body
                .get("expected_arrival")
                .map(Day::deserialize)
                .transpose()?,
        };
        let as_of = Timestamp::try_from(origin.as_of.to_owned()).map_err(de::Error::custom)?;
        Record::new(body, as_of, Coverage::of(origin.state)).map_err(de::Error::custom)
    }
}

fn link(from: Kind, account: &Id, r: &Value) -> serde_json::Result<Link> {
    let r = r
        .as_object()
        .ok_or_else(|| de::Error::custom("a graph ref must be an object"))?;
    if let Some(k) = r.keys().find(|k| !REF_FIELDS.contains(&k.as_str())) {
        return Err(de::Error::custom(format!("unknown graph ref field {k}")));
    }
    let kind = Target::deserialize(r.get("type").unwrap_or(&Value::Null))?;
    Ok(Link {
        rel: Rel::of(from, kind),
        kind,
        account: r
            .get("source")
            .map_or_else(|| Ok(account.clone()), Id::deserialize)?,
        id: Id::deserialize(r.get("external_id").unwrap_or(&Value::Null))?,
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(bytes))
}

// RFC 8785 for what the schema holds: serde_json's Map is a BTreeMap, so keys come out sorted.
fn canonical(v: &impl Serialize) -> Vec<u8> {
    let v = serde_json::to_value(v).expect("schema types serialize to JSON");
    serde_json::to_vec(&v).expect("a Value serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_sorts_keys_and_drops_whitespace() {
        let v: Value =
            serde_json::from_str(r#"{ "b": [1, {"z": null, "a": true}], "a": "x\n\"y" }"#).unwrap();
        assert_eq!(
            canonical(&v),
            br#"{"a":"x\n\"y","b":[1,{"a":true,"z":null}]}"#
        );
    }

    #[test]
    fn rel_follows_the_ontology_reading_of_refs() {
        use Kind::*;
        let r = |a, b| Rel::of(a, Target::Record(b));
        assert_eq!(r(Payment, Payout), Rel::PayoutOf);
        assert_eq!(r(Payout, Refund), Rel::Contains);
        assert_eq!(r(BillPayment, Bill), Rel::Pays);
        assert_eq!(r(Refund, Payment), Rel::Refunds);
        assert_eq!(r(Refund, Invoice), Rel::Credits);
        assert_eq!(r(Payment, Payment), Rel::RecordedAs);
        assert_eq!(r(BankLine, Payout), Rel::Clears);
        assert_eq!(r(BankLine, Bill), Rel::Cites);
        assert_eq!(r(Transfer, Invoice), Rel::Cites);
        assert_eq!(r(Invoice, Payment), Rel::Cites);
        assert_eq!(Rel::of(Payment, Target::Account), Rel::CounterpartyAccount);
    }
}
