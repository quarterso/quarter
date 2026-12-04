// SPDX-License-Identifier: Apache-2.0
// The two F3 webhook reader kinds (Quarter Proofs webhooks): `stripe-events`, a processor's event export with one
// JSON event per line, and `events-log`, an app's processed-event log (CSV with event_id and processed_at). Each
// reads to the one record shape, keeping nothing from an event's payload or the log's other columns.
use serde_json::{Value, json};
use time::macros::format_description;
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

use crate::Error;
use crate::csv::{self, Line};

fn refuse_events(why: impl Into<String>) -> Error {
    Error::File {
        format: "stripe events",
        why: why.into(),
    }
}

// A UTC datetime printed as `YYYY-MM-DDThh:mm:ss`, without a zone marker; the caller adds the fraction and the `Z`.
fn to_utc_seconds(dt: OffsetDateTime) -> Option<String> {
    let fmt = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
    dt.to_offset(UtcOffset::UTC).format(&fmt).ok()
}

// Unix seconds as a UTC RFC 3339 time with a `Z` and no fraction.
fn unix_to_utc(unix: i64) -> Option<String> {
    let dt = OffsetDateTime::from_unix_timestamp(unix).ok()?;
    Some(format!("{}Z", to_utc_seconds(dt)?))
}

// `stripe-events`: one JSON event per line, each read to its external id, type, object and occurrence, and nothing
// else from the payload.
pub fn events(bytes: &[u8]) -> Result<Vec<Line>, Error> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| refuse_events("it is not UTF-8 text; save it as UTF-8"))?;
    // A whole list object (its object is "list", or a bare JSON array) is one value spread over many lines.
    if let Ok(value) = serde_json::from_str::<Value>(text)
        && (value.is_array() || value["object"] == "list")
    {
        return Err(refuse_events(
            "line 1: this is a whole list object, not one event per line; export it as \
             `stripe events list ... | jq -c '.data[]'`",
        ));
    }
    let mut lines = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        if raw.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(raw).map_err(|_| {
            refuse_events(format!(
                "line {n}: this line is not JSON; print one event per line"
            ))
        })?;
        if value["object"] != "event" {
            return Err(refuse_events(format!(
                "line {n}: this is not an event; its object is not \"event\""
            )));
        }
        let external_id = value["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| refuse_events(format!("line {n}: the event has no id")))?;
        let created = value["created"].as_i64().ok_or_else(|| {
            refuse_events(format!(
                "line {n}: the created time is not an integer of Unix seconds"
            ))
        })?;
        let occurred_at = unix_to_utc(created)
            .ok_or_else(|| refuse_events(format!("line {n}: the created time is out of range")))?;
        let object = &value["data"]["object"];
        let mut record = json!({
            "type": "event",
            "external_id": external_id,
            "event_type": value["type"].as_str().unwrap_or_default(),
            "occurred_at": occurred_at,
            "object_type": object["object"].as_str().unwrap_or_default(),
            "livemode": value["livemode"].as_bool().unwrap_or_default(),
        });
        if let Some(id) = object["id"].as_str().filter(|s| !s.is_empty()) {
            record["object_id"] = id.into();
        }
        lines.push(Line { at: n, record });
    }
    Ok(lines)
}

// `events-log`: an app's CSV with event_id and processed_at. Other columns are allowed and never printed.
pub fn log(bytes: &[u8]) -> Result<Vec<Line>, Error> {
    if bytes.len() > csv::MAX_FILE_BYTES {
        return Err(csv::refuse(format!(
            "it is over {} MB; split it",
            csv::MAX_FILE_BYTES >> 20
        )));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| csv::refuse("it is not UTF-8 text; save it as UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rows = csv::split(text, ',')?;
    let mut rows = rows
        .into_iter()
        .filter(|(_, r)| r.iter().any(|c| !c.trim().is_empty()));
    let (header_line, header) = rows
        .next()
        .ok_or_else(|| csv::refuse("the file has no header row with event_id and processed_at"))?;
    let column = |want: &str| {
        header
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(want))
    };
    let id_at = column("event_id")
        .ok_or_else(|| csv::at(header_line, "the header has no event_id column"))?;
    let at_at = column("processed_at")
        .ok_or_else(|| csv::at(header_line, "the header has no processed_at column"))?;
    let mut lines = Vec::new();
    for (n, row) in rows {
        let cell = |i: usize| row.get(i).map_or("", |s| s.trim());
        let id = cell(id_at);
        if id.is_empty() {
            return Err(csv::at(n, "the event_id is empty"));
        }
        let occurred_at = processed_at(n, cell(at_at))?;
        lines.push(Line {
            at: n,
            record: json!({
                "type": "processed_event",
                "external_id": id,
                "occurred_at": occurred_at,
            }),
        });
    }
    Ok(lines)
}

// A processed_at cell read to a UTC RFC 3339 time with a `Z`: RFC 3339 with a zone, or integer Unix seconds.
fn processed_at(line: usize, cell: &str) -> Result<String, Error> {
    let s = cell.trim();
    if s.is_empty() {
        return Err(csv::at(line, "the processed_at is empty"));
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        if s.len() > 10 {
            return Err(csv::at(
                line,
                "the time is a 13-digit number, which looks like milliseconds, not seconds; \
                 write Unix seconds or an RFC 3339 time",
            ));
        }
        let unix: i64 = s
            .parse()
            .map_err(|_| csv::at(line, "the time is not a number Quarter can read"))?;
        return unix_to_utc(unix).ok_or_else(|| csv::at(line, "the time is out of range"));
    }
    rfc3339(line, s)
}

// An RFC 3339 time, with `T` or a space between date and time, read to UTC. A time with no zone is refused.
fn rfc3339(line: usize, s: &str) -> Result<String, Error> {
    let bad = |why: &str| csv::at(line, why);
    let split = s
        .find(['T', ' '])
        .ok_or_else(|| bad("the time is not an RFC 3339 time; write it as 2026-11-12T15:00:00Z"))?;
    let (date_part, rest) = s.split_at(split);
    let rest = &rest[1..];
    let (clock, offset_seconds) = split_zone(rest).ok_or_else(|| {
        bad("the time has no time zone; write it with a Z or an offset like +00:00")
    })?;
    let date = parse_date(date_part).ok_or_else(|| bad("the date is not year-month-day"))?;
    let (hour, minute, second, micros) =
        parse_clock(clock).ok_or_else(|| bad("the time of day is not hh:mm:ss"))?;
    let time =
        Time::from_hms(hour, minute, second).map_err(|_| bad("the time of day is out of range"))?;
    let offset = UtcOffset::from_whole_seconds(offset_seconds)
        .map_err(|_| bad("the time zone offset is out of range"))?;
    let dt = PrimitiveDateTime::new(date, time).assume_offset(offset);
    let base = to_utc_seconds(dt).ok_or_else(|| bad("the time is out of range"))?;
    if micros > 0 {
        Ok(format!("{base}.{micros:06}Z"))
    } else {
        Ok(format!("{base}Z"))
    }
}

// The clock text without its zone, and the zone as whole seconds: a trailing `Z`, or a `+hh:mm`/`-hh:mm` offset.
fn split_zone(rest: &str) -> Option<(&str, i32)> {
    if let Some(clock) = rest.strip_suffix(['Z', 'z']) {
        return Some((clock, 0));
    }
    let at = rest.rfind(['+', '-'])?;
    let (clock, zone) = rest.split_at(at);
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let (h, m) = zone[1..].split_once(':')?;
    let hours: i32 = h.parse().ok()?;
    let minutes: i32 = m.parse().ok()?;
    Some((clock, sign * (hours * 3600 + minutes * 60)))
}

fn parse_date(date: &str) -> Option<Date> {
    let mut parts = date.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

// Hour, minute, second and the fraction truncated to six digits (microseconds).
fn parse_clock(clock: &str) -> Option<(u8, u8, u8, u32)> {
    let (hms, frac) = clock.split_once('.').unwrap_or((clock, ""));
    let mut parts = hms.split(':');
    let hour: u8 = parts.next()?.parse().ok()?;
    let minute: u8 = parts.next()?.parse().ok()?;
    let second: u8 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let micros = if frac.is_empty() {
        0
    } else {
        if !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut six = String::with_capacity(6);
        six.extend(frac.chars().take(6));
        while six.len() < 6 {
            six.push('0');
        }
        six.parse().ok()?
    };
    Some((hour, minute, second, micros))
}
