// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{Value, json};
use time::macros::date;

use super::{Book, Given, Report, System, read, read_given};
use crate::Error;

const FILES: [(&str, System, Report); 8] = [
    (
        "quickbooks-general-ledger.csv",
        System::QuickBooks,
        Report::GeneralLedger,
    ),
    (
        "quickbooks-journal.csv",
        System::QuickBooks,
        Report::Journal,
    ),
    (
        "quickbooks-trial-balance.csv",
        System::QuickBooks,
        Report::TrialBalance,
    ),
    (
        "quickbooks-account-list.csv",
        System::QuickBooks,
        Report::AccountList,
    ),
    (
        "xero-general-ledger.csv",
        System::Xero,
        Report::GeneralLedger,
    ),
    ("xero-journal.csv", System::Xero, Report::Journal),
    ("xero-trial-balance.csv", System::Xero, Report::TrialBalance),
    (
        "xero-chart-of-accounts.csv",
        System::Xero,
        Report::AccountList,
    ),
];

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../fixtures/books/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn book(name: &str) -> Book {
    read(&sample(name), "USD").unwrap()
}

fn cash(account: &str) -> bool {
    [
        "Mercury Checking",
        "Mercury Savings",
        "Business Bank Account",
        "Savings Account",
    ]
    .contains(&account)
}

fn by_id(b: &Book) -> BTreeMap<String, Value> {
    b.records(cash)
        .into_iter()
        .map(|r| (r["external_id"].as_str().unwrap().to_owned(), r))
        .collect()
}

fn refused(text: &str, why: &str) {
    match read(text.as_bytes(), "USD") {
        Err(e @ Error::Csv(_)) => assert!(e.to_string().contains(why), "{e}"),
        Err(e) => panic!("{e}"),
        Ok(b) => panic!("read {:?} {:?}", b.system, b.report),
    }
}

#[test]
fn each_export_is_known_by_its_system_and_report() {
    for (name, system, report) in FILES {
        let b = book(name);
        assert_eq!((b.system, b.report), (system, report), "{name}");
    }
}

#[test]
fn a_quickbooks_general_ledger_reads_twelve_months_of_records() {
    let b = book("quickbooks-general-ledger.csv");
    let records = by_id(&b);
    assert_eq!(records.len(), 111);
    assert_eq!(b.skipped, BTreeMap::from([("Journal Entry".to_owned(), 4)]));
    let months: BTreeSet<&str> = records
        .values()
        .map(|r| &r["occurred_at"].as_str().unwrap()[..7])
        .collect();
    assert_eq!(months.len(), 12);
    assert_eq!(
        records["invoice-1001-2025-11-01"],
        json!({"type": "invoice", "external_id": "invoice-1001-2025-11-01", "occurred_at": "2025-11-01",
               "amount_minor": 1_200_000, "currency": "USD",
               "counterparty": {"name": "Brightfen Labs Inc.", "external_id": "brightfen-labs-inc"}})
    );
    let kinds: BTreeMap<&str, usize> = records.values().fold(BTreeMap::new(), |mut m, r| {
        *m.entry(r["type"].as_str().unwrap()).or_default() += 1;
        m
    });
    assert_eq!(
        kinds,
        BTreeMap::from([
            ("bill", 12),
            ("bill_payment", 12),
            ("invoice", 24),
            ("payment", 60),
            ("refund", 1),
            ("transfer", 2)
        ])
    );
    let deposit = |records: &[Value]| {
        records
            .iter()
            .find(|r| r["occurred_at"] == "2025-11-23")
            .unwrap()["amount_minor"]
            .clone()
    };
    assert_eq!(deposit(&b.records(cash)), json!(465_720));
    assert_eq!(deposit(&b.records(|_| false)), json!(480_000));
    let rent = records
        .values()
        .find(|r| r["counterparty"]["name"] == "Harbor Lane Properties")
        .unwrap();
    assert_eq!(rent["amount_minor"], -450_000);
}

#[test]
fn a_xero_general_ledger_reads_twelve_months_of_records() {
    let b = book("xero-general-ledger.csv");
    let records = by_id(&b);
    assert_eq!(records.len(), 123);
    assert_eq!(
        b.skipped,
        BTreeMap::from([("Manual Journal".to_owned(), 4)])
    );
    assert_eq!(
        records["receivable-payment-inv-0001-2025-11-14"]["amount_minor"],
        1_200_000
    );
    let payout = records
        .values()
        .find(|r| r["type"] == "transfer" && r["occurred_at"] == "2025-11-23")
        .unwrap();
    assert_eq!(payout["amount_minor"], 465_720);
    assert!(payout.get("counterparty").is_none());
    assert_eq!(
        b.accounts
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Accounts Payable",
            "Accounts Receivable",
            "Business Bank Account",
            "Customer Refunds",
            "Hosting",
            "Rent",
            "Sales",
            "Savings Account",
            "Stripe Fees",
            "Stripe Holding Account"
        ]
    );
}

#[test]
fn the_general_ledger_and_the_journal_read_as_the_same_records() {
    for system in ["quickbooks", "xero"] {
        let gl = book(&format!("{system}-general-ledger.csv"));
        let journal = book(&format!("{system}-journal.csv"));
        assert_eq!(by_id(&gl), by_id(&journal), "{system}");
        assert_eq!(gl.skipped, journal.skipped, "{system}");
    }
}

#[test]
fn a_trial_balance_stands_at_its_day_and_nets_to_zero() {
    for name in ["quickbooks-trial-balance.csv", "xero-trial-balance.csv"] {
        let b = book(name);
        assert_eq!(b.as_of.unwrap().to_string(), "2026-10-31", "{name}");
        let net: i64 = b.accounts.iter().filter_map(|a| a.balance_minor).sum();
        assert_eq!((net, b.accounts.len()), (0, 9), "{name}");
    }
    let xero = book("xero-trial-balance.csv");
    let chart = book("xero-chart-of-accounts.csv");
    let names: BTreeSet<&str> = chart.accounts.iter().map(|a| a.name.as_str()).collect();
    assert!(
        xero.accounts
            .iter()
            .all(|a| names.contains(a.name.as_str())),
        "the trial balance names accounts as the chart does, codes left off"
    );
    let stripe = xero
        .accounts
        .iter()
        .find(|a| a.name == "Stripe Holding Account")
        .unwrap();
    assert_eq!(stripe.balance_minor, Some(-25_000));
}

#[test]
fn account_lists_carry_each_accounts_type() {
    for (name, account, kind) in [
        (
            "quickbooks-account-list.csv",
            "Stripe Clearing",
            "Other Current Assets",
        ),
        (
            "xero-chart-of-accounts.csv",
            "Business Bank Account",
            "Bank",
        ),
    ] {
        let b = book(name);
        assert_eq!(b.accounts.len(), 11, "{name}");
        let a = b.accounts.iter().find(|a| a.name == account).unwrap();
        assert_eq!((a.kind.as_str(), a.balance_minor), (kind, None), "{name}");
        assert_eq!(b.records(cash), Vec::<Value>::new());
    }
}

#[test]
fn reading_the_same_export_twice_gives_the_same_records() {
    for (name, ..) in FILES {
        assert_eq!(book(name).records(cash), book(name).records(cash), "{name}");
    }
}

#[test]
fn names_and_accounts_holding_long_digit_runs_are_masked() {
    let text = ",Date,Transaction Type,Num,Name,Memo/Description,Split,Amount,Balance\n\
                Operating 4410028871,,,,,,,,\n\
                ,01/05/2026,Deposit,,Parkway 123456789,,Sales,10.00,10.00\n\
                Sales,,,,,,,,\n\
                ,01/05/2026,Deposit,,Parkway 123456789,,Operating 4410028871,-10.00,-10.00\n";
    let b = read(text.as_bytes(), "USD").unwrap();
    let names: Vec<&str> = b.accounts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Operating ****8871", "Sales"]);
    let records = b.records(|a| a == "Operating ****8871");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["counterparty"]["name"], "Parkway ****6789");
    assert_eq!(records[0]["amount_minor"], 1000);
}

#[test]
fn exports_quarter_cannot_read_are_refused_with_the_reason() {
    refused(
        "Date,Description,Amount\n01/02/2026,Coffee,-4.50\n",
        "no header",
    );
    refused(
        ",Date,Transaction Type,Num,Name,Memo/Description,Split,Amount,Balance\nChecking\n,2026.01.05,Deposit,,,,Sales,10.00,\n",
        "line 3: the date does not read as %m/%d/%Y",
    );
    refused(
        ",Date,Transaction Type,Num,Name,Memo/Description,Split,Amount,Balance\n,01/05/2026,Deposit,,,,Sales,10.00,\n",
        "line 2: no account heads this row",
    );
    refused(
        ",Date,Transaction Type,Num,Name,Memo/Description,Split,Amount,Balance\nChecking\n,01/05/2026,Deposit,,,,Sales,ten,\n",
        "line 3: the amount is not an amount Quarter can read",
    );
    refused(
        ",Date,Transaction Type,Num,Name,Memo/Description,Account,Debit,Credit\n,,,,,,Checking,10.00,\n",
        "line 2: the row continues no transaction",
    );
    refused(
        "Trial Balance\n\n,Debit,Credit\nChecking,10.00,\nSales,,10.00\n",
        "names the day it stands at",
    );
    refused(
        "Account,Type,Detail type\n",
        "no row after the header names an account",
    );
    // A UTF-16 byte order mark is named as UTF-16; other bytes that are not UTF-8 are said to be so.
    match read(&[0xff, 0xfe], "USD") {
        Err(e) => assert!(e.to_string().contains("UTF-16"), "{e}"),
        Ok(_) => panic!("read bytes that are not text"),
    }
    match read(&[0x41, 0xc3, 0x28], "USD") {
        Err(e) => assert!(e.to_string().contains("not UTF-8"), "{e}"),
        Ok(_) => panic!("read bytes that are not text"),
    }
    match read(&sample("quickbooks-journal.csv"), "US") {
        Err(e) => assert!(e.to_string().contains("--currency"), "{e}"),
        Ok(_) => panic!("read with a bad currency"),
    }
}

const QB_JOURNAL: &str = "Thimblequartz Inc.\nJournal\n\n,Date,Transaction Type,Num,Name,Memo/Description,Account,Debit,Credit\n";
const QB_LEDGER: &str = "Thimblequartz Inc.\nGeneral Ledger\n\n,Date,Transaction Type,Num,Name,Memo/Description,Split,Amount,Balance\n";

fn amounts(text: &str, bank: &str) -> Vec<(String, i64)> {
    read(text.as_bytes(), "USD")
        .unwrap()
        .records(|a| a == bank)
        .iter()
        .map(|r| {
            (
                r["external_id"].as_str().unwrap().to_owned(),
                r["amount_minor"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_bounced_payment_and_a_vendor_credit_carry_the_way_cash_moved() {
    let text = format!(
        "{QB_JOURNAL},11/14/2025,Payment,2001,Brightfen,,Mercury Checking,\"12,000.00\",\n\
         ,,,,,,Accounts Receivable (A/R),,\"12,000.00\"\n\
         ,11/20/2025,Payment,2001R,Brightfen,,Mercury Checking,,\"12,000.00\"\n\
         ,,,,,,Accounts Receivable (A/R),\"12,000.00\",\n\
         ,11/21/2025,Expense,,Harbor Lane,,Mercury Checking,50.00,\n\
         ,,,,,,Rent,,50.00\n\
         ,11/22/2025,Expense,,Harbor Lane,,Rent,\"4,500.00\",\n\
         ,,,,,,Mercury Checking,,\"4,500.00\"\n"
    );
    let got = amounts(&text, "Mercury Checking");
    let net: i64 = got.iter().map(|(_, v)| v).sum();
    assert_eq!(net, 5_000 - 450_000, "{got:?}");
    assert_eq!(got[1], ("payment-2001r-2025-11-20".to_owned(), -1_200_000));
}

#[test]
fn exports_that_do_not_balance_are_refused() {
    let gl = String::from_utf8(sample("quickbooks-general-ledger.csv")).unwrap();
    let lines: Vec<&str> = gl.lines().collect();
    let revenue_only = [&lines[..5], &lines[180..218]].concat().join("\n");
    refused(&revenue_only, "does not balance");
    refused(&lines[..120].join("\n"), "does not balance");
    refused(
        &format!(
            "{QB_JOURNAL},11/01/2025,Invoice,1001,Brightfen,,Accounts Receivable (A/R),\"12,000.00\",\n\
             ,,,,,,Subscription Revenue,,11.00\n"
        ),
        "line 5: the Invoice of 2025-11-01 number 1001 for Brightfen does not balance: debits of 12,000.00",
    );
    refused(
        "Thimblequartz Inc.\nTrial Balance\n\"As of October 31, 2026\"\n\n,Debit,Credit\n\
         Mercury Checking,\"195,960.58\",\nSubscription Revenue,,1.00\nTOTAL,\"195,960.58\",1.00\n",
        "the trial balance does not balance",
    );
}

#[test]
fn accounts_named_like_a_summary_row_are_kept() {
    let ledger = format!(
        "{QB_LEDGER}Chase Business,,,,,,,,\n\
         ,11/01/2025,Deposit,,,,Opening Balance Equity,\"10,000.00\",\"10,000.00\"\n\
         Total for Chase Business,,,,,,,\"$10,000.00\",\n\
         Opening Balance Equity,,,,,,,,\n\
         ,11/01/2025,Deposit,,,,Chase Business,\"-10,000.00\",\"-10,000.00\"\n\
         Total for Opening Balance Equity,,,,,,,\"$-10,000.00\",\nTOTAL,,,,,,,0.00,\n"
    );
    let journal = format!(
        "{QB_JOURNAL},11/01/2025,Deposit,D1,,,Chase Business,\"10,000.00\",\n\
         ,,,,,,Opening Balance Equity,,\"10,000.00\"\n"
    );
    for text in [&ledger, &journal] {
        let b = read(text.as_bytes(), "USD").unwrap();
        let names: Vec<&str> = b.accounts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Chase Business", "Opening Balance Equity"]);
        assert_eq!(
            b.records(|a| a == "Chase Business")[0]["amount_minor"],
            1_000_000
        );
    }
    let tb = read(
        b"Trial Balance\n\"As of October 31, 2026\"\n\n,Debit,Credit\nTotal Rewards Payable,,5.00\nChecking,5.00,\nTOTAL,5.00,5.00\n",
        "USD",
    )
    .unwrap();
    assert_eq!(tb.accounts[0].name, "Total Rewards Payable");
}

#[test]
fn same_day_transactions_alike_but_for_amount_stay_apart_in_a_general_ledger() {
    let ledger = format!(
        "{QB_LEDGER}Mercury Checking,,,,,,,,\n\
         ,11/02/2025,Expense,,Harbor Lane,,Rent,\"-4,500.00\",\"-4,500.00\"\n\
         ,11/02/2025,Expense,,Harbor Lane,,Rent,-100.00,\"-4,600.00\"\n\
         Rent,,,,,,,,\n\
         ,11/02/2025,Expense,,Harbor Lane,,Mercury Checking,\"4,500.00\",\"4,500.00\"\n\
         ,11/02/2025,Expense,,Harbor Lane,,Mercury Checking,100.00,\"4,600.00\"\n"
    );
    let journal = format!(
        "{QB_JOURNAL},11/02/2025,Expense,,Harbor Lane,,Rent,\"4,500.00\",\n\
         ,,,,,,Mercury Checking,,\"4,500.00\"\n\
         ,11/02/2025,Expense,,Harbor Lane,,Rent,100.00,\n\
         ,,,,,,Mercury Checking,,100.00\n"
    );
    let gl = amounts(&ledger, "Mercury Checking");
    assert_eq!(gl.len(), 2, "{gl:?}");
    assert_eq!(gl, amounts(&journal, "Mercury Checking"));
}

#[test]
fn a_trial_balance_is_known_by_its_title_not_its_first_header() {
    let b = read(
        b"Thimblequartz Inc.\nTrial Balance\n\"As of October 31, 2026\"\n\nAccount,Debit,Credit\nChecking,10.00,\nSales,,10.00\n",
        "USD",
    )
    .unwrap();
    assert_eq!(b.system, System::QuickBooks);
    refused(
        "Trial Balance\n\"As at October 31, 2026\"\n\nAccount,Debit,Credit\nChecking,10.00,\nSales,,10.00\n",
        "names the day it stands at",
    );
}

#[test]
fn skipped_transaction_types_are_masked() {
    let b = read(
        format!(
            "{QB_JOURNAL},11/01/2025,Payroll 123456789,1,Acme,,Cash,10.00,\n,,,,,,Wages,,10.00\n"
        )
        .as_bytes(),
        "USD",
    )
    .unwrap();
    assert_eq!(
        b.skipped,
        BTreeMap::from([("Payroll ****6789".to_owned(), 1)])
    );
}

#[test]
fn every_transaction_keeps_its_balanced_lines_and_they_sum_to_the_trial_balance() {
    for (ledger, trial) in [
        (
            "quickbooks-general-ledger.csv",
            "quickbooks-trial-balance.csv",
        ),
        ("quickbooks-journal.csv", "quickbooks-trial-balance.csv"),
        ("xero-general-ledger.csv", "xero-trial-balance.csv"),
        ("xero-journal.csv", "xero-trial-balance.csv"),
    ] {
        let b = book(ledger);
        let mut entries: BTreeMap<&str, i64> = BTreeMap::new();
        let mut accounts: BTreeMap<&str, i64> = BTreeMap::new();
        for p in &b.postings {
            *entries.entry(&p.entry).or_default() += p.amount_minor;
            *accounts.entry(&p.account).or_default() += p.amount_minor;
        }
        assert!(entries.values().all(|v| *v == 0), "{ledger}");
        let records: BTreeSet<String> = by_id(&b).into_keys().collect();
        let skipped: usize = b.skipped.values().sum();
        assert_eq!(entries.len(), records.len() + skipped, "{ledger}");
        for a in book(trial).accounts {
            let held = accounts.get(a.name.as_str()).copied().unwrap_or(0);
            assert_eq!(Some(held), a.balance_minor, "{ledger} {}", a.name);
        }
    }
}

const QB_LIST: &str = "Thimblequartz Inc.\nTransaction List by Date\n\n\
    ,Date,Transaction Type,Num,Posting,Name,Memo/Description,Account,Split,Amount\n";

#[test]
fn a_transaction_list_with_a_split_row_is_read_one_row_per_transaction_and_gives_no_ledger_lines() {
    let text = format!(
        "{QB_LIST},10/01/2026,Expense,,Yes,Harbor Lane,,Mercury Checking,Rent,\"-4,500.00\"\n\
         ,10/03/2026,Payment,2001,Yes,Brightfen Labs Inc.,,Mercury Checking,Accounts Receivable (A/R),\"12,000.00\"\n\
         ,10/05/2026,Bill,1001,Yes,Alder & Finch,,Accounts Payable (A/P),-Split-,\"-2,730.65\"\n\
         TOTAL,,,,,,,,,\"4,769.35\"\n"
    );
    let b = read(text.as_bytes(), "USD").unwrap();
    assert_eq!(
        (b.system, b.report),
        (System::QuickBooks, Report::TransactionList)
    );
    assert!(b.postings.is_empty() && b.one_side);
    assert_eq!(b.span, Some((date!(2026 - 10 - 01), date!(2026 - 10 - 05))));
    let got: Vec<(String, i64)> = b
        .records(cash)
        .iter()
        .map(|r| {
            (
                r["external_id"].as_str().unwrap().to_owned(),
                r["amount_minor"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0].1, -450_000);
    assert_eq!(got[1], ("payment-2001-2026-10-03".to_owned(), 1_200_000));
    assert_eq!(got[2], ("bill-1001".to_owned(), 273_065));
    refused(
        &format!("{QB_LIST},10/01/2026,Expense,,Yes,Harbor Lane,,,Rent,\"-4,500.00\"\n"),
        "line 5: no account heads this row (column \"account\"); export the list with the Account column",
    );
}

#[test]
fn a_transaction_list_naming_every_split_gives_the_general_ledger_s_lines() {
    let list = format!(
        "{QB_LIST},10/01/2026,Expense,,Yes,Harbor Lane,,Mercury Checking,Rent,\"-4,500.00\"\n\
         ,10/03/2026,Payment,2001,Yes,Brightfen Labs Inc.,,Mercury Checking,Accounts Receivable (A/R),\"12,000.00\"\n"
    );
    let ledger = format!(
        "{QB_LEDGER}Mercury Checking,,,,,,,,\n\
         ,10/01/2026,Expense,,Harbor Lane,,Rent,\"-4,500.00\",\"-4,500.00\"\n\
         ,10/03/2026,Payment,2001,Brightfen Labs Inc.,,Accounts Receivable (A/R),\"12,000.00\",\"7,500.00\"\n\
         Rent,,,,,,,,\n\
         ,10/01/2026,Expense,,Harbor Lane,,Mercury Checking,\"4,500.00\",\"4,500.00\"\n\
         Accounts Receivable (A/R),,,,,,,,\n\
         ,10/03/2026,Payment,2001,Brightfen Labs Inc.,,Mercury Checking,\"-12,000.00\",\"-12,000.00\"\n"
    );
    let lines = |text: &str| {
        let b = read(text.as_bytes(), "USD").unwrap();
        let mut got: Vec<(String, String, i64)> = b
            .postings
            .iter()
            .map(|p| (p.entry.clone(), p.account.clone(), p.amount_minor))
            .collect();
        got.sort();
        (b.report, b.span, got)
    };
    let (report, span, got) = lines(&list);
    assert_eq!(report, Report::TransactionList);
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!((span, got), (lines(&ledger).1, lines(&ledger).2));
}

#[test]
fn the_newer_general_ledger_heads_its_sections_in_the_distribution_account_column() {
    let newer = "Thimblequartz Inc.\nGeneral Ledger\n\n\
        Distribution account,Transaction date,Transaction type,Num,Name,Memo/Description,Split account,Amount,Balance\n\
        Mercury Checking,,,,,,,,\n\
        ,10/01/2026,Expense,,Harbor Lane,,Rent,\"-4,500.00\",\"-4,500.00\"\n\
        ,10/03/2026,Payment,2001,Brightfen Labs Inc.,,Accounts Receivable (A/R),\"12,000.00\",\"7,500.00\"\n\
        Total for Mercury Checking,,,,,,,\"7,500.00\",\n\
        Rent,,,,,,,,\n\
        ,10/01/2026,Expense,,Harbor Lane,,Mercury Checking,\"4,500.00\",\"4,500.00\"\n\
        Accounts Receivable (A/R),,,,,,,,\n\
        ,10/03/2026,Payment,2001,Brightfen Labs Inc.,,Mercury Checking,\"-12,000.00\",\"-12,000.00\"\n";
    let classic = format!(
        "{QB_LEDGER}Mercury Checking,,,,,,,,\n\
         ,10/01/2026,Expense,,Harbor Lane,,Rent,\"-4,500.00\",\"-4,500.00\"\n\
         ,10/03/2026,Payment,2001,Brightfen Labs Inc.,,Accounts Receivable (A/R),\"12,000.00\",\"7,500.00\"\n\
         Rent,,,,,,,,\n\
         ,10/01/2026,Expense,,Harbor Lane,,Mercury Checking,\"4,500.00\",\"4,500.00\"\n\
         Accounts Receivable (A/R),,,,,,,,\n\
         ,10/03/2026,Payment,2001,Brightfen Labs Inc.,,Mercury Checking,\"-12,000.00\",\"-12,000.00\"\n"
    );
    let b = read(newer.as_bytes(), "USD").unwrap();
    assert_eq!(b.report, Report::GeneralLedger);
    assert_eq!(b.postings.len(), 4);
    let got = amounts(newer, "Mercury Checking");
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got, amounts(&classic, "Mercury Checking"));
    refused(
        "Thimblequartz Inc.\nGeneral Ledger\n\n,Date,Transaction Type,Num,Name,Memo/Description,Split,Balance\n\
         Mercury Checking,,,,,,,\n",
        "the header has no Amount column, nor Debit and Credit",
    );
}

// A ledger whose payroll account has two sub-accounts, as a heading with indented children or by full name,
// and a row of the parent's own after them.
fn nested_ledger(nested: bool, parent_total: &str) -> String {
    let (wages, taxes) = if nested {
        ("   Wages", "   Taxes")
    } else {
        ("Payroll Expenses:Wages", "Payroll Expenses:Taxes")
    };
    let total = |name: &str| format!("{}Total for {name},,,,,,,", if nested { "   " } else { "" });
    [
        "Thimblequartz Inc.,,,,,,,,".to_owned(),
        "General Ledger,,,,,,,,".into(),
        ",Date,Transaction Type,Num,Name,Memo/Description,Split,Amount,Balance".into(),
        "Mercury Checking,,,,,,,,".into(),
        ",10/15/2026,Expense,,Gusto,,Payroll Expenses:Wages,\"-5,000.00\",\"-5,000.00\"".into(),
        ",10/15/2026,Expense,,IRS,,Payroll Expenses:Taxes,-400.00,\"-5,400.00\"".into(),
        ",10/16/2026,Expense,4,ADP,,Payroll Expenses,-75.00,\"-5,475.00\"".into(),
        "Total for Mercury Checking,,,,,,,\"-$5,475.00\",".into(),
        "Payroll Expenses,,,,,,,,".into(),
        format!("{taxes},,,,,,,,"),
        ",10/15/2026,Expense,,IRS,,Mercury Checking,400.00,400.00".into(),
        format!("{}\"$400.00\",", total("Taxes")),
        format!("{wages},,,,,,,,"),
        ",10/15/2026,Expense,,Gusto,,Mercury Checking,\"5,000.00\",\"5,000.00\"".into(),
        format!("{}\"$5,000.00\",", total("Wages")),
        ",10/16/2026,Expense,4,ADP,,Mercury Checking,75.00,75.00".into(),
        format!("{parent_total},,,,,,,\"$5,475.00\","),
    ]
    .join("\n")
        + "\n"
}

// Each Total row of the file, by the account it names, in minor units.
fn file_totals(text: &str) -> BTreeMap<String, i64> {
    text.lines()
        .filter_map(|l| {
            let cells: Vec<&str> = l.splitn(8, ',').collect();
            let name = cells[0].trim().strip_prefix("Total for ")?;
            let name = name.strip_suffix(" with sub-accounts").unwrap_or(name);
            let amount: String = cells[7]
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '-')
                .collect();
            Some((name.to_owned(), amount.parse().unwrap()))
        })
        .collect()
}

#[test]
fn a_ledger_with_sub_accounts_reads_each_under_its_full_name_and_sums_to_its_totals() {
    for nested in [true, false] {
        for parent in [
            "Total for Payroll Expenses",
            "Total for Payroll Expenses with sub-accounts",
        ] {
            let text = nested_ledger(nested, parent);
            let b =
                read(text.as_bytes(), "USD").unwrap_or_else(|e| panic!("{nested} {parent}: {e}"));
            assert_eq!(b.report, Report::GeneralLedger);
            let totals = file_totals(&text);
            assert_eq!(totals.len(), 4);
            for (name, total) in &totals {
                let read: i64 = b
                    .postings
                    .iter()
                    .filter(|p| {
                        let a = p.account.as_str();
                        a == name
                            || a.starts_with(&format!("{name}:"))
                            || a.ends_with(&format!(":{name}"))
                    })
                    .map(|p| p.amount_minor)
                    .sum();
                assert_eq!(read, *total, "{nested} {parent} {name}");
            }
            assert!(
                b.postings
                    .iter()
                    .any(|p| p.account == "Payroll Expenses:Taxes")
            );
            assert_eq!(b.entries.len(), 3);
        }
    }
}

// Sales receipts into the clearing account as (date, num, customer, amount).
fn receipts(rows: &[(&str, &str, &str, &str)]) -> Book {
    let mut text = QB_JOURNAL.to_owned();
    for (day, num, name, amount) in rows {
        let _ = write!(
            text,
            ",{day},Sales Receipt,{num},{name},,Stripe Clearing,{amount},\n,,,,,,Subscription Revenue,,{amount}\n"
        );
    }
    read(text.as_bytes(), "USD").unwrap()
}

fn settled(b: &mut Book, held: &[Value]) -> (Vec<String>, BTreeSet<String>) {
    let mut records = b.records(cash);
    b.settle(&mut records, held, &BTreeMap::new());
    let ids = records
        .iter()
        .map(|r| r["external_id"].as_str().unwrap().to_owned())
        .collect();
    (ids, b.postings.iter().map(|p| p.entry.clone()).collect())
}

#[test]
fn a_number_reused_on_another_day_is_another_record_and_one_held_by_its_number_alone_stays_one() {
    let sep = [
        ("09/03/2026", "1fhtea01", "Customer 9-1", "299.28"),
        ("09/04/2026", "1fhtea02", "Customer 9-2", "249.05"),
    ];
    let (ids, entries) = settled(&mut receipts(&sep), &[]);
    let dated = [
        "sales-receipt-1fhtea01-2026-09-03",
        "sales-receipt-1fhtea02-2026-09-04",
    ];
    assert_eq!(
        (ids, entries),
        (
            dated.map(String::from).to_vec(),
            dated.map(String::from).into()
        )
    );
    let oct = [("10/02/2026", "1fhtea01", "Customer 10-1", "359.99")];
    let (ids, _) = settled(&mut receipts(&oct), &[]);
    assert_eq!(ids, ["sales-receipt-1fhtea01-2026-10-02"]);
    let held: Vec<Value> = [("1fhtea01", "2026-09-03"), ("1fhtea02", "2026-09-04")]
        .iter()
        .map(|(num, day)| {
            json!({"type": "payment", "external_id": format!("sales-receipt-{num}"), "occurred_at": day,
                   "amount_minor": 1, "currency": "USD"})
        })
        .collect();
    let old = ["sales-receipt-1fhtea01", "sales-receipt-1fhtea02"];
    let (ids, entries) = settled(&mut receipts(&sep), &held);
    assert_eq!(
        (ids, entries),
        (old.map(String::from).to_vec(), old.map(String::from).into())
    );
    let (ids, _) = settled(&mut receipts(&oct), &held);
    assert_eq!(ids, ["sales-receipt-1fhtea01-2026-10-02"]);
}

#[test]
fn a_re_export_that_moves_a_receipts_date_updates_it_in_place() {
    let sep = [
        ("09/03/2026", "1fhtea01", "Customer 9-1", "299.28"),
        ("09/04/2026", "1fhtea02", "Customer 9-2", "249.05"),
    ];
    let mut first = receipts(&sep);
    let held = first.records(cash);
    first.settle(&mut held.clone(), &[], &BTreeMap::new());
    let moved = [sep[0], ("09/05/2026", "1fhtea02", "Customer 9-2", "249.05")];
    let kept = [
        "sales-receipt-1fhtea01-2026-09-03",
        "sales-receipt-1fhtea02-2026-09-04",
    ];
    let (ids, entries) = settled(&mut receipts(&moved), &held);
    assert_eq!(
        (ids, entries),
        (
            kept.map(String::from).to_vec(),
            kept.map(String::from).into()
        )
    );
    let old: Vec<Value> = [("1fhtea01", "2026-09-03"), ("1fhtea02", "2026-09-04")]
        .iter()
        .map(|(num, day)| {
            json!({"type": "payment", "external_id": format!("sales-receipt-{num}"), "occurred_at": day,
                   "amount_minor": 1, "currency": "USD"})
        })
        .collect();
    let (ids, _) = settled(&mut receipts(&moved), &old);
    assert_eq!(ids, ["sales-receipt-1fhtea01", "sales-receipt-1fhtea02"]);
    let oct = [("10/02/2026", "1fhtea02", "Customer 10-2", "249.05")];
    let (ids, _) = settled(&mut receipts(&oct), &held);
    assert_eq!(ids, ["sales-receipt-1fhtea02-2026-10-02"]);
}

// Each entry's postings by account, to see which rows were paired.
fn entries(b: &Book) -> BTreeSet<Vec<(String, i64)>> {
    let mut by: BTreeMap<&str, Vec<(String, i64)>> = BTreeMap::new();
    for p in &b.postings {
        by.entry(&p.entry)
            .or_default()
            .push((p.account.clone(), p.amount_minor));
    }
    by.into_values().collect()
}

fn pair(a: (&str, i64), b: (&str, i64)) -> Vec<(String, i64)> {
    let mut v = vec![(a.0.to_owned(), a.1), (b.0.to_owned(), b.1)];
    v.sort();
    v
}

#[test]
fn same_day_transfers_with_no_number_or_name_pair_by_their_split_account() {
    let ledger = format!(
        "{QB_LEDGER}Chase Payroll Checking,,,,,,,,\n\
         ,10/14/2026,Transfer,,,,Mercury Checking,\"20,000.00\",\"20,000.00\"\n\
         Total for Chase Payroll Checking,,,,,,,\"$20,000.00\",\n\
         Mercury Checking,,,,,,,,\n\
         ,10/14/2026,Transfer,,,,Stripe Clearing,\"3,381.27\",\"3,381.27\"\n\
         ,10/14/2026,Transfer,,,,Chase Payroll Checking,\"-20,000.00\",\"-16,618.73\"\n\
         Total for Mercury Checking,,,,,,,\"$-16,618.73\",\n\
         Stripe Clearing,,,,,,,,\n\
         ,10/14/2026,Transfer,,,,Mercury Checking,\"-3,381.27\",\"-3,381.27\"\n\
         Total for Stripe Clearing,,,,,,,\"$-3,381.27\",\nTOTAL,,,,,,,0.00,\n"
    );
    let b = read(ledger.as_bytes(), "USD").unwrap();
    assert_eq!(
        entries(&b),
        [
            pair(
                ("Chase Payroll Checking", 2_000_000),
                ("Mercury Checking", -2_000_000)
            ),
            pair(("Mercury Checking", 338_127), ("Stripe Clearing", -338_127)),
        ]
        .into()
    );
    let split = format!(
        "{QB_LEDGER}Mercury Checking,,,,,,,,\n\
         ,10/14/2026,Deposit,,,,-Split-,500.00,500.00\n\
         ,10/14/2026,Deposit,,,,Sales,200.00,700.00\n\
         Sales,,,,,,,,\n\
         ,10/14/2026,Deposit,,,,Mercury Checking,-200.00,-200.00\n\
         ,10/14/2026,Deposit,,,,Mercury Checking,-300.00,-500.00\n\
         Interest Earned,,,,,,,,\n\
         ,10/14/2026,Deposit,,,,Mercury Checking,-200.00,-200.00\n"
    );
    let b = read(split.as_bytes(), "USD").unwrap();
    assert_eq!(b.postings.iter().map(|p| p.amount_minor).sum::<i64>(), 0);
    assert!(
        entries(&b).contains(&pair(("Mercury Checking", 20_000), ("Sales", -20_000))),
        "{:?}",
        entries(&b)
    );
}

#[test]
fn same_day_xero_transfers_pair_by_their_amounts() {
    let ledger = "Account Transactions\nThimblequartz Ltd\nFor the period 1 October 2026 to 31 October 2026\n\n\
                  Date,Source,Contact,Description,Reference,Debit,Credit,Running Balance\n\
                  Business Bank Account\n\
                  14 Oct 2026,Bank Transfer,,Bank Transfer,,\"3,381.27\",,\"3,381.27\"\n\
                  14 Oct 2026,Bank Transfer,,Bank Transfer,,,\"20,000.00\",\"-16,618.73\"\n\
                  Payroll Account\n\
                  14 Oct 2026,Bank Transfer,,Bank Transfer,,\"20,000.00\",,\"20,000.00\"\n\
                  Stripe Clearing\n\
                  14 Oct 2026,Bank Transfer,,Bank Transfer,,,\"3,381.27\",\"-3,381.27\"\n";
    let b = read(ledger.as_bytes(), "GBP").unwrap();
    assert_eq!(
        entries(&b),
        [
            pair(
                ("Business Bank Account", 338_127),
                ("Stripe Clearing", -338_127)
            ),
            pair(
                ("Business Bank Account", -2_000_000),
                ("Payroll Account", 2_000_000)
            ),
        ]
        .into()
    );
}

#[test]
fn two_same_day_xero_receipts_from_one_contact_stay_two_transactions() {
    let ledger = "Account Transactions\nThimblequartz Ltd\nFor the period 1 October 2026 to 31 October 2026\n\n\
                  Date,Source,Contact,Description,Reference,Debit,Credit,Running Balance\n\
                  Business Bank Account\n\
                  12 Oct 2026,Receive Money,Thorndale,Receive Money,,\"5,881.04\",,\"5,881.04\"\n\
                  Stripe Clearing\n\
                  12 Oct 2026,Receive Money,Thorndale,Stripe sale,,122.13,,122.13\n\
                  Sales\n\
                  12 Oct 2026,Receive Money,Thorndale,Stripe sale,,,122.13,-122.13\n\
                  Consulting Income\n\
                  12 Oct 2026,Receive Money,Thorndale,Receive Money,,,\"5,881.04\",\"-5,881.04\"\n";
    let b = read(ledger.as_bytes(), "GBP").unwrap();
    assert_eq!(
        entries(&b),
        [
            pair(
                ("Business Bank Account", 588_104),
                ("Consulting Income", -588_104)
            ),
            pair(("Sales", -12_213), ("Stripe Clearing", 12_213)),
        ]
        .into()
    );
}

#[test]
fn a_ledger_that_really_does_not_balance_names_the_transaction_its_sides_and_their_difference() {
    let ledger = format!(
        "{QB_LEDGER}Mercury Checking,,,,,,,,\n\
         ,10/14/2026,Transfer,,,,Stripe Clearing,\"3,381.27\",\"3,381.27\"\n\
         Stripe Clearing,,,,,,,,\n\
         ,10/14/2026,Transfer,,,,Mercury Checking,\"-3,000.00\",\"-3,000.00\"\n"
    );
    refused(
        &ledger,
        "line 6: the Transfer of 2026-10-14 does not balance: debits of 3,381.27 to Mercury Checking and \
         credits of 3,000.00 to Stripe Clearing are 381.27 apart; export the whole report for every account, \
         or correct the transaction in the books",
    );
}

fn postings(b: &Book) -> Vec<(String, String, i64)> {
    b.postings
        .iter()
        .map(|p| (p.entry.clone(), p.account.clone(), p.amount_minor))
        .collect()
}

#[test]
fn a_report_footer_is_counted_and_never_read_as_an_entry() {
    let footers = [
        (
            "\n,TOTAL,,,,,,\"$9.00\",\"$9.00\"\n\n\nAccrual basis Sunday, November 29, 2026 09:14 AM GMT-08:00\n",
            2,
        ),
        (
            "\nTOTAL\n\nCash Basis\nSunday, November 29, 2026 09:14 AM GMT-08:00\n\n",
            3,
        ),
        ("\nAccrual Basis Monday, November 30, 2026 07:02 PM\n", 1),
    ];
    for (name, ..) in FILES {
        let plain = book(name);
        for (footer, n) in footers {
            let text = String::from_utf8(sample(name)).unwrap() + footer;
            let b = read(text.as_bytes(), "USD").unwrap();
            assert_eq!(b.footer_rows, plain.footer_rows + n, "{name} {footer:?}");
            assert_eq!(postings(&b), postings(&plain), "{name}");
            assert_eq!(b.records(cash), plain.records(cash), "{name}");
            let accounts = |b: &Book| {
                b.accounts
                    .iter()
                    .map(|a| (a.name.clone(), a.balance_minor))
                    .collect::<Vec<_>>()
            };
            assert_eq!(accounts(&b), accounts(&plain), "{name}");
        }
    }
}

#[test]
fn a_malformed_row_before_or_inside_a_footer_is_still_refused() {
    let journal = String::from_utf8(sample("xero-journal.csv")).unwrap();
    for tail in [
        "99,45 Nov 2026,Spend Money,,,Rent,,1.00,\nAccrual basis Sunday, November 29, 2026 09:14 AM GMT-08:00\n",
        "Accrual basis Sunday, November 29, 2026 09:14 AM GMT-08:00\n99,45 Nov 2026,Spend Money,,,Rent,,1.00,\n",
    ] {
        refused(&(journal.clone() + tail), "the date does not read");
    }
}

#[test]
fn the_last_accounts_total_is_its_section_not_the_report_footer() {
    let plain = book("quickbooks-general-ledger.csv");
    let text = String::from_utf8(sample("quickbooks-general-ledger.csv")).unwrap()
        + "\n\n\"Accrual basis Sunday, November 29, 2026 05:58 PM GMT-08:00\"\n";
    let footed = read(text.as_bytes(), "USD").unwrap();
    assert_eq!((plain.footer_rows, footed.footer_rows), (1, 2));
    assert_eq!(postings(&footed), postings(&plain));
}

#[test]
fn a_ledger_with_no_entry_reads_as_the_period_its_title_states() {
    let quiet = |title: &str| {
        let text = format!(
            "Thimblequartz Inc.\nGeneral Ledger\n{title}\n\n,Date,Transaction Type,Num,Name,Memo/Description,\
             Split,Amount,Balance\nTOTAL,,,,,,,0.00,\n"
        );
        read(text.as_bytes(), "USD").map(|b| (b.entries.len(), b.postings.len(), b.span))
    };
    let april = Some((date!(2026 - 04 - 01), date!(2026 - 04 - 30)));
    for title in [
        "April 2026",
        "April 1 - April 30, 2026",
        "April 1, 2026 - April 30, 2026",
        "1 April 2026 to 30 April 2026",
        "April 1-30, 2026",
        "\"April 1-30, 2026\"",
    ] {
        assert_eq!(quiet(title).unwrap(), (0, 0, april), "{title}");
    }
    assert_eq!(
        quiet("February 2028").unwrap().2,
        Some((date!(2028 - 02 - 01), date!(2028 - 02 - 29)))
    );
    let modern = "Harrow Lane Ceramics\nGeneral Ledger\n\"August 1-31, 2026\"\n\nDistribution account,Transaction date,\
        Transaction type,Num,Name,Memo/Description,Split account,Debit,Credit,Balance\n";
    assert_eq!(
        read(modern.as_bytes(), "USD").unwrap().span,
        Some((date!(2026 - 08 - 01), date!(2026 - 08 - 31)))
    );
    let e = quiet("All Dates").err().unwrap().to_string();
    assert!(e.contains("its title names no period"), "{e}");
}

// One invented month: each row is (account heading, date, type, num, name, split, amount with debits positive).
const MONTH: [(&str, &str, &str, &str, &str, &str, i64); 12] = [
    (
        "Harbor Checking",
        "11/06/2026",
        "Deposit",
        "",
        "Card Processor",
        "Card Clearing",
        7760,
    ),
    (
        "Harbor Checking",
        "11/09/2026",
        "Bill Payment (Check)",
        "3301",
        "Brookfield Clay",
        "Accounts Payable (A/P)",
        -12000,
    ),
    (
        "Card Clearing",
        "11/02/2026",
        "Sales Receipt",
        "1201",
        "Wren Ashby",
        "Pottery Sales",
        8000,
    ),
    (
        "Card Clearing",
        "11/05/2026",
        "Expense",
        "",
        "Card Processor",
        "Card Fees",
        -240,
    ),
    (
        "Card Clearing",
        "11/06/2026",
        "Deposit",
        "",
        "Card Processor",
        "Harbor Checking",
        -7760,
    ),
    (
        "Card Clearing",
        "11/10/2026",
        "Refund Receipt",
        "R-4",
        "Wren Ashby",
        "Pottery Sales",
        -1500,
    ),
    (
        "Accounts Payable (A/P)",
        "11/03/2026",
        "Bill",
        "KS-9",
        "Brookfield Clay",
        "Kiln Supplies",
        -12000,
    ),
    (
        "Accounts Payable (A/P)",
        "11/09/2026",
        "Bill Payment (Check)",
        "3301",
        "Brookfield Clay",
        "Harbor Checking",
        12000,
    ),
    (
        "Pottery Sales",
        "11/02/2026",
        "Sales Receipt",
        "1201",
        "Wren Ashby",
        "Card Clearing",
        -8000,
    ),
    (
        "Pottery Sales",
        "11/10/2026",
        "Refund Receipt",
        "R-4",
        "Wren Ashby",
        "Card Clearing",
        1500,
    ),
    (
        "Kiln Supplies",
        "11/03/2026",
        "Bill",
        "KS-9",
        "Brookfield Clay",
        "Accounts Payable (A/P)",
        12000,
    ),
    (
        "Card Fees",
        "11/05/2026",
        "Expense",
        "",
        "Card Processor",
        "Card Clearing",
        240,
    ),
];
const TYPES: [(&str, &str); 6] = [
    ("Harbor Checking", "Bank"),
    ("Card Clearing", "Bank"),
    ("Accounts Payable (A/P)", "Accounts payable (A/P)"),
    ("Pottery Sales", "Income"),
    ("Kiln Supplies", "Cost of Goods Sold"),
    ("Card Fees", "Expenses"),
];

#[derive(Clone, Copy)]
enum Written {
    DebitsPositive,
    OwnSense,
    DebitCredit,
    OwnSenseAndDebitCredit,
}

fn major(v: i64) -> String {
    format!(
        "{}{}.{:02}",
        if v < 0 { "-" } else { "" },
        v.abs() / 100,
        v.abs() % 100
    )
}

// The month as the newer QuickBooks Online view writes its general ledger.
fn month(written: Written) -> String {
    let credit_side = |a: &str| ["Accounts Payable (A/P)", "Pottery Sales"].contains(&a);
    let head = match written {
        Written::DebitsPositive | Written::OwnSense => "Amount",
        Written::DebitCredit => "Debit,Credit",
        Written::OwnSenseAndDebitCredit => "Amount,Debit,Credit",
    };
    let mut out = format!(
        "Ferncliff Pottery\nGeneral Ledger\n\"November 1-30, 2026\"\n\nDistribution account,Transaction date,\
         Transaction type,Num,Name,Memo/Description,Split account,{head},Balance\n"
    );
    let mut open = "";
    for (account, day, kind, num, name, split, v) in MONTH {
        if account != open {
            if !open.is_empty() {
                let _ = writeln!(out, "Total for {open}");
            }
            let _ = writeln!(out, "{account}");
            open = account;
        }
        let own = if credit_side(account) { -v } else { v };
        let dc = if v > 0 {
            format!("{},", major(v))
        } else {
            format!(",{}", major(-v))
        };
        let cells = match written {
            Written::DebitsPositive => major(v),
            Written::OwnSense => major(own),
            Written::DebitCredit => dc,
            Written::OwnSenseAndDebitCredit => format!("{},{dc}", major(own)),
        };
        let _ = writeln!(out, ",{day},{kind},{num},{name},,{split},{cells},");
    }
    let _ = writeln!(
        out,
        "Total for {open}\n\n\"Accrual Basis Monday, November 30, 2026 09:12 AM GMT-08:00\""
    );
    out
}

fn typed(system: System, account: &str) -> Option<String> {
    TYPES
        .iter()
        .find(|(a, _)| system == System::QuickBooks && a.eq_ignore_ascii_case(account))
        .map(|(_, t)| (*t).to_owned())
}

fn read_typed(text: &str, date_format: Option<&str>) -> Result<Book, Error> {
    let given = Given {
        currency: "USD",
        date_format,
        kind: &typed,
    };
    read_given(text.as_bytes(), &given)
}

fn sorted_postings(b: &Book) -> Vec<(String, String, i64)> {
    let mut p = postings(b);
    p.sort();
    p
}

#[test]
fn a_lone_amount_column_is_read_by_the_sense_under_which_every_transaction_balances() {
    let plain = read_typed(&month(Written::DebitsPositive), None).unwrap();
    let own = read_typed(&month(Written::OwnSense), None).unwrap();
    let sided = read_typed(&month(Written::DebitCredit), None).unwrap();
    let both = read_typed(&month(Written::OwnSenseAndDebitCredit), None).unwrap();
    let reading = |b: &Book| b.amounts.as_ref().map(|a| a.reading);
    assert_eq!(
        [&plain, &own, &sided, &both].map(reading),
        [
            Some("debits_positive"),
            Some("account_sense"),
            Some("debit_and_credit_columns"),
            Some("debit_and_credit_columns"),
        ]
    );
    assert!(
        own.amounts
            .as_ref()
            .unwrap()
            .why
            .contains("4 of 6 transactions"),
        "{}",
        own.amounts.unwrap().why
    );
    assert_eq!(sorted_postings(&plain).len(), 12);
    for b in [&own, &sided, &both] {
        assert_eq!(sorted_postings(b), sorted_postings(&plain));
        assert_eq!(
            b.records(|a| a == "Harbor Checking"),
            plain.records(|a| a == "Harbor Checking")
        );
    }
    assert_eq!(plain.read_as, "QuickBooks Online");
}

#[test]
fn a_ledger_in_each_account_s_own_sense_without_types_is_refused_and_each_way_its_advice_offers_reads_it()
 {
    let own = month(Written::OwnSense);
    let why = read(own.as_bytes(), "USD").err().unwrap().to_string();
    assert!(
        why.contains("import the account list first") && why.contains("tick Debit and Credit"),
        "{why}"
    );
    assert!(read_typed(&own, None).is_ok());
    assert!(read(month(Written::OwnSenseAndDebitCredit).as_bytes(), "USD").is_ok());
}

#[test]
fn a_ledger_balanced_in_neither_sense_is_refused_by_transaction_and_its_debit_and_credit_columns_read()
 {
    let wrong = |system: System, account: &str| {
        if account == "Kiln Supplies" {
            Some("Equity".to_owned())
        } else {
            typed(system, account)
        }
    };
    let given = Given {
        currency: "USD",
        date_format: None,
        kind: &wrong,
    };
    let why = read_given(month(Written::OwnSense).as_bytes(), &given)
        .err()
        .unwrap()
        .to_string();
    assert!(
        why.contains("the Bill of 2026-11-03 number KS-9") && why.contains("balances neither"),
        "{why}"
    );
    assert!(read_given(month(Written::OwnSenseAndDebitCredit).as_bytes(), &given).is_ok());
}

#[test]
fn a_ledger_both_senses_balance_with_different_lines_is_refused_and_its_columns_read() {
    let text = format!(
        "{QB_LEDGER}Pottery Sales\n,11/02/2026,Transfer,,,,Owner Equity,50.00,\nOwner Equity\n\
         ,11/02/2026,Transfer,,,,Pottery Sales,-50.00,\n"
    );
    let kinds = |_: System, a: &str| {
        Some(
            if a == "Owner Equity" {
                "Equity"
            } else {
                "Income"
            }
            .to_owned(),
        )
    };
    let given = Given {
        currency: "USD",
        date_format: None,
        kind: &kinds,
    };
    let why = read_given(text.as_bytes(), &given)
        .err()
        .unwrap()
        .to_string();
    assert!(
        why.contains("both with debits positive and in each account's own sense"),
        "{why}"
    );
    let sided = text
        .replace("Split,Amount,Balance", "Split,Debit,Credit,Balance")
        .replace("50.00,\n", "50.00,,\n")
        .replace("-50.00,,", ",50.00,");
    assert!(read_given(sided.as_bytes(), &given).is_ok(), "{sided}");
}

#[test]
fn an_account_list_s_run_time_row_is_counted_never_an_account() {
    let list = "Ferncliff Pottery\nAccount List\n\nFull name,Type,Detail type,Description,Total balance\n\
        Harbor Checking,Bank,Checking,,77.60\nPottery Sales,Income,Sales of Product Income,,65.00\n\
        \"11/30/2026 9:12:44 AM GMT-08:00\",,,,\nNo Type Row,,,,\n";
    let b = read(list.as_bytes(), "USD").unwrap();
    assert_eq!(
        b.accounts
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        ["Harbor Checking", "Pottery Sales"]
    );
    assert_eq!(b.footer_rows, 2);
    let typed_stamp =
        "Account,Type,Detail Type\nHarbor Checking,Bank,Checking\n\"Nov 30, 2026 09:12\",Bank,\n";
    assert_eq!(read(typed_stamp.as_bytes(), "USD").unwrap().footer_rows, 1);
    let tb = "Ferncliff Pottery\nTrial Balance\n\"As of November 30, 2026\"\n\n,Debit,Credit\n\
        Harbor Checking,65.00,\nPottery Sales,,65.00\n\"30 November 2026 9:12 AM\",,\n";
    let b = read(tb.as_bytes(), "USD").unwrap();
    assert_eq!((b.accounts.len(), b.footer_rows), (2, 1));
}

#[test]
fn a_quickbooks_desktop_ledger_and_account_list_read_as_desktop() {
    let list = ",Account,Type,Balance Total,Description,Accnt. #,Tax Line\n,Harbor Checking,Bank,77.60,,,\n\
        ,Pottery Sales,Income,65.00,,,\n,Pottery Sales:Mugs,Income,0.00,,,\n";
    let b = read(list.as_bytes(), "USD").unwrap();
    assert_eq!(
        (b.read_as, b.report, b.accounts.len()),
        ("QuickBooks Desktop", Report::AccountList, 3)
    );
    let ledger = ",,,Type,Date,Num,Adj,Name,Memo,Split,Debit,Credit,Balance\n\
        ,Harbor Checking,,,,,,,,,,,\n\
        ,,,Sales Receipt,11/02/2026,1201,,Wren Ashby,,Pottery Sales:Mugs,80.00,,80.00\n\
        ,Total Harbor Checking,,,,,,,,,,,80.00\n\
        ,Pottery Sales,,,,,,,,,,,\n\
        ,,Mugs,,,,,,,,,,\n\
        ,,,Sales Receipt,11/02/2026,1201,,Wren Ashby,,Harbor Checking,,80.00,-80.00\n\
        ,,Total Mugs,,,,,,,,,,-80.00\n\
        ,Total Pottery Sales,,,,,,,,,,,-80.00\n\
        TOTAL,,,,,,,,,,,,0.00\n";
    let b = read(ledger.as_bytes(), "USD").unwrap();
    assert_eq!(
        (b.read_as, b.system, b.report),
        (
            "QuickBooks Desktop",
            System::QuickBooks,
            Report::GeneralLedger
        )
    );
    assert_eq!(
        sorted_postings(&b),
        [
            (
                "sales-receipt-1201-2026-11-02".to_owned(),
                "Harbor Checking".to_owned(),
                8000
            ),
            (
                "sales-receipt-1201-2026-11-02".to_owned(),
                "Pottery Sales:Mugs".to_owned(),
                -8000
            ),
        ]
    );
    assert_eq!(
        b.records(|a| a == "Harbor Checking")[0]["amount_minor"],
        8000
    );
}

fn xero_ledger(days: [&str; 2]) -> String {
    format!(
        "General Ledger Detail\nFerncliff Pottery\nFor the period 1 November 2026 to 30 November 2026\n\n\
         Date,Source,Description,Reference,Debit,Credit,Running Balance\nHarbor Account (090),,,,,,\n\
         Opening Balance,,,,,,0.00\n{0},Receive Money,Wren Ashby,R-1,80.00,,\n{1},Spend Money,Brookfield Clay,S-2,,12.00,\n\
         Total Harbor Account (090),,,,,,\nClosing Balance,,,,,,\nSales (200),,,,,,\n\
         {0},Receive Money,Wren Ashby,R-1,,80.00,\nTotal Sales (200),,,,,,\nSupplies (310),,,,,,\n\
         {1},Spend Money,Brookfield Clay,S-2,12.00,,\nTotal Supplies (310),,,,,,\n",
        days[0], days[1]
    )
}

#[test]
fn dates_as_a_spreadsheet_saves_them_read_by_the_one_form_that_fits_and_ask_when_two_fit() {
    let text = read(xero_ledger(["2 Nov 2026", "11 Nov 2026"]).as_bytes(), "USD").unwrap();
    let days = |b: &Book| {
        b.records(|_| false)
            .iter()
            .map(|r| r["occurred_at"].clone())
            .collect::<Vec<_>>()
    };
    let us = xero_ledger(["11/2/2026", "11/11/2026"]);
    let why = read(us.as_bytes(), "USD").err().unwrap().to_string();
    assert!(
        why.contains("--date-format %m/%d/%Y and --date-format %d/%m/%Y"),
        "{why}"
    );
    let us_read = read_typed(&us, Some("%m/%d/%Y")).unwrap();
    assert_eq!(
        (days(&us_read), us_read.date_format.as_str()),
        (days(&text), "%m/%d/%Y")
    );
    // A day past the 12th shows which comes first.
    let uk = read(xero_ledger(["02/11/2026", "13/11/2026"]).as_bytes(), "USD").unwrap();
    assert_eq!(
        (days(&uk)[0].clone(), uk.date_format.as_str()),
        (json!("2026-11-02"), "%d/%m/%Y")
    );
    let iso = read(xero_ledger(["2026-11-02", "2026-11-11"]).as_bytes(), "USD").unwrap();
    assert_eq!(days(&iso), days(&text));
    let wrong = read_typed(&us, Some("%d %b %Y")).err().unwrap().to_string();
    assert!(wrong.contains("--date-format %m/%d/%Y reads"), "{wrong}");
    let bad = read_typed(&us, Some("%Y")).err().unwrap().to_string();
    assert!(bad.contains("a day, a month and a year"), "{bad}");
}

#[test]
fn every_books_refusal_s_advice_reads_the_file_when_followed() {
    // A date no single form reads names the form that reads its cell.
    let mixed = xero_ledger(["2 Nov 2026", "11/13/2026"]);
    let why = read(mixed.as_bytes(), "USD").err().unwrap().to_string();
    assert!(why.contains("--date-format %m/%d/%Y reads"), "{why}");
    assert!(read(xero_ledger(["11/2/2026", "11/13/2026"]).as_bytes(), "USD").is_ok());
    // No amount column: add one.
    let bare = QB_LEDGER.replace(",Amount,Balance", ",Balance");
    let why = read(
        format!("{bare}Harbor Checking\n,11/02/2026,Deposit,,,,Pottery Sales,,\n").as_bytes(),
        "USD",
    )
    .err()
    .unwrap()
    .to_string();
    assert!(why.contains("add the Amount column"), "{why}");
    assert!(read(format!("{QB_LEDGER}Harbor Checking\n,11/02/2026,Deposit,,,,Pottery Sales,5.00,\nPottery Sales\n\
        ,11/02/2026,Deposit,,,,Harbor Checking,-5.00,\n").as_bytes(), "USD").is_ok());
    // No header: the advice names the columns a ledger needs.
    let why = read(b"Date,Memo,Amount\n11/02/2026,x,1.00\n", "USD")
        .err()
        .unwrap()
        .to_string();
    assert!(why.contains("Date, Transaction Type"), "{why}");
    // An empty ledger with no period in its title: export it with the period shown.
    let quiet = format!("{QB_LEDGER}TOTAL,,,,,,,0.00,\n");
    assert!(
        read(quiet.as_bytes(), "USD")
            .err()
            .unwrap()
            .to_string()
            .contains("report period shown")
    );
    assert!(
        read(
            quiet
                .replace("General Ledger\n", "General Ledger\nNovember 2026\n")
                .as_bytes(),
            "USD"
        )
        .is_ok()
    );
}
