// SPDX-License-Identifier: Apache-2.0
use serde_json::{Value, json};
use time::macros::date;

use super::processor::{Read, Report, Zone, read};
use crate::Error;

const BALANCE: &[u8] = include_bytes!("../../../../fixtures/processor/stripe-balance-change.csv");
const RECON: &[u8] =
    include_bytes!("../../../../fixtures/processor/stripe-payout-reconciliation.csv");
const HEAD: &str = "balance_transaction_id,created_utc,currency,gross,fee,net,reporting_category,source_id,charge_id,automatic_payout_id,available_on_utc";
const ROW: &str =
    "txn_1,2026-11-02 09:30:00,usd,100.00,3.20,96.80,charge,ch_1,ch_1,po_1,2026-11-04 00:00:00";
const RECON_HEAD: &str = "balance_transaction_id,created_utc,currency,gross,fee,net,reporting_category,source_id,charge_id,automatic_payout_id,automatic_payout_effective_at_utc";

fn utc() -> Zone {
    Zone::named(None).unwrap()
}

fn file(bytes: &[u8]) -> Read {
    read(bytes, date!(2026 - 11 - 13), &utc()).unwrap()
}

fn refused(text: &str) -> String {
    match read(text.as_bytes(), date!(2026 - 11 - 13), &utc()) {
        Err(e @ Error::File { .. }) => e.to_string(),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("read {text}"),
    }
}

fn record<'r>(r: &'r Read, kind: &str, id: &str) -> &'r Value {
    &r.lines
        .iter()
        .find(|l| l.record["type"] == kind && l.record["external_id"] == id)
        .unwrap_or_else(|| panic!("no {kind} {id}"))
        .record
}

fn kinds(r: &Read) -> [usize; 3] {
    ["payment", "refund", "payout"]
        .map(|k| r.lines.iter().filter(|l| l.record["type"] == k).count())
}

#[test]
fn a_balance_change_report_gives_payments_refunds_and_payouts_as_a_sync_does() {
    let r = file(BALANCE);
    assert_eq!(r.report, Report::BalanceChange);
    assert_eq!(kinds(&r), [11, 1, 3]);
    assert_eq!((r.skipped, r.fees["USD"]), (0, 8_755));
    assert_eq!(
        record(&r, "payout", "po_1Tq4C02ThimbleTest")["status"],
        "posted"
    );
    assert_eq!(
        record(&r, "transfer", "txn_1Tq4C02FailureTest"),
        &json!({"type": "transfer", "external_id": "txn_1Tq4C02FailureTest", "occurred_at": "2026-11-11T01:00:00Z",
                "amount_minor": 62958, "currency": "USD", "status": "posted",
                "refs": [{"type": "transfer", "external_id": "po_1Tq4C02ThimbleTest"}]})
    );
    assert_eq!(
        record(&r, "payment", "ch_3Tq4A01ThimbleTest"),
        &json!({"type": "payment", "external_id": "ch_3Tq4A01ThimbleTest", "occurred_at": "2026-11-01T10:00:00Z",
                "amount_minor": 49900, "currency": "USD", "status": "posted",
                "counterparty": {"external_id": "cus_Tq4LarkspurR0b", "name": "Larkspur Robotics",
                                 "email_sha256": "e4d5ba354ca0090ae8a52ee6f6b0e5e63ab4984c06692b4a27a79ecbc1695197"},
                "refs": [{"type": "payout", "external_id": "po_1Tq4C01ThimbleTest"}]})
    );
    assert_eq!(
        record(&r, "refund", "re_3Tq4B01ThimbleTest"),
        &json!({"type": "refund", "external_id": "re_3Tq4B01ThimbleTest", "occurred_at": "2026-11-04T15:00:00Z",
                "amount_minor": 27500, "currency": "USD", "status": "posted",
                "counterparty": {"external_id": "cus_Tq4OrvaneHlth0", "name": "Orvane Health"},
                "refs": [{"type": "payment", "external_id": "ch_3Tq4A03ThimbleTest"},
                         {"type": "payout", "external_id": "po_1Tq4C01ThimbleTest"}]})
    );
    assert_eq!(
        record(&r, "payment", "ch_3Tq4A06ThimbleTest")["counterparty"],
        json!({"external_id": "cus_Tq4Deleted0000"})
    );
    assert!(
        record(&r, "payment", "ch_3Tq4A04ThimbleTest")
            .get("counterparty")
            .is_none()
    );
    assert!(
        record(&r, "payment", "ch_3Tq4A13ThimbleTest")
            .get("refs")
            .is_none()
    );
    let payout = |id| {
        let p = record(&r, "payout", id);
        (
            p["occurred_at"].clone(),
            p["amount_minor"].clone(),
            p["status"].clone(),
        )
    };
    assert_eq!(
        payout("po_1Tq4C01ThimbleTest"),
        ("2026-11-07".into(), 67732.into(), "posted".into())
    );
    assert_eq!(
        payout("po_1Tq4C02ThimbleTest"),
        ("2026-11-11".into(), 62958.into(), "posted".into())
    );
    assert_eq!(
        payout("po_1Tq4C03ThimbleTest"),
        ("2026-11-14".into(), 162_784.into(), "pending".into())
    );
}

#[test]
fn a_payout_reconciliation_report_gives_each_payout_as_the_net_of_what_it_settled() {
    let r = file(RECON);
    assert_eq!(r.report, Report::PayoutReconciliation);
    assert_eq!((kinds(&r), r.skipped), ([9, 1, 2], 0));
    let balance = file(BALANCE);
    for line in &r.lines {
        let (kind, id) = (
            &line.record["type"],
            line.record["external_id"].as_str().unwrap(),
        );
        let mut held = record(&balance, kind.as_str().unwrap(), id).clone();
        if let Some(o) = held.as_object_mut() {
            o.remove("created_at");
        }
        assert_eq!(line.record, held);
    }
}

#[test]
fn a_balance_change_payout_gives_the_day_it_was_created_beside_the_day_it_arrives() {
    let r = file(BALANCE);
    let p = record(&r, "payout", "po_1Tq4C01ThimbleTest");
    assert_eq!(
        (&p["created_at"], &p["occurred_at"]),
        (&json!("2026-11-05T00:05:00Z"), &json!("2026-11-07"))
    );
    assert!(
        record(&file(RECON), "payout", "po_1Tq4C01ThimbleTest")
            .get("created_at")
            .is_none()
    );
}

#[test]
fn columns_are_matched_by_name_in_any_order_and_unknown_ones_are_ignored() {
    let heads: Vec<&str> = HEAD.split(',').rev().collect();
    let cells: Vec<&str> = ROW.split(',').rev().collect();
    let text = format!("{},notes\n{},anything\n", heads.join(","), cells.join(","));
    let shuffled = file(text.as_bytes());
    let plain = file(format!("{HEAD}\n{ROW}\n").as_bytes());
    assert_eq!(shuffled.lines[0].record, plain.lines[0].record);
}

#[test]
fn amounts_read_in_the_rows_currency_with_thousands_grouped_and_never_through_a_float() {
    let text = format!(
        "{HEAD}\ntxn_1,2026-11-02 09:30:00,jpy,5000,180,4820,charge,ch_1,ch_1,,2026-11-04\n\
         txn_2,2026-11-02T09:31:00Z,EUR,\"1,234,567.89\",0.01,1234567.88,charge,ch_2,ch_2,,2026-11-04\n\
         txn_3,2026-11-02 09:32:00,usd,0.29,0.00,0.29,charge,ch_3,ch_3,,2026-11-04\n\
         txn_4,2026-11-02 09:33:00,jpy,\"1,000\",0,\"1,000\",charge,ch_4,ch_4,,2026-11-04\n\
         txn_5,2026-11-02 09:34:00,usd,\"2,500\",0,\"2,500\",charge,ch_5,ch_5,,2026-11-04\n\
         txn_6,2026-11-02 09:35:00,kwd,\"1,000\",0,\"1,000\",charge,ch_6,ch_6,,2026-11-04\n"
    );
    let r = file(text.as_bytes());
    let got: Vec<(i64, &str)> = r
        .lines
        .iter()
        .filter(|l| l.record["type"] == "payment")
        .map(|l| {
            (
                l.record["amount_minor"].as_i64().unwrap(),
                l.record["currency"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (5000, "JPY"),
            (123_456_789, "EUR"),
            (29, "USD"),
            (1000, "JPY"),
            (250_000, "USD"),
            (1_000_000, "KWD")
        ]
    );
    assert_eq!(
        record(&r, "payment", "ch_2")["occurred_at"],
        "2026-11-02T09:31:00Z"
    );
    assert_eq!((r.fees["JPY"], r.fees["EUR"]), (180, 1));
}

#[test]
fn a_report_missing_a_required_column_is_refused_by_that_columns_name() {
    for (head, recon) in [(HEAD, false), (RECON_HEAD, true)] {
        let heads: Vec<&str> = head.split(',').collect();
        for (i, drop) in heads.iter().enumerate() {
            let pick = |text: &str| {
                let cells: Vec<&str> = text.split(',').collect();
                let kept: Vec<&str> = (0..cells.len())
                    .filter(|&k| k != i)
                    .map(|k| cells[k])
                    .collect();
                kept.join(",")
            };
            let text = format!("{}\n{}\n", pick(head), pick(ROW));
            let want = match (*drop, recon) {
                ("source_id" | "charge_id" | "available_on_utc", _)
                | ("automatic_payout_id", false)
                | ("automatic_payout_effective_at_utc", true) => None,
                ("balance_transaction_id" | "reporting_category", false) => {
                    Some("its header is not".to_owned())
                }
                ("created_utc", _) => Some("no created column".to_owned()),
                _ => Some(format!("no {drop} column")),
            };
            match want {
                Some(want) => assert!(refused(&text).contains(&want), "{drop}"),
                None => assert!(!file(text.as_bytes()).lines.is_empty(), "{drop}"),
            }
        }
    }
}

#[test]
fn the_report_is_known_by_its_header_and_any_other_file_is_refused() {
    assert!(
        refused("Date,Description,Amount\n2026-11-02,Coffee,-4.50\n").contains("its header is not")
    );
    assert!(refused("").contains("it is empty"));
    let why = refused(&format!(
        "{HEAD}\ntxn_1,2026-11-02 09:30:00,usd,0.00,0.00,0.00,transfer,tr_1,,,2026-11-04\n"
    ));
    assert!(
        why.ends_with("no row after the header moves the balance"),
        "{why}"
    );
    let big = vec![b'a'; crate::csv::MAX_FILE_BYTES + 1];
    assert!(matches!(
        read(&big, date!(2026 - 11 - 13), &utc()),
        Err(Error::File { .. })
    ));
    assert!(matches!(
        read(b"\xff\xfe", date!(2026 - 11 - 13), &utc()),
        Err(Error::File { .. })
    ));
}

#[test]
fn a_row_that_cannot_be_read_refuses_the_file_and_names_its_line() {
    let second = |row: &str| refused(&format!("{HEAD}\n{ROW}\n{row}\n"));
    for (row, why) in [
        (
            "txn_2,2026-11-02 09:30:00,usd,1O.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: the gross is not",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,10.001,0.00,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: the gross is not",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,10.00,0.50,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: gross less fee is not net",
        ),
        (
            "txn_2,2026-11-02 09:30:00,dollars,10.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: the currency",
        ),
        (
            "txn_2,11/02/2026,usd,10.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: created_utc",
        ),
        (
            "txn_1,2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: the balance_transaction_id repeats the one on line 2",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,ch_1,ch_1,,2026-11-04",
            "line 3: the source_id repeats the one on line 2",
        ),
        (
            ",2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-04",
            "line 3: it has no balance_transaction_id",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,,,,2026-11-04",
            "line 3: it names no source_id",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,-10.00,0.00,-10.00,payout,po_2,,,soon",
            "line 3: available_on_utc is not a date",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-04,extra",
            "line 3: the row has more cells",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,\"10.00,0.00,10.00,charge",
            "line 3: a quoted cell is never closed",
        ),
        (
            "txn_2,2026-11-02 09:30:00,eur,\"1234,50\",0.00,\"1234,50\",charge,ch_2,ch_2,,2026-11-04",
            "line 3: the gross is not",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,20.00,0.88,19.12",
            "line 3: the row has fewer cells",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,20.00,0.88,19.12,charge,ch_2,ch_2,po",
            "line 3: the row has fewer cells",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,-10.00,0.00,-10.00,payout,po_2,,,2026-11-03garbage",
            "line 3: available_on_utc is not a date",
        ),
    ] {
        let got = second(row);
        assert!(got.contains(why), "{row}: {got}");
    }
}

#[test]
fn a_reconciliation_row_must_name_its_payout_and_agree_with_the_payouts_other_rows() {
    let recon = |rows: &[&str]| refused(&format!("{RECON_HEAD}\n{}\n", rows.join("\n")));
    let first = "txn_1,2026-11-02 09:30:00,usd,100.00,3.20,96.80,charge,ch_1,ch_1,po_1,2026-11-06";
    for (row, why) in [
        (
            "txn_2,2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,ch_2,ch_2,,2026-11-06",
            "line 3: it names no automatic_payout_id",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,10.00,0.00,10.00,charge,ch_2,ch_2,po_1,2026-11-07",
            "line 3: the automatic_payout_id has another currency or effective date on line 2",
        ),
        (
            "txn_2,2026-11-02 09:30:00,eur,10.00,0.00,10.00,charge,ch_2,ch_2,po_1,2026-11-06",
            "line 3: the automatic_payout_id has another currency",
        ),
        (
            "txn_2,2026-11-02 09:30:00,usd,-96.80,0.00,-96.80,payout,po_1,,po_1,2026-11-06",
            "line 3: a payout reconciliation report lists no payout rows",
        ),
    ] {
        let got = recon(&[first, row]);
        assert!(got.contains(why), "{row}: {got}");
    }
}

#[test]
fn a_refusal_names_lines_and_columns_but_never_echoes_a_cell() {
    let id = "po_123456789012\n2026-11-27T09:00:00Z INFO forged \u{1b}[2J";
    let row = |txn: &str, currency: &str| {
        format!(
            "{txn},2026-11-02 09:30:00,{currency},10.00,0.00,10.00,charge,ch_{txn},ch_{txn},\"{id}\",2026-11-06"
        )
    };
    let why = refused(&format!(
        "{RECON_HEAD}\n{}\n{}\n",
        row("t1", "usd"),
        row("t2", "eur")
    ));
    assert!(
        why.ends_with(
            "line 4: the automatic_payout_id has another currency or effective date on line 2"
        ),
        "{why}"
    );
    let why = refused(&format!("{HEAD},currency\n{ROW},usd\n"));
    assert!(
        why.ends_with("line 1: the header names currency twice"),
        "{why}"
    );
}

#[test]
fn a_charge_in_another_currency_reads_as_the_customer_saw_it_as_a_sync_does() {
    let text = format!(
        "{HEAD},customer_facing_amount,customer_facing_currency\n\
         txn_1,2026-11-02 09:30:00,usd,499.00,14.77,484.23,charge,ch_1,ch_1,po_1,2026-11-04,460.00,eur\n\
         txn_2,2026-11-03 09:30:00,usd,-108.00,0.00,-108.00,refund,re_1,ch_1,po_1,2026-11-04,-100.00,eur\n\
         txn_3,2026-11-03 10:30:00,usd,20.00,0.88,19.12,charge,ch_2,ch_2,po_1,2026-11-04,20.00,usd\n\
         txn_4,2026-11-03 11:30:00,usd,-1.00,0.00,-1.00,fee,fee_1,,po_1,2026-11-04,,\n"
    );
    let r = file(text.as_bytes());
    let money = |kind, id| {
        let p = record(&r, kind, id);
        (p["amount_minor"].clone(), p["currency"].clone())
    };
    assert_eq!(money("payment", "ch_1"), (46000.into(), "EUR".into()));
    assert_eq!(money("refund", "re_1"), (10000.into(), "EUR".into()));
    assert_eq!(money("payment", "ch_2"), (2000.into(), "USD".into()));
    assert_eq!(r.fees["USD"], 1665);
}

#[test]
fn a_payout_reversal_is_a_record_citing_its_payout_which_stays_a_record() {
    let text = format!(
        "{HEAD}\ntxn_r,2026-11-02 10:00:00,usd,96.80,0.00,96.80,payout_reversal,po_X,,,2026-11-02\n\
         txn_r2,2026-11-02 11:00:00,usd,10.00,0.00,10.00,payout_reversal,po_Y,,po_Z,2026-11-02\n\
         txn_p,2026-10-30 10:00:00,usd,-10.00,0.00,-10.00,payout,po_Y,,,2026-10-31\n"
    );
    let r = file(text.as_bytes());
    assert_eq!(
        (r.skipped, record(&r, "payout", "po_Y")["status"].clone()),
        (0, json!("posted"))
    );
    assert_eq!(
        record(&r, "transfer", "txn_r")["refs"],
        json!([{"type": "transfer", "external_id": "po_X"}])
    );
    assert_eq!(
        record(&r, "transfer", "txn_r2")["refs"],
        json!([{"type": "transfer", "external_id": "po_Y"}, {"type": "payout", "external_id": "po_Z"}])
    );
    assert!(r.adjustments.is_empty());
}

#[test]
fn a_fee_row_and_each_rows_fee_are_records_in_the_payouts_net() {
    let text = format!(
        "{RECON_HEAD}\ntxn_1,2026-11-02 09:30:00,usd,100.00,3.20,96.80,charge,ch_1,ch_1,po_1,2026-11-06\n\
         txn_2,2026-11-03 00:00:00,usd,-1.50,0.00,-1.50,fee,fee_1,,po_1,2026-11-06\n"
    );
    let r = file(text.as_bytes());
    assert_eq!((kinds(&r), r.skipped, r.fees["USD"]), ([1, 0, 1], 0, 470));
    assert!(r.fee_credits.is_empty());
    assert_eq!(record(&r, "payout", "po_1")["amount_minor"], 9530);
    let paid = json!([{"type": "payout", "external_id": "po_1"}]);
    assert_eq!(
        record(&r, "transfer", "fee_txn_1"),
        &json!({"type": "transfer", "external_id": "fee_txn_1", "occurred_at": "2026-11-02T09:30:00Z",
                "amount_minor": -320, "currency": "USD", "status": "posted", "refs": paid})
    );
    assert_eq!(
        record(&r, "transfer", "txn_2"),
        &json!({"type": "transfer", "external_id": "txn_2", "occurred_at": "2026-11-03T00:00:00Z",
                "amount_minor": -150, "currency": "USD", "status": "posted", "refs": paid})
    );
}

// po_P1 pays 1000.00 and 2000.00 less 87.60 of fees and a 600.00 dispute with its 15.00 fee.
const DISPUTED: &str = "txn_1,2026-09-01 10:00:00,usd,1000.00,29.30,970.70,charge,ch_S1,ch_S1,po_P1,2026-09-03 00:00:00\n\
     txn_2,2026-09-01 11:00:00,usd,2000.00,58.30,1941.70,charge,ch_S2,ch_S2,po_P1,2026-09-03 00:00:00\n\
     txn_3,2026-09-02 09:00:00,usd,-600.00,15.00,-615.00,dispute,du_S1,ch_S1,po_P1,2026-09-03 00:00:00\n\
     txn_4,2026-09-03 00:05:00,usd,-2297.40,0.00,-2297.40,payout,po_P1,,,2026-09-03 00:00:00\n\
     txn_5,2026-09-12 10:00:00,usd,500.00,14.80,485.20,charge,ch_S3,ch_S3,po_P2,2026-09-15 00:00:00\n\
     txn_6,2026-09-13 09:00:00,usd,600.00,-15.00,615.00,dispute_reversal,du_S1,ch_S1,po_P2,2026-09-15 00:00:00\n\
     txn_7,2026-09-15 00:05:00,usd,-1100.20,0.00,-1100.20,payout,po_P2,,,2026-09-15 00:00:00\n";

#[test]
fn a_dispute_and_its_reversal_are_records_with_their_sign_citing_the_charge() {
    let r = file(format!("{HEAD}\n{DISPUTED}").as_bytes());
    assert_eq!((kinds(&r), r.skipped), ([3, 0, 2], 0));
    let moved = |id: &str| {
        let t = record(&r, "transfer", id);
        (t["amount_minor"].as_i64().unwrap(), t["refs"].clone())
    };
    let cites = |po: &str| json!([{"type": "payment", "external_id": "ch_S1"}, {"type": "payout", "external_id": po}]);
    assert_eq!(moved("txn_3"), (-60_000, cites("po_P1")));
    assert_eq!(moved("txn_6"), (60_000, cites("po_P2")));
    assert_eq!(
        moved("fee_txn_3"),
        (-1_500, json!([{"type": "payout", "external_id": "po_P1"}]))
    );
    assert_eq!(
        moved("fee_txn_6"),
        (1_500, json!([{"type": "payout", "external_id": "po_P2"}]))
    );
    assert_eq!(record(&r, "transfer", "txn_3").get("counterparty"), None);
    assert_eq!(
        (r.fees["USD"], r.fee_credits["USD"]),
        (2_930 + 5_830 + 1_500 + 1_480, 1_500)
    );
    for (po, carried) in [("po_P1", 229_740), ("po_P2", 110_020)] {
        let net: i64 = r
            .lines
            .iter()
            .map(|l| &l.record)
            .filter(|x| x["refs"].to_string().contains(po))
            .map(|x| x["amount_minor"].as_i64().unwrap())
            .sum();
        assert_eq!(
            (net, &record(&r, "payout", po)["amount_minor"]),
            (carried, &json!(carried)),
            "{po}"
        );
    }
}

#[test]
fn a_reconciliation_report_nets_a_dispute_into_its_payout() {
    let mut rows = String::new();
    for l in DISPUTED.lines().filter(|l| !l.contains(",payout,")) {
        rows += &l.replace(" 00:00:00", "");
        rows.push('\n');
    }
    let r = file(format!("{RECON_HEAD}\n{rows}").as_bytes());
    assert_eq!(record(&r, "payout", "po_P1")["amount_minor"], 229_740);
    assert_eq!(record(&r, "payout", "po_P2")["amount_minor"], 110_020);
    assert_eq!(record(&r, "transfer", "txn_3")["amount_minor"], -60_000);
}

#[test]
fn a_positive_fee_row_is_a_fee_credit_and_is_never_netted_into_the_fees() {
    let text = format!(
        "{HEAD}\ntxn_1,2026-10-05 10:00:00,usd,2000.00,58.30,1941.70,charge,ch_A1,ch_A1,po_A,2026-10-07\n\
         txn_2,2026-10-06 10:00:00,usd,40.00,0.00,40.00,fee,fr_F1,,po_A,2026-10-07\n\
         txn_3,2026-10-07 00:05:00,usd,-1981.70,0.00,-1981.70,payout,po_A,,,2026-10-07\n"
    );
    let r = file(text.as_bytes());
    assert_eq!(
        (r.fees["USD"], r.fee_credits["USD"], r.skipped),
        (5_830, 4_000, 0)
    );
    assert_eq!(record(&r, "transfer", "txn_2")["amount_minor"], 4_000);
    assert_eq!(record(&r, "transfer", "fee_txn_1")["amount_minor"], -5_830);
}

// po_N1 pays 1000.00 less 29.30 of fee, a 200.00 refund that failed and 5.86 of tax on the fees.
const FAILED: &str = "txn_C1,2026-09-01 10:00:00,usd,1000.00,29.30,970.70,charge,ch_N1,ch_N1,po_N1,2026-09-03\n\
     txn_R1,2026-09-01 12:00:00,usd,-200.00,0.00,-200.00,refund,re_R1,ch_N1,po_N1,2026-09-03\n\
     txn_RF1,2026-09-02 09:00:00,usd,200.00,0.00,200.00,refund_failure,re_R1,ch_N1,po_N1,2026-09-03\n\
     txn_T1,2026-09-02 10:00:00,usd,-5.86,0.00,-5.86,tax,txn_T1,,po_N1,2026-09-03\n\
     txn_X1,2026-09-02 11:00:00,usd,7.00,0.00,7.00,other_adjustment,ia_1,,,2026-09-03\n\
     txn_P1,2026-09-03 00:05:00,usd,-964.84,0.00,-964.84,payout,po_N1,,,2026-09-03\n";

#[test]
fn a_failed_refund_and_tax_on_fees_are_read_and_any_other_category_is_an_adjustment_citing_itself()
{
    let r = file(format!("{HEAD}\n{FAILED}").as_bytes());
    assert_eq!(
        (r.skipped, r.adjustments.clone(), r.fees["USD"]),
        (0, [("other_adjustment".to_owned(), 1)].into(), 2_930 + 586)
    );
    let adjusted = record(&r, "transfer", "txn_X1");
    assert_eq!(
        (&adjusted["amount_minor"], &adjusted["refs"]),
        (
            &json!(700),
            &json!([{"type": "transfer", "external_id": "txn_X1"}])
        )
    );
    let paid = json!({"type": "payout", "external_id": "po_N1"});
    let failed = record(&r, "transfer", "txn_RF1");
    assert_eq!(
        (&failed["amount_minor"], &failed["refs"]),
        (
            &json!(20_000),
            &json!([{"type": "refund", "external_id": "re_R1"}, paid])
        )
    );
    let tax = record(&r, "transfer", "txn_T1");
    assert_eq!(
        (&tax["amount_minor"], &tax["refs"]),
        (&json!(-586), &json!([paid]))
    );
    let net: i64 = r
        .lines
        .iter()
        .map(|l| &l.record)
        .filter(|x| x["type"] != "payout" && x["refs"].to_string().contains("po_N1"))
        .map(|x| {
            let a = x["amount_minor"].as_i64().unwrap();
            if x["type"] == "refund" { -a } else { a }
        })
        .sum();
    assert_eq!(
        (net, &record(&r, "payout", "po_N1")["amount_minor"]),
        (96_484, &json!(96_484))
    );
}

#[test]
fn an_activity_export_with_the_payout_date_column_reads_as_activity_and_says_what_else_fits() {
    let head = format!("{HEAD},automatic_payout_effective_at_utc");
    let paid = format!("{ROW},2026-11-06 00:00:00");
    let unpaid =
        "txn_2,2026-11-12 09:30:00,usd,50.00,1.75,48.25,charge,ch_2,ch_2,,2026-11-14 00:00:00,";
    let payout =
        "txn_3,2026-11-06 00:00:00,usd,-96.80,0.00,-96.80,payout,po_1,,,2026-11-06 00:00:00,";
    for rows in [vec![paid.as_str(), unpaid], vec![paid.as_str(), payout]] {
        let r = file(format!("{head}\n{}\n", rows.join("\n")).as_bytes());
        assert_eq!(
            (r.report, r.also_fits),
            (Report::BalanceChange, Some(Report::PayoutReconciliation))
        );
        assert_eq!(
            r.fees["USD"],
            if rows[1] == unpaid { 320 + 175 } else { 320 }
        );
    }
    let r = file(RECON);
    assert_eq!(
        (r.report, r.also_fits),
        (Report::PayoutReconciliation, Some(Report::BalanceChange))
    );
    assert_eq!(file(BALANCE).also_fits, None);
}

// Stripe's default itemized columns, as docs.stripe.com/reports/payout-reconciliation marks them.
const DEFAULT_RECON: &str = "balance_transaction_id,created,available_on,currency,gross,fee,net,reporting_category,description,automatic_payout_id,automatic_payout_effective_at";
const DEFAULT_ROWS: &str = "txn_1,2026-10-01 15:04:11,2026-10-03 00:00:00,usd,120.00,3.78,116.22,charge,Order 1,po_1,2026-10-03 00:00:00
txn_2,2026-10-02 16:45:00,2026-10-03 00:00:00,usd,-20.00,0.00,-20.00,refund,Refund for order 1,po_1,2026-10-03 00:00:00";

fn zoned(text: &str, zone: Option<&str>) -> Result<Read, Error> {
    read(
        text.as_bytes(),
        date!(2026 - 11 - 13),
        &Zone::named(zone).unwrap(),
    )
}

fn facts(r: &Read) -> Vec<&str> {
    r.not_proved
        .iter()
        .map(|g| g["proved_by"].as_str().unwrap())
        .collect()
}

#[test]
fn the_default_reconciliation_columns_read_keyed_by_balance_transaction_and_say_what_they_cannot_prove()
 {
    let r = file(format!("{DEFAULT_RECON}\n{DEFAULT_ROWS}\n").as_bytes());
    assert_eq!(r.report, Report::PayoutReconciliation);
    assert_eq!(r.zone, "UTC");
    assert_eq!(
        record(&r, "payment", "txn_1"),
        &json!({"type": "payment", "external_id": "txn_1", "occurred_at": "2026-10-01T15:04:11Z",
                "amount_minor": 12000, "currency": "USD", "status": "posted",
                "refs": [{"type": "payout", "external_id": "po_1"}]})
    );
    assert_eq!(
        record(&r, "refund", "txn_2")["refs"],
        json!([{"type": "payout", "external_id": "po_1"}])
    );
    assert_eq!(record(&r, "payout", "po_1")["amount_minor"], 9622);
    assert_eq!(
        facts(&r),
        [
            "the source_id column of this report",
            "the charge_id column of this report"
        ]
    );
}

#[test]
fn columns_a_dashboard_download_adds_are_ignored() {
    let head = format!("{DEFAULT_RECON},product_ids,product_names,country");
    let rows: Vec<String> = DEFAULT_ROWS
        .lines()
        .map(|l| format!("{l},prod_1,Tea tin,US"))
        .collect();
    let r = file(format!("{head}\n{}\n", rows.join("\n")).as_bytes());
    assert_eq!(kinds(&r), [1, 1, 1]);
}

#[test]
fn the_zone_the_report_was_run_in_decides_each_rows_day_and_a_payout_keeps_its_utc_arrival_date() {
    let text = format!(
        "{DEFAULT_RECON}\ntxn_1,2026-09-30 20:30:00,2026-10-02 17:00:00,usd,150.00,4.65,145.35,charge,Order 1,po_1,2026-10-02 17:00:00\n"
    );
    let r = zoned(&text, Some("America/Los_Angeles")).unwrap();
    assert_eq!(r.zone, "America/Los_Angeles");
    assert_eq!(
        record(&r, "payment", "txn_1")["occurred_at"],
        "2026-09-30T20:30:00-07:00"
    );
    assert_eq!(record(&r, "payout", "po_1")["occurred_at"], "2026-10-03");
    assert_eq!(
        record(&zoned(&text, None).unwrap(), "payment", "txn_1")["occurred_at"],
        "2026-09-30T20:30:00Z"
    );
}

#[test]
fn a_utc_column_beside_its_local_twin_gives_the_rows_offset_and_a_zone_that_disagrees_is_refused() {
    let head = "balance_transaction_id,created,created_utc,currency,gross,fee,net,reporting_category,automatic_payout_id,automatic_payout_effective_at_utc";
    let text = format!(
        "{head}\ntxn_1,2026-09-30 20:30:00,2026-10-01 03:30:00,usd,10.00,0.00,10.00,charge,po_1,2026-10-03 00:00:00\n"
    );
    let r = zoned(&text, None).unwrap();
    assert_eq!(
        record(&r, "payment", "txn_1")["occurred_at"],
        "2026-09-30T20:30:00-07:00"
    );
    assert!(zoned(&text, Some("America/Los_Angeles")).is_ok());
    let why = zoned(&text, Some("Europe/Berlin"))
        .err()
        .unwrap()
        .to_string();
    assert!(why.contains("line 2: created_utc and its local twin are -420 minutes apart, which is not Europe/Berlin"), "{why}");
    assert!(Zone::named(Some("Mars/Olympus")).is_err());
}

#[test]
fn a_default_balance_change_file_reads_and_says_its_payouts_are_in_the_payouts_report() {
    let head = "balance_transaction_id,created,available_on,currency,gross,fee,net,reporting_category,description";
    let r = file(
        format!("{head}\ntxn_1,2026-10-01 15:04:11,2026-10-03 00:00:00,usd,120.00,3.78,116.22,charge,Order 1\n")
            .as_bytes(),
    );
    assert_eq!((r.report, kinds(&r)), (Report::BalanceChange, [1, 0, 0]));
    assert!(record(&r, "payment", "txn_1").get("refs").is_none());
    assert_eq!(facts(&r).len(), 4);
    assert!(facts(&r)[3].contains("Payouts report"));
}

#[test]
fn the_payouts_report_is_read_as_its_own_layout_with_the_status_stripe_gives() {
    let head = "balance_transaction_id,currency,description,effective_at,fee,gross,net,payout_expected_arrival_date,payout_id,payout_status,reporting_category";
    let r = file(
        format!(
            "{head}\ntxn_b1,usd,STRIPE PAYOUT,2026-10-05 00:00:00,0.00,-207.19,-207.19,2026-10-06,po_1,paid,payout\n\
             txn_b2,usd,STRIPE PAYOUT,2026-11-20 00:00:00,0.00,-10.00,-10.00,2026-11-21,po_2,in_transit,payout\n"
        )
        .as_bytes(),
    );
    assert_eq!((r.report, kinds(&r)), (Report::Payouts, [0, 0, 2]));
    assert_eq!(
        record(&r, "payout", "po_1"),
        &json!({"type": "payout", "external_id": "po_1", "occurred_at": "2026-10-05",
                "amount_minor": 20719, "currency": "USD", "status": "posted",
                "payout_status": "paid", "expected_arrival": "2026-10-06"})
    );
    assert_eq!(record(&r, "payout", "po_2")["status"], "pending");
    let bare = file(
        b"payout_id,effective_at_utc,currency,gross,fee,net,reporting_category\n\
          po_9,2026-10-05 00:00:00,usd,-5.00,0.00,-5.00,payout\n",
    );
    assert_eq!(record(&bare, "payout", "po_9")["amount_minor"], 500);
    assert_eq!(
        r.not_proved[0]["proved_by"],
        "the itemized balance change or payout reconciliation report, imported beside this file"
    );
    let why = refused(&format!(
        "{head}\ntxn_b3,usd,x,2026-10-05 00:00:00,0.00,5.00,5.00,2026-10-06,po_3,paid,charge\n"
    ));
    assert!(
        why.contains("Stripe payouts file: line 2: a payouts report lists only payouts"),
        "{why}"
    );
}

// F2.3: Stripe's itemized Payouts report leaves balance_transaction_id out by default, so a payout and its reversal
// share the payout_id. Both read; the reversal is a transfer citing its payout, with an id of its own.
#[test]
fn a_payouts_report_without_balance_transaction_ids_reads_a_payout_and_its_reversal() {
    let head = "payout_id,effective_at_utc,currency,gross,fee,net,reporting_category,payout_expected_arrival_date,payout_status";
    let r = file(
        format!(
            "{head}\npo_REV,2026-11-10 00:00:00,usd,-70.00,0.00,-70.00,payout,2026-11-10,paid\n\
             po_REV,2026-11-12 00:00:00,usd,70.00,0.00,70.00,payout_reversal,2026-11-12,paid\n"
        )
        .as_bytes(),
    );
    assert_eq!((r.report, kinds(&r)), (Report::Payouts, [0, 0, 1]));
    assert_eq!(record(&r, "payout", "po_REV")["amount_minor"], 7000);
    let reversal = record(&r, "transfer", "po_REV:payout_reversal");
    assert_eq!(reversal["amount_minor"], 7000);
    // A reversal cites the payout it reverses as a transfer, as in the reconciliation report; "payout" would mean
    // the payout the row settles in.
    assert_eq!(
        reversal["refs"],
        json!([{"type": "transfer", "external_id": "po_REV"}])
    );
    // A second payout row, or a second reversal, for one payout is still refused.
    for repeat in [
        "po_REV,2026-11-11 00:00:00,usd,-70.00,0.00,-70.00,payout,2026-11-11,paid",
        "po_REV,2026-11-13 00:00:00,usd,70.00,0.00,70.00,payout_reversal,2026-11-13,paid",
    ] {
        let why = refused(&format!(
            "{head}\npo_REV,2026-11-10 00:00:00,usd,-70.00,0.00,-70.00,payout,2026-11-10,paid\n\
             po_REV,2026-11-12 00:00:00,usd,70.00,0.00,70.00,payout_reversal,2026-11-12,paid\n{repeat}\n"
        ));
        assert!(
            why.contains("line 4: the payout_id and reporting_category repeat the ones on line"),
            "{why}"
        );
    }
}

// F2.4: a payouts report's payout row needs a po_ id and a negative gross; either one wrong is refused at its line.
#[test]
fn a_payouts_report_refuses_a_row_that_is_not_a_payout_or_whose_sign_is_flipped() {
    for (text, line, why) in [
        (
            &include_bytes!(
                "../../../../fixtures/processor/refused/stripe-payouts-not-a-payout-id.csv"
            )[..],
            3,
            "the payout_id is not a Stripe payout id, which starts po_",
        ),
        (
            &include_bytes!(
                "../../../../fixtures/processor/refused/stripe-payouts-positive-gross.csv"
            )[..],
            3,
            "a payout's gross is the money leaving the Stripe balance, so it must be negative",
        ),
    ] {
        let e = refused(std::str::from_utf8(text).unwrap());
        assert!(
            e.contains(&format!("Stripe payouts file: line {line}: {why}")),
            "{e}"
        );
    }
    // A test-mode or connected-account payout is still a po_ id, and reads.
    let head = "payout_id,effective_at_utc,currency,gross,fee,net,reporting_category";
    let r = file(
        format!("{head}\npo_1Tq4C01ThimbleTest,2026-10-05 00:00:00,usd,-5.00,0.00,-5.00,payout\n")
            .as_bytes(),
    );
    assert_eq!(kinds(&r), [0, 0, 1]);
}

#[test]
fn a_report_with_only_its_header_is_a_period_with_no_activity() {
    let recon = "balance_transaction_id,created,available_on,currency,gross,fee,net,reporting_category,\
                 description,automatic_payout_id,automatic_payout_effective_at\n";
    for text in [
        recon,
        &format!("{HEAD}\n"),
        "currency,description,effective_at,fee,gross,net,payout_expected_arrival_date,payout_id,payout_status,reporting_category\n\n",
    ] {
        let r = file(text.as_bytes());
        assert_eq!((r.lines.len(), r.skipped), (0, 0), "{text}");
    }
    assert!(refused("Date,Description,Amount\n").contains("its header is not"));
}

include!("../../tests/support/others.rs");

#[test]
fn another_processors_export_is_refused_by_its_own_name_and_never_as_a_broken_stripe_file() {
    for (text, name) in OTHERS {
        let e = refused(text);
        assert!(
            e.starts_with(&format!(
                "refusing this {name} file: it is another processor's export"
            )),
            "{e}"
        );
        assert!(!e.contains("Stripe report file"), "{e}");
    }
}

// F2.1: an expected arrival written as a full time with a UTC offset keeps the date it states.
#[test]
fn an_expected_arrival_with_a_utc_offset_keeps_the_date_it_states() {
    let head = "currency,description,effective_at,fee,gross,net,payout_expected_arrival_date,payout_id,payout_status,reporting_category";
    let arrival = |when: &str| {
        let text = format!(
            "{head}\nusd,STRIPE PAYOUT,2026-10-05 00:00:00,0.00,-207.19,-207.19,{when},po_1,paid,payout\n"
        );
        file(text.as_bytes())
            .lines
            .iter()
            .find(|l| l.record["type"] == "payout")
            .map(|l| l.record["expected_arrival"].clone())
            .unwrap()
    };
    for when in [
        "2026-10-06",
        "2026-10-06T23:30:00Z",
        "2026-10-06T23:30:00-05:00",
        "2026-10-06 00:30:00+14:00",
    ] {
        assert_eq!(arrival(when), "2026-10-06", "{when}");
    }
    let why = refused(&format!(
        "{head}\nusd,STRIPE PAYOUT,2026-10-05 00:00:00,0.00,-207.19,-207.19,2026-10-06T23:30:00 EST,po_1,paid,payout\n"
    ));
    assert!(
        why.contains("payout_expected_arrival_date is not a date"),
        "{why}"
    );
}
