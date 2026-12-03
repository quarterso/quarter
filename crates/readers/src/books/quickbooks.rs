// SPDX-License-Identifier: Apache-2.0
// QuickBooks Online and QuickBooks Desktop report exports.

use super::{Dialect, Head, Report, System};

const TYPES: &[(&str, &str, i8)] = &[
    ("invoice", "invoice", 0),
    ("payment", "payment", 1),
    ("sales receipt", "payment", 1),
    ("deposit", "payment", 1),
    ("refund", "refund", -1),
    ("refund receipt", "refund", -1),
    ("credit memo", "refund", 0),
    ("bill", "bill", 0),
    ("bill payment", "bill_payment", -1),
    ("bill payment (check)", "bill_payment", -1),
    ("bill payment (credit card)", "bill_payment", -1),
    ("expense", "payment", -1),
    ("check", "payment", -1),
    ("credit card expense", "payment", -1),
    ("transfer", "transfer", 0),
];

// The names QuickBooks Desktop gives the same transactions.
const DESKTOP_TYPES: &[(&str, &str, i8)] = &[
    ("bill pmt -check", "bill_payment", -1),
    ("bill pmt -ccard", "bill_payment", -1),
    ("credit card charge", "payment", -1),
    ("liability check", "payment", -1),
];

pub(super) const DIALECT: Dialect = Dialect {
    system: System::QuickBooks,
    edition: "QuickBooks Online",
    date_format: "%m/%d/%Y",
    date: &["date", "transaction date"],
    kind: &["transaction type"],
    num: &["num", "no."],
    party: &["name"],
    account: &["account", "distribution account"],
    split: &["split"],
    amount: &["amount"],
    debit: &["debit"],
    credit: &["credit"],
    journal: &[],
    list_name: &["account", "full name"],
    list_type: &["type", "account type"],
    as_of: ("as of ", "%B %d, %Y"),
    coded: false,
    types: &[TYPES],
    detect,
};

// Desktop heads each account in an indent column and names the transaction type Type.
pub(super) const DESKTOP: Dialect = Dialect {
    edition: "QuickBooks Desktop",
    kind: &["type"],
    account: &[],
    list_name: &["account"],
    list_type: &["type"],
    types: &[TYPES, DESKTOP_TYPES],
    detect: desktop,
    ..DIALECT
};

fn detect(h: &Head) -> Option<Report> {
    let books = |names: &[&str]| h.has(names);
    if books(&["detail type"]) && books(DIALECT.list_name) {
        return Some(Report::AccountList);
    }
    let entries = books(DIALECT.debit) && books(DIALECT.credit);
    let unnamed =
        h.cells.first().is_some_and(String::is_empty) || h.title.contains(DIALECT.as_of.0);
    if unnamed && entries && h.title.contains("trial balance") {
        return Some(Report::TrialBalance);
    }
    if !books(DIALECT.kind) || !books(DIALECT.date) {
        return None;
    }
    // A transaction list puts each transaction on one row, naming both its account and the other side.
    if books(DIALECT.split) && books(&["account"]) {
        Some(Report::TransactionList)
    } else if books(&["split", "split account"]) {
        Some(Report::GeneralLedger)
    } else if books(&["account"]) && entries {
        Some(Report::Journal)
    } else {
        None
    }
}

fn desktop(h: &Head) -> Option<Report> {
    let books = |names: &[&str]| h.has(names);
    let amounts = books(DIALECT.amount) || books(DIALECT.debit) && books(DIALECT.credit);
    if books(DESKTOP.kind) && books(&["date"]) && books(DIALECT.split) && amounts {
        return Some(Report::GeneralLedger);
    }
    (books(DESKTOP.list_name) && books(DESKTOP.list_type) && !books(DIALECT.date))
        .then_some(Report::AccountList)
}
