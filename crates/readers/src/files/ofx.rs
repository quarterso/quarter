// SPDX-License-Identifier: Apache-2.0
use super::{Entry, Id, Out, digits, iso_currency};
use crate::{Error, day, mask, minor, places};

const MAX_DEPTH: usize = 32;

// Windows-1252 at 0x80 to 0x9F; the rest of its upper half is Latin-1.
const CP1252: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

// The OFX 1.x header before <OFX> declares the charset.
pub(super) fn charset_1252(bytes: &[u8]) -> bool {
    let head = bytes.split(|&b| b == b'<').next().unwrap_or_default();
    String::from_utf8_lossy(head)
        .lines()
        .any(|l| l.trim() == "CHARSET:1252")
}

pub(super) fn decode_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9f => CP1252[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

// One tree for both forms: in OFX 1.x SGML a tag holding text is closed by the next tag.
struct Node {
    name: String,
    value: Option<String>,
    at: usize,
    kids: Vec<Node>,
}

impl Node {
    fn get(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }

    fn path(&self, names: &[&str]) -> Option<&Node> {
        names.iter().try_fold(self, |n, name| n.get(name))
    }

    fn text(&self, names: &[&str]) -> Option<&str> {
        self.path(names)?.value.as_deref()
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.kids.iter().filter(move |k| k.name == name)
    }
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn tree(text: &str, out: &Out) -> Result<Node, Error> {
    let start = text
        .find("<OFX>")
        .ok_or_else(|| out.refuse("it has no <OFX> element"))?;
    let mut line = 1 + text[..start].matches('\n').count();
    let mut stack = vec![Node {
        name: String::new(),
        value: None,
        at: 0,
        kids: Vec::new(),
    }];
    let mut rest = &text[start..];
    while let Some(open) = rest.find('<') {
        line += rest[..open].matches('\n').count();
        let tag_end = rest[open..]
            .find('>')
            .ok_or_else(|| out.at(line, "a tag is never closed"))?
            + open;
        let tag = &rest[open + 1..tag_end];
        rest = &rest[tag_end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            // Some writers close a value late, after the values that follow it, as <CODE>0 <SEVERITY>INFO
            // </SEVERITY> </CODE>. The next tag already closed it, so a close naming a value read in the open
            // element changes nothing.
            let late = stack.last().is_some_and(|open| {
                open.kids
                    .iter()
                    .any(|k| k.name == name && k.value.is_some())
            }) && !stack.iter().any(|n| n.name == name);
            if late {
                continue;
            }
            let k = stack
                .iter()
                .rposition(|n| n.name == name)
                .filter(|&k| k > 0)
                .ok_or_else(|| out.at(line, &format!("</{}> closes nothing", mask(name))))?;
            while stack.len() > k {
                let done = stack.pop().expect("k is above the root");
                stack.last_mut().expect("the root stays").kids.push(done);
            }
            continue;
        }
        // An empty XML element, as <BALAMT/>, holds no value.
        let empty = tag.strip_suffix('/').map(str::trim_end);
        let name = empty.unwrap_or(tag);
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
        {
            return Err(out.at(line, "a tag name is not one OFX uses"));
        }
        if empty.is_some() {
            stack.last_mut().expect("the root stays").kids.push(Node {
                name: name.into(),
                value: None,
                at: line,
                kids: Vec::new(),
            });
            continue;
        }
        let value_end = rest.find('<').unwrap_or(rest.len());
        let value = rest[..value_end].trim();
        let node = Node {
            name: tag.into(),
            value: None,
            at: line,
            kids: Vec::new(),
        };
        if value.is_empty() {
            if stack.len() > MAX_DEPTH {
                return Err(out.at(line, "the elements nest too deep"));
            }
            stack.push(node);
            continue;
        }
        line += rest[..value_end].matches('\n').count();
        rest = &rest[value_end..];
        let close = format!("</{tag}>");
        if rest.starts_with(&close) {
            rest = &rest[close.len()..];
        }
        stack.last_mut().expect("the root stays").kids.push(Node {
            value: Some(unescape(value)),
            ..node
        });
    }
    if stack.len() > 1 {
        return Err(out.refuse(&format!(
            "the file ends inside <{}>",
            mask(&stack[stack.len() - 1].name)
        )));
    }
    let mut root = stack.pop().expect("the root stays");
    root.kids
        .pop()
        .filter(|n| n.name == "OFX" && root.kids.is_empty())
        .ok_or_else(|| out.refuse("it holds more than the one <OFX> element"))
}

fn amount(text: &str, places: i32) -> Option<i64> {
    let text = text.strip_prefix('+').unwrap_or(text);
    // OFX allows a comma as the decimal point.
    if text.contains('.') {
        minor(text, places)
    } else {
        minor(&text.replace(',', "."), places)
    }
}

fn status(node: &Node, out: &Out) -> Result<(), Error> {
    match node.text(&["STATUS", "CODE"]) {
        Some("0") => Ok(()),
        Some(code) if digits(code) && code.len() <= 5 => {
            Err(out.at(node.at, &format!("the bank answered with status {code}")))
        }
        Some(_) => Err(out.at(node.at, "the status code is not a number")),
        None => Err(out.at(node.at, "the response has no status code")),
    }
}

pub(super) fn read(text: &str, out: &mut Out) -> Result<(), Error> {
    let ofx = tree(text, out)?;
    if let Some(sonrs) = ofx.path(&["SIGNONMSGSRSV1", "SONRS"]) {
        status(sonrs, out)?;
    }
    let mut any = false;
    for (set, trnrs, rs, from) in [
        ("BANKMSGSRSV1", "STMTTRNRS", "STMTRS", "BANKACCTFROM"),
        (
            "CREDITCARDMSGSRSV1",
            "CCSTMTTRNRS",
            "CCSTMTRS",
            "CCACCTFROM",
        ),
    ] {
        for set in ofx.all(set) {
            for t in set.all(trnrs) {
                status(t, out)?;
                let rs = t
                    .get(rs)
                    .ok_or_else(|| out.at(t.at, "the response holds no statement"))?;
                statement(rs, from, out)?;
                any = true;
            }
        }
    }
    if !any {
        return Err(out.refuse("it holds no bank or card statement"));
    }
    Ok(())
}

fn statement(rs: &Node, from: &str, out: &mut Out) -> Result<(), Error> {
    let currency = rs
        .text(&["CURDEF"])
        .filter(|c| iso_currency(c))
        .ok_or_else(|| out.at(rs.at, "the statement has no 3-letter currency in CURDEF"))?;
    let acct = rs
        .get(from)
        .ok_or_else(|| out.at(rs.at, "the statement names no account"))?;
    let number = acct.text(&["ACCTID"]).unwrap_or("");
    let own = out.account(acct.text(&["BANKID"]).unwrap_or(""), number, acct.at)?;
    let closing = rs
        .text(&["LEDGERBAL", "BALAMT"])
        .map(|b| {
            amount(b, places(currency))
                .ok_or_else(|| out.at(rs.at, "the ledger balance is not an amount"))
        })
        .transpose()?;
    for t in rs
        .path(&["BANKTRANLIST"])
        .into_iter()
        .flat_map(|l| l.all("STMTTRN"))
    {
        let currency = t.text(&["CURRENCY", "CURSYM"]).unwrap_or(currency);
        if !iso_currency(currency) {
            return Err(out.at(t.at, "the currency is not a 3-letter ISO 4217 code"));
        }
        let posted = t.text(&["DTPOSTED"]).unwrap_or("");
        let day = posted
            .get(..8)
            .filter(|d| digits(d))
            .and_then(|d| day(&format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..])))
            .ok_or_else(|| out.at(t.at, "DTPOSTED is not a YYYYMMDD date"))?;
        let amount_minor = t
            .text(&["TRNAMT"])
            .and_then(|a| amount(a, places(currency)))
            .ok_or_else(|| out.at(t.at, "TRNAMT is not an amount"))?;
        let fitid = t
            .text(&["FITID"])
            .ok_or_else(|| out.at(t.at, "the transaction has no FITID"))?;
        let to = t.get("BANKACCTTO").or_else(|| t.get("CCACCTTO"));
        let paid_to = to
            .map(|to| {
                out.account(
                    to.text(&["BANKID"]).unwrap_or(""),
                    to.text(&["ACCTID"]).unwrap_or(""),
                    to.at,
                )
            })
            .transpose()?;
        let name = t
            .text(&["NAME"])
            .or_else(|| t.text(&["PAYEE", "NAME"]))
            .or_else(|| t.text(&["MEMO"]));
        let payout = t
            .text(&["MEMO"])
            .and_then(|m| m.split_whitespace().find(|w| w.starts_with("po_")));
        let e = Entry {
            at: t.at,
            id: Id::Bank(fitid),
            day,
            amount_minor,
            currency,
            name,
            party_id: t
                .text(&["PAYEEID"])
                .or_else(|| t.text(&["EXTDPAYEE", "PAYEEID"])),
            payout,
            paid_to,
            status: None,
            references: Vec::new(),
        };
        out.push(&own, e)?;
    }
    out.statement(number, currency, closing);
    Ok(())
}
