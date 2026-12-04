// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use roxmltree::{Document, Node};

use super::{Entry, Id, Out, hash, iso_currency};
use crate::{Error, SAMPLE, day, minor, places, spoken};

const NAMESPACE: &str = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.";
// The elements a statement and an entry hold from .02 to .12; anything else is a change this reader has not seen.
const STMT: [&str; 17] = [
    "Id",
    "StmtPgntn",
    "ElctrncSeqNb",
    "RptgSeq",
    "LglSeqNb",
    "CreDtTm",
    "FrToDt",
    "CpyDplctInd",
    "RptgSrc",
    "Acct",
    "RltdAcct",
    "Intrst",
    "Bal",
    "TxsSummry",
    "Ntry",
    "AddtlStmtInf",
    "SplmtryData",
];
const NTRY: [&str; 19] = [
    "NtryRef",
    "Amt",
    "CdtDbtInd",
    "RvslInd",
    "Sts",
    "BookgDt",
    "ValDt",
    "AcctSvcrRef",
    "Avlbty",
    "BkTxCd",
    "ComssnWvrInd",
    "AddtlInfInd",
    "AmtDtls",
    "Chrgs",
    "TechInptChanl",
    "Intrst",
    "CardTx",
    "NtryDtls",
    "AddtlNtryInf",
];

// Where ISO 20022 keeps a party's own id, an organisation's before a person's.
const ID_PATHS: &[&[&str]] = &[
    &["Id", "OrgId", "Othr", "Id"],
    &["Id", "OrgId", "LEI"],
    &["Id", "OrgId", "AnyBIC"],
    &["Id", "OrgId", "BICOrBEI"],
    &["Id", "PrvtId", "Othr", "Id"],
];

// A batch transaction, its signed amount and its id.
type Part<'a, 'i> = (Option<Node<'a, 'i>>, i64, String);

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|c| c.tag_name().name() == name)
}

fn path<'a, 'i>(node: Node<'a, 'i>, names: &[&str]) -> Option<Node<'a, 'i>> {
    names.iter().try_fold(node, |n, name| child(n, name))
}

fn text<'a>(node: Node<'a, '_>, names: &[&str]) -> Option<&'a str> {
    path(node, names)?.text().map(str::trim)
}

fn all<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |c| c.tag_name().name() == name)
}

// Every transaction's details an entry holds, in document order.
fn details<'a, 'i>(ntry: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    all(ntry, "NtryDtls")
        .flat_map(|d| all(d, "TxDtls"))
        .collect()
}

fn own_amount<'a, 'i>(tx: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    child(tx, "Amt").or_else(|| path(tx, &["AmtDtls", "TxAmt", "Amt"]))
}

// The other party's name, own id and account in one transaction's details: the creditor of a debit, the debtor of a credit.
fn other_party<'a>(tx: Option<Node<'a, '_>>, debit: bool) -> [Option<&'a str>; 3] {
    let (party, account) = if debit {
        ("Cdtr", "CdtrAcct")
    } else {
        ("Dbtr", "DbtrAcct")
    };
    let parties = tx.and_then(|t| child(t, "RltdPties"));
    // From .08 on the party sits under Pty.
    let who = parties
        .and_then(|p| child(p, party))
        .map(|p| child(p, "Pty").unwrap_or(p));
    let name = who.and_then(|p| text(p, &["Nm"]));
    let party_id = who
        .and_then(|p| ID_PATHS.iter().find_map(|at| text(p, at)))
        .filter(|id| !id.is_empty());
    let paid_to = parties
        .and_then(|p| path(p, &[account, "Id"]))
        .and_then(|id| text(id, &["IBAN"]).or_else(|| text(id, &["Othr", "Id"])));
    [name, party_id, paid_to]
}

// The bank's reference, then each cited transaction's end-to-end reference, each once.
fn cited_references<'a>(
    ntry: Node<'a, '_>,
    cited: &[Node<'a, '_>],
) -> Vec<(&'static str, &'a str)> {
    let mut refs: Vec<(&'static str, &'a str)> = Vec::new();
    let each = std::iter::once(("bank", text(ntry, &["AcctSvcrRef"]))).chain(
        cited
            .iter()
            .map(|t| ("end_to_end", text(*t, &["Refs", "EndToEndId"]))),
    );
    for (kind, r) in each {
        if let Some(r) = r
            && !refs.contains(&(kind, r))
        {
            refs.push((kind, r));
        }
    }
    refs
}

struct Reader<'a, 'b> {
    doc: &'a Document<'a>,
    out: &'a mut Out<'b>,
    // Rows are counted forward from the last one, as entries come in document order.
    pos: usize,
    row: usize,
    // How often each account's bank ref, as keyed, has been read so far.
    refs: HashMap<String, usize>,
}

impl Reader<'_, '_> {
    fn row(&mut self, node: Node) -> usize {
        let pos = node.range().start;
        if pos < self.pos {
            (self.pos, self.row) = (0, 1);
        }
        let skipped = &self.doc.input_text()[self.pos..pos];
        self.row += skipped.bytes().filter(|&b| b == b'\n').count();
        self.pos = pos;
        self.row
    }

    fn at(&self, node: Node, why: &str) -> Error {
        self.out
            .at(self.doc.text_pos_at(node.range().start).row as usize, why)
    }

    // Keyed without its status, so a pending entry books in place.
    fn unstatused(&self, ntry: Node) -> String {
        let (input, r) = (self.doc.input_text(), ntry.range());
        match child(ntry, "Sts").map(|n| n.range()) {
            Some(sts) => [&input[r.start..sts.start], &input[sts.end..r.end]].concat(),
            None => input[r].to_owned(),
        }
    }

    fn sign(&self, parent: Node, value: i64) -> Result<i64, Error> {
        match text(parent, &["CdtDbtInd"]) {
            Some("CRDT") => Ok(value),
            Some("DBIT") => Ok(-value),
            _ => Err(self.at(parent, "CdtDbtInd is not CRDT or DBIT")),
        }
    }

    fn decimal(&self, node: Node, places: i32) -> Result<i64, Error> {
        node.text()
            .map(str::trim)
            .filter(|t| !t.starts_with(['-', '+']))
            .and_then(|t| minor(t, places))
            .ok_or_else(|| self.at(node, "the amount is not a decimal amount"))
    }

    // An Amt element with its currency and its CdtDbtInd sibling, credit positive.
    fn signed(&self, parent: Node) -> Result<(i64, String), Error> {
        let amt = child(parent, "Amt").ok_or_else(|| self.at(parent, "an amount is missing"))?;
        let (value, currency) = self.amount(amt)?;
        Ok((self.sign(parent, value)?, currency))
    }

    fn amount(&self, amt: Node) -> Result<(i64, String), Error> {
        let currency = amt
            .attribute("Ccy")
            .filter(|c| iso_currency(c))
            .ok_or_else(|| self.at(amt, "the amount has no 3-letter Ccy"))?;
        Ok((self.decimal(amt, places(currency))?, currency.into()))
    }

    // A transaction's own amount, from .03 on beside its own CdtDbtInd, in .02 under AmtDtls; its sign the entry's where it gives none.
    fn part(&self, tx: Node, ntry: Node) -> Result<(i64, String), Error> {
        let amt = own_amount(tx)
            .ok_or_else(|| self.at(tx, "a transaction in a batch entry has no amount"))?;
        let (value, currency) = self.amount(amt)?;
        let signer = if child(tx, "CdtDbtInd").is_some() {
            tx
        } else {
            ntry
        };
        Ok((self.sign(signer, value)?, currency))
    }

    // A batch entry's transactions, each with its amount, or None when they cannot stand for the entry: one in
    // another currency, or amounts that do not sum exactly to the entry's.
    fn parts<'a, 'i>(
        &self,
        ntry: Node<'a, 'i>,
        txs: &[Node<'a, 'i>],
        value: i64,
        ccy: &str,
        base: &str,
    ) -> Result<Option<Vec<Part<'a, 'i>>>, Error> {
        let mut parts = Vec::with_capacity(txs.len());
        let mut total = Some(0i64);
        for (n, tx) in txs.iter().enumerate() {
            let (amount, currency) = self.part(*tx, ntry)?;
            if currency != ccy {
                return Ok(None);
            }
            total = total.and_then(|t| t.checked_add(amount));
            parts.push((Some(*tx), amount, format!("{base}/{}", n + 1)));
        }
        Ok((total == Some(value)).then_some(parts))
    }

    fn balance(&self, stmt: Node, code: &str) -> Result<Option<i64>, Error> {
        all(stmt, "Bal")
            .find(|b| text(*b, &["Tp", "CdOrPrtry", "Cd"]) == Some(code))
            .map(|b| self.signed(b).map(|(v, _)| v))
            .transpose()
    }

    // The summary is optional; where given, its count, gross sum and net equal the entries'.
    fn totals(
        &self,
        stmt: Node,
        count: u64,
        sum: i64,
        net: i64,
        currency: &str,
    ) -> Result<(), Error> {
        let Some(totals) = path(stmt, &["TxsSummry", "TtlNtries"]) else {
            return Ok(());
        };
        let places = places(currency);
        if let Some(n) = text(totals, &["NbOfNtries"]) {
            let stated = n.parse::<u64>().map_err(|_| {
                self.at(
                    totals,
                    "the transaction summary's entry count is not a number",
                )
            })?;
            if stated != count {
                return Err(self.at(
                    totals,
                    &format!(
                        "the transaction summary states {stated} entries and the statement holds {count}: {SAMPLE}"
                    ),
                ));
            }
        }
        let differs = |what: &str, stated: i64, read: i64| {
            self.at(
                totals,
                &format!(
                    "the transaction summary's {what} does not equal the entries' (difference {}): {SAMPLE}",
                    spoken(i128::from(stated) - i128::from(read), currency)
                ),
            )
        };
        if let Some(s) = text(totals, &["Sum"]) {
            let stated = minor(s, places).ok_or_else(|| {
                self.at(
                    totals,
                    "the transaction summary's total is not a decimal amount",
                )
            })?;
            if stated != sum {
                return Err(differs("total", stated, sum));
            }
        }
        // .02 puts the net in TtlNetNtryAmt beside its CdtDbtInd; later versions nest both in TtlNetNtry.
        match child(totals, "TtlNetNtry")
            .map(|n| (n, child(n, "Amt")))
            .or_else(|| child(totals, "TtlNetNtryAmt").map(|a| (totals, Some(a))))
        {
            Some((parent, Some(amt))) => {
                let stated = self.sign(parent, self.decimal(amt, places)?)?;
                if stated != net {
                    return Err(differs("net", stated, net));
                }
            }
            Some((parent, None)) => return Err(self.at(parent, "an amount is missing")),
            None => {}
        }
        Ok(())
    }

    fn account_currency(&self, stmt: Node) -> Result<Option<String>, Error> {
        path(stmt, &["Acct", "Ccy"])
            .map(|ccy| {
                ccy.text()
                    .map(str::trim)
                    .filter(|c| iso_currency(c))
                    .map(str::to_owned)
                    .ok_or_else(|| self.at(ccy, "the currency is not a 3-letter ISO 4217 code"))
            })
            .transpose()
    }

    fn understood(&self, node: Node, known: &[&str]) -> Result<(), Error> {
        match node
            .children()
            .filter(Node::is_element)
            .find(|c| !known.contains(&c.tag_name().name()))
        {
            Some(c) => Err(self.at(
                c,
                &format!(
                    "the {} holds {}, which this reader does not understand, so the file is not read",
                    node.tag_name().name(),
                    crate::mask(c.tag_name().name())
                ),
            )),
            None => Ok(()),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn statement(&mut self, stmt: Node) -> Result<(), Error> {
        self.understood(stmt, &STMT)?;
        let id = path(stmt, &["Acct", "Id"])
            .ok_or_else(|| self.at(stmt, "the statement names no account"))?;
        let number = text(id, &["IBAN"])
            .or_else(|| text(id, &["Othr", "Id"]))
            .ok_or_else(|| self.at(id, "the account has no IBAN or other id"))?;
        let at = self.row(id);
        let own = self.out.account("", number, at)?;
        let (opening, closing) = (self.balance(stmt, "OPBD")?, self.balance(stmt, "CLBD")?);
        let (mut count, mut sum, mut net, mut booked) = (0u64, 0i64, 0i64, 0i64);
        let mut currency = self.account_currency(stmt)?;
        for ntry in all(stmt, "Ntry") {
            self.understood(ntry, &NTRY)?;
            let (value, ccy) = self.signed(ntry)?;
            if *currency.get_or_insert_with(|| ccy.clone()) != ccy {
                return Err(self.at(ntry, "the entry's currency is not the account's"));
            }
            count += 1;
            sum = sum
                .checked_add(value.abs())
                .ok_or_else(|| self.at(ntry, "the amounts overflow"))?;
            net += value;
            let sts = text(ntry, &["Sts", "Cd"]).or_else(|| text(ntry, &["Sts"]));
            let status = match sts {
                Some("BOOK") => None,
                Some("PDNG") => Some("pending"),
                Some("INFO") => {
                    self.out.skipped += 1;
                    continue;
                }
                _ => return Err(self.at(ntry, "the entry status is not BOOK, PDNG or INFO")),
            };
            if status.is_none() {
                booked += value;
            }
            let when = text(ntry, &["BookgDt", "Dt"])
                .or_else(|| text(ntry, &["BookgDt", "DtTm"]))
                .or_else(|| text(ntry, &["ValDt", "Dt"]))
                .or_else(|| text(ntry, &["ValDt", "DtTm"]));
            let day = when
                .and_then(day)
                .ok_or_else(|| self.at(ntry, "the entry has no booking or value date"))?;
            let at = self.row(ntry);
            // NtryRef is unique only within its statement, so its day scopes it.
            let scoped = text(ntry, &["NtryRef"]).map(|r| format!("{day}:{r}"));
            let (mut base, bank) = match (text(ntry, &["AcctSvcrRef"]), scoped) {
                (Some(r), _) => (r.to_owned(), true),
                (None, Some(r)) => (r, true),
                (None, None) => (self.unstatused(ntry), false),
            };
            // A bank can repeat its ref: on each part of one collective credit, or one NtryRef for a day's entries.
            // The first entry keeps the plain ref, so every file read before keeps its ids. A later one adds a hash
            // of its own text, and an entry whose text repeats too, as two equal card payments, adds its place
            // among them. A copy the statement's balances do not hold is still refused by the balance check.
            if bank {
                if self.refs.contains_key(&format!("{own}:{base}")) {
                    base = format!("{base}|{}", hash(&self.unstatused(ntry)));
                }
                let n = self.refs.entry(format!("{own}:{base}")).or_insert(0);
                *n += 1;
                if *n > 1 {
                    base = format!("{base}#{n}");
                }
            }
            let txs = details(ntry);
            // A batch entry is one record per transaction, so each party and each repeat is seen, but only when every
            // transaction gives its amount and they sum exactly to the entry. Otherwise the entry stays one record
            // that cites every transaction's reference and names no one party.
            let parts = if txs.len() > 1 && txs.iter().all(|t| own_amount(*t).is_some()) {
                self.parts(ntry, &txs, value, &ccy, &base)?
            } else {
                None
            };
            let split = parts.is_some();
            let parts = if let Some(parts) = parts {
                let whole = if bank { base.clone() } else { hash(&base) };
                self.out.split.push(format!("{own}:{whole}"));
                parts
            } else {
                vec![(txs.first().copied(), value, base)]
            };
            for (tx, amount, id) in parts {
                // The transactions this record stands for: its own, or every one of an entry kept whole.
                let cited: Vec<Node<'_, '_>> = if split {
                    tx.into_iter().collect()
                } else {
                    txs.clone()
                };
                let one = match cited.as_slice() {
                    [t] => Some(*t),
                    _ => None,
                };
                let [name, party_id, paid_to] = other_party(one, amount < 0);
                let name = name
                    .or_else(|| one.filter(|_| split).and_then(|t| text(t, &["AddtlTxInf"])))
                    .or_else(|| text(ntry, &["AddtlNtryInf"]));
                let paid_to = paid_to.map(|n| self.out.account("", n, at)).transpose()?;
                let e = Entry {
                    at,
                    id: if bank { Id::Bank(&id) } else { Id::Text(&id) },
                    day,
                    amount_minor: amount,
                    currency: &ccy,
                    name,
                    party_id,
                    // The remittance text, the end-to-end reference or the entry note can carry a Stripe payout id.
                    payout: super::payout_in(
                        cited
                            .iter()
                            .flat_map(|t| {
                                [
                                    text(*t, &["RmtInf", "Ustrd"]),
                                    text(*t, &["Refs", "EndToEndId"]),
                                ]
                            })
                            .chain([text(ntry, &["AddtlNtryInf"])]),
                    ),
                    paid_to,
                    status,
                    references: cited_references(ntry, &cited),
                };
                self.out.push(&own, e)?;
            }
        }
        let currency = currency.unwrap_or_else(|| "USD".into());
        self.totals(stmt, count, sum, net, &currency)?;
        if let (Some(open), Some(close)) = (opening, closing)
            && open.checked_add(booked) != Some(close)
        {
            let gap = i128::from(close) - i128::from(open) - i128::from(booked);
            return Err(self.at(
                stmt,
                &format!(
                    "the opening balance plus the booked entries does not equal the closing balance (difference {}): {SAMPLE}",
                    spoken(gap, &currency)
                ),
            ));
        }
        self.out.statement(number, &currency, closing);
        Ok(())
    }
}

pub(super) fn read(text: &str, out: &mut Out) -> Result<(), Error> {
    let doc = Document::parse(text)
        .map_err(|e| out.refuse(&format!("it is not well-formed XML (line {})", e.pos().row)))?;
    let root = doc.root_element();
    let version = root
        .tag_name()
        .namespace()
        .and_then(|ns| ns.strip_prefix(NAMESPACE))
        .filter(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_digit()));
    if root.tag_name().name() != "Document" || version.is_none() {
        return Err(out.refuse("it is not a camt.053 document"));
    }
    let body =
        child(root, "BkToCstmrStmt").ok_or_else(|| out.refuse("it holds no BkToCstmrStmt"))?;
    let mut reader = Reader {
        doc: &doc,
        out,
        pos: 0,
        row: 1,
        refs: HashMap::new(),
    };
    let mut any = false;
    for stmt in all(body, "Stmt") {
        reader.statement(stmt)?;
        any = true;
    }
    if !any {
        return Err(reader.out.refuse("it holds no statement"));
    }
    Ok(())
}
