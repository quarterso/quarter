// SPDX-License-Identifier: Apache-2.0
use std::fmt::Write as _;

use serde_json::{Value, json};

use super::{File, Format, detect, read};
use crate::Fingerprints;

const OFX: &str = include_str!("../../../../fixtures/bankfiles/operating.ofx");
const QFX: &str = include_str!("../../../../fixtures/bankfiles/card.qfx");
const BAI2: &str = include_str!("../../../../fixtures/bankfiles/operating.bai");
const CAMT: &str = include_str!("../../../../fixtures/bankfiles/operating.camt053.xml");
const CAMT_02: &str = include_str!("../../../../fixtures/bankfiles/savings.camt053.xml");
const ACH: &str = include_str!("../../../../fixtures/bankfiles/vendors.ach");
const ALL: [&str; 6] = [OFX, QFX, BAI2, CAMT, CAMT_02, ACH];
const NUMBERS: [&str; 13] = [
    "7730012345",
    "9876543210",
    "123456780",
    "987654320",
    "5550001111",
    "4000123412341234",
    "3300445566",
    "8800112233",
    "7700990011",
    "2200334455",
    "6620004444",
    "GB33BUKB20201555555555",
    "GB29NWBK60161331926819",
];

fn keys() -> Fingerprints {
    Fingerprints::new(&[7; 32])
}

fn ok(text: &str) -> File {
    read(text.as_bytes(), &keys()).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(text: &str) -> String {
    match read(text.as_bytes(), &keys()) {
        Ok(_) => panic!("read a file it should refuse"),
        Err(e) => e.to_string(),
    }
}

fn amounts(f: &File) -> Vec<i64> {
    f.lines
        .iter()
        .map(|l| l.record["amount_minor"].as_i64().unwrap())
        .collect()
}

fn records(f: &File) -> Vec<&Value> {
    f.lines.iter().map(|l| &l.record).collect()
}

fn closing(f: &File) -> Vec<(String, String, Option<i64>)> {
    f.accounts
        .iter()
        .map(|a| (a.account.clone(), a.currency.clone(), a.closing_minor))
        .collect()
}

#[test]
fn each_format_is_detected_and_csv_is_not() {
    let got: Vec<Option<Format>> = ALL.iter().map(|t| detect(t.as_bytes())).collect();
    let want = [
        Format::Ofx,
        Format::Ofx,
        Format::Bai2,
        Format::Camt053,
        Format::Camt053,
        Format::Nacha,
    ]
    .map(Some);
    assert_eq!(got, want);
    assert_eq!(
        detect(b"Date,Description,Amount\n09/18/2026,x,1.00\n"),
        None
    );
    let e = refused("Date,Description,Amount\n09/18/2026,x,1.00\n");
    assert!(e.contains("quarter import csv"), "{e}");
}

#[test]
fn ofx_sgml_lines_and_the_ledger_balance_read_whole() {
    let f = ok(OFX);
    assert_eq!(amounts(&f), [1_748_860, -125_000, -8645, -500_000]);
    assert_eq!(
        closing(&f),
        [("****2345".into(), "USD".into(), Some(5_235_215))]
    );
    let r = records(&f);
    assert_eq!(r[0]["occurred_at"], "2026-09-18");
    assert_eq!(r[0]["counterparty"]["name"], "STRIPE TRANSFER");
    assert_eq!(r[2]["counterparty"]["name"], "Ferro & Lune Coffee");
    assert_eq!(
        r[3]["refs"][0]["external_id"],
        keys().account("987654320", "5550001111").unwrap()
    );
    assert!(
        r[0]["external_id"]
            .as_str()
            .unwrap()
            .ends_with(":202609180001")
    );
}

#[test]
fn ofx_xml_card_statement_reads_its_payee_and_balance() {
    let f = ok(QFX);
    assert_eq!(amounts(&f), [-4210, -1999, 10_000]);
    assert_eq!(f.lines[1].record["counterparty"]["name"], "Quillfern Fonts");
    assert_eq!(
        closing(&f),
        [("****1234".into(), "USD".into(), Some(-196_209))]
    );
}

#[test]
fn bai2_details_tie_to_the_trailers_and_the_ledger_balances() {
    let f = ok(BAI2);
    assert_eq!(amounts(&f), [1_748_860, -125_000, -8645, 250_000]);
    assert_eq!(
        closing(&f),
        [
            ("****2345".into(), "USD".into(), Some(5_985_215)),
            ("****1111".into(), "USD".into(), Some(1_000_000))
        ]
    );
    let r = records(&f);
    assert_eq!(
        r[3]["counterparty"]["name"],
        "Incoming wire Larkspur invoice ****6114"
    );
    assert_eq!(r[0]["occurred_at"], "2026-09-18");
}

#[test]
fn a_bai2_reference_or_memo_naming_a_stripe_payout_cites_it() {
    // The customer reference of the first detail, and the memo of the second, name payouts; totals are unchanged.
    let text = BAI2
        .replace(
            "BR0918001,,STRIPE TRANSFER",
            "BR0918001,po_1Tq4C,STRIPE TRANSFER",
        )
        .replace(
            "CHK1042,Check paid Parkway Garage",
            "CHK1042,Check paid po_9XyZ",
        );
    let f = ok(&text);
    let r = records(&f);
    let payout = |v: &Value| {
        v["refs"].as_array().and_then(|refs| {
            refs.iter()
                .find(|x| x["type"] == "payout")
                .map(|x| x["external_id"].clone())
        })
    };
    assert_eq!(payout(r[0]), Some(Value::from("po_1Tq4C")));
    assert_eq!(payout(r[1]), Some(Value::from("po_9XyZ")));
    assert_eq!(payout(r[2]), None);
    // A word that only starts like an id is not one.
    assert_eq!(
        super::payout_in([Some("po_"), Some("po_1-2 x"), Some("expo_1")]),
        None
    );
}

#[test]
fn a_camt_remittance_naming_a_stripe_payout_cites_it() {
    let cites = |text: &str| -> Vec<Value> {
        records(&ok(text))
            .into_iter()
            .flat_map(|r| r["refs"].as_array().cloned().unwrap_or_default())
            .filter(|x| x["type"] == "payout")
            .map(|x| x["external_id"].clone())
            .collect()
    };
    assert_eq!(cites(CAMT).len(), 0);
    let text = CAMT.replace(
        "<Ustrd>Invoice PG-77</Ustrd>",
        "<Ustrd>Invoice PG-77 po_7CmQ</Ustrd>",
    );
    assert_eq!(cites(&text), [Value::from("po_7CmQ")]);
}

#[test]
fn bai2_and_camt_lines_keep_their_references() {
    let bai2 = ok(BAI2);
    let r = records(&bai2);
    // An empty customer reference is left out, never written as an empty id. A run of six or more digits is masked,
    // as in a party id, since a reference can hold an account number.
    assert_eq!(
        r[0]["references"],
        json!([{"kind": "bank", "id": "BR****8001"}])
    );
    assert_eq!(
        r[1]["references"],
        json!([{"kind": "bank", "id": "BR****8002"}, {"kind": "customer", "id": "CHK1042"}])
    );
    let camt = ok(CAMT);
    let c = records(&camt);
    assert!(
        c.iter()
            .any(|x| x["references"] == json!([{"kind": "bank", "id": "SYN0918A1"}])),
        "{c:?}"
    );
    // A reference with a space is not a schema id: the file still reads, and the drop is listed, not silent.
    let spaced = BAI2.replace("BR0918002,CHK1042", "BR0918002,CHK 1042");
    let f = ok(&spaced);
    assert_eq!(
        records(&f)[1]["references"],
        json!([{"kind": "bank", "id": "BR****8002"}])
    );
    assert_eq!(
        f.dropped,
        [json!({"line": 5, "kind": "customer", "why": "it contains a space"})]
    );
    assert!(!Value::from(f.dropped.clone()).to_string().contains("1042"));
    assert_eq!(ok(BAI2).dropped.len(), 0);
}

#[test]
fn camt_053_booked_entries_tie_opening_to_closing_and_the_summary_ties() {
    let f = ok(CAMT);
    assert_eq!(amounts(&f), [1_748_860, -125_000, -8645]);
    assert_eq!(f.skipped, 1);
    assert_eq!(
        closing(&f),
        [("****2345".into(), "USD".into(), Some(5_743_860))]
    );
    let r = records(&f);
    assert_eq!(r[2]["status"], "pending");
    assert_eq!(r[1]["occurred_at"], "2026-09-19");
    assert_eq!(r[1]["counterparty"]["name"], "Parkway Garage");
    assert_eq!(
        r[1]["refs"][0]["external_id"],
        keys().account("", "6620004444").unwrap()
    );
    let old = ok(CAMT_02);
    assert_eq!(amounts(&old), [25_000]);
    assert_eq!(old.lines[0].record["currency"], "GBP");
    assert_eq!(
        old.lines[0].record["counterparty"]["name"],
        "Larkspur Holdings"
    );
    assert_eq!(
        closing(&old),
        [("****5555".into(), "GBP".into(), Some(1_025_000))]
    );
}

#[test]
fn nacha_entries_tie_to_the_batch_and_file_controls_and_name_the_receiver_account() {
    let f = ok(ACH);
    assert_eq!(amounts(&f), [412_500, 98_000, 962_500]);
    assert_eq!(f.skipped, 1);
    assert!(f.accounts.is_empty());
    let r = records(&f);
    let kinds: Vec<&Value> = r.iter().map(|x| &x["type"]).collect();
    assert_eq!(kinds, ["bill_payment", "bill_payment", "payment"]);
    assert_eq!(
        r[0]["counterparty"],
        json!({"name": "Northpeak Freightways", "external_id": "ach_northpeakfreightways"})
    );
    assert!(r.iter().all(|x| x.get("status").is_none()));
    assert_eq!(r[0]["occurred_at"], "2026-09-18");
    assert_eq!(
        r[0]["refs"][0]["external_id"],
        keys().account("987654320", "3300445566").unwrap()
    );
}

#[test]
fn no_record_or_shown_account_carries_a_full_account_or_routing_number() {
    for text in ALL {
        let f = ok(text);
        let shown = format!(
            "{} {}",
            Value::from(records(&f).into_iter().cloned().collect::<Vec<_>>()),
            closing(&f).iter().map(|a| a.0.as_str()).collect::<String>()
        );
        for n in NUMBERS {
            assert!(!shown.contains(n), "{n} in {shown}");
        }
    }
}

#[test]
fn a_file_read_twice_gives_the_same_ids() {
    for text in ALL {
        let ids = |f: File| {
            f.lines
                .into_iter()
                .map(|l| l.record["external_id"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(ok(text)), ids(ok(text)));
    }
}

#[test]
fn a_control_total_that_does_not_tie_is_refused_with_its_line() {
    for (text, from, to, why) in [
        (
            ACH,
            "0000000962500000000510500 ",
            "0000000962500000000510600 ",
            "line 9: the file control does not tie",
        ),
        (
            ACH,
            "00000009625000000005105009876543210",
            "00000009625000000005105019876543210",
            "line 8: the batch control does not tie to the batch opened on line 2",
        ),
        (
            ACH,
            "6221234567808800112233",
            "6221234567818800112233",
            "line 4: the receiving routing number fails its check digit",
        ),
        (
            BAI2,
            "49,14370225,7/",
            "49,14370226,7/",
            "line 9: the account trailer does not tie",
        ),
        (
            BAI2,
            "49,14370225,7/",
            "49,14370225,6/",
            "line 9: the account trailer does not tie",
        ),
        (
            BAI2,
            "98,16370225,2,11/",
            "98,16370225,2,12/",
            "line 12: the group trailer does not tie",
        ),
        (
            BAI2,
            "99,16370225,1,13/",
            "99,16370225,2,13/",
            "line 13: the file trailer does not tie",
        ),
        (
            BAI2,
            "010,4120000,,,015,5985215",
            "010,4120001,,,015,5985214",
            "the opening balance plus the entries does not equal the closing balance (difference -0.02 USD): \
             the file may be incomplete or a sample",
        ),
        (
            CAMT,
            "<Sum>18837.05</Sum>",
            "<Sum>18837.06</Sum>",
            "the transaction summary's total does not equal the entries' (difference 0.01 USD): \
             the file may be incomplete or a sample",
        ),
        (
            CAMT,
            "<NbOfNtries>4</NbOfNtries>",
            "<NbOfNtries>3</NbOfNtries>",
            "the transaction summary states 3 entries and the statement holds 4",
        ),
        (
            CAMT,
            "57438.60",
            "57438.61",
            "line 5: the opening balance plus the booked entries",
        ),
    ] {
        assert!(text.contains(from), "{from}");
        let e = refused(&text.replacen(from, to, 1));
        assert!(e.contains(why), "{e}");
    }
}

const MALFORMED: &[(&str, &str, &str, &str)] = &[
    (
        OFX,
        "<TRNAMT>-86.45",
        "<TRNAMT>-86.4.5",
        "refusing this OFX file: line 55: TRNAMT is not an amount",
    ),
    (
        OFX,
        "<FITID>202609200001",
        "<FITID>202609190001",
        "line 55: the id repeats the one on line 46",
    ),
    (
        OFX,
        "<DTPOSTED>20260919",
        "<DTPOSTED>2026-09-19",
        "DTPOSTED is not a YYYYMMDD date",
    ),
    (
        OFX,
        "<CODE>0\n<SEVERITY>INFO\n</STATUS>\n<DTSERVER>",
        "<CODE>15500\n<SEVERITY>ERROR\n</STATUS>\n<DTSERVER>",
        "status 15500",
    ),
    (
        OFX,
        "</BANKTRANLIST>",
        "</BANKTRANLISTX>",
        "</BANKTRANLISTX> closes nothing",
    ),
    (
        QFX,
        "<CURDEF>USD</CURDEF>",
        "",
        "no 3-letter currency in CURDEF",
    ),
    (
        BAI2,
        "16,698,8645,Z",
        "16,698,8645,Q",
        "line 6: the funds type is not one BAI2 defines",
    ),
    (
        BAI2,
        "16,475,125000",
        "16,975,125000",
        "line 5: the type code is not a credit or debit",
    ),
    (
        BAI2,
        "16,475,125000",
        "16,475,-125000",
        "line 5: the amount is not a whole number",
    ),
    (
        BAI2,
        "02,THIMBLEQ,123456780,1,260918",
        "02,THIMBLEQ,123456780,1,261318",
        "the as-of date is not a YYMMDD date",
    ),
    (
        BAI2,
        "99,16370225,1,13/",
        "",
        "the file ends before its file trailer",
    ),
    (
        CAMT,
        "<Sts>",
        "<NtryAmtTp>GROSS</NtryAmtTp><Sts>",
        "the Ntry holds NtryAmtTp, which this reader does not understand, so the file is not read",
    ),
    (
        CAMT,
        "camt.053.001.08",
        "camt.053.001.8",
        "it is not a camt.053 document",
    ),
    (
        CAMT,
        "<Cd>PDNG</Cd>",
        "<Cd>HELD</Cd>",
        "the entry status is not BOOK, PDNG or INFO",
    ),
    (
        CAMT,
        "<Amt Ccy=\"USD\">1250.00</Amt>",
        "<Amt Ccy=\"USD\">-1250.00</Amt>",
        "the amount is not a decimal amount",
    ),
    (
        CAMT,
        "<Amt Ccy=\"USD\">1250.00</Amt>",
        "<Amt Ccy=\"EUR\">1250.00</Amt>",
        "the entry's currency is not the account's",
    ),
    (
        CAMT,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<?xml version=\"1.0\"?><!DOCTYPE d [<!ENTITY x \"y\">]>",
        "not well-formed XML",
    ),
    (
        ACH,
        "6239876543207700990011",
        "6309876543207700990011",
        "line 5: the transaction code is not a credit or debit",
    ),
    (
        ACH,
        "705Annual",
        "805Annual",
        "line 7: the batch control does not tie",
    ),
    (
        ACH,
        "260918   1",
        "261318   1",
        "line 2: the effective entry date is not a YYMMDD date",
    ),
];

#[test]
fn a_malformed_file_is_refused_with_a_clear_reason() {
    for &(text, from, to, why) in MALFORMED {
        assert!(text.contains(from), "{from}");
        let e = refused(&text.replacen(from, to, 1));
        assert!(e.contains(why), "{e}");
        for n in NUMBERS {
            assert!(!e.contains(n), "{e}");
        }
    }
}

#[test]
fn a_truncated_file_is_refused_or_reads_every_line_and_never_panics() {
    for text in ALL {
        let whole: Vec<Value> = ok(text).lines.into_iter().map(|l| l.record).collect();
        for cut in 0..text.len() {
            if let Ok(f) = read(&text.as_bytes()[..cut], &keys()) {
                let got: Vec<Value> = f.lines.into_iter().map(|l| l.record).collect();
                assert_eq!(got, whole, "cut at {cut}");
            }
        }
    }
}

#[test]
fn flipped_and_dropped_bytes_never_panic() {
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for text in ALL {
        for _ in 0..2000 {
            let mut bytes = text.as_bytes().to_vec();
            for _ in 0..=next() % 4 {
                let i = usize::try_from(next() % bytes.len() as u64).unwrap();
                match next() % 3 {
                    0 => bytes[i] = next().to_le_bytes()[0],
                    1 => drop(bytes.remove(i)),
                    _ => bytes.insert(i, b"<>,/9\n"[usize::try_from(next() % 6).unwrap()]),
                }
            }
            let _ = read(&bytes, &keys());
        }
    }
}

fn ids(f: &File) -> Vec<Value> {
    f.lines
        .iter()
        .map(|l| l.record["external_id"].clone())
        .collect()
}

fn bai2_day(day: &str, open: i64, close: i64, fee: i64) -> String {
    let total = open + close + fee;
    format!(
        "01,SYNBANK,THIMBLEQ,260921,0800,1,80,,2/\n02,THIMBLEQ,123456780,1,{day},,USD,2/\n\
         03,7730012345,USD,010,{open},,,015,{close},,/\n16,698,{fee},0,,,MONTHLY SERVICE FEE\n\
         49,{total},3/\n98,{total},1,5/\n99,{total},1,7/\n"
    )
}

fn camt(entries: &str, currency: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.08\">\
         <BkToCstmrStmt><Stmt><Acct><Id><Othr><Id>7730012345</Id></Othr></Id><Ccy>{currency}</Ccy></Acct>\
         {entries}</Stmt></BkToCstmrStmt></Document>"
    )
}

fn ntry(refs: &str, amount: &str, sts: &str, day: &str) -> String {
    format!(
        "<Ntry>{refs}<Amt Ccy=\"USD\">{amount}</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts><Cd>{sts}</Cd></Sts>\
         <BookgDt><Dt>{day}</Dt></BookgDt><AddtlNtryInf>Ferro and Lune Coffee</AddtlNtryInf></Ntry>"
    )
}

#[test]
fn bai2_a_group_or_account_record_continued_on_88_counts_its_continuation() {
    let split = BAI2
        .replacen("260918,,USD,2/", "260918,/\n88,USD,2/", 1)
        .replacen("5985215,,,100,", "5985215,,/\n88,100,", 1)
        .replacen("49,14370225,7/", "49,14370225,8/", 1)
        .replacen("98,16370225,2,11/", "98,16370225,2,13/", 1)
        .replacen("99,16370225,1,13/", "99,16370225,1,15/", 1);
    assert_eq!(amounts(&ok(&split)), amounts(&ok(BAI2)));
}

fn bai2_detail(detail: &str, records: u32) -> String {
    let total = 100_000 + 98_500 + 1500;
    format!(
        "01,SYNBANK,THIMBLEQ,260921,0800,1,80,,2/\n02,THIMBLEQ,123456780,1,260918,,USD,2/\n\
         03,7730012345,USD,010,100000,,,015,98500,,/\n{detail}\n\
         49,{total},{}/\n98,{total},1,{}/\n99,{total},1,{}/\n",
        records + 2,
        records + 4,
        records + 6
    )
}

#[test]
fn bai2_text_continued_on_88_runs_on_without_a_comma_and_keeps_the_id_it_had() {
    let name =
        |text: &str, n| ok(&bai2_detail(text, n)).lines[0].record["counterparty"]["name"].clone();
    let split = "16,455,1500,Z,BR1,FP-310,FENWICK PACKAG\n88,ING ACH PMT";
    assert_eq!(name(split, 2), "FENWICK PACKAGING ACH PMT");
    assert_eq!(
        name(
            "16,455,1500,Z,BR1,FP-310,FENWICK\n88, PACKAGING\n88, ACH PMT",
            3
        ),
        "FENWICK PACKAGING ACH PMT"
    );
    // A detail with no text ends at its slash, and the narrative on its 88 is its text.
    assert_eq!(
        name("16,455,1500,Z,BR1,FP-310/\n88,FENWICK PACKAGING ACH PMT", 2),
        "FENWICK PACKAGING ACH PMT"
    );
    let before = ok(&bai2_detail(
        "16,455,1500,Z,BR1,FP-310,FENWICK PACKAG,ING ACH PMT",
        1,
    ));
    assert_eq!(ids(&ok(&bai2_detail(split, 2))), ids(&before));
}

#[test]
fn bai2_the_same_detail_on_another_day_keeps_its_own_id() {
    let first = ok(&bai2_day("260918", 100_000, 98_500, 1500));
    let next = ok(&bai2_day("260919", 98_500, 97_000, 1500));
    assert_ne!(ids(&first), ids(&next));
}

#[test]
fn bai2_details_that_overflow_the_account_net_are_refused() {
    let text = "01,SYNBANK,THIMBLEQ,260921,0800,1,80,,2/\n02,THIMBLEQ,123456780,1,260918,,USD,2/\n\
        03,7730012345,USD,400,-9223372036854775807,,,/\n16,165,9223372036854775807,0,BR1,,A\n\
        16,165,9223372036854775807,0,BR2,,B\n49,9223372036854775807,4/\n\
        98,9223372036854775807,1,6/\n99,9223372036854775807,1,8/\n";
    assert!(refused(text).contains("line 5: the amounts overflow"));
}

#[test]
fn a_statement_with_no_activity_reads_its_closing_balance() {
    let text = "01,SYNBANK,THIMBLEQ,260921,0800,1,80,,2/\n02,THIMBLEQ,123456780,1,260918,,USD,2/\n\
        03,5550001111,USD,010,1000000,,,015,1000000,,/\n49,2000000,2/\n98,2000000,1,4/\n99,2000000,1,6/\n";
    let f = ok(text);
    assert!(f.lines.is_empty());
    assert_eq!(
        closing(&f),
        [("****1111".into(), "USD".into(), Some(1_000_000))]
    );
    assert!(ok(&camt("", "USD")).lines.is_empty());
}

#[test]
fn nacha_a_resent_file_keeps_its_ids_and_another_originator_does_not() {
    let resent = ACH.replacen("2609181200A", "2609181630B", 1);
    assert_eq!(ids(&ok(&resent)), ids(&ok(ACH)));
    let other = ACH.replacen("9876543210", "1112223334", 1);
    assert_ne!(ids(&ok(&other)), ids(&ok(ACH)));
    let untimed = ACH.replacen("2609181200A", "260918    A", 1);
    assert_eq!(ids(&ok(&untimed)), ids(&ok(ACH)));
}

#[test]
fn nacha_a_header_with_its_trailing_blanks_trimmed_is_read() {
    let (head, rest) = ACH.split_once('\n').unwrap();
    let trimmed = format!("{}\n{rest}", head.trim_end());
    assert_eq!(ids(&ok(&trimmed)), ids(&ok(ACH)));
}

#[test]
fn camt_a_later_version_whose_elements_are_the_same_reads_as_an_earlier_one() {
    for v in ["12", "13"] {
        let later = CAMT.replace("camt.053.001.08", &format!("camt.053.001.{v}"));
        assert_eq!(amounts(&ok(&later)), amounts(&ok(CAMT)), "{v}");
    }
}

#[test]
fn camt_sequence_entry_refs_on_later_statements_keep_their_own_ids() {
    let a = ok(&camt(
        &ntry("<NtryRef>1</NtryRef>", "86.45", "BOOK", "2026-09-18"),
        "USD",
    ));
    let b = ok(&camt(
        &ntry("<NtryRef>1</NtryRef>", "12.00", "BOOK", "2026-09-19"),
        "USD",
    ));
    assert_ne!(ids(&a), ids(&b));
}

#[test]
fn camt_a_pending_entry_without_refs_keeps_its_id_when_it_books() {
    let pending = ok(&camt(&ntry("", "86.45", "PDNG", "2026-09-20"), "USD"));
    let booked = ok(&camt(&ntry("", "86.45", "BOOK", "2026-09-20"), "USD"));
    assert_eq!(ids(&pending), ids(&booked));
    assert_eq!(pending.lines[0].record["status"], "pending");
}

#[test]
fn camt_the_account_currency_must_be_an_iso_code() {
    let e = refused(&camt("", "4111111111111111"));
    assert!(e.contains("not a 3-letter ISO 4217 code"), "{e}");
    assert!(!e.contains("4111111111111111"), "{e}");
}

#[test]
fn camt_a_statement_near_the_size_cap_reads_in_linear_time() {
    let one = ntry("", "86.45", "BOOK", "2026-09-18");
    let entries = one.repeat((9 << 20) / one.len());
    let started = std::time::Instant::now();
    let f = ok(&camt(&entries, "USD"));
    assert!(f.lines.len() > 25_000);
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

#[test]
fn ofx_1x_in_its_declared_charset_1252_reads_accented_names() {
    let mut bytes = OFX.as_bytes().to_vec();
    let at = OFX.find("<NAME>Parkway").unwrap() + "<NAME>".len();
    bytes.splice(at..at, [0xE9, 0x80]);
    let f = read(&bytes, &keys()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        f.lines[1].record["counterparty"]["name"],
        "\u{e9}\u{20ac}Parkway Garage"
    );
    let utf8 = OFX.replacen("CHARSET:1252", "CHARSET:NONE", 1);
    let mut bytes = utf8.into_bytes();
    bytes.insert(at, 0xE9);
    assert!(read(&bytes, &keys()).is_err());
}

#[test]
fn a_payee_id_is_kept_from_every_place_a_bank_file_puts_it() {
    let paid = |party: &str| {
        format!(
            "<NtryRef>E1</NtryRef><Amt Ccy=\"USD\">310.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts><Cd>BOOK</Cd></Sts>\
             <BookgDt><Dt>2026-10-02</Dt></BookgDt><NtryDtls><TxDtls><RltdPties>{party}\
             <CdtrAcct><Id><Othr><Id>6620004444</Id></Othr></Id></CdtrAcct></RltdPties></TxDtls></NtryDtls>"
        )
    };
    for (party, id) in [
        (
            "<Cdtr><Pty><Nm>Oakfield Freight</Nm><Id><OrgId><Othr><Id>OAK-1</Id></Othr></OrgId></Id></Pty></Cdtr>",
            "OAK-1",
        ),
        (
            "<Cdtr><Nm>Oakfield Freight</Nm><Id><OrgId><Othr><Id>OAK-1</Id></Othr></OrgId></Id></Cdtr>",
            "OAK-1",
        ),
        (
            "<Cdtr><Pty><Nm>Oakfield Freight</Nm><Id><OrgId><LEI>5493001KJTIIGC8Y1R12</LEI></OrgId></Id></Pty></Cdtr>",
            "****3001KJTIIGC8Y1R12",
        ),
        (
            "<Cdtr><Pty><Nm>Oakfield Freight</Nm><Id><OrgId><AnyBIC>OAKFUS33</AnyBIC></OrgId></Id></Pty></Cdtr>",
            "OAKFUS33",
        ),
        (
            "<Cdtr><Pty><Nm>Ada Lune</Nm><Id><PrvtId><Othr><Id>AL-7</Id></Othr></PrvtId></Id></Pty></Cdtr>",
            "AL-7",
        ),
    ] {
        let f = ok(&camt(&format!("<Ntry>{}</Ntry>", paid(party)), "USD"));
        let cp = &f.lines[0].record["counterparty"];
        assert_eq!(cp["external_id"], id, "{party}");
        assert!(cp["name"].is_string(), "{party}");
    }
    let none = ok(&camt(
        &format!(
            "<Ntry>{}</Ntry>",
            paid("<Cdtr><Pty><Nm>Parkway Garage</Nm></Pty></Cdtr>")
        ),
        "USD",
    ));
    assert!(
        none.lines[0].record["counterparty"]
            .get("external_id")
            .is_none()
    );
    let ofx = OFX.replace(
        "<NAME>Transfer to savings\n",
        "<NAME>Oakfield Freight\n<PAYEEID>OAK-1\n",
    );
    assert_eq!(
        records(&ok(&ofx))[3]["counterparty"]["external_id"],
        "OAK-1"
    );
}

// A debit batch as banks send a payment run, each payee under its own TxDtls.
fn batch(parts: &[(&str, &str, &str)], total: &str) -> String {
    let mut txs = String::new();
    for (amount, name, account) in parts {
        write!(
            txs,
            "<TxDtls><Refs><EndToEndId>NOTPROVIDED</EndToEndId></Refs><Amt Ccy=\"USD\">{amount}</Amt>\
             <CdtDbtInd>DBIT</CdtDbtInd><RltdPties><Cdtr><Pty><Nm>{name}</Nm></Pty></Cdtr>\
             <CdtrAcct><Id><Othr><Id>{account}</Id></Othr></Id></CdtrAcct></RltdPties></TxDtls>"
        )
        .unwrap();
    }
    camt(
        &format!(
            "<Ntry><Amt Ccy=\"USD\">{total}</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts><Cd>BOOK</Cd></Sts>\
             <BookgDt><Dt>2026-10-05</Dt></BookgDt><AcctSvcrRef>BATCH-77</AcctSvcrRef>\
             <NtryDtls><Btch><NbOfTxs>{}</NbOfTxs></Btch>{txs}</NtryDtls></Ntry>",
            parts.len()
        ),
        "USD",
    )
}

#[test]
fn camt_a_batch_entry_is_one_record_per_transaction_each_with_its_own_party_and_account() {
    let f = ok(&batch(
        &[
            ("310.00", "Oakfield Freight", "6620004444"),
            ("310.00", "Oakfield Freight", "6620004444"),
            ("95.50", "Parkway Garage", "8800112233"),
        ],
        "715.50",
    ));
    assert_eq!(amounts(&f), [-31_000, -31_000, -9_550]);
    let names: Vec<&Value> = records(&f)
        .iter()
        .map(|r| &r["counterparty"]["name"])
        .collect();
    assert_eq!(
        names,
        [
            &json!("Oakfield Freight"),
            &json!("Oakfield Freight"),
            &json!("Parkway Garage")
        ]
    );
    let accounts: Vec<&Value> = records(&f)
        .iter()
        .map(|r| &r["refs"][0]["external_id"])
        .collect();
    assert_eq!(accounts[0], accounts[1]);
    assert_ne!(accounts[0], accounts[2]);
    let ids = ids(&f);
    assert!(ids[0] != ids[1] && ids[1] != ids[2]);
    assert!(ids[0].as_str().unwrap().ends_with(":BATCH-77/1"));
    assert_eq!(f.split.len(), 1);
    assert!(f.split[0].ends_with(":BATCH-77"));
}

#[test]
fn camt_a_batch_whose_transactions_give_no_amount_stays_one_record() {
    let text = batch(
        &[
            ("310.00", "Oakfield Freight", "6620004444"),
            ("95.50", "Parkway Garage", "8800112233"),
        ],
        "405.50",
    )
    .replace("<Amt Ccy=\"USD\">310.00</Amt>", "")
    .replace("<Amt Ccy=\"USD\">95.50</Amt>", "");
    let f = ok(&text);
    assert_eq!((amounts(&f), f.split.len()), (vec![-40_550], 0));
    assert!(ids(&f)[0].as_str().unwrap().ends_with(":BATCH-77"));
}

#[test]
fn camt_an_element_not_understood_is_named_with_its_digits_masked() {
    for (element, shown) in [
        ("Acct41111111111111112", "Acct****1112"),
        ("X-4111-1111-1111-1111", "X-****1111"),
    ] {
        let e = refused(&camt(&format!("<{element}/>"), "USD"));
        assert!(e.contains(&format!("the Stmt holds {shown},")), "{e}");
        assert!(!e.contains("4111"), "{e}");
    }
}

// Rule S (F2.1): a batch splits only when every transaction gives its amount and they sum exactly to the entry.
#[test]
fn camt_a_batch_whose_transactions_do_not_sum_stays_one_record_citing_each_transaction() {
    let parts = [
        ("310.00", "Oakfield Freight", "6620004444"),
        ("95.50", "Parkway Garage", "8800112233"),
    ];
    let cited = |text: String| {
        text.replacen("NOTPROVIDED", "E2E-310", 1)
            .replacen("NOTPROVIDED", "E2E-95", 1)
    };
    let f = ok(&cited(batch(&parts, "405.00")));
    assert_eq!((amounts(&f), f.split.len()), (vec![-40_500], 0));
    let r = records(&f);
    assert!(ids(&f)[0].as_str().unwrap().ends_with(":BATCH-77"));
    assert_eq!(
        r[0]["references"],
        json!([{"kind": "bank", "id": "BATCH-77"}, {"kind": "end_to_end", "id": "E2E-310"},
            {"kind": "end_to_end", "id": "E2E-95"}])
    );
    // Kept whole, it names no one party and pays to no one account: neither stands for the whole amount.
    assert!(r[0].get("counterparty").is_none(), "{}", r[0]);
    assert!(r[0].get("refs").is_none(), "{}", r[0]);
    // A transaction in another currency cannot stand for its part of the entry either.
    let other =
        cited(batch(&parts, "405.50")).replacen("Ccy=\"USD\">95.50", "Ccy=\"EUR\">95.50", 1);
    let f = ok(&other);
    assert_eq!((amounts(&f), f.split.len()), (vec![-40_550], 0));
    // A sign that is neither CRDT nor DBIT is still refused, naming it.
    let e = refused(&batch(&parts, "405.50").replacen(
        "<CdtDbtInd>DBIT</CdtDbtInd><RltdPties>",
        "<CdtDbtInd>DEBIT</CdtDbtInd><RltdPties>",
        1,
    ));
    assert!(e.contains("CdtDbtInd is not CRDT or DBIT"), "{e}");
}

// The synthetic BAI2 variants (F2.1): shapes public sample files showed.
const BAI2_EMPTY_SUMMARY: &str =
    include_str!("../../../../fixtures/bankfiles/variants/bai2-empty-summary.bai");
const BAI2_NO_TYPE_CODE: &str =
    include_str!("../../../../fixtures/bankfiles/variants/bai2-amount-without-type-code.bai");
const BAI2_BALANCE_OFF: &str =
    include_str!("../../../../fixtures/bankfiles/variants/bai2-balance-off.bai");

#[test]
fn bai2_an_account_record_with_an_empty_summary_reads_its_details() {
    let f = ok(BAI2_EMPTY_SUMMARY);
    assert_eq!(amounts(&f), [150_000, -25_000, 90_000]);
    let at: Vec<usize> = f.lines.iter().map(|l| l.at).collect();
    assert_eq!(at, [4, 5, 8]);
    // An account with no currency of its own takes its group's.
    assert_eq!(
        closing(&f),
        [
            ("****2345".into(), "USD".into(), None),
            ("****1111".into(), "USD".into(), None)
        ]
    );
}

#[test]
fn bai2_an_amount_without_a_type_code_is_refused() {
    let e = refused(BAI2_NO_TYPE_CODE);
    assert!(e.contains("line 3: an amount has no type code"), "{e}");
}

#[test]
fn bai2_balances_that_do_not_add_up_are_refused_naming_the_difference() {
    let e = refused(BAI2_BALANCE_OFF);
    assert!(
        e.contains(
            "line 5: the opening balance plus the entries does not equal the closing balance \
             (difference 50.00 USD): the file may be incomplete or a sample"
        ),
        "{e}"
    );
}

#[test]
fn camt_an_entry_with_one_transaction_stays_one_record_and_a_02_batch_reads_its_amounts() {
    let one = ok(&batch(
        &[("310.00", "Oakfield Freight", "6620004444")],
        "310.00",
    ));
    assert_eq!((amounts(&one), one.split.len()), (vec![-31_000], 0));
    assert!(ids(&one)[0].as_str().unwrap().ends_with(":BATCH-77"));
    let old = batch(
        &[
            ("310.00", "Oakfield Freight", "6620004444"),
            ("95.50", "Parkway Garage", "8800112233"),
        ],
        "405.50",
    )
    .replace(
        "<Amt Ccy=\"USD\">310.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><RltdPties>",
        "<AmtDtls><TxAmt><Amt Ccy=\"USD\">310.00</Amt></TxAmt></AmtDtls><RltdPties>",
    )
    .replace(
        "<Amt Ccy=\"USD\">95.50</Amt><CdtDbtInd>DBIT</CdtDbtInd><RltdPties>",
        "<AmtDtls><TxAmt><Amt Ccy=\"USD\">95.50</Amt></TxAmt></AmtDtls><RltdPties>",
    );
    assert_eq!(amounts(&ok(&old)), [-31_000, -9_550]);
}

// A shape a public card statement showed: each value closed late, after the values that follow it.
#[test]
fn ofx_values_closed_late_read_as_if_closed_in_place_and_a_stray_close_is_still_refused() {
    let late = OFX.replacen(
        "<CODE>0\n<SEVERITY>INFO\n</STATUS>\n<DTSERVER>",
        "<CODE>0\n<SEVERITY>INFO\n</SEVERITY>\n</CODE>\n</STATUS>\n<DTSERVER>",
        1,
    );
    let (plain, closed) = (ok(OFX), ok(&late));
    assert_eq!(amounts(&closed), amounts(&plain));
    assert_eq!(ids(&closed), ids(&plain));
    assert_eq!(closing(&closed), closing(&plain));
    // A close naming a value of the element above the open one is not late; it closes nothing.
    let stray = OFX.replacen(
        "<STMTRS>\n<CURDEF>USD",
        "<STMTRS>\n</TRNUID>\n<CURDEF>USD",
        1,
    );
    let why = refused(&stray);
    assert!(why.contains("</TRNUID> closes nothing"), "{why}");
}

// The fixture's file header, batch header, and its four entries and one addenda.
fn ach_parts() -> (String, String, Vec<String>) {
    let l: Vec<&str> = ACH.lines().collect();
    (
        l[0].into(),
        l[1].into(),
        l[2..7].iter().map(|s| (*s).to_owned()).collect(),
    )
}

// A NACHA file from batch headers and their records, with the controls and the block padding computed.
fn ach_file(head: &str, batches: &[(String, Vec<String>)]) -> String {
    let mut lines = vec![head.to_owned()];
    let mut file = [0u64; 4];
    for (i, (header, recs)) in batches.iter().enumerate() {
        let number = format!("{:07}", i + 1);
        lines.push(format!("{}{number}", &header[..87]));
        let [mut entries, mut hash, mut debit, mut credit] = [0u64; 4];
        for r in recs {
            entries += 1;
            if r.starts_with('6') {
                hash += r[3..11].parse::<u64>().unwrap();
                let amount: u64 = r[29..39].parse().unwrap();
                if matches!(r.as_bytes()[2], b'1'..=b'4') {
                    credit += amount;
                } else {
                    debit += amount;
                }
            }
            lines.push(r.clone());
        }
        lines.push(format!(
            "8{}{entries:06}{:010}{debit:012}{credit:012}{}{:25}{}{number}",
            &header[1..4],
            hash % 10_000_000_000,
            &header[40..50],
            "",
            &header[79..87]
        ));
        for (total, n) in file.iter_mut().zip([entries, hash, debit, credit]) {
            *total += n;
        }
    }
    let blocks = (lines.len() + 1).div_ceil(10);
    lines.push(format!(
        "9{:06}{blocks:06}{:08}{:010}{:012}{:012}{:39}",
        batches.len(),
        file[0],
        file[1] % 10_000_000_000,
        file[2],
        file[3],
        ""
    ));
    while !lines.len().is_multiple_of(10) {
        lines.push("9".repeat(94));
    }
    lines.join("\n") + "\n"
}

// A batch header with another effective entry date and standard entry class.
fn dated(header: &str, date: &str, sec: &str) -> String {
    format!(
        "{}{sec}{}{date}{}",
        &header[..50],
        &header[53..69],
        &header[75..]
    )
}

// The entry with its addenda flag set, then a return addenda (type 99, reason R01) naming its trace.
fn returned(entry: &str) -> Vec<String> {
    let trace = &entry[79..94];
    vec![
        format!("{}1{trace}", &entry[..78]),
        format!("799R01{trace}{:6}{}{:44}{trace}", "", &entry[3..11], ""),
    ]
}

#[test]
fn nacha_the_test_file_builder_rebuilds_the_fixture() {
    let (head, header, recs) = ach_parts();
    assert_eq!(ach_file(&head, &[(header, recs)]), ACH);
    assert_eq!(ok(ACH).not_proved, Vec::<Value>::new());
}

#[test]
fn nacha_a_return_batch_with_a_zero_or_blank_effective_date_reads_as_the_file_creation_date() {
    let (head, header, recs) = ach_parts();
    let head = head.replacen("2609181200", "2609211200", 1);
    for date in ["000000", "      "] {
        let batch = [returned(&recs[0]), returned(&recs[1])].concat();
        let f = ok(&ach_file(&head, &[(dated(&header, date, "PPD"), batch)]));
        assert_eq!(amounts(&f), [412_500, 98_000], "{date:?}");
        assert!(records(&f).iter().all(|r| r["occurred_at"] == "2026-09-21"));
        assert_eq!(f.not_proved.len(), 1);
        let fact = f.not_proved[0]["fact"].as_str().unwrap();
        assert!(fact.contains("one search summary"), "{fact}");
        assert!(
            fact.contains("not on the Nacha Operating Rules text"),
            "{fact}"
        );
    }
}

#[test]
fn nacha_cor_and_enr_batches_with_no_effective_date_read_and_skip_their_zero_entries() {
    let (head, header, recs) = ach_parts();
    for (sec, date) in [("COR", "000000"), ("ENR", "      ")] {
        let f = ok(&ach_file(
            &head,
            &[(dated(&header, date, sec), vec![recs[2].clone()])],
        ));
        assert!(f.lines.is_empty(), "{sec}");
        assert_eq!(f.skipped, 1);
        assert_eq!(f.not_proved.len(), 1);
    }
}

#[test]
fn nacha_an_undated_batch_that_is_not_all_returns_is_still_refused() {
    let (head, header, recs) = ach_parts();
    let undated = dated(&header, "000000", "CCD");
    let mixed = [returned(&recs[0]), vec![recs[1].clone()]].concat();
    for batch in [recs.clone(), mixed] {
        let e = refused(&ach_file(&head, &[(undated.clone(), batch)]));
        assert!(
            e.contains("line 2: the effective entry date is not a YYMMDD date"),
            "{e}"
        );
    }
    let e = refused(&ach_file(
        &head.replacen("2609181200", "2613181200", 1),
        &[(undated, returned(&recs[0]))],
    ));
    assert!(
        e.contains("the file creation date is not a YYMMDD date"),
        "{e}"
    );
    let bad = refused(&ach_file(&head, &[(dated(&header, "16    ", "CCD"), recs)]));
    assert!(bad.contains("line 2: the effective entry date"), "{bad}");
}

#[test]
fn nacha_a_trace_repeated_in_another_batch_reads_and_the_first_keeps_its_old_id() {
    let (head, header, recs) = ach_parts();
    let two = ok(&ach_file(
        &head,
        &[(header.clone(), recs.clone()), (header, recs)],
    ));
    assert_eq!(
        amounts(&two),
        [412_500, 98_000, 962_500, 412_500, 98_000, 962_500]
    );
    let (one, two) = (ids(&ok(ACH)), ids(&two));
    assert_eq!(two[..3], one[..]);
    assert!(two[3..].iter().all(|id| !one.contains(id)));
    // The id every file read before this rule has: the effective date and the trace alone.
    let own = keys().account("123456780", "9876543210").unwrap();
    assert_eq!(
        one[0],
        json!(format!(
            "{own}:{}",
            super::hash("2026-09-18,123456780000001")
        ))
    );
}

#[test]
fn nacha_a_trace_repeated_in_the_same_batch_is_refused() {
    let (head, header, mut recs) = ach_parts();
    recs[1] = format!("{}{}", &recs[1][..79], &recs[0][79..]);
    let e = refused(&ach_file(&head, &[(header, recs)]));
    assert!(
        e.contains("line 4: the trace number repeats the one on line 3 in the same batch"),
        "{e}"
    );
}

#[test]
fn ofx_an_empty_element_reads_as_no_value() {
    let sgml = OFX.replacen(
        "<BALAMT>52352.15\n<DTASOF>20260921",
        "<BALAMT/>\n<DTASOF />",
        1,
    );
    assert_ne!(sgml, OFX);
    let f = ok(&sgml);
    assert_eq!(amounts(&f), amounts(&ok(OFX)));
    assert_eq!(ids(&f), ids(&ok(OFX)));
    assert_eq!(closing(&f), [("****2345".into(), "USD".into(), None)]);
    let xml = QFX.replacen(
        "<BALAMT>-1962.09</BALAMT><DTASOF>20260921</DTASOF>",
        "<BALAMT/><DTASOF/>",
        1,
    );
    assert_ne!(xml, QFX);
    assert_eq!(
        closing(&ok(&xml)),
        [("****1234".into(), "USD".into(), None)]
    );
    // A value the reader needs is still missing when its element is empty.
    let e = refused(&OFX.replacen("<FITID>202609180001", "<FITID/>", 1));
    assert!(e.contains("the transaction has no FITID"), "{e}");
    let e = refused(&OFX.replacen("<BALAMT>52352.15", "<BAL AMT/>", 1));
    assert!(e.contains("a tag name is not one OFX uses"), "{e}");
}

#[test]
fn bai2_several_records_on_one_line_read_as_one_record_each() {
    let lines = bai2_day("260918", 100_000, 98_500, 1500).replacen("FEE\n", "FEE/\n", 1);
    let joined: Vec<&str> = lines.lines().collect();
    let one = ok(&joined.join("   "));
    let each = ok(&lines);
    assert_eq!(amounts(&one), [-1500]);
    assert_eq!(ids(&one), ids(&each));
    assert_eq!(closing(&one), closing(&each));
    assert_eq!(
        one.lines[0].record["counterparty"]["name"],
        "MONTHLY SERVICE FEE"
    );
    // Three records on a line and two on the next, as one writer does.
    let mixed = format!(
        "{}\n{}\n{}",
        joined[..3].join(" "),
        joined[3..5].join("  "),
        joined[5..].join("\n")
    );
    assert_eq!(ids(&ok(&mixed)), ids(&each));
    // A slash inside a detail's text, with no blank after it, stays in the text.
    let text = ok(&bai2_detail("16,455,1500,Z,BR1,FP-310,PO A/16,B FEE", 1));
    assert_eq!(
        text.lines[0].record["counterparty"]["name"],
        "PO A/16,B FEE"
    );
}

fn collective(ntry_ref: &str, amount: &str) -> String {
    ntry(
        &format!("<NtryRef>{ntry_ref}</NtryRef><AcctSvcrRef>COLL-5</AcctSvcrRef>"),
        amount,
        "BOOK",
        "2026-09-18",
    )
}

#[test]
fn camt_a_repeated_bank_ref_reads_and_the_first_entry_keeps_its_old_id() {
    let alone = ok(&camt(&collective("N1", "120.00"), "USD"));
    let both = camt(
        &format!(
            "{}{}",
            collective("N1", "120.00"),
            collective("N2", "80.00")
        ),
        "USD",
    );
    let f = ok(&both);
    assert_eq!(amounts(&f), [-12_000, -8000]);
    assert_eq!(ids(&f)[0], ids(&alone)[0]);
    let later = f.lines[1].record["external_id"].as_str().unwrap();
    let (_, hashed) = later.split_once(":COLL-5|").unwrap();
    assert!(
        hashed.len() == 24 && hashed.bytes().all(|b| b.is_ascii_hexdigit()),
        "{later}"
    );
    assert_eq!(ids(&ok(&both)), ids(&f));
}

#[test]
fn camt_one_ntry_ref_for_a_day_s_entries_reads_each_by_its_own_text() {
    let day = |amount| ntry("<NtryRef>7</NtryRef>", amount, "BOOK", "2026-09-18");
    let alone = ok(&camt(&day("10.00"), "USD"));
    let f = ok(&camt(
        &format!("{}{}{}", day("10.00"), day("20.00"), day("30.00")),
        "USD",
    ));
    let got = ids(&f);
    assert_eq!(got[0], ids(&alone)[0]);
    assert!(
        got[1].as_str().unwrap().contains(":2026-09-18:7|"),
        "{}",
        got[1]
    );
    assert!(got[1] != got[2] && got[0] != got[1]);
}

fn bal(code: &str, amount: &str) -> String {
    format!(
        "<Bal><Tp><CdOrPrtry><Cd>{code}</Cd></CdOrPrtry></Tp><Amt Ccy=\"USD\">{amount}</Amt>\
         <CdtDbtInd>CRDT</CdtDbtInd><Dt><Dt>2026-09-18</Dt></Dt></Bal>"
    )
}

#[test]
fn camt_two_equal_payments_under_one_bank_ref_read_by_their_place_and_a_copy_the_balances_lack_is_refused()
 {
    let card = || collective("N1", "4.50");
    let three = format!("{}{}{}", card(), card(), card());
    let f = ok(&camt(&three, "USD"));
    assert_eq!(amounts(&f), [-450, -450, -450]);
    let got = ids(&f);
    assert_eq!(got[0], ids(&ok(&camt(&card(), "USD")))[0]);
    let second = got[1].as_str().unwrap();
    let third = got[2].as_str().unwrap();
    assert!(
        second.contains(":COLL-5|") && !second.contains('#'),
        "{second}"
    );
    assert_eq!(third, format!("{second}#2"));
    assert_eq!(ids(&ok(&camt(&three, "USD"))), got);
    // Where the statement gives balances, they decide whether the second payment is real.
    let two = format!("{}{}", card(), card());
    let real = format!("{}{}{two}", bal("OPBD", "100.00"), bal("CLBD", "91.00"));
    assert_eq!(amounts(&ok(&camt(&real, "USD"))), [-450, -450]);
    let copy = format!("{}{}{two}", bal("OPBD", "100.00"), bal("CLBD", "95.50"));
    let e = refused(&camt(&copy, "USD"));
    assert!(
        e.contains(
            "the opening balance plus the booked entries does not equal the closing balance (difference 4.50 USD)"
        ),
        "{e}"
    );
}

#[test]
fn bai2_with_no_currency_in_its_group_or_account_reads_as_usd_and_says_which_lines() {
    let text = include_str!("../../../../fixtures/bankfiles/variants/bai2-no-currency.bai");
    let f = ok(text);
    assert_eq!(amounts(&f), [150_000]);
    assert_eq!(f.lines[0].record["currency"], "USD");
    assert_eq!(f.defaulted_currency, [4]);
    // A group or an account that names its currency is not the default.
    assert_eq!(ok(BAI2).defaulted_currency, Vec::<usize>::new());
    assert_eq!(
        ok(BAI2_EMPTY_SUMMARY).defaulted_currency,
        Vec::<usize>::new()
    );
}
