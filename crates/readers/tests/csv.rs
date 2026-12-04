// SPDX-License-Identifier: Apache-2.0
use std::fmt::Write as _;

use readers::Error;
use readers::csv::{
    CURRENCY, Columns, DATE_FORMAT, DECIMAL, MAX_FILE_BYTES, MAX_ROW_BYTES, ROW_ID, Skip,
    Statement, THOUSANDS, read,
};
use serde_json::{Value, json};

fn usd() -> Columns<'static> {
    Columns {
        date: None,
        description: None,
        amount: None,
        credit: None,
        debit: None,
        id: None,
        balance: None,
        currency_column: None,
        date_format: DATE_FORMAT,
        date_format_given: true,
        thousands: Some(THOUSANDS),
        decimal: DECIMAL,
        currency: CURRENCY,
        source: "checking",
        positive_is_money_in: false,
        identity: None,
        headerless: false,
        held: None,
    }
}

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/csv/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn records(s: &Statement) -> Vec<&Value> {
    s.lines.iter().map(|l| &l.record).collect()
}

fn amounts(s: &Statement) -> Vec<i64> {
    s.lines
        .iter()
        .map(|l| l.record["amount_minor"].as_i64().unwrap())
        .collect()
}

fn refused(text: &str, c: &Columns, why: &str) -> String {
    match read(text.as_bytes(), c) {
        Err(e @ Error::Csv(_)) => {
            let e = e.to_string();
            assert!(e.contains(why), "{e}");
            e
        }
        Err(e) => panic!("{e}"),
        Ok(s) => panic!("read {} lines", s.lines.len()),
    }
}

#[test]
fn a_signed_amount_file_reads_by_its_header_names() {
    let s = read(&sample("signed.csv"), &usd()).unwrap();
    assert_eq!(amounts(&s), [1_748_860, -4200, -150_000, -450, -450]);
    assert_eq!(s.skipped, [(5, Skip::NoAmount)]);
    assert_eq!(s.balance_minor, Some(1_968_915));
    assert_eq!(
        s.lines.iter().map(|l| l.at).collect::<Vec<_>>(),
        [2, 3, 4, 6, 7]
    );
    let first = records(&s)[0];
    assert_eq!(first["type"], "bank_line");
    assert_eq!(first["occurred_at"], "2026-11-02");
    assert_eq!(first["currency"], "USD");
    assert_eq!(
        first["counterparty"],
        json!({"name": "STRIPE TRANSFER, ST-4Q2"})
    );
    assert_eq!(
        records(&s)[1]["counterparty"]["name"],
        "Parkway Garage ****8871"
    );
}

#[test]
fn formula_cells_are_kept_as_text_and_never_read_as_amounts() {
    let s = read(&sample("signed.csv"), &usd()).unwrap();
    assert_eq!(
        records(&s)[2]["counterparty"]["name"],
        "=HYPERLINK(\"http://x\")"
    );
    for cell in ["=1+2", "@SUM(A1)", "+1e3", "=-5"] {
        let text = format!("Date,Description,Amount\n2026-11-02,x,{cell}\n");
        refused(&text, &usd(), "line 2: the amount is not an amount");
    }
}

#[test]
fn a_credit_and_debit_file_reads_after_its_preamble_in_any_order() {
    let c = Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let s = read(&sample("split.csv"), &c).unwrap();
    assert_eq!(amounts(&s), [2_250_000, -825_000, -1500]);
    assert_eq!(
        records(&s)
            .iter()
            .map(|r| r["occurred_at"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["2026-11-09", "2026-11-06", "2026-11-02"]
    );
    assert_eq!(s.balance_minor, Some(4_000_000));
    assert_eq!(s.lines[0].at, 5);
}

#[test]
fn common_header_names_are_found_whatever_their_case() {
    for (header, row, want) in [
        ("DATE,DESCRIPTION,AMOUNT", "2026-11-02,x,1.00", 100),
        (
            "Transaction Date,Memo,Transaction Amount",
            "2026-11-02,x,-2.5",
            -250,
        ),
        ("Booking Date,Details,Credit,Debit", "2026-11-02,x,,3", -300),
        (
            "Value Date,Narrative,Money In,Money Out",
            "2026-11-02,x,4,",
            400,
        ),
        (
            "Posted Date,Payee,Debit Amount,Credit Amount",
            "2026-11-02,x,,5",
            500,
        ),
        (
            " date , description , paid out , paid in ",
            "2026-11-02,x,6,",
            -600,
        ),
    ] {
        let s = read(format!("{header}\n{row}\n").as_bytes(), &usd())
            .unwrap_or_else(|e| panic!("{header}: {e}"));
        assert_eq!(amounts(&s), [want], "{header}");
    }
}

#[test]
fn named_columns_win_over_the_header_names() {
    let text = "Date,Booked,Text,Amount,Value,Ref,Saldo\n\
                2026-11-01,02.11.2026,RENT,999.00,\"-1.234,56\",T-1,\"10.000,00\"\n\
                2026-11-01,03.11.2026,RENT,999.00,\"12,5\",T-2,\"10.012,50\"\n";
    let c = Columns {
        date: Some("booked"),
        description: Some("Text"),
        amount: Some("Value"),
        id: Some("Ref"),
        balance: Some("Saldo"),
        date_format: "%d.%m.%Y",
        thousands: Some('.'),
        decimal: ',',
        currency: "eur",
        ..usd()
    };
    let s = read(text.as_bytes(), &c).unwrap();
    assert_eq!(amounts(&s), [-123_456, 1250]);
    assert_eq!(
        records(&s)
            .iter()
            .map(|r| (
                r["external_id"].as_str().unwrap(),
                r["occurred_at"].as_str().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("T-1", "2026-11-02"), ("T-2", "2026-11-03")]
    );
    assert_eq!(records(&s)[0]["currency"], "EUR");
    assert_eq!(s.balance_minor, Some(1_001_250));
}

#[test]
fn amounts_are_exact_minor_units_in_the_currencys_places() {
    let read_one = |cell: &str, c: &Columns| {
        let text = format!("Date,Description,Amount\n2026-11-02,x,\"{cell}\"\n");
        read(text.as_bytes(), c).map(|s| amounts(&s)[0])
    };
    let dollars = usd();
    for (cell, want) in [
        ("$1,234.56", 123_456),
        ("-$5", -500),
        ("(12.30)", -1230),
        ("+7.1", 710),
        (".5", 50),
        ("5.", 500),
        ("1,234,567.00", 123_456_700),
        ("0.00", 0),
        ("€3.00", 300),
    ] {
        assert_eq!(read_one(cell, &dollars).unwrap(), want, "{cell}");
    }
    for cell in [
        "1,23.00", "12,34", "(-5)", "1.005", "1e3", "--5", "5 USD", "-", "0x10",
    ] {
        assert!(read_one(cell, &dollars).is_err(), "{cell}");
    }
    let yen = Columns {
        currency: "JPY",
        ..usd()
    };
    assert_eq!(read_one("1,500", &yen).unwrap(), 1500);
    assert!(read_one("1.5", &yen).is_err());
    let plain = Columns {
        thousands: None,
        ..usd()
    };
    assert!(read_one("1,500.00", &plain).is_err());
    let swiss = Columns {
        thousands: Some('\''),
        ..usd()
    };
    assert_eq!(read_one("1'500.25", &swiss).unwrap(), 150_025);
}

#[test]
fn date_formats_read_as_given_and_nothing_else() {
    for (format, cell, want) in [
        ("%Y-%m-%d", "2026-11-02", "2026-11-02"),
        ("%m/%d/%Y", "1/9/2026", "2026-01-09"),
        ("%d/%m/%y", "09/01/26", "2026-01-09"),
        ("%Y%m%d", "20261102", "2026-11-02"),
    ] {
        let c = Columns {
            date_format: format,
            ..usd()
        };
        let s = read(
            format!("Date,Description,Amount\n{cell},x,1\n").as_bytes(),
            &c,
        )
        .unwrap();
        assert_eq!(records(&s)[0]["occurred_at"], want, "{format}");
    }
    for cell in ["2026-02-30", "2026-11-02 10:00", "11/02/2026", ""] {
        refused(
            &format!("Date,Description,Amount\n{cell},x,1\n"),
            &usd(),
            "line 2: the date does not read as %Y-%m-%d",
        );
    }
}

#[test]
fn identical_rows_get_the_same_ids_with_an_occurrence_and_a_reread_gives_the_same() {
    let ids = |bytes: &[u8]| -> Vec<String> {
        let s = read(bytes, &usd()).unwrap();
        s.lines
            .iter()
            .map(|l| l.record["external_id"].as_str().unwrap().to_owned())
            .collect()
    };
    let same = b"Date,Description,Amount\n2026-11-05,COFFEE,-4.50\n2026-11-05,COFFEE,-4.50\n\
                 2026-11-05,COFFEE,-4.50\n2026-11-05,COFFEE,-4.51\n";
    let got = ids(same);
    assert_eq!(
        got[1..3],
        [format!("{}#2", got[0]), format!("{}#3", got[0])]
    );
    assert!(got[3] != got[0] && got[0].starts_with(ROW_ID));
    assert!(got.iter().all(|id| id.len() >= ROW_ID.len() + 24));
    let sample = sample("signed.csv");
    assert_eq!(ids(&sample), ids(&sample));
    let unique: std::collections::BTreeSet<String> = ids(&sample).into_iter().collect();
    assert_eq!(unique.len(), 5);
}

#[test]
fn a_row_with_no_amount_is_skipped_and_one_with_both_columns_is_refused() {
    let text = "Date,Description,Credit,Debit\n2026-11-02,note,,\n2026-11-02,x,0.00,4.00\n,,,\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(
        (amounts(&s), s.skipped),
        (vec![-400], vec![(2, Skip::NoAmount), (4, Skip::Blank)])
    );
    refused(
        "Date,Description,Credit,Debit\n2026-11-02,x,1.00,4.00\n",
        &usd(),
        "line 2: the row has an amount in both the credit and the debit column",
    );
}

#[test]
fn malformed_files_are_refused_with_the_line_and_never_a_cell() {
    let c = usd();
    let head = "Date,Description,Amount\n";
    for (body, why) in [
        (
            "2026-11-02,\"Larkspur 4410028871,1\n",
            "line 2: a quoted cell is never closed",
        ),
        (
            "2026-11-02,Larkspur,1,4410028871\n",
            "line 2: the row has more cells than the header",
        ),
        (
            "2026-11-02,Larkspur,1\n2026-11-03,Larkspur,abc\n",
            "line 3: the amount is not",
        ),
        ("2026-11-02,x,\n", "no row after the header has an amount"),
    ] {
        let e = refused(&format!("{head}{body}"), &c, why);
        assert!(!e.contains("Larkspur") && !e.contains("4410028871"), "{e}");
    }
    refused(
        "Posted,Text,Value\n2026-11-02,x,1\n",
        &c,
        "no header in its first 10 rows",
    );
    refused(
        "Date,Description,Amount,Amount\n2026-11-02,x,1,2\n",
        &c,
        "the header names the amount column twice",
    );
    refused(
        "Id,Date,Description,Amount\nA,2026-11-02,x,1\nB,2026-11-03,x,1\nA,2026-11-04,x,1\n",
        &Columns {
            id: Some("Id"),
            ..usd()
        },
        "line 4: the id repeats the one on line 2",
    );
    assert!(matches!(
        read(b"Date,Description,Amount\n2026-11-02,\xff,1\n", &c),
        Err(Error::Csv(m)) if m.contains("not UTF-8")
    ));
}

#[test]
fn files_and_rows_over_their_caps_are_refused_before_they_are_read() {
    let c = usd();
    let big = vec![b'a'; MAX_FILE_BYTES + 1];
    assert!(matches!(read(&big, &c), Err(Error::Csv(m)) if m.contains("over 10 MB")));
    let long = format!(
        "Date,Description,Amount\n2026-11-02,\"{}\",1\n",
        "x\n".repeat(MAX_ROW_BYTES)
    );
    refused(&long, &c, "line 2: the row is over 4096 bytes");
    let fits = format!(
        "Date,Description,Amount\n2026-11-02,{},1\n",
        "x".repeat(MAX_ROW_BYTES - 15)
    );
    assert_eq!(read(fits.as_bytes(), &c).unwrap().lines.len(), 1);
}

#[test]
fn a_column_map_that_cannot_work_is_refused() {
    let text = "Date,Description,Amount\n2026-11-02,x,1\n";
    for (c, why) in [
        (
            Columns {
                amount: Some("Amount"),
                credit: Some("In"),
                debit: Some("Out"),
                ..usd()
            },
            "not both",
        ),
        (
            Columns {
                credit: Some("In"),
                ..usd()
            },
            "together",
        ),
        (
            Columns {
                currency: "US",
                ..usd()
            },
            "--currency",
        ),
        (
            Columns {
                date_format: "%Y-%b-%m",
                ..usd()
            },
            "--date-format",
        ),
        (
            Columns {
                date_format: "%Y-%m-%d %Z",
                ..usd()
            },
            "--date-format",
        ),
        (
            Columns {
                thousands: Some('.'),
                ..usd()
            },
            "--thousands",
        ),
        (
            Columns {
                thousands: Some('_'),
                ..usd()
            },
            "--thousands",
        ),
    ] {
        refused(text, &c, why);
    }
}

#[test]
fn a_currency_column_gives_each_row_its_currency_and_places() {
    let text = "Date,Description,Amount,Currency\n2026-11-02,TOKYO HOTEL,-15000,JPY\n\
                2026-11-03,BERLIN CAFE,-4.50,eur\n2026-11-04,x,1.00,\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(amounts(&s), [-15000, -450, 100]);
    assert_eq!(
        records(&s)
            .iter()
            .map(|r| r["currency"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["JPY", "EUR", "USD"]
    );
    refused(
        "Date,Description,Amount,Currency\n2026-11-02,x,1.5,JPY\n",
        &usd(),
        "line 2: the amount is not",
    );
    refused(
        "Date,Description,Amount,Currency\n2026-11-02,x,1,US\n",
        &usd(),
        "line 2: the currency is not a 3-letter ISO 4217 code",
    );
    let named = Columns {
        currency_column: Some("Waehrung"),
        ..usd()
    };
    let s = read(
        b"Date,Description,Amount,Waehrung\n2026-11-02,x,-7,JPY\n",
        &named,
    )
    .unwrap();
    assert_eq!(
        (amounts(&s), &records(&s)[0]["currency"]),
        (vec![-7], &json!("JPY"))
    );
}

#[test]
fn a_row_with_more_cells_than_the_header_is_refused_unless_they_are_empty() {
    refused(
        "Date,Description,Amount,Balance\n2026-11-02,ACME,$1,234.56,\"2,000.00\"\n",
        &usd(),
        "line 2: the row has more cells than the header",
    );
    let s = read(b"Date,Description,Amount\n2026-11-02,x,1.00,\n", &usd()).unwrap();
    assert_eq!(amounts(&s), [100]);
}

#[test]
fn a_date_format_may_hold_a_time_and_a_month_name() {
    for (format, cell) in [
        ("%Y-%m-%d %H:%M:%S", "2026-11-02 10:15:23"),
        ("%d %b %Y", "02 Nov 2026"),
        ("%d-%b-%y", "2-nov-26"),
        ("%B %d %Y", "November 2 2026"),
    ] {
        let c = Columns {
            date_format: format,
            ..usd()
        };
        let s = read(
            format!("Date,Description,Amount\n{cell},x,1\n").as_bytes(),
            &c,
        )
        .unwrap_or_else(|e| panic!("{format}: {e}"));
        assert_eq!(records(&s)[0]["occurred_at"], "2026-11-02", "{format}");
    }
    for (format, cell) in [
        ("%Y-%m-%d %H:%M:%S", "2026-11-02 24:00:00"),
        ("%d %b %Y", "02 Nev 2026"),
    ] {
        let c = Columns {
            date_format: format,
            ..usd()
        };
        refused(
            &format!("Date,Description,Amount\n{cell},x,1\n"),
            &c,
            "line 2: the date does not read",
        );
    }
}

#[test]
fn an_unreadable_balance_found_by_its_header_only_drops_the_closing_balance() {
    let text = "Date,Description,Amount,Balance\n2026-11-02,COFFEE,-4.50,about 1000\n\
                2026-11-03,PAY,100.00,1100.00\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!((amounts(&s), s.balance_minor), (vec![-450, 10000], None));
    let named = Columns {
        balance: Some("Balance"),
        ..usd()
    };
    refused(text, &named, "line 2: the balance is not an amount");
}

#[test]
fn a_stray_quote_or_text_after_a_quoted_cell_is_kept_as_text() {
    let text = "Date,Description,Amount\n2026-11-02,HOME DEPOT 3/4\" PVC,-4.50\n\
                2026-11-03,\"ACME\" INC,-1.00\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(
        records(&s)
            .iter()
            .map(|r| r["counterparty"]["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["HOME DEPOT 3/4\" PVC", "ACME INC"]
    );
}

#[test]
fn a_statement_saved_with_other_line_endings_keeps_its_ids() {
    let id = |text: &str| {
        let s = read(text.as_bytes(), &usd()).unwrap();
        records(&s)[0]["external_id"].clone()
    };
    let crlf = "Date,Description,Amount\r\n2026-11-02,\"ACME\r\nWIRE\",-4.50\r\n";
    assert_eq!(id(crlf), id(&crlf.replace("\r\n", "\n")));
    assert_eq!(id(crlf), id(&crlf.replace("\r\n", "\r")));
}

#[test]
fn the_closing_balance_is_after_the_newest_line_in_either_order() {
    for (text, want) in [
        (
            "Date,Description,Amount,Balance\n2026-11-05,LATE,-10.00,90.00\n2026-11-05,EARLY,-5.00,100.00\n",
            Some(9000),
        ),
        (
            "Date,Description,Amount,Balance\n2026-11-05,EARLY,-5.00,100.00\n2026-11-05,LATE,-10.00,90.00\n",
            Some(9000),
        ),
        (
            "Date,Description,Amount,Balance\n2026-11-03,A,-4.50,1991.00\n2026-11-04,B,-1000,\n",
            Some(99_100),
        ),
        (
            "Date,Description,Amount,Balance\n2026-11-04,B,-1000,\n2026-11-03,A,-4.50,1991.00\n",
            Some(99_100),
        ),
        (
            "Date,Description,Amount,Balance\n2026-11-05,A,5.00,105.00\n2026-11-05,B,-5.00,100.00\n",
            None,
        ),
    ] {
        let s = read(text.as_bytes(), &usd()).unwrap();
        assert_eq!(s.balance_minor, want, "{text}");
    }
}

#[test]
fn a_totals_or_balance_row_is_skipped_wherever_its_label_sits() {
    let c = Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let body =
        "Date,Description,Amount\n10/01/2026,Rent,-100.00\n10/02/2026,Total Wine & More,-55.00\n";
    for (tail, skip) in [
        (",Total,-155.00\n", Skip::Total),
        (",,-155.00\n", Skip::Total),
        ("Totals:,,-155.00\n", Skip::Total),
        ("10/31/2026,Closing Balance,1355.50\n", Skip::Balance),
        ("10/31/2026,Opening balance:,1200.00\n", Skip::Balance),
    ] {
        let s = read(format!("{body}{tail}").as_bytes(), &c).unwrap();
        assert_eq!(amounts(&s), [-10_000, -5_500], "{tail}");
        assert_eq!(s.skipped, [(4, skip)], "{tail}");
    }
    refused(
        &format!("{body},Rent,-100.00\n"),
        &c,
        "line 4: the date does not read as %m/%d/%Y (column \"Date\")",
    );
}

#[test]
fn a_line_keeps_its_id_when_only_the_running_balance_or_a_header_name_moves() {
    let ids = |text: &str| -> Vec<String> {
        let s = read(text.as_bytes(), &usd()).unwrap();
        s.lines
            .iter()
            .map(|l| l.record["external_id"].as_str().unwrap().to_owned())
            .collect()
    };
    let first = ids(
        "Date,Description,Amount,Balance\n2026-10-01,Deposit,250.00,1250.00\n\
                     2026-10-02,Rent,-100.00,1150.00\n",
    );
    let corrected = ids(
        "Date,Description,Amount,Balance\n2026-10-01,Deposit,205.00,1205.00\n\
                         2026-10-02,Rent,-100.00,1105.00\n",
    );
    let renamed = ids(
        "Posting Date,Description,Amount,Balance\n2026-10-01,Deposit,250.00,1250.00\n\
                       2026-10-02,Rent,-100.00,1150.00\n",
    );
    assert!(first[0] != corrected[0] && first[1] == corrected[1]);
    assert_eq!(first, renamed);
}

fn ids_of(text: &str, c: &Columns) -> Vec<String> {
    let s = read(text.as_bytes(), c).unwrap();
    s.lines
        .iter()
        .map(|l| l.record["external_id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_status_column_keeps_failed_rows_out_and_pending_rows_pending() {
    let text = "Date,Description,Amount,Status\n2026-10-24,Northwind Hosting,-899.00,Failed\n\
                2026-10-24,Northwind Hosting,-899.00,Declined\n2026-10-24,Acme,-10.00,Cancelled\n\
                2026-10-24,Acme,-11.00,canceled\n2026-10-24,Acme,-12.00,Reversed\n\
                2026-10-25,Northwind Hosting,-899.00,Sent\n2026-10-26,Payroll,-500.00,Pending\n\
                2026-10-27,Interest,1.25,\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    let statuses: Vec<&str> = s
        .lines
        .iter()
        .map(|l| l.record["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        [
            "void", "void", "void", "void", "void", "posted", "pending", "posted"
        ]
    );
    assert_eq!(
        s.statuses,
        [("not_posted", 5), ("pending", 1), ("posted", 2)]
            .into_iter()
            .collect()
    );
    let counted: usize = s.statuses.values().sum();
    assert_eq!(counted, s.lines.len());
    let posted = ids_of(&text.replace("Pending", "Posted"), &usd());
    assert_eq!(posted, ids_of(text, &usd()));
}

#[test]
fn bank_status_words_are_read_by_word_and_a_word_not_known_is_named() {
    let statuses = [
        "FAILED ",
        "  declined",
        "Voided",
        "Rejected",
        "Payment failed",
        "In progress",
        "Completed",
        "Mystery",
    ];
    let rows: Vec<String> = statuses
        .iter()
        .map(|s| format!("2026-10-24,Acme,-10.00,{s}"))
        .collect();
    let text = format!("Date,Description,Amount,State\n{}\n", rows.join("\n"));
    let s = read(text.as_bytes(), &usd()).unwrap();
    let stored: Vec<&str> = s
        .lines
        .iter()
        .map(|l| l.record["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        stored,
        [
            "void", "void", "void", "void", "void", "pending", "posted", "posted"
        ]
    );
    assert_eq!(
        s.statuses,
        [("not_posted", 5), ("pending", 1), ("posted", 2)]
            .into_iter()
            .collect()
    );
    assert_eq!(
        s.unread_statuses,
        [("Mystery".to_owned(), 1)].into_iter().collect()
    );
}

const MERCURY: &str = "Date (UTC),Description,Amount,Status,Source Account,Bank Description,Reference,Note,\
    Last Four Digits,Name On Card,Mercury Category,Category,GL Code,Timestamp,Original Currency,Check Number,Tags\n";

#[test]
fn a_day_first_format_given_for_a_date_utc_column_is_kept() {
    let text = "Date (UTC),Description,Amount,Currency\n02-10-2026,STRIPE TRANSFER,145.35,EUR\n\
                05-10-2026,KILNWORKS SUPPLY,-415.00,EUR\n09-10-2026,CARD 4411 CAFE,-12.50,EUR\n";
    let given = Columns {
        date_format: "%d-%m-%Y",
        currency: "EUR",
        ..usd()
    };
    let days = |c: &Columns| -> Vec<Value> {
        records(&read(text.as_bytes(), c).unwrap())
            .iter()
            .map(|r| r["occurred_at"].clone())
            .collect()
    };
    assert_eq!(
        days(&given),
        [
            json!("2026-10-02"),
            json!("2026-10-05"),
            json!("2026-10-09")
        ]
    );
    let unread = Columns {
        currency: "EUR",
        ..usd()
    };
    assert_eq!(
        days(&unread),
        [
            json!("2026-02-10"),
            json!("2026-05-10"),
            json!("2026-09-10")
        ]
    );
}

#[test]
fn a_mercury_export_reads_out_of_the_box() {
    let text = format!(
        "{MERCURY}10-30-2026,Stripe,4657.20,Sent,Mercury Checking ••4410,STRIPE TRANSFER,,,,,Income,,,\
         10-30-2026 14:22:05,,,\n\
         10-29-2026,Harbor Lane Properties,-4500.00,Sent,Mercury Checking ••4410,HARBOR LANE,,,,,Rent,,,\
         10-29-2026 09:01:44,,,\n\
         10-31-2026,AWS,-31.70,Pending,Mercury Checking ••4410,AWS,,,4410,Ada Lin,Software,,,10-31-2026 08:00:00,,,\n\
         10-28-2026,Northwind Hosting,-899.00,Failed,Mercury Checking ••4410,NORTHWIND,,,,,Software,,,\
         10-28-2026 10:00:00,,,\n"
    );
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(amounts(&s), [465_720, -450_000, -3_170, -89_900]);
    assert_eq!(
        records(&s)
            .iter()
            .map(|r| (&r["occurred_at"], &r["status"], &r["counterparty"]["name"]))
            .collect::<Vec<_>>(),
        [
            (&json!("2026-10-30"), &json!("posted"), &json!("Stripe")),
            (
                &json!("2026-10-29"),
                &json!("posted"),
                &json!("Harbor Lane Properties")
            ),
            (&json!("2026-10-31"), &json!("pending"), &json!("AWS")),
            (
                &json!("2026-10-28"),
                &json!("void"),
                &json!("Northwind Hosting")
            )
        ]
    );
    assert!(s.card_spend.is_none());
    for given in ["%d-%m-%Y", "%m/%d/%Y"] {
        let named = Columns {
            date_format: given,
            ..usd()
        };
        assert_eq!(ids_of(&text, &named), ids_of(&text, &usd()), "{given}");
    }
}

#[test]
fn a_refusal_names_only_the_headers_it_cannot_find_and_their_flags() {
    let c = usd();
    for (head, why) in [
        (
            "Posted At (UTC),Description,Amount\n",
            "no header in its first 10 rows names the date column; name it with --date",
        ),
        (
            "Date,Description,Value\n",
            "no header in its first 10 rows names the amount (or credit and debit) column; name it with \
             --amount, or --credit and --debit",
        ),
        (
            "Date,Text,Value\n",
            "no header in its first 10 rows names the description and amount (or credit and debit) columns; \
             name them with --description and --amount, or --credit and --debit",
        ),
        (
            "Date;Description;Amount\n",
            "no row after the header has an amount; name the column that holds them with --amount, or \
             --credit and --debit",
        ),
    ] {
        let e = refused(&format!("Acme Bank\n{head}2026-11-02,x,1\n"), &c, why);
        assert!(e.ends_with(why), "{e}");
    }
    let named = Columns {
        amount: Some("Net"),
        currency_column: Some("Ccy"),
        ..usd()
    };
    refused(
        "Date,Description,Amount\n2026-11-02,x,1\n",
        &named,
        "names the amount and currency columns; name them with --amount and --currency-column",
    );
}

fn spend(text: &str, c: &Columns) -> (Vec<i64>, Vec<Value>, Option<Value>) {
    let s = read(text.as_bytes(), c).unwrap();
    let names = records(&s)
        .iter()
        .map(|r| r["counterparty"]["name"].clone())
        .collect();
    (amounts(&s), names, s.card_spend)
}

#[test]
fn card_and_spend_exports_read_as_money_out_to_the_merchant() {
    let ramp = "Transaction ID,Transaction Date,Settlement Date,Merchant Name,Amount,Currency,User,Card Last 4,\
                Category,Memo\n\
                t1,2026-10-02,2026-10-03,Figma,45.00,USD,Ada Lin,4410,Software,\n\
                t2,2026-10-05,2026-10-06,United Airlines,612.40,USD,Ada Lin,4410,Travel,\n\
                t3,2026-10-09,2026-10-10,Blue Bottle Coffee,18.75,USD,Bo Chen,8871,Meals,\n";
    let brex = "Date,Posted Date,Merchant,Amount,Currency,Card,User,Category,Memo\n\
                2026-10-02,2026-10-03,Figma,45.00,USD,Card ending 4410,Ada Lin,Software,\n\
                2026-10-05,2026-10-06,United Airlines,612.40,USD,Card ending 4410,Ada Lin,Travel,\n\
                2026-10-09,2026-10-10,Blue Bottle Coffee,18.75,USD,Card ending 8871,Bo Chen,Meals,\n";
    let amex = "Date,Description,Card Member,Account #,Amount\n\
                10/02/2026,Figma,ADA LIN,-41001,45.00\n\
                10/05/2026,United Airlines,ADA LIN,-41001,612.40\n\
                10/09/2026,Blue Bottle Coffee,BO CHEN,-41019,18.75\n";
    let us = || Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let merchants = [
        json!("Figma"),
        json!("United Airlines"),
        json!("Blue Bottle Coffee"),
    ];
    for (file, c, merchant, card) in [
        (ramp, usd(), "Merchant Name", "Merchant Name"),
        (brex, usd(), "Merchant", "Merchant"),
        (amex, us(), "Description", "Card Member"),
    ] {
        let (out, named, why) = spend(file, &c);
        assert_eq!(
            (out, named),
            (vec![-4_500, -61_240, -1_875], merchants.to_vec()),
            "{merchant}"
        );
        assert_eq!(
            why,
            Some(
                json!({"why": format!("3 of 3 amounts in column \"Amount\" are positive and the header has a \
                \"{card}\" column and no balance column, as a card or spend export does, so a positive amount \
                is a charge, money out, and a negative one a refund or payment, money in, with column \
                \"{merchant}\" as the party; give --positive-is-money-in if positive amounts are money in"),
                "lines": 3, "named": 3, "refunds": 0, "amount_minor_by_currency": {"USD": -67_615}})
            )
        );
        let as_written = Columns {
            positive_is_money_in: true,
            ..c
        };
        let (out, _, why) = spend(file, &as_written);
        assert_eq!((out, why), (vec![4_500, 61_240, 1_875], None));
    }
    let refunded =
        format!("{amex}10/20/2026,PAYMENT RECEIVED - THANK YOU,ADA LIN,-41001,-675.15\n");
    let (out, _, why) = spend(&refunded, &us());
    assert_eq!(out, [-4_500, -61_240, -1_875, 67_515]);
    let why = why.unwrap();
    assert_eq!(
        (
            &why["lines"],
            &why["refunds"],
            &why["amount_minor_by_currency"]
        ),
        (&json!(4), &json!(1), &json!({"USD": -100})),
        "{why}"
    );
    let spent = format!(
        "{amex}10/20/2026,AWS,ADA LIN,-41001,-31.70\n10/21/2026,Zoom,ADA LIN,-41001,-9.00\n\
         10/22/2026,Slack,ADA LIN,-41001,-8.75\n10/23/2026,Notion,ADA LIN,-41001,-10.00\n"
    );
    assert_eq!(spend(&spent, &us()).2, None);
    let bank = "Date,Description,Amount\n2026-10-02,Stripe,45.00\n2026-10-05,Stripe,612.40\n";
    assert_eq!(spend(bank, &usd()).2, None);
}

#[test]
fn a_wise_statement_of_deposits_only_is_read_as_written() {
    let text = "TransferWise ID,Date,Amount,Currency,Description,Payment Reference,Running Balance,Exchange From,\
                Exchange To,Exchange Rate,Payer Name,Payee Name,Payee Account Number,Merchant,Card Last Four Digits,\
                Card Holder Full Name,Attachment,Note,Total fees\n\
                TRANSFER-2001,15-10-2026,582.35,EUR,Received money from STRIPE PAYMENTS EUROPE LTD with reference \
                STRIPE,STRIPE,582.35,,,,STRIPE PAYMENTS EUROPE LTD,,,,,,,,0.00\n\
                TRANSFER-2002,22-10-2026,324.86,EUR,Received money from STRIPE PAYMENTS EUROPE LTD with reference \
                STRIPE,STRIPE,907.21,,,,STRIPE PAYMENTS EUROPE LTD,,,,,,,,0.00\n";
    let c = Columns {
        date_format: "%d-%m-%Y",
        currency: "EUR",
        ..usd()
    };
    let s = read(text.as_bytes(), &c).unwrap();
    assert_eq!((amounts(&s), s.card_spend), (vec![58_235, 32_486], None));
}

#[test]
fn a_semicolon_tab_or_pipe_file_is_read_by_its_header_and_says_which() {
    for (sep, name) in [
        (",", "comma"),
        (";", "semicolon"),
        ("\t", "tab"),
        ("|", "pipe"),
    ] {
        let text = format!(
            "Date{sep}Description{sep}Amount\n2026-10-01{sep}\"Coffee{sep} shop\"{sep}-4.50\n2026-10-02{sep}PAYOUT{sep}1669.52\n"
        );
        let s = read(text.as_bytes(), &usd()).unwrap();
        assert_eq!((amounts(&s), s.separator), (vec![-450, 166_952], name));
        assert_eq!(
            records(&s)[0]["counterparty"]["name"],
            format!("Coffee{sep} shop").trim()
        );
    }
    let s = read(
        b"Date;Description;Amount\n2026-10-01;Fees, bank;-4.50\n",
        &usd(),
    )
    .unwrap();
    assert_eq!((amounts(&s), s.separator), (vec![-450], "semicolon"));
}

#[test]
fn each_refusal_of_a_separated_file_names_a_fix_that_reads_it() {
    let decimal = "Date;Description;Amount\n2026-10-01;Rent;-1.250,00\n2026-10-02;Coffee;-4,50\n";
    let e = refused(decimal, &usd(), "--decimal , --thousands .");
    assert!(e.starts_with("refusing this CSV file: line 2:"), "{e}");
    let fixed = Columns {
        decimal: ',',
        thousands: Some('.'),
        ..usd()
    };
    assert_eq!(
        amounts(&read(decimal.as_bytes(), &fixed).unwrap()),
        [-125_000, -450]
    );
    refused(
        "Date;Description;Amount\n2026-10-01;Coffee;shop;-4.50\n2026-10-02;x;1.00\n2026-10-03;y;1.00\n",
        &usd(),
        "quote a cell that holds a semicolon",
    );
    let quoted = "Date;Description;Amount\n2026-10-01;\"Coffee;shop\";-4.50\n";
    assert_eq!(amounts(&read(quoted.as_bytes(), &usd()).unwrap()), [-450]);
    let named = "Buchungstag\tText\tBetrag\n2026-10-01\tCoffee\t-4.50\n";
    refused(
        named,
        &usd(),
        "names the date, description and amount (or credit and debit) columns; name them with --date",
    );
    let c = Columns {
        date: Some("Buchungstag"),
        description: Some("Text"),
        amount: Some("Betrag"),
        ..usd()
    };
    assert_eq!(read(named.as_bytes(), &c).unwrap().separator, "tab");
}

// One month as four banks export it, with a note, a category and a tag cell given as {note}, {category} and {tag}.
const LAYOUTS: [(&str, &str); 4] = [
    (
        "Date (UTC),Description,Amount,Status,Source Account,Bank Description,Reference,Note,Last Four Digits,\
         Name On Card,Category,GL Code,Timestamp,Original Currency,Check Number,Tags\r\n",
        "10-14-2026,Stripe,3381.27,Sent,Mercury Checking ••4410,STRIPE TRANSFER,,{note},,,,,10-14-2026 09:12:01,,,\r\n\
         10-15-2026,Harbor Lane,-4500.00,Sent,Mercury Checking ••4410,HARBOR LANE ACH,,,,,{category},,10-15-2026 10:00:00,,,{tag}\r\n\
         10-15-2026,Harbor Lane,-4500.00,Sent,Mercury Checking ••4410,HARBOR LANE ACH,,,,,,,10-15-2026 10:00:00,,,\r\n",
    ),
    (
        "Date,Description,Debit,Credit,Balance,Notes,Category,Tags\n",
        "2026-10-14,STRIPE TRANSFER,,3381.27,13381.27,{note},,\n\
         2026-10-15,HARBOR LANE ACH,4500.00,,8881.27,,{category},{tag}\n\
         2026-10-15,HARBOR LANE ACH,4500.00,,4381.27,,,\n",
    ),
    (
        "Posted Date,Description,Amount,Status,Memo,Expense Category,Labels\n",
        "2026-10-14,STRIPE TRANSFER,3381.27,Posted,{note},,\n\
         2026-10-15,HARBOR LANE ACH,-4500.00,Posted,,{category},{tag}\n\
         2026-10-15,HARBOR LANE ACH,-4500.00,Posted,,,\n",
    ),
    (
        "Booking Date;Text;Amount;Currency;Reference;Comment;GL Account;Tag\n",
        "2026-10-14;STRIPE TRANSFER;3381,27;EUR;RF-1001;{note};;\n\
         2026-10-15;HARBOR LANE;-4500,00;EUR;;;{category};{tag}\n\
         2026-10-15;HARBOR LANE;-4500,00;EUR;;;;\n",
    ),
];

fn exported(layout: usize, note: &str, category: &str, tag: &str) -> Statement {
    let (head, rows) = LAYOUTS[layout];
    let text = format!("{head}{rows}")
        .replace("{note}", note)
        .replace("{category}", category)
        .replace("{tag}", tag);
    let c = Columns {
        description: (layout == 3).then_some("Text"),
        thousands: (layout != 3).then_some(THOUSANDS),
        decimal: if layout == 3 { ',' } else { DECIMAL },
        ..usd()
    };
    read(text.as_bytes(), &c).unwrap()
}

fn keys(s: &Statement) -> Vec<(String, Value)> {
    s.lines
        .iter()
        .map(|l| {
            let id = l.record["external_id"].as_str().unwrap().to_owned();
            (id, l.record["memo_sha256"].clone())
        })
        .collect()
}

#[test]
fn a_month_exported_three_times_with_a_note_category_and_tag_edited_keeps_each_lines_id() {
    for layout in 0..LAYOUTS.len() {
        let [first, noted, tagged] = [
            exported(layout, "", "", ""),
            exported(layout, "Oct payout", "", ""),
            exported(layout, "Oct payout", "Rent", "ops"),
        ]
        .map(|s| keys(&s));
        let ids = |k: &[(String, Value)]| k.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&first), ids(&noted), "layout {layout}");
        assert_eq!(ids(&first), ids(&tagged), "layout {layout}");
        assert_eq!(first[2].0, format!("{}#2", first[1].0), "layout {layout}");
        assert!(
            first.iter().all(|(_, memo)| memo.is_null()),
            "layout {layout}"
        );
        assert!(
            noted[0].1.is_string() && noted[0].1 == tagged[0].1,
            "layout {layout}"
        );
        assert!(
            noted[1].1.is_null() && tagged[1].1.is_string(),
            "layout {layout}"
        );
        assert!(tagged[2].1.is_null(), "layout {layout}");
    }
    let mapping = exported(0, "", "", "").mapping;
    let identity: Vec<&str> = mapping["identity"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        !identity
            .iter()
            .any(|c| ["Note", "Category", "GL Code", "Tags", "Status"].contains(c))
    );
    assert!(identity.contains(&"Bank Description") && identity.contains(&"Reference"));
}

#[test]
fn a_memo_read_as_the_description_stays_in_the_identity() {
    let text = |memo: &str| format!("Date,Memo,Amount,Note\n2026-10-14,{memo},10.00,x\n");
    let c = usd();
    assert_ne!(ids_of(&text("Rent"), &c), ids_of(&text("Rent Oct"), &c));
}

#[test]
fn a_pending_line_keeps_its_id_when_it_posts_on_another_day_if_the_bank_gives_a_reference() {
    let head = "Date,Description,Amount,Status,Bank Reference\n";
    let pending =
        format!("{head}2026-10-30,AWS,-31.70,Pending,TX-77\n2026-10-30,Gusto,-500.00,Pending,\n");
    let posted =
        format!("{head}2026-11-02,AWS,-31.70,Posted,TX-77\n2026-11-02,Gusto,-500.00,Posted,\n");
    let (before, after) = (ids_of(&pending, &usd()), ids_of(&posted, &usd()));
    assert_eq!(before[0], after[0]);
    assert_ne!(before[1], after[1]);
}

#[test]
fn identity_columns_given_by_the_caller_key_the_line_and_the_rest_are_edits() {
    let text = |kind: &str, label: &str| {
        format!(
            "Date,Description,Amount,Type,Label,Owner\n2026-10-14,Stripe,10.00,{kind},{label},Ada\n"
        )
    };
    let given = ["Type"];
    let c = Columns {
        identity: Some(&given),
        ..usd()
    };
    assert_eq!(ids_of(&text("ACH", "x"), &c), ids_of(&text("ACH", "y"), &c));
    assert_ne!(
        ids_of(&text("ACH", "x"), &c),
        ids_of(&text("Wire", "x"), &c)
    );
    let owner = read(text("ACH", "x").as_bytes(), &c).unwrap();
    assert!(owner.lines[0].record["memo_sha256"].is_string());
    let unknown = ["Kind"];
    let c = Columns {
        identity: Some(&unknown),
        ..usd()
    };
    refused(
        &text("ACH", "x"),
        &c,
        "names the identity column; name it with --identity",
    );
}

#[test]
fn a_reference_the_payer_repeats_each_month_never_keys_two_lines_as_one() {
    let head =
        "Date,Counter Party,Reference,Type,Amount (USD),Balance (USD),Spending Category,Notes\n";
    let nov = "2026-11-02,Harbor Lane Properties,RENT,PAYMENT,-1500.00,8500.00,BILLS,\n\
               2026-11-14,Stripe,STRIPE PAYOUT,DEPOSIT,2011.18,10511.18,INCOME,\n";
    let both = format!(
        "{head}2026-10-01,Harbor Lane Properties,RENT,PAYMENT,-1500.00,8500.00,BILLS,\n\
         2026-10-14,Stripe,STRIPE PAYOUT,DEPOSIT,3381.27,11881.27,INCOME,\n{nov}"
    );
    let c = Columns {
        description: Some("Counter Party"),
        amount: Some("Amount (USD)"),
        balance: Some("Balance (USD)"),
        ..usd()
    };
    let (both, nov) = (ids_of(&both, &c), ids_of(&format!("{head}{nov}"), &c));
    assert_eq!(both[2..], nov[..]);
    assert!(both[..2].iter().all(|id| !nov.contains(id)), "{both:?}");
}

#[test]
fn a_failed_line_and_its_retry_the_same_day_are_two_lines_in_either_order() {
    let head = "Date (UTC),Description,Amount,Status\n";
    let first = format!("{head}10-07-2026,Northwind Hosting,-899.00,Failed\n");
    let retried = format!(
        "{head}10-07-2026,Northwind Hosting,-899.00,Sent\n10-07-2026,Northwind Hosting,-899.00,Failed\n"
    );
    let c = Columns {
        date_format: "%m-%d-%Y",
        ..usd()
    };
    let (first, retried) = (ids_of(&first, &c), ids_of(&retried, &c));
    assert_eq!(first[0], retried[1]);
    assert_ne!(retried[0], retried[1]);
}

#[test]
fn identity_column_names_are_kept_masked() {
    let text = "Date,Description,Amount,Acct 000123454321,Notes\n2026-10-14,Stripe,10.00,x,\n";
    let mapping = read(text.as_bytes(), &usd()).unwrap().mapping;
    assert!(!mapping.to_string().contains("000123454321"), "{mapping}");
    assert!(
        mapping["identity"]
            .as_array()
            .unwrap()
            .contains(&json!("Acct ****4321")),
        "{mapping}"
    );
}

#[test]
fn six_bank_wordings_of_a_sign_read_as_money_in_and_out() {
    let files = [
        "Date,Description,Amount\n2026-11-02,RENT,\"1,234.56-\"\n2026-11-03,DEPOSIT,\"2,000.00\"\n",
        "Date,Description,Amount\n2026-11-02,RENT,\"1,234.56 DR\"\n2026-11-03,DEPOSIT,\"2,000.00 CR\"\n",
        "Date,Description,Amount\n2026-11-02,RENT,DR 1234.56\n2026-11-03,DEPOSIT,cr 2000.00\n",
        "Date,Description,Amount,Dr/Cr\n2026-11-02,RENT,1234.56,D\n2026-11-03,DEPOSIT,2000.00,C\n",
        "Date,Transaction,Description,Amount\n2026-11-02,DEBIT,RENT,-1234.56\n\
         2026-11-03,CREDIT,DEPOSIT,2000.00\n",
        "Date,Description,Amount,Credit/Debit Indicator,Balance\n2026-11-02,RENT,1234.56,Debit,765.44 DR\n\
         2026-11-03,DEPOSIT,2000.00,Credit,\"1,234.56 CR\"\n",
    ];
    let read: Vec<_> = files
        .iter()
        .map(|text| read(text.as_bytes(), &usd()).unwrap())
        .collect();
    for (s, text) in read.iter().zip(files) {
        assert_eq!(amounts(s), [-123_456, 200_000], "{text}");
    }
    assert_eq!(read[5].balance_minor, Some(123_456));
    assert_eq!(read[5].mapping["indicator"], "Credit/Debit Indicator");
    assert!(read[0].mapping.get("indicator").is_none());
}

#[test]
fn a_sign_given_two_ways_that_disagree_is_refused_by_row() {
    for (text, why) in [
        (
            "Date,Description,Amount\n2026-11-02,RENT,-1234.56 CR\n",
            "line 2: the amount's sign and the debit or credit",
        ),
        (
            "Date,Description,Amount,Dr/Cr\n2026-11-02,PAY,10.00,C\n2026-11-02,RENT,-1234.56,C\n",
            "line 3: the amount's sign and the debit or credit",
        ),
        (
            "Date,Description,Credit,Debit\n2026-11-02,RENT,,1234.56 CR\n",
            "line 2: the amount's sign and the debit or credit",
        ),
        (
            "Date,Description,Credit,Debit,Dr/Cr\n2026-11-02,RENT,,1234.56,C\n",
            "line 2: the amount's sign and the debit or credit",
        ),
        (
            "Date,Description,Amount,Dr/Cr\n2026-11-02,RENT,1234.56,X\n",
            "line 2: the debit or credit column says \"X\"",
        ),
        (
            "Date,Description,Amount\n2026-11-02,RENT,-1234.56-\n",
            "line 2: the amount is not an amount",
        ),
    ] {
        refused(text, &usd(), why);
    }
}

include!("support/others.rs");

#[test]
fn another_processors_export_is_refused_by_its_own_name_even_with_its_columns_named() {
    let named = Columns {
        date: Some("Date"),
        description: Some("Name"),
        amount: Some("Net"),
        ..usd()
    };
    for (text, name) in OTHERS {
        for c in [usd(), Columns { ..named }] {
            let e = refused(
                text,
                &c,
                &format!("its header is a {name} export, not a bank statement"),
            );
            assert!(
                e.contains("import the bank statement its payouts reach"),
                "{e}"
            );
        }
    }
}

#[test]
fn a_type_column_of_other_words_is_not_read_as_a_sign() {
    let text = "Details,Posting Date,Description,Amount,Type,Balance\n\
                DEBIT,11/02/2026,RENT,-1234.56,ACH_DEBIT,100.00\nCREDIT,11/03/2026,DEPOSIT,2000.00,CHECK_DEPOSIT,2100.00\n";
    let c = Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let s = read(text.as_bytes(), &c).unwrap();
    assert_eq!(amounts(&s), [-123_456, 200_000]);
    assert!(s.mapping.get("indicator").is_none());
}

#[test]
fn a_card_export_with_a_minus_in_its_credit_column_reads_that_line_as_money_in() {
    let text = "Transaction Date,Description,Debit,Credit\n2026-11-02,STORE,45.10,\n2026-11-03,PAYMENT THANK YOU,,-300.00\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(amounts(&s), [-4510, 30_000]);
}

#[test]
fn a_file_with_no_header_row_reads_by_column_numbers() {
    let plain = "2026-03-02,Parkway Garage,-95.50\n2026-03-03,Client deposit,1200.00\n";
    let e = refused(
        plain,
        &usd(),
        "add --no-header and give the columns by number",
    );
    assert!(
        e.contains("such as --date 1 --amount 2 --description 5"),
        "{e}"
    );
    let numbered = Columns {
        date: Some("1"),
        description: Some("2"),
        amount: Some("3"),
        headerless: true,
        ..usd()
    };
    let s = read(plain.as_bytes(), &numbered).unwrap();
    assert_eq!(amounts(&s), [-9550, 120_000]);
    assert_eq!(s.lines[0].record["counterparty"]["name"], "Parkway Garage");
    assert_eq!(s.mapping["amount"], "3");
    let unflagged = Columns {
        headerless: false,
        ..numbered
    };
    assert_eq!(
        amounts(&read(plain.as_bytes(), &unflagged).unwrap()),
        [-9550, 120_000]
    );
    refused(
        plain,
        &Columns {
            headerless: true,
            ..usd()
        },
        "with --no-header, give the date, description and amount columns by number",
    );
}

#[test]
fn the_starred_five_column_layout_a_bank_writes_without_a_header_reads_with_or_without_options() {
    let us = Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let text = "\"03/04/2026\",\"-42.10\",\"*\",\"1043\",\"CHECK 1043\"\n\
                \"03/05/2026\",\"300.00\",\"*\",\"\",\"MOBILE DEPOSIT\"\n";
    let bare = read(text.as_bytes(), &us).unwrap();
    assert_eq!(amounts(&bare), [-4210, 30_000]);
    assert_eq!(
        bare.lines[1].record["counterparty"]["name"],
        "MOBILE DEPOSIT"
    );
    let named = Columns {
        date: Some("1"),
        amount: Some("2"),
        description: Some("5"),
        headerless: true,
        ..us
    };
    assert_eq!(ids_of(text, &named), ids_of(text, &us));
    let headed = format!("Date,Amount,Star,Check,Description\n{text}");
    assert_eq!(
        amounts(&read(headed.as_bytes(), &us).unwrap()),
        [-4210, 30_000]
    );
}

#[test]
fn a_date_format_that_does_not_fit_is_answered_with_the_form_the_cells_are_in() {
    let file = |days: &[&str]| {
        let rows: Vec<String> = days
            .iter()
            .map(|d| format!("{d},Parkway Garage,-9.50"))
            .collect();
        format!("Date,Description,Amount\n{}\n", rows.join("\n"))
    };
    let e = refused(&file(&["03.04.2026", "28.04.2026"]), &usd(), "line 2:");
    assert!(
        e.ends_with("its cells are written DD.DD.DDDD, which --date-format %d.%m.%Y reads"),
        "{e}"
    );
    let e = refused(&file(&["03/04/2026", "05/04/2026"]), &usd(), "line 2:");
    assert!(
        e.contains("which --date-format %m/%d/%Y and --date-format %d/%m/%Y both read"),
        "{e}"
    );
    let us = Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let e = refused(&file(&["2026-04-03", "2026-04-28"]), &us, "line 2:");
    assert!(e.ends_with("which --date-format %Y-%m-%d reads"), "{e}");
    assert!(!e.contains("2026-04-03"), "{e}");
    let e = refused(&file(&["Q2 2026"]), &usd(), "line 2:");
    assert!(
        e.contains("written aD DDDD, which no date format Quarter knows reads"),
        "{e}"
    );
}

// Six card and bank layouts, each a 12.00 refund or payment in and two charges out, in invented wordings.
#[test]
fn a_debit_or_credit_column_says_the_side_whatever_sign_it_is_written_with() {
    let files = [
        "Status,Date,Description,Debit,Credit\nCleared,2026-11-03,KILN SHOP,18.40,\nCleared,2026-11-04,CLAY CO,96.25,\nCleared,2026-11-09,KILN SHOP,,-12.00\n",
        "Posted Date,Card,Description,Debit,Credit\n2026-11-03,0001,KILN SHOP,18.40,\n2026-11-04,0001,CLAY CO,96.25,\n2026-11-09,0001,KILN SHOP,,12.00\n",
        "Date,Description,Paid Out,Paid In,Balance\n2026-11-03,KILN SHOP,18.40,,81.60\n2026-11-04,CLAY CO,96.25,,-14.65\n2026-11-09,KILN SHOP,,12.00,-2.65\n",
        "Date,Description,Withdrawals,Deposits\n2026-11-03,KILN SHOP,-18.40,\n2026-11-04,CLAY CO,-96.25,\n2026-11-09,KILN SHOP,,12.00\n",
        "Date,Description,Debit,Credit\n2026-11-03,KILN SHOP,(18.40),\n2026-11-04,CLAY CO,(96.25),\n2026-11-09,KILN SHOP,,(12.00)\n",
        "Date,Description,Money Out,Money In\n2026-11-03,KILN SHOP,18.40 DR,\n2026-11-04,CLAY CO,96.25 DR,\n2026-11-09,KILN SHOP,,12.00 CR\n",
    ];
    for text in files {
        let s = read(text.as_bytes(), &usd()).unwrap();
        assert_eq!(amounts(&s), [-1840, -9625, 1200], "{text}");
    }
}

#[test]
fn a_debit_or_credit_column_holding_both_signs_is_refused_and_the_advice_reads_the_file() {
    let text = "Date,Description,Debit,Credit\n2026-11-03,KILN SHOP,18.40,\n2026-11-09,KILN SHOP,-12.00,\n";
    let why = refused(
        text,
        &usd(),
        "line 3: column \"Debit\" holds both positive and negative amounts",
    );
    assert!(why.contains("one signed amount column"), "{why}");
    let signed =
        "Date,Description,Amount\n2026-11-03,KILN SHOP,-18.40\n2026-11-09,KILN SHOP,12.00\n";
    assert_eq!(
        amounts(&read(signed.as_bytes(), &usd()).unwrap()),
        [-1840, 1200]
    );
}

#[test]
fn a_name_column_leads_the_party_and_the_memo_text_stays_on_the_line() {
    let text = "Date,Transaction,Name,Memo,Amount\n\
                2026-10-06,CREDIT,STRIPE,TRANSFER po_s3 PELLUCID KITES,200.00\n\
                2026-10-05,DEBIT,,SERVICE CHARGE OCT,-25.00\n\
                2026-10-05,DEBIT,,WIRE FEE OCT,-25.00\n\
                2026-10-14,DEBIT,BRISKWATER TWINE,,-310.00\n";
    let s = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(
        (&s.mapping["description"], &s.mapping["party"]),
        (&json!("Memo"), &json!("Name"))
    );
    let r = records(&s);
    let names: Vec<&Value> = r.iter().map(|r| &r["counterparty"]["name"]).collect();
    assert_eq!(
        names,
        [
            "STRIPE TRANSFER po_s3 PELLUCID KITES",
            "SERVICE CHARGE OCT",
            "WIRE FEE OCT",
            "BRISKWATER TWINE"
        ]
    );
    assert!(
        r.iter()
            .all(|r| !r["external_id"].as_str().unwrap().contains('#'))
    );
    let alone = "Date,Name,Amount\n2026-10-14,BRISKWATER TWINE,-310.00\n";
    let s = read(alone.as_bytes(), &usd()).unwrap();
    assert_eq!(s.mapping["description"], "Name");
    assert_eq!(records(&s)[0]["counterparty"]["name"], "BRISKWATER TWINE");
}

#[test]
fn a_source_keeps_the_date_and_description_columns_it_was_first_read_by() {
    let text = "Transaction Date,Post Date,Name,Memo,Amount\n2026-11-03,2026-11-05,KILN SHOP,CARD 0042,-18.40\n";
    let fresh = read(text.as_bytes(), &usd()).unwrap();
    assert_eq!(records(&fresh)[0]["occurred_at"], "2026-11-05");
    let held = json!({"date": "Transaction Date", "description": "Name"});
    let c = Columns {
        held: Some(&held),
        ..usd()
    };
    let s = read(text.as_bytes(), &c).unwrap();
    assert_eq!(
        (&s.mapping["date"], &s.mapping["description"]),
        (&json!("Transaction Date"), &json!("Name"))
    );
    assert_eq!(records(&s)[0]["occurred_at"], "2026-11-03");
    assert!(
        s.mapping["date_why"]
            .as_str()
            .is_some_and(|w| w.contains("first read by")),
        "{}",
        s.mapping
    );
    let gone = json!({"date": "Booking Date"});
    let c = Columns {
        held: Some(&gone),
        ..usd()
    };
    let s = read(text.as_bytes(), &c).unwrap();
    assert_eq!(records(&s)[0]["occurred_at"], "2026-11-05");
}

#[test]
fn a_line_is_dated_by_the_day_it_posted_and_the_answer_says_so() {
    for header in [
        "Transaction Date,Post Date",
        "Trans. Date,Posted Date",
        "Transaction Date,Posting Date",
    ] {
        let text = format!("{header},Description,Amount\n2026-11-03,2026-11-05,KILN SHOP,-18.40\n");
        let s = read(text.as_bytes(), &usd()).unwrap();
        assert_eq!(records(&s)[0]["occurred_at"], "2026-11-05", "{header}");
        assert!(
            s.mapping["date_why"]
                .as_str()
                .is_some_and(|w| w.contains("posted")),
            "{header}"
        );
    }
}

#[test]
fn a_header_with_no_row_under_it_is_an_empty_file_and_a_row_with_no_amount_is_refused() {
    let quiet = read(b"Date,Description,Amount\n\n", &usd()).unwrap();
    assert_eq!(
        (quiet.lines.len(), quiet.mapping["amount"].as_str()),
        (0, Some("Amount"))
    );
    refused(
        "Date,Description,Amount\n2026-11-03,KILN SHOP,\n",
        &usd(),
        "no row after the header has an amount",
    );
}

// Invented rows in two shapes public samples showed: Odoo's statement import names the description Label, and
// hledger's sample Note.
#[test]
fn a_label_or_note_column_is_the_description_only_when_no_description_column_is_named() {
    for header in ["Date,Label,Amount", "Date,Note,Amount", "date,LABEL,amount"] {
        let s = read(
            format!("{header}\n2026-11-02,Brightwater Coffee,-4.50\n").as_bytes(),
            &usd(),
        )
        .unwrap_or_else(|e| panic!("{header}: {e}"));
        assert_eq!(amounts(&s), [-450], "{header}");
        assert_eq!(
            records(&s)[0]["counterparty"]["name"],
            "Brightwater Coffee",
            "{header}"
        );
    }
    // Beside a description column, a note stays the person's edit: not the description, and not part of the id.
    let noted = |note: &str| {
        read(
            format!("Date,Description,Note,Amount\n2026-11-02,Larkspur Freight,{note},-9.00\n")
                .as_bytes(),
            &usd(),
        )
        .unwrap()
    };
    let (first, edited) = (noted("paid by Ines"), noted("paid by Tomas"));
    assert_eq!(
        records(&first)[0]["counterparty"]["name"],
        "Larkspur Freight"
    );
    assert_eq!(
        records(&first)[0]["external_id"],
        records(&edited)[0]["external_id"]
    );
}

// Invented rows in the shape of a US bank's checking download a public sample showed: a title line, then a header
// whose debit and credit columns carry their sign, then two lines of notes before the transactions.
const SIGNED_HEADS: &str = "Transactions  for Checking account XYZ as of 11/12/2026 16:00:10 ET\n\
    \"Date\",\"Type\",\"Check #\",\"Description\",\"Withdrawal (-)\",\"Deposit (+)\",\"RunningBalance\"\n\
    \"Pending Transactions are not reflected within this sort criterion.\"\n\
    \"Posted Transactions\"\n\
    \"11/09/2026\",\"WIRE\",\"\",\"Incoming Wire Transfer\",\"\",\"$2,000.00\",\"$2,450.00\"\n\
    \"11/06/2026\",\"CHECK\",\"1002\",\"Check Paid #1002\",\"$120.50\",\"\",\"$450.00\"\n\
    \"11/02/2026\",\"ATM\",\"\",\"ATM Withdrawal Larkspur\",\"$29.50\",\"\",\"$570.50\"\n";

#[test]
fn withdrawal_and_deposit_columns_marked_with_their_sign_read_under_a_title_line() {
    let c = Columns {
        date_format: "%m/%d/%Y",
        ..usd()
    };
    let s = read(SIGNED_HEADS.as_bytes(), &c).unwrap();
    assert_eq!(amounts(&s), [200_000, -12_050, -2_950]);
    assert_eq!(s.lines.iter().map(|l| l.at).collect::<Vec<_>>(), [5, 6, 7]);
    assert_eq!(s.skipped, [(3, Skip::NoAmount), (4, Skip::NoAmount)]);
    // RunningBalance is the balance column, so it gives the closing balance and never keys a line.
    assert_eq!(s.balance_minor, Some(245_000));
    assert_eq!(
        (s.mapping["credit"].as_str(), s.mapping["debit"].as_str()),
        (Some("Deposit (+)"), Some("Withdrawal (-)"))
    );
    let moved = SIGNED_HEADS
        .replace("$2,450.00", "$2,451.00")
        .replace("$450.00", "$451.00")
        .replace("$570.50", "$571.50");
    let again = read(moved.as_bytes(), &c).unwrap();
    assert_eq!(
        records(&s)
            .iter()
            .map(|r| &r["external_id"])
            .collect::<Vec<_>>(),
        records(&again)
            .iter()
            .map(|r| &r["external_id"])
            .collect::<Vec<_>>()
    );
}

// Before RunningBalance was a balance name it keyed each line. A line's id hashes its cells, not the header, so a
// "Running Total" column, which still keys, gives the ids that read gave.
const RUNNING: &str = "Date,Description,Amount,RunningBalance\n\
    2026-11-02,Brightwater Coffee,-4.50,95.50\n\
    2026-11-03,Larkspur Freight,-9.00,86.50\n";

fn ids(s: &Statement) -> Vec<&Value> {
    s.lines.iter().map(|l| &l.record["external_id"]).collect()
}

#[test]
fn a_source_first_read_with_its_running_balance_in_the_id_keeps_those_ids() {
    let before = read(
        RUNNING
            .replace("RunningBalance", "Running Total")
            .as_bytes(),
        &usd(),
    )
    .unwrap();
    let held = json!({"date": "Date", "description": "Description", "amount": "Amount",
        "identity": ["Date", "Description", "Amount", "RunningBalance"]});
    let kept = read(
        RUNNING.as_bytes(),
        &Columns {
            held: Some(&held),
            ..usd()
        },
    )
    .unwrap();
    assert_eq!(ids(&kept), ids(&before));
    assert_eq!(kept.balance_minor, Some(8650));
    assert_eq!(
        kept.mapping["identity"],
        json!(["Date", "Description", "Amount", "RunningBalance"])
    );
    // A source first read now leaves the balance out of its ids.
    let fresh = read(RUNNING.as_bytes(), &usd()).unwrap();
    assert_ne!(ids(&fresh), ids(&before));
    assert_eq!(
        fresh.mapping["identity"],
        json!(["Date", "Description", "Amount"])
    );
}

// F2.1: where no date format is given, the whole date column may decide one, and only when every way of reading
// it gives the same days.
fn deducing() -> Columns<'static> {
    Columns {
        date_format_given: false,
        ..usd()
    }
}

fn dated(dates: &[&str]) -> String {
    let mut text = String::from("Date,Description,Amount\n");
    for (n, d) in dates.iter().enumerate() {
        writeln!(text, "{d},Line {n},-1.00").unwrap();
    }
    text
}

fn days(s: &Statement) -> Vec<String> {
    s.lines
        .iter()
        .map(|l| l.record["occurred_at"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_month_first_column_decides_its_format_and_says_so() {
    let s = read(dated(&["11/02/2026", "11/14/2026"]).as_bytes(), &deducing()).unwrap();
    assert_eq!(days(&s), ["2026-11-02", "2026-11-14"]);
    let said = "%m/%d/%Y (deduced from the column)";
    assert_eq!(s.date_format.as_deref(), Some(said));
    assert_eq!(s.mapping["date_format"], said);
    let s = read(dated(&["14/11/2026", "02/11/2026"]).as_bytes(), &deducing()).unwrap();
    assert_eq!(days(&s), ["2026-11-14", "2026-11-02"]);
    assert_eq!(
        s.date_format.as_deref(),
        Some("%d/%m/%Y (deduced from the column)")
    );
}

#[test]
fn a_year_first_column_with_slashes_is_read() {
    let s = read(dated(&["2026/11/02", "2026/11/03"]).as_bytes(), &deducing()).unwrap();
    assert_eq!(days(&s), ["2026-11-02", "2026-11-03"]);
    assert_eq!(
        s.date_format.as_deref(),
        Some("%Y/%m/%d (deduced from the column)")
    );
}

#[test]
fn a_column_that_reads_either_way_is_refused_with_the_hint() {
    for dates in [&["03/04/2026", "05/06/2026"][..], &["03/04/2026"][..]] {
        let e = read(dated(dates).as_bytes(), &deducing())
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("both read as different days"), "{e}");
        assert!(e.contains("--date-format %m/%d/%Y"), "{e}");
    }
    // One row decides when it can only be read one way, and a column whose day and month are equal reads the same
    // either way.
    let one = read(dated(&["13/04/2026"]).as_bytes(), &deducing()).unwrap();
    assert_eq!(days(&one), ["2026-04-13"]);
    let equal = read(dated(&["03/03/2026", "04/04/2026"]).as_bytes(), &deducing()).unwrap();
    assert_eq!(days(&equal), ["2026-03-03", "2026-04-04"]);
}

#[test]
fn a_column_that_mixes_day_first_and_month_first_is_refused_as_inconsistent() {
    let e = read(dated(&["13/04/2026", "04/14/2026"]).as_bytes(), &deducing())
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("are not written one way"), "{e}");
}

#[test]
fn a_date_format_given_always_wins_over_the_column() {
    let given = |f: &'static str| Columns {
        date_format: f,
        date_format_given: true,
        ..usd()
    };
    let s = read(dated(&["03/04/2026"]).as_bytes(), &given("%d/%m/%Y")).unwrap();
    assert_eq!(days(&s), ["2026-04-03"]);
    assert_eq!(s.date_format, None);
    assert!(s.mapping.get("date_format").is_none());
    let e = read(dated(&["11/14/2026"]).as_bytes(), &given(DATE_FORMAT))
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("the date does not read as %Y-%m-%d"), "{e}");
    // An ISO column reads as it always did and says nothing more.
    let iso = read(dated(&["2026-11-02"]).as_bytes(), &deducing()).unwrap();
    assert_eq!(iso.date_format, None);
}

#[test]
fn a_csv_that_is_not_a_bank_statement_is_still_refused_with_a_date_it_could_read() {
    let text =
        "Name,Email,Joined\nAda,ada@example.com,11/14/2026\nGrace,grace@example.com,11/15/2026\n";
    let e = read(text.as_bytes(), &deducing())
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("no header in its first"), "{e}");
}

// R2 (F2.1): a books report is refused as a bank statement, whether or not its dates read, so a ledger never becomes
// bank lines. It reads as books, as before.
#[test]
fn a_books_report_is_refused_as_a_bank_statement_whatever_its_dates() {
    for name in [
        "quickbooks-general-ledger.csv",
        "quickbooks-journal.csv",
        "xero-general-ledger.csv",
        "xero-journal.csv",
    ] {
        let path = format!("{}/../../fixtures/books/{name}", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path).unwrap();
        for c in [deducing(), usd()] {
            let e = read(&bytes, &c).err().unwrap().to_string();
            assert!(e.contains("it is a books report"), "{name}: {e}");
            assert!(e.contains("--as books"), "{name}: {e}");
        }
        assert!(readers::books::read(&bytes, CURRENCY).is_ok(), "{name}");
    }
}
