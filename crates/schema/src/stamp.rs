// SPDX-License-Identifier: Apache-2.0
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

#[derive(Debug, thiserror::Error)]
#[error("a time must fall in the years 0001 to 9999")]
pub struct OutOfRange;

// Fixed-width UTC with microseconds, so stored times compare correctly as text.
pub fn iso(t: OffsetDateTime) -> Result<String, OutOfRange> {
    let t = t
        .checked_to_offset(UtcOffset::UTC)
        .filter(|t| (1..=9999).contains(&t.year()))
        .ok_or(OutOfRange)?;
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.microsecond()
    ))
}

pub enum Parsed {
    Zoned(OffsetDateTime),
    Naive(PrimitiveDateTime),
}

struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn eat(&mut self, byte: u8) -> bool {
        let hit = self.text.get(self.at) == Some(&byte);
        self.at += usize::from(hit);
        hit
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.text.get(self.at).copied();
        self.at += 1;
        byte
    }

    fn digit_next(&self) -> bool {
        self.text.get(self.at).is_some_and(u8::is_ascii_digit)
    }

    fn done(&self) -> bool {
        self.at >= self.text.len()
    }

    fn number(&mut self, width: usize) -> Option<u16> {
        let digits = self.text.get(self.at..self.at + width)?;
        self.at += width;
        digits.iter().try_fold(0u16, |n, b| {
            b.is_ascii_digit().then(|| n * 10 + u16::from(b - b'0'))
        })
    }

    // Two-digit parts after the first, all with colons or none, as in 12:30:05 or 123005.
    fn parts(&mut self, first: u16) -> Option<[u16; 3]> {
        let mut out = [first, 0, 0];
        let colons = self.text.get(self.at) == Some(&b':');
        for part in &mut out[1..] {
            if colons && self.eat(b':') || !colons && self.digit_next() {
                *part = self.number(2)?;
            } else {
                break;
            }
        }
        Some(out)
    }

    // Any number of digits after . or , kept to microseconds; like Python, it can follow any part.
    fn micros(&mut self) -> Option<u32> {
        if !self.eat(b'.') && !self.eat(b',') {
            return Some(0);
        }
        let start = self.at;
        while self.digit_next() {
            self.at += 1;
        }
        let digits = &self.text[start..self.at];
        (!digits.is_empty()).then(|| {
            (0..6).fold(0, |n, i| {
                n * 10 + digits.get(i).map_or(0, |b| u32::from(b - b'0'))
            })
        })
    }
}

pub fn parse_time(text: &str) -> Option<Parsed> {
    let mut c = Cursor {
        text: text.as_bytes(),
        at: 0,
    };
    let year = c.number(4).filter(|y| *y >= 1)?;
    let extended = c.eat(b'-');
    let month = c.number(2)?;
    if extended && !c.eat(b'-') {
        return None;
    }
    let day = c.number(2)?;
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    let date = Date::from_calendar_date(i32::from(year), month, u8::try_from(day).ok()?).ok()?;
    if c.done() {
        // Python's records read a 10-character date as midnight UTC; any other bare date is naive.
        return Some(if text.len() == 10 {
            Parsed::Zoned(date.midnight().assume_utc())
        } else {
            Parsed::Naive(date.midnight())
        });
    }
    if !matches!(c.next()?, b'T' | b't' | b' ') {
        return None;
    }
    let hour = c.number(2)?;
    let [hour, minute, second] = c.parts(hour)?;
    let micros = c.micros()?;
    let time = Time::from_hms_micro(
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
        u8::try_from(second).ok()?,
        micros,
    )
    .ok()?;
    let naive = PrimitiveDateTime::new(date, time);
    if c.done() {
        return Some(Parsed::Naive(naive));
    }
    let offset = if c.eat(b'Z') {
        UtcOffset::UTC
    } else {
        let sign = match c.next()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let hours = c.number(2)?;
        let [h, m, s] = c.parts(hours)?;
        if h > 23 || m > 59 || s > 59 {
            return None;
        }
        let signed = |v: u16| i8::try_from(v).ok().map(|v| v * sign);
        UtcOffset::from_hms(signed(h)?, signed(m)?, signed(s)?).ok()?
    };
    c.done().then(|| Parsed::Zoned(naive.assume_offset(offset)))
}

pub fn parse_utc(text: &str) -> Option<OffsetDateTime> {
    parse_time(text).map(|p| match p {
        Parsed::Zoned(t) => t,
        Parsed::Naive(t) => t.assume_utc(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse_as_python_reads_them() {
        for (text, want) in [
            ("2026-10-25", "2026-10-25T00:00:00.000000Z"),
            ("20261025", "2026-10-25T00:00:00.000000Z"),
            ("2026-10-25T12", "2026-10-25T12:00:00.000000Z"),
            ("2026-10-25T12Z", "2026-10-25T12:00:00.000000Z"),
            ("2026-10-25t1230Z", "2026-10-25T12:30:00.000000Z"),
            ("2026-10-25 12:30:05+0200", "2026-10-25T10:30:05.000000Z"),
            ("20261025T123005-05", "2026-10-25T17:30:05.000000Z"),
            ("2026-10-25T12:00:00,5Z", "2026-10-25T12:00:00.500000Z"),
            (
                "2026-10-25T12:00:00.1234567Z",
                "2026-10-25T12:00:00.123456Z",
            ),
            (
                "2026-10-25T12:00:00+00:00:30",
                "2026-10-25T11:59:30.000000Z",
            ),
            ("2026-10-25T12:00:00-00:00", "2026-10-25T12:00:00.000000Z"),
        ] {
            assert_eq!(
                parse_utc(text).map(|t| iso(t).unwrap()).as_deref(),
                Some(want),
                "{text}"
            );
        }
        for bad in [
            "0000-01-01",
            "2026-1025",
            "202610-25",
            "2026-10-25T",
            "2026-10-25T24:00Z",
            "2026-10-25T12:60Z",
            "2026-10-25T12:0000Z",
            "2026-10-25T12:00:00z",
            "2026-10-25T12:00:00.Z",
            "2026-10-25T12:00:00+24:00",
            "2026-10-25T12:00:00+0",
            "2026-10-25T12:00:00Z ",
            "2026-02-30",
            "+2026-10-25",
        ] {
            assert!(parse_utc(bad).is_none(), "{bad}");
        }
        assert!(matches!(parse_time("20261025"), Some(Parsed::Naive(_))));
        assert!(matches!(
            parse_time("2026-10-25T12:00"),
            Some(Parsed::Naive(_))
        ));
        let late = parse_utc("9999-12-31T23:59:59-23:59").unwrap();
        assert!(iso(late).is_err());
    }
}
