// SPDX-License-Identifier: Apache-2.0
use std::borrow::Cow;

// The system a ledger's records carry when no books system is named.
pub const BOOKS: &str = "books:other";
// Every books system, and books for any other. Never shrink.
pub const GATED: &[&str] = &["quickbooks", "xero", BOOKS];
// A source of this kind is books data whatever its system.
pub const LEDGER: &str = "ledger";
const MASK_FROM: usize = 6;
// A run read across a gap is cut from 9 digits, where the ingest account check starts, so spaced counts stay text.
const ACCOUNT_FROM: usize = 9;
const SHOWN: usize = 4;

pub fn gated(system: &str) -> bool {
    GATED.contains(&system)
}

// The system a source's records carry: its books system on any name, books for any other ledger, else its own name.
pub fn record_system<'s>(name: &'s str, system: Option<&'s str>, kind: &str) -> &'s str {
    match system {
        _ if gated(name) => name,
        Some(s) if gated(s) => s,
        _ if kind == LEDGER => BOOKS,
        _ => name,
    }
}

pub fn books_source(name: &str, system: Option<&str>, kind: &str) -> bool {
    gated(record_system(name, system, kind))
}

fn long_run(text: &str) -> bool {
    let mut run = 0;
    text.chars().any(|c| {
        run = if c.is_numeric() { run + 1 } else { 0 };
        run >= MASK_FROM
    })
}

pub fn luhn(digits: &[u8]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            let d = u32::from(d - b'0') << (i % 2);
            d - if d > 9 { 9 } else { 0 }
        })
        .sum();
    sum.is_multiple_of(10)
}

// ISO/IEC 7812: payment cards start with 3 to 6, or 2221 to 2720.
fn issued(d: &[u8]) -> bool {
    matches!(d[0], b'3'..=b'6') || (&b"2221"[..]..=&b"2720"[..]).contains(&&d[..4])
}

// A Unicode space, hidden character, bullet or middle dot reads as a space, a dash as a hyphen, a fullwidth digit as a digit.
fn plain(c: char) -> char {
    match c {
        '\u{ff10}'..='\u{ff19}' => char::from_digit(u32::from(c) - 0xff10, 10).unwrap_or(c),
        '\u{200b}'..='\u{200f}'
        | '\u{2060}'..='\u{2064}'
        | '\u{feff}'
        | '\u{180e}'
        | '\u{034f}'
        | '\u{061c}'
        | '\u{b7}'
        | '\u{2022}'
        | '\u{2027}'
        | '\u{2219}'
        | '\u{22c5}'
        | '\u{30fb}'
        | '\u{ff65}' => ' ',
        '\u{ad}'
        | '\u{2010}'..='\u{2015}'
        | '\u{2212}'
        | '\u{058a}'
        | '\u{05be}'
        | '\u{1400}'
        | '\u{1806}'
        | '\u{2e17}'
        | '\u{2e1a}'
        | '\u{2e3a}'
        | '\u{2e3b}'
        | '\u{2e40}'
        | '\u{2e5d}'
        | '\u{301c}'
        | '\u{3030}'
        | '\u{30a0}'
        | '\u{fe31}'
        | '\u{fe32}'
        | '\u{fe58}'
        | '\u{fe63}'
        | '\u{ff0d}'
        | '\u{10ead}' => '-',
        c if c.is_whitespace() => ' ',
        c => c,
    }
}

// One separator character, up to 3 times, between the groups of a card or an IBAN.
fn separator(b: &[u8], at: usize) -> Option<&[u8]> {
    let s = *b
        .get(at)
        .filter(|s| **s == b' ' || s.is_ascii_punctuation())?;
    let width = b[at..].iter().take(3).take_while(|c| **c == s).count();
    Some(&b[at..at + width])
}

fn card(b: &[u8], start: usize) -> Option<(usize, [u8; SHOWN])> {
    let run = |at: usize| b[at..].iter().take_while(|c| c.is_ascii_digit()).count();
    let sep = separator(b, start + 4)?;
    let (s, width) = (sep[0], sep.len());
    let word = |at: usize| {
        b.get(at)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_' && s != b'_')
    };
    if run(start) != 4 || !issued(&b[start..]) {
        return None;
    }
    let (mut digits, mut groups, mut k) = ([0; 19], [(start + 4, 4); 16], 1);
    digits[..4].copy_from_slice(&b[start..start + 4]);
    let (mut at, mut total) = (start + 4, 4);
    while b[at..].starts_with(sep) {
        let n = run(at + width);
        let end = at + width + n;
        // A hyphen into letters, or digits into letters, is an id or a hash.
        if n == 0 && s == b'-' && word(at + width) || n > 0 && word(end) {
            return None;
        }
        // An expiry, a date or a decimal after the card is not one of its groups.
        let joined = b
            .get(end)
            .is_some_and(|c| c.is_ascii_punctuation() && *c != s)
            && b.get(end + 1).is_some_and(u8::is_ascii_digit);
        if n == 0 || n > 6 || total + n > 19 || joined {
            break;
        }
        digits[total..total + n].copy_from_slice(&b[at + width..end]);
        (total, at) = (total + n, end);
        groups[k] = (end, total);
        k += 1;
    }
    let len = |j: usize| groups[j].1 - groups[j - 1].1;
    (1..k).rev().find_map(|j| {
        let (end, total) = groups[j];
        let shaped = len(j) >= 2 && (1..j).all(|m| len(m) >= 3);
        let mut last = [0; SHOWN];
        last.copy_from_slice(&digits[total - SHOWN..total]);
        (shaped && total >= 12 && luhn(&digits[..total])).then_some((end, last))
    })
}

// ISO 13616 lengths by country.
const IBAN: &[(&[u8], usize)] = &[
    (b"AD", 24),
    (b"AE", 23),
    (b"AL", 28),
    (b"AT", 20),
    (b"AZ", 28),
    (b"BA", 20),
    (b"BE", 16),
    (b"BG", 22),
    (b"BH", 22),
    (b"BR", 29),
    (b"BY", 28),
    (b"CH", 21),
    (b"CR", 22),
    (b"CY", 28),
    (b"CZ", 24),
    (b"DE", 22),
    (b"DK", 18),
    (b"DO", 28),
    (b"EE", 20),
    (b"EG", 29),
    (b"ES", 24),
    (b"FI", 18),
    (b"FO", 18),
    (b"FR", 27),
    (b"GB", 22),
    (b"GE", 22),
    (b"GI", 23),
    (b"GL", 18),
    (b"GR", 27),
    (b"GT", 28),
    (b"HR", 21),
    (b"HU", 28),
    (b"IE", 22),
    (b"IL", 23),
    (b"IQ", 23),
    (b"IS", 26),
    (b"IT", 27),
    (b"JO", 30),
    (b"KW", 30),
    (b"KZ", 20),
    (b"LB", 28),
    (b"LC", 32),
    (b"LI", 21),
    (b"LT", 20),
    (b"LU", 20),
    (b"LV", 21),
    (b"MC", 27),
    (b"MD", 24),
    (b"ME", 22),
    (b"MK", 19),
    (b"MR", 27),
    (b"MT", 31),
    (b"MU", 30),
    (b"NL", 18),
    (b"NO", 15),
    (b"PK", 24),
    (b"PL", 28),
    (b"PS", 29),
    (b"PT", 25),
    (b"QA", 29),
    (b"RO", 24),
    (b"RS", 22),
    (b"SA", 24),
    (b"SC", 31),
    (b"SE", 24),
    (b"SI", 19),
    (b"SK", 24),
    (b"SM", 27),
    (b"ST", 25),
    (b"SV", 28),
    (b"TL", 23),
    (b"TN", 24),
    (b"TR", 26),
    (b"UA", 29),
    (b"VA", 22),
    (b"VG", 24),
    (b"XK", 20),
];

// Written whole or in groups of 4, in either case.
fn iban(b: &[u8], start: usize) -> Option<(usize, [u8; SHOWN])> {
    let country = b.get(start..start + 2)?.to_ascii_uppercase();
    let len = IBAN.iter().find(|(c, _)| *c == country)?.1;
    let sep = separator(b, start + 4).unwrap_or_default();
    let (mut code, mut n, mut at) = ([0; 34], 0, start);
    while n < len {
        if n > 0 && n % 4 == 0 {
            if !b[at..].starts_with(sep) {
                return None;
            }
            at += sep.len();
        }
        let c = b.get(at)?.to_ascii_uppercase();
        let fits = if n < 2 {
            c.is_ascii_uppercase()
        } else if n < 4 {
            c.is_ascii_digit()
        } else {
            c.is_ascii_uppercase() || c.is_ascii_digit()
        };
        if !fits {
            return None;
        }
        (code[n], n, at) = (c, n + 1, at + 1);
    }
    if b.get(at)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        return None;
    }
    let rem = code[4..len].iter().chain(&code[..4]).fold(0, |r, c| {
        let v = u32::from(if c.is_ascii_digit() {
            c - b'0'
        } else {
            c - b'A' + 10
        });
        (r * if v > 9 { 100 } else { 10 } + v) % 97
    });
    let mut last = [0; SHOWN];
    last.copy_from_slice(&code[len - SHOWN..len]);
    (rem == 1).then_some((at, last))
}

fn found(b: &[u8]) -> Vec<(usize, usize, [u8; SHOWN])> {
    let (mut out, mut i, mut word) = (Vec::new(), 0, false);
    while i < b.len() {
        let c = b[i];
        let starts = c.is_ascii_digit() && !word && (i == 0 || !b[i - 1].is_ascii_digit());
        let named = c.is_ascii_alphabetic()
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_');
        let hit = if starts {
            card(b, i)
        } else if named {
            iban(b, i)
        } else {
            None
        };
        if let Some((end, last)) = hit {
            out.push((i, end, last));
            i = end;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            word = true;
        } else if !c.is_ascii_digit() && c != b'-' {
            word = false;
        }
        i += 1;
    }
    out
}

fn calendar(y: u32, m: u32, d: u32) -> bool {
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)) => 29,
        2 => 28,
        _ => 0,
    };
    (1..=days).contains(&d)
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

// The month a whole word at i names in full or by its first three letters, and where the word ends.
fn month(c: &[char], i: usize) -> Option<(u32, usize)> {
    if i > 0 && c[i - 1].is_ascii_alphanumeric() {
        return None;
    }
    let len = c[i..]
        .iter()
        .take_while(|ch| ch.is_ascii_alphabetic())
        .count();
    if len < 3 || c.get(i + len).is_some_and(char::is_ascii_digit) {
        return None;
    }
    let word: String = c[i..i + len].iter().map(char::to_ascii_lowercase).collect();
    let at = MONTHS
        .iter()
        .position(|m| word == *m || word == m[..3] || word == "sept" && m.starts_with("sep"))?;
    Some((u32::try_from(at + 1).ok()?, i + len))
}

// The value of the digits at i, up to 4 of them, and how many there are.
fn number(c: &[char], i: usize) -> (u32, usize) {
    let rest = c.get(i..).unwrap_or_default();
    let len = rest.iter().take_while(|ch| ch.is_ascii_digit()).count();
    let value = rest[..len.min(4)]
        .iter()
        .fold(0, |sum, ch| sum * 10 + ch.to_digit(10).unwrap_or(0));
    (value, len)
}

fn year(value: u32) -> bool {
    (1900..=2099).contains(&value)
}

// A date stands alone: no digit, or a mark and a digit, just before or just after it.
fn bounded(c: &[char], start: usize, end: usize) -> bool {
    let digit = |at: usize| c.get(at).is_some_and(char::is_ascii_digit);
    let mark = |at: usize| c.get(at).is_some_and(char::is_ascii_punctuation);
    let before =
        start > 0 && (digit(start - 1) || start > 1 && mark(start - 1) && digit(start - 2));
    !(before || digit(end) || mark(end) && digit(end + 1))
}

// Where a written date or a time starting with the digits at i ends: a real calendar day or hh:mm.
fn dated(c: &[char], i: usize) -> Option<usize> {
    let digit = |at: usize| c.get(at).is_some_and(char::is_ascii_digit);
    let short = |len: usize| (1..=2).contains(&len);
    let (first, len1) = number(c, i);
    let sep = *c.get(i + len1)?;
    let joined = |at: usize, by: char| c.get(at) == Some(&by) && digit(at + 1);
    if sep == ':' {
        let (second, len2) = number(c, i + len1 + 1);
        let mut end = i + len1 + 1 + len2;
        if i >= 2 && joined(i - 1, sep) && digit(i - 2)
            || len1 > 2
            || first > 23
            || len2 != 2
            || second > 59
        {
            return None;
        }
        if joined(end, ':') {
            match number(c, end + 1) {
                (0..=60, 2) => end += 3,
                _ => return None,
            }
        }
        return (!digit(end) && !joined(end, ':')).then_some(end);
    }
    if !matches!(sep, '-' | '/' | '.' | ' ') {
        return None;
    }
    // A day, a month's name and a year: 15 Oct 2026, 15-Oct-26.
    if let Some((m, e)) = month(c, i + len1 + 1) {
        let (y, len3) = number(c, e + 1);
        let end = e + 1 + len3;
        let y = if len3 == 2 { 2000 + y } else { y };
        let day = short(len1)
            && sep != '/'
            && c.get(e) == Some(&sep)
            && (len3 == 4 && year(y) || len3 == 2 && sep != ' ')
            && calendar(y, m, first);
        return (day && bounded(c, i, end)).then_some(end);
    }
    let (second, len2) = number(c, i + len1 + 1);
    // No digit group beside it past spaces, so a year and month is never the start of a number in groups.
    let apart = |end: usize| {
        !c[end..]
            .iter()
            .find(|ch| **ch != ' ')
            .is_some_and(char::is_ascii_digit)
            && !c[..i]
                .iter()
                .rev()
                .find(|ch| **ch != ' ')
                .is_some_and(char::is_ascii_digit)
    };
    if c.get(i + len1 + 1 + len2) != Some(&sep) {
        // A month and day with no year, as banks write them: 10/15; or a period: 2026-10.
        let end = i + len1 + 1 + len2;
        let day = sep == '/'
            && short(len1)
            && len2 == 2
            && (calendar(2000, first, second) || calendar(2000, second, first));
        let period = sep != ' '
            && len1 == 4
            && year(first)
            && short(len2)
            && (1..=12).contains(&second)
            && apart(end);
        return ((day || period) && bounded(c, i, end)).then_some(end);
    }
    let (third, len3) = number(c, i + len1 + 2 + len2);
    let end = i + len1 + 2 + len2 + len3;
    let spaced = sep != ' ' || len2 == 2 && (len1 == 4 && len3 == 2 || len1 == 2 && len3 == 4);
    let day = if len1 == 4 {
        year(first) && short(len2) && short(len3) && calendar(first, second, third)
    } else {
        let y = if len3 == 4 { third } else { 2000 + third };
        short(len1)
            && short(len2)
            && (len3 == 4 && year(third) || len3 == 2 && sep != ' ')
            && (calendar(y, second, first) || calendar(y, first, second))
    };
    // Spaced digits, or a two-digit year, with more digits beside them are a number in groups, not a date.
    let alone = sep != ' ' && (len1 == 4 || len3 == 4) || apart(end);
    (spaced && day && alone && bounded(c, i, end)).then_some(end)
}

// Where a date written with its month's name first ends: Oct 27, 2026.
fn named(c: &[char], i: usize) -> Option<usize> {
    let (month, word) = month(c, i)?;
    let (day, days) = number(c, word + 1);
    let at = word + 1 + days + usize::from(c.get(word + 1 + days) == Some(&','));
    let (y, years) = number(c, at + 1);
    let end = at + 1 + years;
    let real = c.get(word) == Some(&' ')
        && (1..=2).contains(&days)
        && c.get(at) == Some(&' ')
        && years == 4
        && year(y)
        && calendar(y, month, day);
    (real && bounded(c, i, end)).then_some(end)
}

// Which characters are part of a written date or time.
fn kept(c: &[char]) -> Vec<bool> {
    let mut kept = vec![false; c.len()];
    let mut i = 0;
    while i < c.len() {
        let end = if c[i].is_ascii_digit() && (i == 0 || !c[i - 1].is_ascii_digit()) {
            dated(c, i)
        } else if c[i].is_ascii_alphabetic() {
            named(c, i)
        } else {
            None
        };
        match end {
            Some(end) => {
                kept[i..end].fill(true);
                i = end;
            }
            None => i += 1,
        }
    }
    kept
}

// Text as the maskers read it, with where each byte starts in the text as written, the dates and times it holds and the gaps read as one separator.
struct Read {
    text: String,
    from: Vec<usize>,
    kept: Vec<bool>,
    joined: Vec<bool>,
}

// How the gap between groups a and b is written, its spaces as one and a bracket around a group left out, and whether it reads as one separator; None when they are not next to each other.
fn shape(c: &[char], (s1, e1): (usize, usize), (s2, e2): (usize, usize)) -> Option<(String, bool)> {
    let before = |at: usize| c[..at].iter().rev().find(|ch| **ch != ' ').copied();
    let after = |at: usize| c[at..].iter().find(|ch| **ch != ' ').copied();
    let gap = &c[e1..s2];
    if !gap.iter().all(|ch| *ch == ' ' || ch.is_ascii_punctuation()) {
        return None;
    }
    let mut core: Vec<char> = gap.iter().copied().filter(|ch| *ch != ' ').collect();
    let closes = [(')', '('), (']', '['), ('}', '{')]
        .iter()
        .any(|(close, open)| core.first() == Some(close) && before(s1) == Some(*open));
    let opens = [('(', ')'), ('[', ']'), ('{', '}')]
        .iter()
        .any(|(open, close)| core.last() == Some(open) && after(e2) == Some(*close));
    let mut written = String::new();
    for (k, ch) in gap.iter().enumerate() {
        let bracket = closes && k == gap.iter().position(|ch| *ch != ' ').unwrap_or(0)
            || opens && k == gap.iter().rposition(|ch| *ch != ' ').unwrap_or(0);
        if !bracket && (*ch != ' ' || !written.ends_with(' ')) {
            written.push(*ch);
        }
    }
    if closes {
        core.remove(0);
    }
    if opens && !core.is_empty() {
        core.pop();
    }
    let marks = written.trim();
    // A mark with spaces around it, a dash with a space on one side, or any one mark beside a bracket.
    let spaced = written.starts_with(' ') && written.ends_with(' ')
        || marks.starts_with('-') && written.contains(' ')
        || closes
        || opens;
    let mark = core.len() <= 3
        && core
            .iter()
            .all(|ch| *ch == core[0] && !"()[]{}".contains(*ch))
        && marks.chars().eq(core.iter().copied())
        && spaced;
    if core.is_empty() {
        written = " ".into();
    }
    Some((written, gap.len() > 1 && (core.is_empty() || mark)))
}

// The gaps between groups of letters and digits that read as one separator: spaces, hidden characters, a spaced mark or brackets around a group, written alike on both sides of the number.
fn gaps(c: &[char], kept: &[bool]) -> Vec<(usize, usize, char)> {
    let free = |k: usize| c.get(k).is_some_and(char::is_ascii_alphanumeric) && !kept[k];
    let mut groups = Vec::new();
    let mut k = 0;
    while k < c.len() {
        let start = k;
        while free(k) {
            k += 1;
        }
        if k > start {
            groups.push((start, k));
        } else {
            k += 1;
        }
    }
    let digits = |(s, e): (usize, usize)| c[s..e].iter().any(char::is_ascii_digit);
    // A group with letters and digits beside a gap read as a space is an IBAN's group of 4, not an id.
    let short = |(s, e): (usize, usize)| {
        e - s <= 4 || c[s..e].iter().all(char::is_ascii_digit) || !digits((s, e))
    };
    let links: Vec<Option<(String, bool)>> =
        groups.windows(2).map(|w| shape(c, w[0], w[1])).collect();
    // A gap to a further group with digits must be written the same, so a spaced mark between two numbers stays a field separator.
    let alike = |link: &Option<(String, bool)>, far: (usize, usize), own: &str| {
        link.as_ref().is_none_or(|l| !digits(far) || l.0 == own)
    };
    let mut read: Vec<bool> = links
        .iter()
        .enumerate()
        .map(|(j, link)| {
            let (a, b) = (groups[j], groups[j + 1]);
            link.as_ref().is_some_and(|(own, joins)| {
                *joins
                    && (digits(a) || digits(b))
                    && short(a)
                    && short(b)
                    && j.checked_sub(1)
                        .is_none_or(|p| alike(&links[p], groups[p], own))
                    && links
                        .get(j + 1)
                        .is_none_or(|l| alike(l, groups[j + 2], own))
            })
        })
        .collect();
    // A bracket around a group inside a number is read away on both sides of it or on neither.
    let opens = |j: usize| {
        c[groups[j].1..groups[j + 1].0]
            .iter()
            .any(|ch| "([{".contains(*ch))
    };
    let closes = |j: usize| {
        c[groups[j].1..groups[j + 1].0]
            .iter()
            .any(|ch| ")]}".contains(*ch))
    };
    for j in 0..read.len() {
        let lone = |k: usize| links[k].is_some() && !read[k];
        if read[j]
            && j + 1 < read.len()
            && opens(j)
            && closes(j + 1)
            && digits(groups[j + 2])
            && lone(j + 1)
            || read[j] && j > 0 && closes(j) && opens(j - 1) && digits(groups[j - 1]) && lone(j - 1)
        {
            read[j] = false;
        }
    }
    let mut out = Vec::new();
    for (j, read) in read.into_iter().enumerate() {
        // A mark written alone beside a bracket stays that mark, as its neighbours read.
        let as_one = links[j]
            .as_ref()
            .and_then(|l| l.0.chars().next().filter(|_| l.0.len() == 1))
            .unwrap_or(' ');
        if read {
            out.push((groups[j].1, groups[j + 1].0, as_one));
        }
    }
    out
}

fn read(text: &str) -> Read {
    let c: Vec<(usize, char)> = text.char_indices().map(|(at, c)| (at, plain(c))).collect();
    let chars: Vec<char> = c.iter().map(|p| p.1).collect();
    let kept = kept(&chars);
    let mut gaps = gaps(&chars, &kept).into_iter().peekable();
    let mut r = Read {
        text: String::with_capacity(text.len()),
        from: Vec::with_capacity(text.len() + 1),
        kept: Vec::with_capacity(text.len()),
        joined: Vec::with_capacity(text.len()),
    };
    let mut i = 0;
    while i < c.len() {
        let (ch, end, joined) = match gaps.next_if(|g| g.0 == i) {
            Some((_, end, one)) => (one, end, true),
            None => (chars[i], i + 1, false),
        };
        r.text.push(ch);
        for _ in 0..ch.len_utf8() {
            r.from.push(c[i].0);
            r.kept.push(kept[i]);
            r.joined.push(joined);
        }
        i = end;
    }
    r.from.push(text.len());
    r
}

// The text as the maskers read it, its dates and times blanked: what a check for a number or a payee's name reads.
pub fn as_read(text: &str) -> String {
    let r = read(text);
    r.text
        .char_indices()
        .map(|(at, ch)| if r.kept[at] { ' ' } else { ch })
        .collect()
}

// Cards and IBANs as byte ranges of the text as written.
fn spans(text: &str) -> Vec<(usize, usize, [u8; SHOWN])> {
    let b = text.as_bytes();
    let gap = |k: usize| b[k] == b' ' || b[k].is_ascii_punctuation();
    let gappy = (1..b.len().saturating_sub(1))
        .any(|k| b[k - 1].is_ascii_alphanumeric() && gap(k) && gap(k + 1));
    if !gappy && text.chars().all(|c| plain(c) == c) {
        return found(b);
    }
    spans_of(text, &read(text))
}

// Where a gap was read as one space, a number may also be found as written; of two readings of one number, the longer.
fn spans_of(text: &str, r: &Read) -> Vec<(usize, usize, [u8; SHOWN])> {
    let mut all: Vec<(usize, usize, [u8; SHOWN])> = found(r.text.as_bytes())
        .into_iter()
        .map(|(start, end, last)| (r.from[start], r.from[end], last))
        .collect();
    if !r.joined.contains(&true) {
        return all;
    }
    let read: String = text.chars().map(plain).collect();
    let mut from = Vec::with_capacity(read.len() + 1);
    for (at, c) in text.char_indices() {
        from.extend(std::iter::repeat_n(at, plain(c).len_utf8()));
    }
    from.push(text.len());
    all.extend(
        found(read.as_bytes())
            .into_iter()
            .map(|(start, end, last)| (from[start], from[end], last)),
    );
    all.sort_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
    let mut out: Vec<(usize, usize, [u8; SHOWN])> = Vec::with_capacity(all.len());
    for span in all {
        match out.last_mut() {
            Some(last) if span.0 < last.1 => {
                if span.1 - span.0 > last.1 - last.0 {
                    *last = span;
                }
            }
            _ => out.push(span),
        }
    }
    out
}

// A card or an IBAN becomes **** and its last 4, unless it is part of a word or hyphenated id.
pub fn cards(text: &str) -> Cow<'_, str> {
    let spans = spans(text);
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }
    let (mut out, mut copied) = (String::with_capacity(text.len()), 0);
    for (start, end, last) in spans {
        out.push_str(&text[copied..start]);
        out.push_str("****");
        out.extend(last.map(char::from));
        copied = end;
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

// Each run of digit groups split only by marks, as its groups: letters end a run.
fn digit_groups(text: &str) -> Vec<Vec<&[u8]>> {
    let mut runs = vec![Vec::new()];
    for part in text.as_bytes().split(|b| !b.is_ascii_alphanumeric()) {
        let mut rest = part;
        while !rest.is_empty() {
            let lead = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            if lead > 0 {
                runs.last_mut().expect("never empty").push(&rest[..lead]);
            }
            let letters = rest[lead..]
                .iter()
                .take_while(|b| b.is_ascii_alphabetic())
                .count();
            if letters > 0 {
                runs.push(Vec::new());
            }
            rest = &rest[lead + letters..];
        }
    }
    runs.retain(|r| !r.is_empty());
    runs
}

fn paid(d: &[u8]) -> bool {
    (13..=19).contains(&d.len()) && issued(d) && luhn(d)
}

// Whether an id holds a card or an IBAN with its groups split by any marks, as 4111-1111-1111-1111 or GB82.WEST.1234.
pub fn holds_account(text: &str) -> bool {
    let alnum = || text.bytes().filter(u8::is_ascii_alphanumeric);
    let opens = |w: &[u8]| {
        w[0].is_ascii_alphabetic()
            && w[1].is_ascii_alphabetic()
            && w[2].is_ascii_digit()
            && w[3].is_ascii_digit()
    };
    // Most ids have too few digits for a card and nothing an IBAN opens with.
    if alnum().filter(u8::is_ascii_digit).count() < 13
        && !alnum().collect::<Vec<_>>().windows(4).any(opens)
    {
        return false;
    }
    let card = digit_groups(text).iter().any(|run| {
        (0..run.len()).any(|i| {
            run[i..]
                .iter()
                .scan(Vec::new(), |d, g| {
                    d.extend_from_slice(g);
                    (d.len() <= 19).then(|| paid(d))
                })
                .any(|p| p)
        })
    });
    let groups: Vec<&[u8]> = text
        .as_bytes()
        .split(|b| !b.is_ascii_alphanumeric())
        .filter(|g| !g.is_empty())
        .collect();
    let whole = |code: &[u8]| iban(code, 0).is_some_and(|(end, _)| end == code.len());
    card || (0..groups.len()).any(|i| {
        let g = groups[i];
        // In a lowercase hash only an IBAN of digits counts, as no hash letter is a bank's code.
        let hash = g.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let whole =
            |code: &[u8]| whole(code) && !(hash && code[2..].iter().any(u8::is_ascii_alphabetic));
        (0..g.len())
            .filter(|&o| {
                // An IBAN opens with two letters and two digits.
                let mut head = g[o..]
                    .iter()
                    .chain(groups[i + 1..].iter().copied().flatten());
                let mut next = |f: fn(&u8) -> bool| head.next().is_some_and(f);
                next(u8::is_ascii_alphabetic)
                    && next(u8::is_ascii_alphabetic)
                    && next(u8::is_ascii_digit)
                    && next(u8::is_ascii_digit)
            })
            .any(|o| {
                let mut code = g[o..].to_ascii_uppercase();
                let mut len = None;
                for next in std::iter::once(&[][..]).chain(groups[i + 1..].iter().copied()) {
                    code.extend(next.to_ascii_uppercase());
                    if code.len() < 2 {
                        continue;
                    }
                    // Only the code as long as its country's IBAN can be one.
                    let l = *len.get_or_insert_with(|| {
                        IBAN.iter()
                            .find(|(c, _)| code.starts_with(c))
                            .map_or(0, |c| c.1)
                    });
                    if code.len() >= l {
                        return code.len() == l && whole(&code);
                    }
                }
                false
            })
    })
}

// Whether a card, or an IBAN of digits, lies anywhere in the text, inside longer digits or a word: for an id shown whole.
pub fn account_within(text: &str) -> bool {
    let card = digit_groups(text).iter().any(|run| {
        let d = run.concat();
        (13..=19).any(|len| d.windows(len).any(paid))
    });
    let word = |g: &[u8]| {
        let code = g.to_ascii_uppercase();
        (0..code.len()).any(|at| {
            IBAN.iter()
                .find(|(c, _)| code[at..].starts_with(c))
                .and_then(|(_, len)| code.get(at..at + len))
                .is_some_and(|w| w[2..].iter().all(u8::is_ascii_digit) && iban(w, 0).is_some())
        })
    };
    card || holds_account(text)
        || text
            .as_bytes()
            .split(|b| !b.is_ascii_alphanumeric())
            .any(word)
}

// For text the store keeps: digit groups, cards, IBANs and numbers already masked, joined by one space or dash, are one run; a date or time stays whole.
pub fn mask_grouped(text: &str) -> String {
    let r = read(text);
    let spans = spans_of(text, &r);
    let c: Vec<(usize, char, bool, bool)> = r
        .text
        .char_indices()
        .map(|(at, ch)| (r.from[at], ch, r.kept[at], r.joined[at]))
        .collect();
    let at = |i: usize| c.get(i).map_or(text.len(), |p| p.0);
    let digit = |i: usize| c.get(i).is_some_and(|p| p.1.is_ascii_digit() && !p.2);
    let span = |i: usize, s: usize| spans.get(s).filter(|f| f.0 == at(i)).copied();
    let masked = |i: usize| {
        (i..i + 4).all(|k| c.get(k).is_some_and(|p| p.1 == '*'))
            && (i + 4..i + 8).all(digit)
            && !digit(i + 8)
    };
    // A card or IBAN, or **** and 4 digits: where it ends, its last 4, and whether it was a span.
    let piece = |i: usize, s: usize| match span(i, s) {
        Some((_, end, last)) => Some((end, last.map(char::from), true)),
        None => (masked(i) && span(i + 4, s).is_none())
            .then(|| (at(i + 8), [4, 5, 6, 7].map(|k| c[i + k].1), false)),
    };
    // One run from i: where it ends, the next span, its digits, whether it holds a piece and whether it crossed a gap read as a space.
    let run = |mut i: usize, mut s: usize, across: bool| {
        let (mut shown, mut whole, mut crossed) = (Vec::new(), false, false);
        loop {
            if let Some((end, last, spanned)) = piece(i, s) {
                shown.extend(last);
                whole = true;
                s += usize::from(spanned);
                while at(i) < end {
                    i += 1;
                }
            } else {
                while digit(i) && span(i, s).is_none() {
                    shown.push(c[i].1);
                    i += 1;
                }
            }
            let joins = c
                .get(i)
                .is_some_and(|p| matches!(p.1, ' ' | '-') && (across || !p.3))
                && (digit(i + 1) || piece(i + 1, s).is_some());
            if !joins {
                break;
            }
            crossed |= c[i].3;
            i += 1;
        }
        (i, s, shown, whole, crossed)
    };
    let (mut out, mut i, mut s) = (String::with_capacity(text.len()), 0, 0);
    while i < c.len() {
        if piece(i, s).is_none() && !digit(i) {
            let from = i;
            i += 1;
            while c.get(i).is_some_and(|p| p.0 == c[from].0) {
                i += 1;
            }
            out.push_str(&text[at(from)..at(i)]);
            continue;
        }
        let mut cut = run(i, s, true);
        if cut.4 && !cut.3 && cut.2.len() < ACCOUNT_FROM {
            cut = run(i, s, false);
        }
        let (end, next, shown, whole, _) = cut;
        if whole || shown.len() >= MASK_FROM {
            out.push_str("****");
            out.extend(&shown[shown.len() - SHOWN..]);
        } else {
            out.push_str(&text[at(i)..at(end)]);
        }
        (i, s) = (end, next);
    }
    mask(&out).into_owned()
}

// Every run of 6 or more digits becomes **** and its last 4, as Python's redact; digits are Unicode digits.
pub fn mask(text: &str) -> Cow<'_, str> {
    match cards(text) {
        Cow::Borrowed(t) => digit_runs(t),
        Cow::Owned(t) if long_run(&t) => Cow::Owned(digit_runs(&t).into_owned()),
        Cow::Owned(t) => Cow::Owned(t),
    }
}

fn digit_runs(text: &str) -> Cow<'_, str> {
    if !long_run(text) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut run: Vec<char> = Vec::new();
    let flush = |out: &mut String, run: &mut Vec<char>| {
        if run.len() >= MASK_FROM {
            out.push_str("****");
            out.extend(&run[run.len() - SHOWN..]);
        } else {
            out.extend(run.iter());
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_numeric() {
            run.push(c);
        } else {
            flush(&mut out, &mut run);
            out.push(c);
        }
    }
    flush(&mut out, &mut run);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_and_month_standing_alone_stays_whole_and_is_masked_inside_a_number() {
        for whole in [
            "2026-10",
            "2026/10",
            "October 2026",
            "period 2026.10 closed",
            "2026-10 and 2026-11",
        ] {
            assert_eq!(mask_grouped(whole), whole);
        }
        for (text, want) in [
            ("2026-10-4455-66", "****5566"),
            ("2026-10 4455", "****4455"),
            ("12 2026-10", "****2610"),
        ] {
            assert_eq!(mask_grouped(text), want, "{text}");
        }
    }

    #[test]
    fn an_account_in_an_id_is_found_in_any_separator_form() {
        for id in [
            "4111111111111111",
            "txn-4111-1111-1111-1111",
            "txn4111.1111.1111.1111",
            "a/4111/1111/1111/1111/b",
            "iban-GB82WEST12345698765432",
            "ref.GB82.WEST.1234.5698.7654.32",
            "row_4111111111111111abcdefab",
            "4111111111111111X",
            "ref-f378282246310005",
            "deposit-378282246310005a",
            "row_00de89370400440532013000",
        ] {
            assert!(holds_account(id) && account_within(id), "{id}");
        }
        for id in [
            "row_545454545454545400000000",
            "bafp_07537045dd67e13c:x4111111111111111999",
            "row_de8937040044053201300099",
        ] {
            assert!(!holds_account(id) && account_within(id), "{id}");
        }
        for id in [
            "row_6233e0337b184546c3424189",
            "inv-2026-10-15-0001",
            "4111-1111-1111-1112",
            "PO20261113000123",
            "row_d5f400a08f93d2913e329150",
        ] {
            assert!(!holds_account(id) && !account_within(id), "{id}");
        }
    }

    #[test]
    fn text_that_ends_inside_a_written_date_is_read_whole_and_never_panics() {
        for whole in ["Period: Oct 2026", "Oct 2026", "Paid Oct 15", "Oct 15"] {
            assert_eq!(mask(whole), whole);
            assert_eq!(mask_grouped(whole), whole);
        }
        let texts = [
            "PAYROLL Oct 27, 2026 10:00:00 ACH 4539 1488 0343 6467",
            "Tue, 27 Oct 2026 10:00:00 +0000",
            "2026-10-27 27.10.2026 10/27/2026 27 Oct 2026 Oct 27",
            "IBAN DE89 3704 0044 0532 0130 00 due 1 Jan",
        ];
        for text in texts {
            let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
            for end in ends.into_iter().chain([text.len()]) {
                let cut = &text[..end];
                let _ = (mask(cut), mask_grouped(cut), cards(cut), as_read(cut));
            }
        }
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.next() % n as u64).unwrap()
        }
    }

    fn runs(text: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut run = 0;
        for c in text.chars().chain(std::iter::once('x')) {
            if c.is_numeric() {
                run += 1;
            } else if run > 0 {
                out.push(run);
                run = 0;
            }
        }
        out
    }

    #[test]
    fn masking_holds_on_random_strings() {
        let alphabet: Vec<char> =
            "0123456789٣٤٥٦٧٨١٢ab-_ *é\u{ff11}\u{a0}\u{2013}\t\n\u{200b}\u{ad},:."
                .chars()
                .collect();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..20_000 {
            let len = rng.below(40);
            let text: String = (0..len)
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            let out = mask(&text);
            assert!(
                runs(&out).iter().all(|r| *r < MASK_FROM),
                "{text:?} -> {out:?}"
            );
            assert_eq!(mask(&out), out, "masking twice changes nothing: {text:?}");
            let grouped = mask_grouped(&text);
            assert!(
                runs(&grouped).iter().all(|r| *r < MASK_FROM),
                "{text:?} -> {grouped:?}"
            );
            if runs(&text).iter().all(|r| *r < MASK_FROM) {
                assert!(matches!(out, Cow::Borrowed(_)), "{text:?}");
            }
            let strip = |s: &str| {
                s.chars()
                    .filter(|c| !c.is_numeric() && *c != '*')
                    .collect::<String>()
            };
            assert_eq!(strip(&text), strip(&out), "{text:?}");
            let tails: Vec<String> = {
                let mut all = Vec::new();
                let mut run = String::new();
                for c in text.chars().chain(std::iter::once('x')) {
                    if c.is_numeric() {
                        run.push(c);
                    } else {
                        if run.chars().count() >= MASK_FROM {
                            let skip = run.chars().count() - SHOWN;
                            all.push(format!(
                                "****{}",
                                run.chars().skip(skip).collect::<String>()
                            ));
                        }
                        run.clear();
                    }
                }
                all
            };
            for tail in tails {
                assert!(out.contains(&tail), "{text:?} -> {out:?} lacks {tail}");
            }
        }
        assert_eq!(mask("acct 123456789 and 12345"), "acct ****6789 and 12345");
        assert_eq!(mask("١٢٣٤٥٦٧"), "****٤٥٦٧");
    }

    #[test]
    fn a_card_number_written_in_groups_keeps_only_its_last_four() {
        for (text, want) in [
            ("4111 1111 1111 1111", "****1111"),
            ("4111-1111-1111-1111", "****1111"),
            ("card 5555 5555 5555 4444, thanks", "card ****4444, thanks"),
            ("Amex 3782 822463 10005.", "Amex ****0005."),
            ("Diners 3056-9309-0259-04", "Diners ****5904"),
            ("6011 0009 9013 9424", "****9424"),
            ("Mastercard 2221 0000 0000 0009", "Mastercard ****0009"),
            ("4111 1111 1111 1111 110", "****1110"),
            (
                "a 4111 1111 1111 1111 b 5555-5555-5555-4444",
                "a ****1111 b ****4444",
            ),
            ("2026-4111 1111 1111 1111", "2026-****1111"),
            ("#4111 1111 1111 1111", "#****1111"),
            ("4111 1111 1111 1111 12/28", "****1111 12/28"),
            ("5555 5555 5555 4444 123", "****4444 123"),
            ("5555-5555-5555-4444-123", "****4444-123"),
            ("4111 1111 1111 1111 2028", "****1111 2028"),
            ("4111-1111-1111-1111-2028", "****1111-2028"),
            ("4111 1111 1111 1111 1111", "****1111 1111"),
            ("4111-1111-1111-1111-12", "****1111-12"),
            ("5555 5555 5555 4444 12 28", "****4444 12 28"),
            ("3782 822463 10005 12/28", "****0005 12/28"),
            ("Qty 2 4111 1111 1111 1111", "Qty 2 ****1111"),
            ("1 4111 1111 1111 1111 49.99", "1 ****1111 49.99"),
            ("page 3 4111 1111 1111 1111", "page 3 ****1111"),
            ("12-4111-1111-1111-1111", "12-****1111"),
            (
                "card_dot 4012.8888.8888.1881 ACME",
                "card_dot ****1881 ACME",
            ),
            ("4000/0566/5566/5556", "****5556"),
            (
                "card_underscore 5105_1051_0510_5100",
                "card_underscore ****5100",
            ),
            ("4242  4242  4242  4242", "****4242"),
            ("4111--1111--1111--1111", "****1111"),
            ("4000\u{a0}0025\u{a0}0000\u{a0}3155", "****3155"),
            ("3782\u{2013}822463\u{2013}10005", "****0005"),
            ("4111\u{202f}1111\u{202f}1111\u{202f}1111 x", "****1111 x"),
            ("4111\u{2212}1111\u{2212}1111\u{2212}1111", "****1111"),
            ("IBAN GB82 WEST 1234 5698 7654 32.", "IBAN ****5432."),
            ("GB82WEST12345698765432", "****5432"),
            ("DE89-3704-0044-0532-0130-00 ok", "****3000 ok"),
            (
                "\u{fc}ber DE89\u{a0}3704\u{a0}0044\u{a0}0532\u{a0}0130\u{a0}00",
                "\u{fc}ber ****3000",
            ),
        ] {
            assert_eq!(mask(text), want, "{text}");
            assert_eq!(mask(want), want, "{want}");
        }
    }

    #[test]
    fn text_with_no_card_shaped_number_is_masked_as_before() {
        for text in [
            "2026-11-27T10:15:30.000000Z",
            "2026-11-27 10:15:30",
            "27 11 2026",
            "ent_000123",
            "rec_4111111111111111",
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "$1,234,567.89 and 4,111,111,111,111.11",
            "1 111 111 111 111",
            "+1 415-555-0123",
            "+44 20 7946 0958",
            "(415) 555 0123",
            "INV-2026-1113-0001",
            "invoice 4111-1111-1111-1112",
            "4111 1111-1111 1111",
            "4111.1111 1111.1111",
            "4111\u{202f}1111\u{2212}1111\u{2212}1111",
            "GB82 WEST 1234 5698 7654 33",
            "GB82WEST1234569876543",
            "XGB82WEST12345698765432",
            "4111 1111 11",
            "10 20 30 40 50 60 70 80",
            "1000 2000 3000 4000 5000",
            "acct 123456789",
            "INV-2026-2741-5229",
            "txn_9736-2768-6060-0723",
            "po-4184-0198-3675",
            "INV-2276-804-175-23",
            "INV 9160 2175 9771",
            "5b3a5680-0491-4640-bd8b-3f70f3bc6be8",
            "e69e9d5a-0026-4390-9795-d917cdb6ff93",
            "de22985f-cd0a-4671-8402-1328e398aec8",
            "710cfc90-4abf-4558-8410-5764df6a23f2",
            "b829-665a-1169-4707-2637-2451-26f1-38f6",
            "2529-3762-4614-d4d2-0e10-3da0-1a1a-5668",
            "2375 7199 8020 718c44744666d1c",
            "0030 3647 277 860",
            "0010 4965 233 836",
            "0023 4818 809 957 1994-09-17 - 1994-09-17",
            "1474 606 3763 4254",
            "1246 8582 3033 2028-08-11T06:27:20Z",
        ] {
            assert!(matches!(cards(text), Cow::Borrowed(_)), "{text}");
            assert_eq!(mask(text), digit_runs(text), "{text}");
        }
    }

    #[test]
    fn lists_of_years_are_not_cards() {
        for first in 1900..=2039 {
            for n in 3..=5 {
                let years: Vec<String> = (first..first + n).map(|y| y.to_string()).collect();
                for text in [
                    years.join(" "),
                    years.join("-"),
                    format!("FY {}", years.join(" ")),
                ] {
                    assert!(matches!(cards(&text), Cow::Borrowed(_)), "{text}");
                }
            }
        }
    }

    // The masker on main before cards took any separator and IBANs, kept to prove nothing else moved.
    fn old_card(b: &[u8], start: usize) -> Option<(usize, [u8; SHOWN])> {
        let run = |at: usize| b[at..].iter().take_while(|c| c.is_ascii_digit()).count();
        let word = |at: usize| {
            b.get(at)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        };
        let sep = *b.get(start + 4).filter(|s| matches!(s, b' ' | b'-'))?;
        if run(start) != 4 || !issued(&b[start..]) {
            return None;
        }
        let (mut digits, mut groups, mut k) = ([0; 19], [(start + 4, 4); 16], 1);
        digits[..4].copy_from_slice(&b[start..start + 4]);
        let (mut at, mut total) = (start + 4, 4);
        while b.get(at) == Some(&sep) {
            let n = run(at + 1);
            let end = at + 1 + n;
            if n == 0 && sep == b'-' && word(at + 1) || n > 0 && word(end) {
                return None;
            }
            let joined = b
                .get(end)
                .is_some_and(|c| c.is_ascii_punctuation() && *c != sep)
                && b.get(end + 1).is_some_and(u8::is_ascii_digit);
            if n == 0 || n > 6 || total + n > 19 || joined {
                break;
            }
            digits[total..total + n].copy_from_slice(&b[at + 1..end]);
            (total, at) = (total + n, end);
            groups[k] = (end, total);
            k += 1;
        }
        let len = |j: usize| groups[j].1 - groups[j - 1].1;
        (1..k).rev().find_map(|j| {
            let (end, total) = groups[j];
            let shaped = len(j) >= 2 && (1..j).all(|m| len(m) >= 3);
            let mut last = [0; SHOWN];
            last.copy_from_slice(&digits[total - SHOWN..total]);
            (shaped && total >= 12 && luhn(&digits[..total])).then_some((end, last))
        })
    }

    fn old_cards(text: &str) -> Cow<'_, str> {
        let b = text.as_bytes();
        let (mut out, mut copied, mut i, mut word) = (String::new(), 0, 0, false);
        while i < b.len() {
            let c = b[i];
            let starts = c.is_ascii_digit() && !word && (i == 0 || !b[i - 1].is_ascii_digit());
            if let Some((end, last)) = starts.then(|| old_card(b, i)).flatten() {
                out.push_str(&text[copied..i]);
                out.push_str("****");
                out.extend(last.iter().map(|d| char::from(*d)));
                (copied, i) = (end, end);
                continue;
            }
            if c.is_ascii_alphabetic() || c == b'_' {
                word = true;
            } else if !c.is_ascii_digit() && c != b'-' {
                word = false;
            }
            i += 1;
        }
        if copied == 0 {
            return Cow::Borrowed(text);
        }
        out.push_str(&text[copied..]);
        Cow::Owned(out)
    }

    fn old_mask(text: &str) -> String {
        digit_runs(&old_cards(text)).into_owned()
    }

    fn old_grouped(text: &str) -> String {
        let c: Vec<char> = text.chars().collect();
        let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
        let mut out = String::new();
        let mut i = 0;
        while i < c.len() {
            if !digit(i) {
                out.push(c[i]);
                i += 1;
                continue;
            }
            let mut end = i + 1;
            while digit(end) || matches!(c.get(end), Some(' ' | '-')) && digit(end + 1) {
                end += 1;
            }
            let digits: Vec<char> = c[i..end]
                .iter()
                .copied()
                .filter(char::is_ascii_digit)
                .collect();
            if digits.len() >= 6 {
                out.push_str("****");
                out.extend(&digits[digits.len() - 4..]);
            } else {
                out.extend(&c[i..end]);
            }
            i = end;
        }
        out
    }

    fn shown(text: &str) -> usize {
        as_read(text).bytes().filter(u8::is_ascii_digit).count()
    }

    #[test]
    fn the_new_masker_differs_from_main_only_on_cards_ibans_and_the_new_separators() {
        let alphabet = b"0123456789012345678901234567890123456789    --../_,:**GBDEWSTaxgbdewst";
        let seeds = [
            "4012.8888.8888.1881",
            "4000/0566/5566/5556",
            "5105_1051_0510_5100",
            "4242  4242  4242  4242",
            "GB82 WEST 1234 5698 7654 32",
            "DE89370400440532013000",
            "4111 1111 1111 1111",
            "SQ *4111 1111 1111 1111",
            "3782.822463.10005",
            "gb82 west 1234 5698 7654 32",
        ];
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let (mut differ, mut total) = (0, 300_000);
        for n in 0..total {
            let len = rng.below(40);
            let mut text: String = (0..len)
                .map(|_| char::from(alphabet[rng.below(alphabet.len())]))
                .collect();
            if n % 8 == 0 {
                let at = rng.below(text.len() + 1);
                text.insert_str(at, seeds[rng.below(seeds.len())]);
            }
            let (old, new) = (old_mask(&text), mask(&text).into_owned());
            assert!(shown(&new) <= shown(&old), "{text:?}: {old:?} -> {new:?}");
            let (main, grouped) = (old_mask(&old_grouped(&text)), mask_grouped(&text));
            assert!(
                shown(&grouped) <= shown(&main),
                "{text:?}: {main:?} -> {grouped:?}"
            );
            let r = read(&text);
            if spans(&text).is_empty() && r.text == text && !r.kept.contains(&true) {
                assert_eq!(grouped, mask(&old_grouped(&text)), "{text:?}");
            }
            if new == old {
                continue;
            }
            differ += 1;
            let mut by_new_rule = text.clone();
            for (start, end, last) in spans(&text).into_iter().rev() {
                let masked = format!("****{}", last.map(char::from).iter().collect::<String>());
                if old_mask(&text[start..end]) != masked {
                    by_new_rule.replace_range(start..end, &masked);
                }
            }
            assert_ne!(by_new_rule, text, "{text:?}: {old:?} -> {new:?}");
            assert_eq!(old_mask(&by_new_rule), new, "{text:?}");
        }
        total -= differ;
        assert!(differ > 1_000 && total > 250_000, "{differ} differ");
    }

    #[test]
    fn digit_groups_join_across_a_unicode_space_or_dash_and_no_other_separator() {
        for (text, want) in [
            ("acct 0001 2345 6789", "acct ****6789"),
            ("acct 0001\u{a0}2345\u{a0}6789", "acct ****6789"),
            ("ssn 078\u{2013}05\u{2013}1120", "ssn ****1120"),
            ("ssn 078-05-1120", "ssn ****1120"),
            ("acct_dot 9876.5432.1012", "acct_dot 9876.5432.1012"),
            ("acct 0001  2345  6789", "acct ****6789"),
            ("Space Acct 0001 2345 6789 LLC", "Space Acct ****6789 LLC"),
            ("IBAN GB82 WEST 1234 5698 7654 32", "IBAN ****5432"),
            ("IBAN DE89 3704 0044 0532 0130 00", "IBAN ****3000"),
            ("card 4012.8888.8888.1881", "card ****1881"),
            ("Route 66 - Exit 4", "Route 66 - Exit 4"),
        ] {
            assert_eq!(mask_grouped(text), want, "{text}");
            assert_eq!(mask_grouped(want), want, "{want}");
        }
    }

    #[test]
    fn a_card_or_iban_is_masked_whatever_single_separator_or_case_it_is_written_in() {
        for (text, want) in [
            ("card_tab 4111\t1111\t1111\t1111", "card_tab ****1111"),
            ("4111\n1111\n1111\n1111", "****1111"),
            ("COMMA 5105,1051,0510,5100 X", "COMMA ****5100 X"),
            ("4111:1111:1111:1111", "****1111"),
            ("card_3sp 4111   1111   1111   1111", "card_3sp ****1111"),
            ("amex_dot 3782.822463.10005 ACME", "amex_dot ****0005 ACME"),
            ("3782/822463/10005", "****0005"),
            ("3782_822463_10005", "****0005"),
            ("diners_dot 3056.930902.5904", "diners_dot ****5904"),
            (
                "DOT IBAN GB82.WEST.1234.5698.7654.32 Y",
                "DOT IBAN ****5432 Y",
            ),
            ("IBAN GB82  WEST  1234  5698  7654  32", "IBAN ****5432"),
            ("IBAN GB82\tWEST\t1234\t5698\t7654\t32", "IBAN ****5432"),
            (
                "iban_lower gb82 west 1234 5698 7654 32",
                "iban_lower ****5432",
            ),
            ("FR1420041010050500013M02606", "****2606"),
            (
                "\u{ff14}\u{ff11}\u{ff11}\u{ff11} \u{ff11}\u{ff11}\u{ff11}\u{ff11} \u{ff11}\u{ff11}\u{ff11}\u{ff11} \u{ff11}\u{ff11}\u{ff11}\u{ff11}",
                "****1111",
            ),
            ("4111\u{200b}1111\u{200b}1111\u{200b}1111", "****1111"),
            ("4111\u{ad}1111\u{ad}1111\u{ad}1111", "****1111"),
        ] {
            assert_eq!(mask(text), want, "{text:?}");
            assert_eq!(mask_grouped(text), want, "{text:?}");
        }
    }

    #[test]
    fn a_number_is_masked_however_its_groups_are_spaced_joined_or_hidden() {
        let joins = [
            " - ",
            " / ",
            " . ",
            " _ ",
            " -",
            "- ",
            "\u{2013} ",
            " \u{2013} ",
            "\u{b7}",
            " \u{b7} ",
            "\u{200c}",
            "\u{200d}",
            "\u{2060}",
            "\t",
            "  ",
            "\u{a0}\u{a0}",
            " \u{200b} ",
            " | ",
            " : ",
            " * ",
            " + ",
            " ~ ",
            " # ",
            " = ",
            "\u{2022}",
            " \u{2022} ",
        ];
        for join in joins {
            let card = ["4539", "1488", "0343", "6467"].join(join);
            let iban = ["DE89", "3704", "0044", "0532", "0130", "00"].join(join);
            for (text, want) in [
                (format!("T01 PAY {card} END"), "T01 PAY ****6467 END"),
                (format!("IBAN {iban}"), "IBAN ****3000"),
            ] {
                assert_eq!(mask(&text), want, "{text:?}");
                assert_eq!(mask_grouped(&text), want, "{text:?}");
            }
            for (parts, want) in [
                (&["0001", "2345", "6789"][..], "ACCT ****6789"),
                (&["123", "45", "6789"][..], "SSN ****6789"),
                (&["12", "3456789"][..], "EIN ****6789"),
            ] {
                let text = format!("{} {}", &want[..want.len() - 9], parts.join(join));
                assert_eq!(mask_grouped(&text), want, "{text:?}");
            }
        }
        for (text, want) in [
            ("T06 PAY 4539  1488\t0343  6467 END", "T06 PAY ****6467 END"),
            ("T07 PAY (4539) 1488 0343 6467 END", "T07 PAY (****6467 END"),
            ("4111 1111 1111 1111: 13", "****1111: 13"),
            ("Invoices 10 - 12 of 40", "Invoices 10 - 12 of 40"),
            (
                "IBAN GB82 - WEST - 1234 - 5698 - 7654 - 32",
                "IBAN ****5432",
            ),
            ("IBAN GB82 (WEST) 1234 5698 7654 32", "IBAN ****5432"),
            (
                "IBAN GB82 \u{b7} WEST \u{b7} 1234 5698 7654 32",
                "IBAN ****5432",
            ),
            ("17811.04 ( 48548.40", "17811.04 ( 48548.40"),
            ("XKA ( 4539 ) 1488 0343 6467 END", "XKA ( ****6467 END"),
            (
                "XK IBAN DE89 | 3704 | 0044 | 0532 | 0130 | 00",
                "XK IBAN ****3000",
            ),
        ] {
            assert_eq!(mask(text), want, "{text:?}");
            assert_eq!(mask_grouped(text), want, "{text:?}");
        }
        assert_eq!(mask("4918 ) 5240 55729"), "4918 ) 5240 55729");
        assert_eq!(mask("4111 1111 1111 1111 - 12"), "****1111 - 12");
        assert_eq!(mask_grouped("4111 1111 1111 1111 - 12"), "****1111 - 12");
    }

    #[test]
    fn a_spaced_mark_between_two_numbers_or_in_a_short_count_stays_text() {
        for (text, grouped) in [
            ("Suite 730 - 589 Main St", "Suite 730 - 589 Main St"),
            ("Qty 120 | 450 units", "Qty 120 | 450 units"),
            ("Pages 100 - 250", "Pages 100 - 250"),
            (
                "22 Mar 2019 - 401-469-3908 - 951-614-8697",
                "22 Mar 2019 - ****3908 - ****8697",
            ),
            (
                "AWS - ZIP 68898-2603 - 523-828-7615",
                "AWS - ZIP ****2603 - ****7615",
            ),
            ("(866) 249-2186", "(866) ****2186"),
            (
                "424607.22 (738) 440-9962 (921) 865-6036",
                "****4607.22 (738) ****9962 (921) ****6036",
            ),
            (
                "ch_e9f8a6d21040\t(303) 604-3532",
                "ch_e9f8a6d21040\t(303) ****3532",
            ),
            ("Due 2026 - 3344", "Due 2026 - 3344"),
        ] {
            assert_eq!(mask(text), digit_runs(text), "{text:?}");
            assert_eq!(mask_grouped(text), grouped, "{text:?}");
        }
    }

    #[test]
    fn a_written_date_or_time_is_never_masked() {
        for text in [
            "GUSTO PAYROLL 2026-10-15",
            "GUSTO PAYROLL 2026-10-30",
            "Date: Tue, 27 Oct 2026 10:00:00 +0000",
            "Paid on Tue, 27 Oct 2026 10:00 and on 2026 12 05.",
            "due 2026-10-27, paid 10/15/2026 and 15.10.2026",
            "2026-11-27T10:15:30Z",
            "2026-11-27 10:15:30",
            "statement 2026-10-01 - 2026-10-31",
            "2024-02-29 and 29/02/2024 and 1999/12/31",
            "ref 1234 10:30",
            "05 11 2026 and 2026 11 05",
            "ADP PAYROLL 15 OCT 2026",
            "PAYCHEX PAYROLL 15-Oct-2026",
            "GUSTO PAYROLL 10/15",
            "paid 27 October 2026, due Sept 3, 2026",
        ] {
            assert_eq!(mask_grouped(text), text, "{text:?}");
            assert_eq!(mask(text), text, "{text:?}");
        }
        for (text, want) in [
            ("2026-02-30", "****0230"),
            ("2025-02-29", "****0229"),
            ("2026-10-15-1234", "****1234"),
            ("ACCT 1234-2026-10-15", "ACCT ****1015"),
            ("1899-12-31", "****1231"),
            ("2026-10-15 4111 1111 1111 1111", "2026-10-15 ****1111"),
            ("Oct 27, 2026 - 123456", "Oct 27, 2026 - ****3456"),
            (
                "Invoice dated 27 October 2026 - 334455 units",
                "Invoice dated 27 October 2026 - ****4455 units",
            ),
            (
                "Café Noir\t25 Jul 1999\t-971945.43",
                "Café Noir\t25 Jul 1999\t-****1945.43",
            ),
            (
                "Date: Tue, 27 Oct 2026\t123456",
                "Date: Tue, 27 Oct 2026\t****3456",
            ),
            ("ACCT 2026-10-15.12345678", "ACCT ****1015.****5678"),
            (
                "XKJ FPS 12-10-15 12345678 J SMITH",
                "XKJ FPS ****5678 J SMITH",
            ),
            ("31 Feb 2026 123456", "31 Feb ****3456"),
        ] {
            assert_eq!(mask_grouped(text), want, "{text:?}");
        }
        let payee = |text: &str| {
            as_read(text)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        for pair in [
            ["ADP PAYROLL 15 OCT 2026", "ADP PAYROLL 30 OCT 2026"],
            ["PAYCHEX PAYROLL 15-Oct-2026", "PAYCHEX PAYROLL 30-Oct-2026"],
            ["GUSTO PAYROLL 10/15", "GUSTO PAYROLL 2026-10-30"],
        ] {
            assert_eq!(payee(pair[0]), payee(pair[1]), "{pair:?}");
        }
    }

    #[test]
    fn a_number_after_an_asterisk_shows_no_more_than_main() {
        for (text, want) in [
            ("SQ *4111 1111 1111 1111 ACME", "SQ *****1111 ACME"),
            ("PAYPAL *123 456 789 CO", "PAYPAL *****6789 CO"),
            ("5*010113956157840 0571", "5*****0571"),
        ] {
            assert_eq!(mask_grouped(text), want, "{text}");
        }
    }

    #[test]
    fn luhn_is_the_standard_check() {
        for yes in ["4111111111111111", "378282246310005", "79927398713", "0"] {
            assert!(luhn(yes.as_bytes()), "{yes}");
        }
        for no in ["4111111111111112", "79927398710"] {
            assert!(!luhn(no.as_bytes()), "{no}");
        }
    }

    #[test]
    fn every_masker_reads_every_cut_of_varied_text_without_panicking() {
        let texts = [
            "",
            "7",
            "é",
            "2026-10-27",
            "2026-10-27T10:15:00Z",
            "2026-10-27 09:00:59 UTC",
            "27.10.2026 18:30",
            "10/27/2026 4:05 PM",
            "27 Oct 2026",
            "October 27, 2026",
            "Paid Oct 15",
            "Period: Sep 2026",
            "4111 1111 1111 1111",
            "4111-1111-1111-1111",
            "4111.1111.1111.1111/2026-10-27",
            "6011/1111/1111/1117:2026-10-27",
            "Card 5500\u{a0}0055\u{2013}5555\u{2009}5559 refunded",
            "GB82 WEST 1234 5698 7654 32",
            "de89370400440532013000",
            "FR14-2004-1010-0505-0001-3M02-606",
            "ORIG CO NAME:STRIPE ORIG ID:18009485 DESC DATE:261015 CO ENTRY DESCR:TRANSFER SEC:CCD TRACE#:021000020000001 IND ID:ST-X1Y2Z3",
            "ORIG CO NAME:GUSTO ORIG ID:91388640 IND NAME:Zoë Ångström-Nuñez",
            "Müller GmbH Überweisung 12.03.2026 IBAN DE89 3704 0044 0532 0130 00",
            "株式会社 振込 2026年10月27日 口座 1234567890",
            "ssn 078-05-1120 acct ****1234",
            "**2026-10-27** 12 05 2026 12 05 2026",
            "Ref 20261027 / 0123456789012345678",
        ];
        for text in texts {
            for (at, _) in text.char_indices().chain([(text.len(), ' ')]) {
                for cut in [&text[..at], &text[at..]] {
                    let _ = mask(cut);
                    let _ = mask_grouped(cut);
                    let _ = cards(cut);
                    let _ = as_read(cut);
                }
            }
        }
    }
}
