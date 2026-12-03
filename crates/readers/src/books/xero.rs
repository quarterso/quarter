// SPDX-License-Identifier: Apache-2.0
// Xero report exports: debits read as positive, credits as negative.

use super::{Dialect, Head, Report, System};

pub(super) const DIALECT: Dialect = Dialect {
    system: System::Xero,
    edition: "Xero",
    date_format: "%d %b %Y",
    date: &["date"],
    kind: &["source"],
    num: &["reference"],
    party: &["contact"],
    account: &["account"],
    split: &[],
    amount: &[],
    debit: &["debit"],
    credit: &["credit"],
    journal: &["journal number"],
    list_name: &["*name", "name"],
    list_type: &["*type", "type"],
    as_of: ("as at ", "%d %B %Y"),
    coded: true,
    types: &[&[
        ("receivable invoice", "invoice", 0),
        ("receivable payment", "payment", 1),
        ("receive money", "payment", 1),
        ("receivable credit note", "refund", 0),
        ("payable invoice", "bill", 0),
        ("payable payment", "bill_payment", -1),
        ("spend money", "payment", -1),
        ("bank transfer", "transfer", 0),
    ]],
    detect,
};

fn detect(h: &Head) -> Option<Report> {
    let has = |names: &[&str]| h.has(names);
    if has(&["*code", "code"]) && has(DIALECT.list_name) && has(DIALECT.list_type) {
        return Some(Report::AccountList);
    }
    let entries = has(DIALECT.debit) && has(DIALECT.credit);
    if !entries {
        return None;
    }
    if !has(DIALECT.date) {
        return (has(DIALECT.account)
            && h.title.contains("trial balance")
            && h.title.contains(DIALECT.as_of.0))
        .then_some(Report::TrialBalance);
    }
    if !has(DIALECT.kind) {
        return None;
    }
    Some(if has(DIALECT.journal) && has(DIALECT.account) {
        Report::Journal
    } else {
        Report::GeneralLedger
    })
}
