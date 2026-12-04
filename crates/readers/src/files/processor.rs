// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use jiff::tz::TimeZone;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime, UtcOffset};

use super::iso_currency;
use crate::csv::{self, Line, MAX_FILE_BYTES};
use crate::{Error, places, stripe};

// Each time column under its UTC name, then the name Stripe gives it in the report's own time zone.
const CREATED: [&str; 2] = ["created_utc", "created"];
const EFFECTIVE: [&str; 2] = [
    "automatic_payout_effective_at_utc",
    "automatic_payout_effective_at",
];
const AVAILABLE: [&str; 2] = ["available_on_utc", "available_on"];
const PAID: [&str; 2] = ["effective_at_utc", "effective_at"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    PayoutReconciliation,
    BalanceChange,
    Payouts,
}

impl Report {
    pub fn name(self) -> &'static str {
        match self {
            Report::PayoutReconciliation => "Stripe payout reconciliation",
            Report::BalanceChange => "Stripe balance change",
            Report::Payouts => "Stripe payouts",
        }
    }

    // Where the Stripe Dashboard downloads the report.
    fn found(self) -> &'static str {
        match self {
            Report::PayoutReconciliation => "Reports, then Payout reconciliation",
            Report::BalanceChange => {
                "Reports, then Balance, in the Balance change from activity section"
            }
            Report::Payouts => "Reports, then Balance, in the Payouts section",
        }
    }

    // The layouts whose columns the header holds, the one read first; an activity export can hold both.
    fn of(heads: &[String], rows: &[&(usize, Vec<String>)]) -> Vec<Report> {
        let at = |name: &str| heads.iter().position(|h| h == name);
        let has = |name: &str| at(name).is_some();
        let either = |names: [&str; 2]| names.iter().any(|n| has(n));
        if has("payout_id") && either(PAID) {
            return vec![Report::Payouts];
        }
        let recon = either(EFFECTIVE);
        let change = has("balance_transaction_id") && has("reporting_category");
        let (category, payout) = (at("reporting_category"), at("automatic_payout_id"));
        // Payout rows, or rows no payout has taken yet, are the balance's activity.
        let activity = || {
            either(AVAILABLE)
                && rows.iter().any(|(_, row)| {
                    category.is_some_and(|i| cell(row, i) == "payout")
                        || payout.is_none_or(|i| cell(row, i).is_empty())
                })
        };
        let (r, b) = (Report::PayoutReconciliation, Report::BalanceChange);
        match (recon, change) {
            (true, true) if activity() => vec![b, r],
            (true, true) => vec![r, b],
            (true, false) => vec![r],
            (false, true) => vec![b],
            (false, false) => Vec::new(),
        }
    }
}

pub struct Read {
    pub report: Report,
    // The zone the file's times were read in.
    pub zone: String,
    // What this file cannot prove, each with the column or report that would.
    pub not_proved: Vec<Value>,
    // The other layout whose columns the header also holds, when there is one.
    pub also_fits: Option<Report>,
    pub lines: Vec<Line>,
    pub skipped: usize,
    // Rows of a category read as an adjustment to the balance, by category.
    pub adjustments: BTreeMap<String, usize>,
    // Fees charged and fee credits, each as the records carry them, by currency.
    pub fees: BTreeMap<String, i64>,
    pub fee_credits: BTreeMap<String, i64>,
}

// A time column, its UTC twin when the header also holds it, and whether the column itself is in UTC.
#[derive(Clone, Copy)]
struct Time {
    at: usize,
    utc: bool,
    twin: Option<usize>,
}

struct Columns {
    txn: usize,
    created: Time,
    currency: usize,
    gross: usize,
    fee: usize,
    net: usize,
    category: usize,
    // Absent, a row is keyed by its balance_transaction_id.
    source: Option<usize>,
    charge: Option<usize>,
    payout: Option<usize>,
    // The payout's date: its effective date in reconciliation and payouts, the payout row's available date in balance change.
    paid_on: Option<Time>,
    status: Option<usize>,
    // The day Stripe expects the payout to arrive, when the report carries it.
    arrival: Option<usize>,
    customer: Option<usize>,
    name: Option<usize>,
    email: Option<usize>,
    facing_amount: Option<usize>,
    facing_currency: Option<usize>,
}

impl Columns {
    fn new(
        heads: &[String],
        report: Report,
        refuse: impl Fn(String) -> Error,
    ) -> Result<Self, Error> {
        let find = |name: &str| {
            let mut hits = (0..heads.len()).filter(|&i| heads[i] == name);
            match (hits.next(), hits.next()) {
                (Some(_), Some(_)) => Err(refuse(format!("the header names {name} twice"))),
                (i, _) => Ok(i),
            }
        };
        let lacks = |name: &str| {
            refuse(format!(
                "it has no {name} column; in the Stripe Dashboard open {}, click Download, \
                 choose Itemized, keep the {name} column and download it again",
                report.found()
            ))
        };
        let need = |name: &str| find(name)?.ok_or_else(|| lacks(name));
        let time = |[utc, local]: [&str; 2]| -> Result<Option<Time>, Error> {
            Ok(match (find(utc)?, find(local)?) {
                (Some(at), twin) => Some(Time {
                    at,
                    utc: true,
                    twin,
                }),
                (None, Some(at)) => Some(Time {
                    at,
                    utc: false,
                    twin: None,
                }),
                (None, None) => None,
            })
        };
        let need_time = |names: [&str; 2]| time(names)?.ok_or_else(|| lacks(names[1]));
        let (created, source, payout, paid_on) = match report {
            Report::PayoutReconciliation => (
                need_time(CREATED)?,
                find("source_id")?,
                Some(need("automatic_payout_id")?),
                Some(need_time(EFFECTIVE)?),
            ),
            Report::BalanceChange => (
                need_time(CREATED)?,
                find("source_id")?,
                find("automatic_payout_id")?,
                time(AVAILABLE)?,
            ),
            Report::Payouts => {
                let paid = need_time(PAID)?;
                (paid, Some(need("payout_id")?), None, Some(paid))
            }
        };
        // A payout row is known by its payout_id where the report leaves out its balance transaction.
        let txn = match (find("balance_transaction_id")?, report) {
            (Some(i), _) => i,
            (None, Report::Payouts) => need("payout_id")?,
            (None, _) => need("balance_transaction_id")?,
        };
        Ok(Columns {
            txn,
            created,
            currency: need("currency")?,
            gross: need("gross")?,
            fee: need("fee")?,
            net: need("net")?,
            category: need("reporting_category")?,
            source,
            charge: find("charge_id")?,
            payout,
            paid_on,
            status: find("payout_status")?,
            arrival: find("payout_expected_arrival_date")?,
            customer: find("customer_id")?,
            name: find("customer_name")?,
            email: find("customer_email")?,
            facing_amount: find("customer_facing_amount")?,
            facing_currency: find("customer_facing_currency")?,
        })
    }

    fn not_proved(&self, report: Report) -> Vec<Value> {
        let mut out = Vec::new();
        if report == Report::Payouts {
            out.push(gap(
                "the sales, refunds and fees of the period, which Stripe's payouts report never lists",
                "the itemized balance change or payout reconciliation report, imported beside this file",
            ));
            return out;
        }
        if self.source.is_none() {
            out.push(gap(
                "the charge or refund id of each row, so rows are keyed by balance_transaction_id",
                "the source_id column of this report",
            ));
        }
        if self.charge.is_none() {
            out.push(gap(
                "the charge each refund or dispute returns",
                "the charge_id column of this report",
            ));
        }
        if self.payout.is_none() {
            out.push(gap(
                "the payout that paid out each row",
                "the automatic_payout_id column, or the itemized payout reconciliation report",
            ));
        }
        out
    }
}

// A fact a file cannot prove, and what would prove it.
pub fn gap(fact: &str, proved_by: &str) -> Value {
    json!({"fact": fact, "proved_by": proved_by})
}

// The zone a report's times are written in; a time with its UTC twin beside it states its own offset.
pub struct Zone {
    name: String,
    tz: TimeZone,
    given: bool,
}

impl Zone {
    pub fn named(name: Option<&str>) -> Result<Zone, Error> {
        let given = name.is_some();
        let name = name.unwrap_or("UTC");
        let tz = TimeZone::get(name).map_err(|_| Error::File {
            format: "Stripe report",
            why: format!(
                "the time zone {} is not one Quarter knows; give the zone the report was run in, \
                 such as UTC or America/New_York",
                crate::mask(name)
            ),
        })?;
        Ok(Zone {
            name: name.to_owned(),
            tz,
            given,
        })
    }

    // The zone's name, as a read answers it.
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    // Whether the zone was given rather than taken as UTC.
    pub(super) fn given(&self) -> bool {
        self.given
    }

    fn at(&self, utc: OffsetDateTime) -> Option<UtcOffset> {
        let ts = jiff::Timestamp::from_second(utc.unix_timestamp()).ok()?;
        UtcOffset::from_whole_seconds(self.tz.to_offset(ts).seconds()).ok()
    }

    // A time the zone skips or repeats takes the offset before the change, as Stripe's local times do not say.
    pub(super) fn local(&self, t: PrimitiveDateTime) -> Option<OffsetDateTime> {
        let civil = jiff::civil::date(
            i16::try_from(t.year()).ok()?,
            i8::try_from(u8::from(t.month())).ok()?,
            i8::try_from(t.day()).ok()?,
        )
        .at(
            i8::try_from(t.hour()).ok()?,
            i8::try_from(t.minute()).ok()?,
            i8::try_from(t.second()).ok()?,
            0,
        );
        let ts = self.tz.to_ambiguous_timestamp(civil).compatible().ok()?;
        let offset = UtcOffset::from_whole_seconds(self.tz.to_offset(ts).seconds()).ok()?;
        Some(t.assume_offset(offset))
    }
}

struct Payout<'a> {
    id: &'a str,
    at: usize,
    currency: String,
    day: Date,
    net: i64,
}

struct Txn<'a> {
    at: usize,
    id: &'a str,
    category: &'a str,
    source: &'a str,
    currency: String,
    gross: i64,
    fee: i64,
    net: i64,
    // The amount and currency the customer saw, which a sync reads from the charge or refund.
    facing: Option<(i64, String)>,
    occurred: String,
    payout: Option<&'a str>,
}

const OTHER: &str = "it is another processor's export, which Quarter reads with its own import command, \
     such as quarter import paypal-activity, and never as a Stripe report; the Stripe files read";

// Another processor's export, known by the columns its publisher documents, lower case.
pub fn other(heads: &[String]) -> Option<&'static str> {
    let has = |names: &[&str]| names.iter().all(|n| heads.iter().any(|h| h == n));
    let either = |names: &[&str]| names.iter().any(|n| heads.iter().any(|h| h == n));
    if has(&["psp reference", "merchant account", "batch number"])
        && either(&["net credit (nc)", "gross credit (gc)"])
    {
        Some("Adyen settlement details")
    } else if has(&[
        "payout date",
        "charges",
        "refunds",
        "adjustments",
        "fees",
        "total",
    ]) {
        Some("Shopify Payments payouts")
    } else if has(&[
        "transaction date",
        "type",
        "order",
        "payout status",
        "payout id",
        "available on",
        "net",
    ]) {
        Some("Shopify Payments transactions")
    } else if has(&[
        "date",
        "time",
        "name",
        "type",
        "status",
        "gross",
        "fee",
        "net",
        "transaction id",
    ]) && either(&["timezone", "time zone"])
    {
        Some("PayPal activity download")
    } else {
        None
    }
}

pub fn read(bytes: &[u8], today: Date, zone: &Zone) -> Result<Read, Error> {
    let plain = |why: &str| Error::File {
        format: "Stripe report",
        why: why.into(),
    };
    if bytes.len() > MAX_FILE_BYTES {
        return Err(plain(&format!(
            "it is over {} MB; split it",
            MAX_FILE_BYTES >> 20
        )));
    }
    let text = crate::check::utf8(bytes, "it is not UTF-8 text").map_err(|why| plain(&why))?;
    let rows = csv::rows(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|e| match e {
        Error::Csv(why) => plain(&why),
        e @ Error::File { .. } => e,
    })?;
    let rows: Vec<&(usize, Vec<String>)> = rows
        .iter()
        .filter(|(_, row)| row.iter().any(|c| !c.trim().is_empty()))
        .collect();
    let Some(((head_line, header), rows)) = rows.split_first() else {
        return Err(plain("it is empty"));
    };
    let heads: Vec<String> = header.iter().map(|h| h.trim().to_lowercase()).collect();
    let fits = Report::of(&heads, rows);
    if fits.is_empty()
        && let Some(name) = other(&heads)
    {
        return Err(Error::File {
            format: name,
            why: format!(
                "{OTHER} here are Stripe's itemized payout reconciliation, balance change and payouts reports"
            ),
        });
    }
    let Some(&report) = fits.first() else {
        return Err(plain(
            "its header is not a Stripe itemized payout reconciliation, balance change or payouts report",
        ));
    };
    let c = Columns::new(&heads, report, |why| Error::File {
        format: report.name(),
        why: format!("line {head_line}: {why}"),
    })?;
    let mut r = Reader {
        report,
        not_proved: c.not_proved(report),
        c,
        heads: &heads,
        today,
        zone,
        lines: Vec::new(),
        skipped: 0,
        adjustments: BTreeMap::new(),
        fees: BTreeMap::new(),
        fee_credits: BTreeMap::new(),
        txns: HashMap::new(),
        ids: HashMap::new(),
        payouts: Vec::new(),
        held: HashMap::new(),
    };
    for (line, row) in rows {
        r.row(*line, row)?;
    }
    let read = r.finish(rows.is_empty())?;
    Ok(Read {
        also_fits: fits.get(1).copied(),
        ..read
    })
}

struct Reader<'a> {
    report: Report,
    not_proved: Vec<Value>,
    c: Columns,
    heads: &'a [String],
    today: Date,
    zone: &'a Zone,
    lines: Vec<Line>,
    skipped: usize,
    adjustments: BTreeMap<String, usize>,
    fees: BTreeMap<String, i64>,
    fee_credits: BTreeMap<String, i64>,
    // A row's key: its balance_transaction_id, or, in a payouts report that leaves that column out, its payout_id
    // with its reporting_category, since a payout and its reversal share the payout_id.
    txns: HashMap<(&'a str, &'a str), usize>,
    ids: HashMap<(&'static str, &'a str), usize>,
    payouts: Vec<Payout<'a>>,
    held: HashMap<&'a str, usize>,
}

impl<'a> Reader<'a> {
    // A payouts report without a balance_transaction_id column keys its rows by payout_id.
    fn by_payout_id(&self) -> bool {
        self.c.source == Some(self.c.txn)
    }

    fn at(&self, line: usize, why: &str) -> Error {
        Error::File {
            format: self.report.name(),
            why: format!("line {line}: {why}"),
        }
    }

    fn row(&mut self, line: usize, row: &'a [String]) -> Result<(), Error> {
        let t = self.txn(line, row)?;
        if self.report == Report::PayoutReconciliation {
            self.settle(&t, self.paid_on(line, row)?)?;
        }
        let kind = match (t.category, self.report) {
            (_, Report::Payouts) if t.category != "payout" && t.category != "payout_reversal" => {
                return Err(self.at(
                    line,
                    "a payouts report lists only payouts and their reversals",
                ));
            }
            ("charge", _) => "payment",
            ("refund", _) => "refund",
            ("payout", Report::PayoutReconciliation) => {
                return Err(self.at(line, "a payout reconciliation report lists no payout rows"));
            }
            ("payout", _) => "payout",
            _ => "transfer",
        };
        if kind == "transfer" {
            // A dispute names its charge, a failed refund or a payout reversal what it returns, an adjustment itself.
            let cited = stripe::cites(t.category).map(|cites| {
                let id = match cites {
                    "payment" => self
                        .c
                        .charge
                        .map(|i| cell(row, i))
                        .filter(|ch| !ch.is_empty())
                        .or(Some(t.source)),
                    "refund" => Some(t.source),
                    _ if t.category == "payout_reversal" => Some(t.source),
                    _ => {
                        *self.adjustments.entry(t.category.to_owned()).or_default() += 1;
                        None
                    }
                };
                (cites, id.filter(|id| !id.is_empty()).unwrap_or(t.id))
            });
            // Keyed by payout_id, a reversal's own id would be its payout's, so it names its category too.
            let id = if self.by_payout_id() {
                format!("{}:{}", t.id, t.category)
            } else {
                t.id.to_owned()
            };
            self.moved(&t, &id, t.gross, cited)?;
        } else {
            if t.source.is_empty() {
                return Err(self.at(line, "it names no source_id"));
            }
            if let Some(first) = self.ids.insert((kind, t.source), line) {
                return Err(self.at(
                    line,
                    &format!("the source_id repeats the one on line {first}"),
                ));
            }
            let record = if kind == "payout" {
                if self.report == Report::Payouts {
                    self.payouts_row(line, &t)?;
                }
                let day = self.paid_on(line, row)?;
                let status = self.c.status.map(|i| cell(row, i));
                let mut record = payout_record(
                    t.source,
                    self.outflow(&t)?,
                    &t.currency,
                    day,
                    self.today,
                    status,
                );
                let arrival = match self.c.arrival.map(|i| cell(row, i)) {
                    Some(text) if !text.is_empty() => Some(self.arrival_day(line, text)?),
                    _ => None,
                };
                stripe::payout_extras(&mut record, status, arrival.as_deref());
                if self.report == Report::BalanceChange {
                    record["created_at"] = t.occurred.clone().into();
                }
                record
            } else {
                self.movement(kind, &t, row)?
            };
            self.lines.push(Line { at: line, record });
        }
        if t.fee == 0 {
            return Ok(());
        }
        let charged = t
            .fee
            .checked_neg()
            .ok_or_else(|| self.at(line, "the fee overflows"))?;
        self.moved(&t, &format!("fee_{}", t.id), charged, None)
    }

    // A balance movement that is no sale, refund or payout; one citing nothing is a fee or a fee credit.
    fn moved(
        &mut self,
        t: &Txn<'a>,
        id: &str,
        amount: i64,
        cited: Option<(&str, &str)>,
    ) -> Result<(), Error> {
        if amount == 0 {
            return Ok(());
        }
        if cited.is_none() {
            let (total, by) = if amount < 0 {
                (&mut self.fees, amount.checked_neg())
            } else {
                (&mut self.fee_credits, Some(amount))
            };
            let held = total.entry(t.currency.clone()).or_default();
            match by.and_then(|by| held.checked_add(by)) {
                Some(sum) => *held = sum,
                None => return Err(self.at(t.at, "the fees overflow")),
            }
        }
        let record = stripe::transfer(id, &t.occurred, amount, &t.currency, cited, t.payout);
        self.lines.push(Line { at: t.at, record });
        Ok(())
    }

    // Every row's checks.
    fn txn(&mut self, line: usize, row: &'a [String]) -> Result<Txn<'a>, Error> {
        let c = &self.c;
        if row.len() < self.heads.len() {
            return Err(self.at(line, "the row has fewer cells than the header"));
        }
        if row[self.heads.len()..].iter().any(|s| !s.trim().is_empty()) {
            return Err(self.at(line, "the row has more cells than the header"));
        }
        let txn = cell(row, c.txn);
        if txn.is_empty() {
            return Err(self.at(line, "it has no balance_transaction_id"));
        }
        let by_payout = self.by_payout_id();
        let category = if by_payout { cell(row, c.category) } else { "" };
        if let Some(first) = self.txns.insert((txn, category), line) {
            let why = if by_payout {
                format!("the payout_id and reporting_category repeat the ones on line {first}")
            } else {
                format!("the balance_transaction_id repeats the one on line {first}")
            };
            return Err(self.at(line, &why));
        }
        let currency = cell(row, c.currency).to_ascii_uppercase();
        if !iso_currency(&currency) {
            return Err(self.at(line, "the currency is not a 3-letter ISO 4217 code"));
        }
        // Stripe writes amounts in major units with a decimal point, so a comma only groups thousands.
        let money = |i: usize, what: &str, currency: &str| {
            csv::amount(cell(row, i), Some(','), '.', places(currency)).ok_or_else(|| {
                self.at(
                    line,
                    &format!("the {what} is not an amount Quarter can read"),
                )
            })
        };
        let (gross, fee, net) = (
            money(c.gross, "gross", &currency)?,
            money(c.fee, "fee", &currency)?,
            money(c.net, "net", &currency)?,
        );
        let facing = match c.facing_currency.map(|i| cell(row, i).to_ascii_uppercase()) {
            Some(code) if !code.is_empty() => {
                if !iso_currency(&code) {
                    return Err(self.at(
                        line,
                        "the customer_facing_currency is not a 3-letter ISO 4217 code",
                    ));
                }
                let Some(i) = c.facing_amount else {
                    return Err(self.at(
                        line,
                        "it has a customer_facing_currency but no customer_facing_amount column",
                    ));
                };
                let amount = money(i, "customer_facing_amount", &code)?;
                let amount = amount
                    .checked_abs()
                    .ok_or_else(|| self.at(line, "the customer_facing_amount overflows"))?;
                Some((amount, code))
            }
            _ => None,
        };
        if gross.checked_sub(fee) != Some(net) {
            return Err(self.at(line, "gross less fee is not net"));
        }
        let occurred = self
            .time(line, row, c.created)?
            .format(&Rfc3339)
            .map_err(|_| self.at(line, "the time is out of range"))?;
        Ok(Txn {
            at: line,
            id: txn,
            category: cell(row, c.category),
            source: c.source.map_or(txn, |i| cell(row, i)),
            currency,
            gross,
            fee,
            net,
            facing,
            occurred,
            payout: c.payout.map(|i| cell(row, i)).filter(|p| !p.is_empty()),
        })
    }

    // The row's time in the zone that decides its day; a UTC twin beside a local column gives that row's offset.
    fn time(&self, line: usize, row: &[String], t: Time) -> Result<OffsetDateTime, Error> {
        let head = &self.heads[t.at];
        let text = cell(row, t.at);
        let bad = || {
            self.at(
                line,
                &format!("{head} is not a time such as 2026-11-01 12:00:00"),
            )
        };
        let written = naive(text).ok_or_else(bad)?;
        let instant = if t.utc || text.ends_with('Z') {
            written.assume_utc()
        } else {
            self.zone.local(written).ok_or_else(bad)?
        };
        let offset = match t.twin.map(|i| naive(cell(row, i))) {
            Some(Some(local)) => {
                let apart = (local - written).whole_seconds();
                let offset = i32::try_from(apart)
                    .ok()
                    .and_then(|s| UtcOffset::from_whole_seconds(s).ok())
                    .ok_or_else(bad)?;
                if self.zone.given && self.zone.at(instant) != Some(offset) {
                    return Err(self.at(
                        line,
                        &format!(
                            "{head} and its local twin are {} minutes apart, which is not {} at that time; \
                             give the zone the report was run in",
                            apart / 60,
                            self.zone.name
                        ),
                    ));
                }
                offset
            }
            Some(None) => return Err(bad()),
            None => self.zone.at(instant).ok_or_else(bad)?,
        };
        Ok(instant.to_offset(offset))
    }

    // A payout's day is the UTC date Stripe sets its arrival on, whatever zone the file is written in.
    fn paid_on(&self, line: usize, row: &[String]) -> Result<Date, Error> {
        let Some(t) = self.c.paid_on else {
            let [utc, local] = AVAILABLE;
            return Err(self.at(
                line,
                &format!("a payout row needs an {local} or {utc} column for its day"),
            ));
        };
        let text = cell(row, t.at);
        if let Ok(day) = Date::parse(text, format_description!("[year]-[month]-[day]")) {
            return Ok(day);
        }
        self.time(line, row, Time { twin: None, ..t })
            .map(|at| at.to_offset(UtcOffset::UTC).date())
            .map_err(|_| self.at(line, &format!("{} is not a date", self.heads[t.at])))
    }

    // The expected arrival is a day. A full time keeps the date it states, at Z or before a UTC offset: converting
    // it would move it to another day.
    fn arrival_day(&self, line: usize, text: &str) -> Result<String, Error> {
        if let Ok(day) = Date::parse(text, format_description!("[year]-[month]-[day]")) {
            return Ok(day.to_string());
        }
        let stated = text.get(..19).filter(|_| {
            text.get(19..).is_some_and(|rest| {
                UtcOffset::parse(
                    rest,
                    format_description!("[offset_hour sign:mandatory]:[offset_minute]"),
                )
                .is_ok()
            })
        });
        naive(stated.unwrap_or(text))
            .map(|t| t.date().to_string())
            .ok_or_else(|| self.at(line, "payout_expected_arrival_date is not a date"))
    }

    // A payouts report's payout row: Stripe names every payout po_ and writes its gross negative, the money leaving the
    // balance. Anything else is not a payout, or the sign was flipped, and would be answered as if it were one.
    fn payouts_row(&self, line: usize, t: &Txn) -> Result<(), Error> {
        let named = t.source.strip_prefix("po_").is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric())
        });
        if !named {
            return Err(self.at(
                line,
                "the payout_id is not a Stripe payout id, which starts po_",
            ));
        }
        if t.gross >= 0 {
            return Err(self.at(
                line,
                "a payout's gross is the money leaving the Stripe balance, so it must be negative",
            ));
        }
        Ok(())
    }

    fn outflow(&self, t: &Txn) -> Result<i64, Error> {
        t.gross
            .checked_neg()
            .ok_or_else(|| self.at(t.at, "the gross overflows"))
    }

    fn settle(&mut self, t: &Txn<'a>, day: Date) -> Result<(), Error> {
        let Some(id) = t.payout else {
            return Err(self.at(t.at, "it names no automatic_payout_id"));
        };
        let Some(&i) = self.held.get(id) else {
            self.held.insert(id, self.payouts.len());
            self.payouts.push(Payout {
                id,
                at: t.at,
                currency: t.currency.clone(),
                day,
                net: t.net,
            });
            return Ok(());
        };
        let p = &self.payouts[i];
        if p.currency != t.currency || p.day != day {
            let why = format!(
                "the automatic_payout_id has another currency or effective date on line {}",
                p.at
            );
            return Err(self.at(t.at, &why));
        }
        let net = p.net.checked_add(t.net);
        self.payouts[i].net = net.ok_or_else(|| self.at(t.at, "the payout overflows"))?;
        Ok(())
    }

    fn movement(&self, kind: &str, t: &Txn, row: &[String]) -> Result<Value, Error> {
        let c = &self.c;
        let optional = |i: Option<usize>| i.map(|i| cell(row, i));
        let customer = match optional(c.customer).filter(|id| !id.is_empty()) {
            Some(id) => json!({"id": id, "name": optional(c.name), "email": optional(c.email)}),
            None => Value::Null,
        };
        let (amount, paid) = if kind == "refund" {
            let charge = c.charge.map(|i| cell(row, i)).filter(|ch| !ch.is_empty());
            (self.outflow(t)?, charge)
        } else {
            (t.gross, None)
        };
        let (amount, currency) = match &t.facing {
            Some((amount, currency)) => (*amount, currency),
            None => (amount, &t.currency),
        };
        let mut r = json!({"type": kind, "external_id": t.source, "occurred_at": t.occurred,
                           "amount_minor": amount, "currency": currency, "status": "posted"});
        let refs: Vec<Value> = paid
            .map(|ch| json!({"type": "payment", "external_id": ch}))
            .into_iter()
            .chain(
                t.payout
                    .map(|po| json!({"type": "payout", "external_id": po})),
            )
            .collect();
        if let Some(cp) = stripe::counterparty(&customer) {
            r["counterparty"] = cp;
        }
        if !refs.is_empty() {
            r["refs"] = refs.into();
        }
        Ok(r)
    }

    // A header and no row is a period with no activity; rows that move nothing are not.
    fn finish(mut self, quiet: bool) -> Result<Read, Error> {
        for p in &self.payouts {
            self.lines.push(Line {
                at: p.at,
                record: payout_record(p.id, p.net, &p.currency, p.day, self.today, None),
            });
        }
        if self.report == Report::BalanceChange
            && !self.lines.iter().any(|l| l.record["type"] == "payout")
        {
            self.not_proved.push(gap(
                "the payouts, which Stripe's balance change section never lists",
                "the itemized Payouts report from the Balance report's Payouts section, imported beside this file",
            ));
        }
        if self.lines.is_empty() && !quiet {
            return Err(Error::File {
                format: self.report.name(),
                why: "no row after the header moves the balance".into(),
            });
        }
        Ok(Read {
            report: self.report,
            zone: self.zone.name.clone(),
            not_proved: self.not_proved,
            also_fits: None,
            lines: self.lines,
            skipped: self.skipped,
            adjustments: self.adjustments,
            fees: self.fees,
            fee_credits: self.fee_credits,
        })
    }
}

// A payout is paid once its arrival day has come, as a sync reads Stripe's paid status, unless the file gives it.
pub(super) fn payout_record(
    id: &str,
    amount: i64,
    currency: &str,
    day: Date,
    today: Date,
    status: Option<&str>,
) -> Value {
    let status = match status.filter(|s| !s.is_empty()) {
        Some(s) => stripe::payout_status(Some(s)).0,
        None if day <= today => "posted",
        None => "pending",
    };
    json!({"type": "payout", "external_id": id, "occurred_at": day.to_string(),
           "amount_minor": amount, "currency": currency, "status": status})
}

fn cell(row: &[String], i: usize) -> &str {
    row.get(i).map_or("", |s| s.trim())
}

fn naive(text: &str) -> Option<PrimitiveDateTime> {
    let text = text.strip_suffix('Z').unwrap_or(text).replacen('T', " ", 1);
    PrimitiveDateTime::parse(
        &text,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .ok()
}
