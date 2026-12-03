// SPDX-License-Identifier: Apache-2.0
use serde_json::{Value, json};
use time::Date;
use time::macros::date;

use super::processor::Zone;
use super::seller::{Export, Read, given_id, read};
use crate::Error;

const TODAY: Date = date!(2026 - 11 - 13);

fn utc() -> Zone {
    Zone::named(None).unwrap()
}

fn file(export: Export, text: &str) -> Read {
    read(export, text.as_bytes(), TODAY, &utc()).unwrap()
}

fn refused(export: Export, text: &str) -> String {
    match read(export, text.as_bytes(), TODAY, &utc()) {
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

fn kinds(r: &Read) -> [usize; 4] {
    ["payment", "refund", "payout", "transfer"]
        .map(|k| r.lines.iter().filter(|l| l.record["type"] == k).count())
}

// Invented rows in the layout PayPal documents for the activity download, a subset of its columns.
const PAYPAL: &str = "Date,Time,TimeZone,Name,Type,Status,Currency,Gross,Fee,Net,From Email Address,\
    To Email Address,Transaction ID,Reference Txn ID,Balance,Balance Impact\n";
const PAID_ADA: &str = "10/01/2026,09:15:00,PDT,Ada Quill,Express Checkout Payment,Completed,USD,100.00,-3.20,96.80,\
    ada@example.invalid,shop@example.invalid,5PA11111AA111111A,,\"1,096.80\",Credit\n";
const PAID_BO: &str = "10/02/2026,10:00:00,PDT,Bo Rook 4410028871,Express Checkout Payment,Completed,USD,50.00,-1.75,48.25,\
    bo@example.invalid,shop@example.invalid,5PA22222BB222222B,,\"1,145.05\",Credit\n";
const WITHDRAWN: &str = "10/03/2026,02:00:00,PDT,,General withdrawal - bank account,Completed,USD,-145.05,0.00,-145.05,\
    shop@example.invalid,,7WD33333CC333333C,,\"1,000.00\",Debit\n";

fn paypal(rows: &[&str]) -> Read {
    file(
        Export::PaypalActivity,
        &format!("{PAYPAL}{}", rows.concat()),
    )
}

#[test]
fn a_paypal_month_gives_payments_their_fees_and_each_withdrawal_as_a_payout() {
    let r = paypal(&[PAID_ADA, PAID_BO, WITHDRAWN]);
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!((r.skipped, r.fees["USD"]), (0, 495));
    assert_eq!(
        record(&r, "payment", "5PA11111AA111111A"),
        &json!({"type": "payment", "external_id": "5PA11111AA111111A", "occurred_at": "2026-10-01T09:15:00-07:00",
                "amount_minor": 10000, "currency": "USD", "status": "posted",
                "counterparty": {"name": "Ada Quill",
                                 "email_sha256": "0c52fde079e9cc46f1bc761faad8853400d712c75e6bcaef10623457901e6034"}})
    );
    // A name is masked as Stripe's path masks it, and an email is kept only as its hash.
    assert_eq!(
        record(&r, "payment", "5PA22222BB222222B")["counterparty"],
        json!({"name": "Bo Rook ****8871",
               "email_sha256": "293185e427aead02697ff12be3f52d575e48bdac7a8560bb88c6711cd6120ff0"})
    );
    assert_eq!(
        record(&r, "transfer", "fee_5PA11111AA111111A"),
        &json!({"type": "transfer", "external_id": "fee_5PA11111AA111111A", "occurred_at": "2026-10-01T09:15:00-07:00",
                "amount_minor": -320, "currency": "USD", "status": "posted"})
    );
    assert_eq!(
        record(&r, "payout", "7WD33333CC333333C"),
        &json!({"type": "payout", "external_id": "7WD33333CC333333C", "occurred_at": "2026-10-03",
                "amount_minor": 14505, "currency": "USD", "status": "posted"})
    );
    assert!(r.lines.iter().all(|l| l.record.get("refs").is_none()));
    assert_eq!(r.not_proved.len(), 1);
}

#[test]
fn a_paypal_refund_cites_its_payment_and_the_fee_it_returns_is_a_fee_credit() {
    let refund = "10/04/2026,11:00:00,PDT,Ada Quill,Payment refund,Completed,USD,-40.00,1.28,-38.72,\
        shop@example.invalid,ada@example.invalid,8RF44444DD444444D,5PA11111AA111111A,\"1,058.08\",Debit\n";
    let r = paypal(&[PAID_ADA, refund]);
    assert_eq!(kinds(&r), [1, 1, 0, 2]);
    assert_eq!(
        record(&r, "refund", "8RF44444DD444444D"),
        &json!({"type": "refund", "external_id": "8RF44444DD444444D", "occurred_at": "2026-10-04T11:00:00-07:00",
                "amount_minor": 4000, "currency": "USD", "status": "posted",
                "refs": [{"type": "payment", "external_id": "5PA11111AA111111A"}],
                "counterparty": {"name": "Ada Quill",
                                 "email_sha256": "0c52fde079e9cc46f1bc761faad8853400d712c75e6bcaef10623457901e6034"}})
    );
    assert_eq!((r.fees["USD"], r.fee_credits["USD"]), (320, 128));
}

#[test]
fn a_paypal_chargeback_and_its_reversal_cite_the_payment_and_its_fee_cites_nothing() {
    let rows = [
        PAID_ADA,
        "10/05/2026,08:00:00,PDT,Ada Quill,Chargeback,Completed,USD,-100.00,0.00,-100.00,shop@example.invalid,\
         ada@example.invalid,9CB55555EE555555E,5PA11111AA111111A,996.80,Debit\n",
        "10/05/2026,08:00:01,PDT,Ada Quill,Chargeback fee,Completed,USD,-20.00,0.00,-20.00,shop@example.invalid,\
         ada@example.invalid,9CF66666FF666666F,5PA11111AA111111A,976.80,Debit\n",
        "10/20/2026,13:00:00,PDT,Ada Quill,Chargeback reversal,Completed,USD,100.00,0.00,100.00,\
         ada@example.invalid,shop@example.invalid,9CR77777GG777777G,5PA11111AA111111A,\"1,076.80\",Credit\n",
    ];
    let r = paypal(&rows);
    assert_eq!(kinds(&r), [1, 0, 0, 4]);
    let cites = json!([{"type": "payment", "external_id": "5PA11111AA111111A"}]);
    assert_eq!(record(&r, "transfer", "9CB55555EE555555E")["refs"], cites);
    assert_eq!(
        record(&r, "transfer", "9CB55555EE555555E")["amount_minor"],
        -10000
    );
    assert_eq!(record(&r, "transfer", "9CR77777GG777777G")["refs"], cites);
    assert_eq!(
        record(&r, "transfer", "9CF66666FF666666F").get("refs"),
        None
    );
    assert_eq!(r.fees["USD"], 2320);
    assert!(r.adjustments.is_empty());
}

#[test]
fn paypal_fees_on_rows_of_their_own_are_fees_and_reserves_are_adjustments_citing_themselves() {
    let rows = [
        "10/02/2026,11:37:23,PDT,,General non-payment-related fee,Completed,USD,-25.00,0.00,-25.00,\
         shop@example.invalid,,4FE88888HH888888H,,975.00,Debit\n",
        "10/02/2026,12:00:00,PDT,,Reserve hold,Completed,USD,-47.56,0.00,-47.56,shop@example.invalid,,\
         4RH99999JJ999999J,,927.44,Debit\n",
        "10/02/2026,12:30:00,PDT,,Payment hold,Completed,USD,10.00,0.00,10.00,shop@example.invalid,,\
         4MM00000KK000000K,,927.44,Memo\n",
    ];
    let r = paypal(&rows);
    assert_eq!(kinds(&r), [0, 0, 0, 2]);
    assert_eq!((r.fees["USD"], r.skipped), (2500, 1));
    assert_eq!(
        record(&r, "transfer", "4RH99999JJ999999J")["refs"],
        json!([{"type": "transfer", "external_id": "4RH99999JJ999999J"}])
    );
    assert_eq!(r.adjustments["Reserve hold"], 1);
}

#[test]
fn a_paypal_download_in_two_currencies_keeps_each_row_in_its_own() {
    let euro = "10/02/2026,16:59:03,PDT,Ada Quill,Express Checkout Payment,Completed,EUR,363.70,-10.85,352.85,\
        ada@example.invalid,shop@example.invalid,8EU12345LL123456L,,352.85,Credit\n";
    let out = "10/07/2026,02:00:00,PDT,,General withdrawal - bank account,Completed,EUR,-352.85,0.00,-352.85,\
        shop@example.invalid,,9EW12345MM123456M,,0.00,Debit\n";
    let r = paypal(&[PAID_ADA, euro, out]);
    assert_eq!((r.fees["USD"], r.fees["EUR"]), (320, 1085));
    assert_eq!(record(&r, "payout", "9EW12345MM123456M")["currency"], "EUR");
    assert_eq!(
        record(&r, "payout", "9EW12345MM123456M")["amount_minor"],
        35285
    );
}

#[test]
fn a_header_only_paypal_download_reads_as_no_activity_and_a_damaged_one_names_its_column() {
    let r = paypal(&[]);
    assert_eq!((r.lines.len(), r.skipped), (0, 0));
    let damaged = "Date,Time,TimeZone,Name,Type,Status,Currency,Fee,Net,Transaction ID\n\
                   10/01/2026,09:15:00,PDT,Ada Quill,Express Checkout Payment,Completed,USD,-3.20,96.80,5PA1\n";
    let e = refused(Export::PaypalActivity, damaged);
    assert!(
        e.starts_with(
            "refusing this PayPal activity download file: line 1: it has no Gross column"
        ),
        "{e}"
    );
    let unbalanced = PAID_ADA.replace("96.80", "96.00");
    assert!(
        refused(Export::PaypalActivity, &format!("{PAYPAL}{unbalanced}"))
            .contains("line 2: Gross and Fee")
    );
    let twice = refused(
        Export::PaypalActivity,
        &format!("{PAYPAL}{PAID_ADA}{PAID_ADA}"),
    );
    assert!(
        twice.contains("line 3: the Transaction ID repeats the one on line 2"),
        "{twice}"
    );
}

#[test]
fn a_zone_paypal_writes_that_quarter_does_not_know_is_read_in_the_zone_given_or_refused() {
    let row = PAID_ADA.replace(",PDT,", ",XYZT,");
    let text = format!("{PAYPAL}{row}");
    assert!(refused(Export::PaypalActivity, &text).contains("give --timezone"));
    let zone = Zone::named(Some("America/Los_Angeles")).unwrap();
    let r = read(Export::PaypalActivity, text.as_bytes(), TODAY, &zone).unwrap();
    assert_eq!(
        record(&r, "payment", "5PA11111AA111111A")["occurred_at"],
        "2026-10-01T09:15:00-07:00"
    );
}

#[test]
fn an_id_of_digits_takes_a_prefix_a_payout_reading_drops() {
    assert_eq!(super::seller::id("90265355107"), "id_90265355107");
    assert_eq!(
        super::seller::id("200-2133211-7093147"),
        "id_200-2133211-7093147"
    );
    assert_eq!(super::seller::id("TX8911297XT"), "TX8911297XT");
    assert_eq!(given_id("id_90265355107"), "90265355107");
    assert_eq!(given_id("id_card"), "id_card");
    assert_eq!(given_id("TX8911297XT"), "TX8911297XT");
}

// Invented rows in the layout Shopify documents for the payout transactions export.
const SHOPIFY: &str = "Transaction Date,Type,Order,Card Brand,Card Source,Payout Status,Payout Date,Payout ID,\
    Available On,Amount,Fee,Net,Checkout,Payment Method Name,Presentment Amount,Presentment Currency,Currency\n";
const CHARGE_A: &str = "2026-10-02 21:46:13 -0700,charge,#2001,visa,online,paid,2026-10-07,51234567890,2026-10-04,\
    100.00,3.20,96.80,4123456789012,card,100.00,USD,USD\n";
const CHARGE_B: &str = "2026-10-03 10:00:00 -0700,charge,#2002,visa,online,paid,2026-10-07,51234567890,2026-10-05,\
    50.00,1.75,48.25,4123456789013,card,50.00,USD,USD\n";

fn shopify(rows: &[&str]) -> Read {
    file(
        Export::ShopifyTransactions,
        &format!("{SHOPIFY}{}", rows.concat()),
    )
}

#[test]
fn shopify_transactions_give_each_payout_the_net_of_the_rows_it_carried() {
    let r = shopify(&[CHARGE_A, CHARGE_B]);
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!(r.fees["USD"], 495);
    let payout = json!([{"type": "payout", "external_id": "id_51234567890"}]);
    assert_eq!(
        record(&r, "payment", "id_4123456789012"),
        &json!({"type": "payment", "external_id": "id_4123456789012", "occurred_at": "2026-10-02T21:46:13-07:00",
                "amount_minor": 10000, "currency": "USD", "status": "posted", "refs": payout})
    );
    assert_eq!(
        record(&r, "transfer", "fee_id_4123456789012"),
        &json!({"type": "transfer", "external_id": "fee_id_4123456789012", "occurred_at": "2026-10-02T21:46:13-07:00",
                "amount_minor": -320, "currency": "USD", "status": "posted", "refs": payout})
    );
    assert_eq!(
        record(&r, "payout", "id_51234567890"),
        &json!({"type": "payout", "external_id": "id_51234567890", "occurred_at": "2026-10-07",
                "amount_minor": 14505, "currency": "USD", "status": "posted"})
    );
}

#[test]
fn a_shopify_refund_cites_its_charge_and_a_pending_row_cites_no_payout() {
    let refund = "2026-10-08 16:44:54 -0700,refund,#2001,visa,online,paid,2026-10-14,59999999999,2026-10-10,\
        -40.00,0.00,-40.00,4123456789012,card,-40.00,USD,USD\n";
    let pending = "2026-10-30 09:00:00 -0700,charge,#2003,visa,online,pending,,,2026-11-01,\
        20.00,0.89,19.11,4123456789014,card,20.00,USD,USD\n";
    let r = shopify(&[CHARGE_A, refund, pending]);
    assert_eq!(kinds(&r), [2, 1, 2, 2]);
    assert_eq!(
        record(&r, "refund", "refund_id_4123456789012_1791503094"),
        &json!({"type": "refund", "external_id": "refund_id_4123456789012_1791503094",
                "occurred_at": "2026-10-08T16:44:54-07:00", "amount_minor": 4000, "currency": "USD", "status": "posted",
                "refs": [{"type": "payment", "external_id": "id_4123456789012"},
                         {"type": "payout", "external_id": "id_59999999999"}]})
    );
    assert_eq!(
        record(&r, "payout", "id_59999999999")["amount_minor"],
        -4000
    );
    assert_eq!(record(&r, "payment", "id_4123456789014").get("refs"), None);
    assert_eq!(r.fees["USD"], 409);
}

#[test]
fn a_shopify_chargeback_cites_its_charge_and_an_adjustment_or_reserve_cites_itself() {
    let rows = [
        CHARGE_A,
        "2026-10-10 14:41:15 -0700,chargeback,#2001,visa,online,paid,2026-10-14,52222222222,2026-10-12,\
         -100.00,0.00,-100.00,4123456789012,card,-100.00,USD,USD\n",
        "2026-10-12 14:37:06 -0700,adjustment,#2001,visa,online,paid,2026-10-14,52222222222,2026-10-14,\
         -15.00,0.00,-15.00,4123456789012,card,-15.00,USD,USD\n",
        "2026-10-12 15:00:00 -0700,reserved_funds,,,,paid,2026-10-14,52222222222,2026-10-14,\
         -8.00,0.00,-8.00,,,-8.00,USD,USD\n",
    ];
    let r = shopify(&rows);
    assert_eq!(kinds(&r), [1, 0, 2, 4]);
    assert_eq!(
        record(&r, "transfer", "chargeback_id_4123456789012_1791668475")["refs"],
        json!([{"type": "payment", "external_id": "id_4123456789012"},
               {"type": "payout", "external_id": "id_52222222222"}])
    );
    assert_eq!(
        record(&r, "transfer", "adjustment_id_4123456789012_1791841026")["refs"][0],
        json!({"type": "transfer", "external_id": "adjustment_id_4123456789012_1791841026"})
    );
    assert_eq!(
        (r.adjustments["adjustment"], r.adjustments["reserved_funds"]),
        (1, 1)
    );
    assert_eq!(
        record(&r, "payout", "id_52222222222")["amount_minor"],
        -12300
    );
    assert_eq!(r.fees["USD"], 320);
}

#[test]
fn shopify_transactions_in_two_currencies_make_a_payout_each_and_a_payout_keeps_one_day() {
    let cad = "2026-10-04 08:00:00 -0700,charge,#2004,visa,online,paid,2026-10-07,53333333333,2026-10-06,\
        80.00,2.62,77.38,4123456789015,card,80.00,CAD,CAD\n";
    let r = shopify(&[CHARGE_A, cad]);
    assert_eq!(record(&r, "payout", "id_53333333333")["currency"], "CAD");
    assert_eq!((r.fees["USD"], r.fees["CAD"]), (320, 262));
    let moved = CHARGE_B.replace(",2026-10-07,", ",2026-10-08,");
    let e = refused(
        Export::ShopifyTransactions,
        &format!("{SHOPIFY}{CHARGE_A}{moved}"),
    );
    assert!(
        e.contains("line 3: the Payout ID has another currency or Payout Date on line 2"),
        "{e}"
    );
}

#[test]
fn a_header_only_shopify_export_reads_as_no_activity_and_a_damaged_one_names_its_column() {
    assert!(shopify(&[]).lines.is_empty());
    let damaged = "Transaction Date,Type,Order,Payout Status,Payout Date,Payout ID,Fee,Net,Currency\n\
                   2026-10-02 21:46:13 -0700,charge,#2001,paid,2026-10-07,51234567890,3.20,96.80,USD\n";
    let e = refused(Export::ShopifyTransactions, damaged);
    assert!(
        e.starts_with(
            "refusing this Shopify Payments transactions file: line 1: it has no Amount column"
        ),
        "{e}"
    );
    let off = CHARGE_A.replace("96.80", "96.00");
    assert!(
        refused(Export::ShopifyTransactions, &format!("{SHOPIFY}{off}"))
            .contains("Amount less Fee is not Net")
    );
}

// Invented rows in the layout Shopify documents for the payouts export.
const SHOPIFY_PAYOUTS: &str = "Payout Date,Status,Charges,Refunds,Adjustments,Marketplace Sales Tax,Advances,\
    Reserved Funds,Fees,Retried Amount,Total,Currency,Bank Reference\n";
const PAID_OUT: &str =
    "2026-10-14,paid,585.09,-20.00,-239.56,0.00,0.00,0.00,-17.87,0.00,307.66,USD,BWKX9VUZJSP8\n";

fn shopify_payouts(rows: &[&str]) -> Read {
    file(
        Export::ShopifyPayouts,
        &format!("{SHOPIFY_PAYOUTS}{}", rows.concat()),
    )
}

#[test]
fn a_shopify_payout_row_gives_its_payout_and_a_record_per_kind_it_totals() {
    let r = shopify_payouts(&[PAID_OUT]);
    assert_eq!(kinds(&r), [1, 1, 1, 2]);
    let payout = json!({"type": "payout", "external_id": "BWKX9VUZJSP8"});
    assert_eq!(
        record(&r, "payout", "BWKX9VUZJSP8"),
        &json!({"type": "payout", "external_id": "BWKX9VUZJSP8", "occurred_at": "2026-10-14",
                "amount_minor": 30766, "currency": "USD", "status": "posted"})
    );
    assert_eq!(
        record(&r, "payment", "charges_BWKX9VUZJSP8"),
        &json!({"type": "payment", "external_id": "charges_BWKX9VUZJSP8", "occurred_at": "2026-10-14",
                "amount_minor": 58509, "currency": "USD", "status": "posted", "refs": [payout]})
    );
    assert_eq!(
        record(&r, "refund", "refunds_BWKX9VUZJSP8")["amount_minor"],
        2000
    );
    assert_eq!(
        record(&r, "transfer", "fees_BWKX9VUZJSP8")["refs"],
        json!([payout])
    );
    assert_eq!(
        record(&r, "transfer", "adjustments_BWKX9VUZJSP8")["refs"],
        json!([{"type": "transfer", "external_id": "adjustments_BWKX9VUZJSP8"}, payout])
    );
    assert_eq!((r.fees["USD"], r.adjustments["adjustments"]), (1787, 1));
}

#[test]
fn shopify_payouts_in_two_currencies_and_an_older_layout_with_no_bank_reference_are_read() {
    let cad =
        "2026-10-07,paid,622.67,0.00,0.00,0.00,0.00,0.00,-18.95,0.00,603.72,CAD,TUFVHRR9LPJP\n";
    let r = shopify_payouts(&[PAID_OUT, cad]);
    assert_eq!(record(&r, "payout", "TUFVHRR9LPJP")["currency"], "CAD");
    assert_eq!((r.fees["USD"], r.fees["CAD"]), (1787, 1895));
    let older = "Payout Date,Status,Charges,Refunds,Adjustments,Reserved Funds,Fees,Retried Amount,Total,Currency\n\
                 2026-03-04,paid,80.00,0.00,0.00,0.00,-2.62,0.00,77.38,CAD\n";
    let r = file(Export::ShopifyPayouts, older);
    assert_eq!(
        record(&r, "payout", "payout_2026-03-04_CAD")["amount_minor"],
        7738
    );
}

#[test]
fn a_header_only_shopify_payouts_export_is_no_activity_and_a_damaged_one_names_its_column() {
    assert!(shopify_payouts(&[]).lines.is_empty());
    let damaged = "Payout Date,Status,Charges,Refunds,Adjustments,Fees,Currency,Bank Reference\n\
                   2026-10-14,paid,585.09,0.00,0.00,-17.87,USD,BWKX9VUZJSP8\n";
    let e = refused(Export::ShopifyPayouts, damaged);
    assert!(
        e.starts_with(
            "refusing this Shopify Payments payouts file: line 1: it has no Total column"
        ),
        "{e}"
    );
    let off = PAID_OUT.replace("307.66", "300.00");
    assert!(
        refused(Export::ShopifyPayouts, &format!("{SHOPIFY_PAYOUTS}{off}"))
            .contains("do not add up")
    );
    let twice = refused(
        Export::ShopifyPayouts,
        &format!("{SHOPIFY_PAYOUTS}{PAID_OUT}{PAID_OUT}"),
    );
    assert!(
        twice.contains("line 3: the payout repeats the one on line 2"),
        "{twice}"
    );
}

// Invented rows in the layout Adyen documents for the settlement details report, a subset of its columns.
const ADYEN: &str = "Company Account,Merchant Account,Psp Reference,Merchant Reference,Payment Method,Creation Date,\
    Type,Modification Reference,Gross Currency,Gross Debit (GC),Gross Credit (GC),Exchange Rate,Net Currency,\
    Net Debit (NC),Net Credit (NC),Commission (NC),Batch Number\n";
const SETTLED_1: &str = "Acme,AcmeECOM,8812345678901234,R-1,mc,2026-10-02 09:17:45,Settled,8812345678901234,USD,,\
    100.00,1,USD,,96.80,3.20,7\n";
const SETTLED_2: &str = "Acme,AcmeECOM,8812345678905678,R-2,visa,2026-10-03 10:00:00,Settled,8812345678905678,USD,,\
    50.00,1,USD,,48.25,1.75,7\n";
const BATCH_7: &str = "Acme,AcmeECOM,,,,2026-10-07 02:00:00,MerchantPayout,\"TX1234567XT batch 7, AcmeECOM\",USD,,,\
    1,USD,145.05,,,7\n";

fn adyen(rows: &[&str]) -> Read {
    file(
        Export::AdyenSettlement,
        &format!("{ADYEN}{}", rows.concat()),
    )
}

#[test]
fn an_adyen_batch_gives_its_sales_their_fees_and_its_merchant_payout_by_its_tx_reference() {
    let r = adyen(&[SETTLED_1, SETTLED_2, BATCH_7]);
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!(r.fees["USD"], 495);
    let payout = json!([{"type": "payout", "external_id": "TX1234567XT"}]);
    assert_eq!(
        record(&r, "payment", "id_8812345678901234"),
        &json!({"type": "payment", "external_id": "id_8812345678901234", "occurred_at": "2026-10-02T09:17:45Z",
                "amount_minor": 10000, "currency": "USD", "status": "posted", "refs": payout})
    );
    assert_eq!(
        record(&r, "transfer", "fee_id_8812345678901234")["amount_minor"],
        -320
    );
    assert_eq!(
        record(&r, "payout", "TX1234567XT"),
        &json!({"type": "payout", "external_id": "TX1234567XT", "occurred_at": "2026-10-07",
                "amount_minor": 14505, "currency": "USD", "status": "posted"})
    );
}

#[test]
fn an_adyen_refund_cites_its_payment_and_a_batch_with_no_payout_row_cites_none() {
    let refund = "Acme,AcmeECOM,8812345678901234,R-1,mc,2026-10-08 10:00:00,Refunded,8899999999990001,USD,40.00,,\
        1,USD,40.00,,,8\n";
    let r = adyen(&[SETTLED_1, SETTLED_2, BATCH_7, refund]);
    assert_eq!(kinds(&r), [2, 1, 1, 2]);
    assert_eq!(
        record(&r, "refund", "id_8899999999990001"),
        &json!({"type": "refund", "external_id": "id_8899999999990001", "occurred_at": "2026-10-08T10:00:00Z",
                "amount_minor": 4000, "currency": "USD", "status": "posted",
                "refs": [{"type": "payment", "external_id": "id_8812345678901234"}]})
    );
}

#[test]
fn an_adyen_chargeback_and_its_reversal_cite_the_payment_and_fee_rows_are_fees() {
    let rows = [
        SETTLED_2,
        "Acme,AcmeECOM,8812345678905678,R-2,visa,2026-10-09 14:32:08,Chargeback,8877777777770001,USD,50.00,,\
         1,USD,50.00,,,8\n",
        "Acme,AcmeECOM,,,,2026-10-10 15:40:19,Fee,Chargeback fee,USD,,,1,USD,15.00,,,8\n",
        "Acme,AcmeECOM,8812345678905678,R-2,visa,2026-10-15 10:59:48,ChargebackReversed,8877777777770002,USD,,\
         50.00,1,USD,,50.00,,8\n",
        "Acme,AcmeECOM,,,,2026-10-14 02:00:00,MerchantPayout,\"TX7654321XT batch 8, AcmeECOM\",USD,,,1,USD,\
         35.00,,,8\n",
    ];
    let r = adyen(&rows);
    assert_eq!(kinds(&r), [1, 0, 1, 4]);
    assert_eq!(
        record(&r, "transfer", "id_8877777777770001")["refs"],
        json!([{"type": "payment", "external_id": "id_8812345678905678"},
               {"type": "payout", "external_id": "TX7654321XT"}])
    );
    assert_eq!(
        record(&r, "transfer", "id_8877777777770001")["amount_minor"],
        -5000
    );
    assert_eq!(
        record(&r, "transfer", "id_8877777777770002")["amount_minor"],
        5000
    );
    // The Settled row's fee, then the chargeback fee.
    assert_eq!(r.fees["USD"], 175 + 1500);
}

#[test]
fn adyen_reserves_cite_themselves_and_each_currency_has_its_own_payout() {
    let rows = [
        SETTLED_1,
        "Acme,AcmeECOM,,,,2026-10-03 08:16:47,ReserveAdjustment,Reserve,USD,,,1,USD,10.00,,,7\n",
        "Acme,AcmeECOM,8812345678909999,R-3,mc,2026-10-04 08:00:00,Settled,8812345678909999,EUR,,80.00,1,EUR,,\
         77.38,2.62,7\n",
        "Acme,AcmeECOM,,,,2026-10-07 02:00:00,MerchantPayout,\"TX1111111XT batch 7, AcmeECOM\",USD,,,1,USD,86.80,,,7\n",
        "Acme,AcmeECOM,,,,2026-10-07 02:00:00,MerchantPayout,,EUR,,,1,EUR,77.38,,,7\n",
    ];
    let r = adyen(&rows);
    assert_eq!(kinds(&r), [2, 0, 2, 3]);
    assert_eq!(r.adjustments["ReserveAdjustment"], 1);
    assert_eq!((r.fees["USD"], r.fees["EUR"]), (320, 262));
    // A payout row with no TX reference is known by its batch and currency.
    assert_eq!(
        record(&r, "payment", "id_8812345678909999")["refs"],
        json!([{"type": "payout", "external_id": "batch_7_EUR"}])
    );
    assert_eq!(record(&r, "payout", "batch_7_EUR")["amount_minor"], 7738);
    let reserve = r
        .lines
        .iter()
        .find(|l| l.record["type"] == "transfer" && l.record["amount_minor"] == -1000)
        .unwrap();
    assert_eq!(reserve.record["refs"][0]["type"], "transfer");
    assert_eq!(reserve.record["refs"][1]["external_id"], "TX1111111XT");
}

#[test]
fn a_header_only_adyen_report_is_no_activity_and_a_damaged_one_names_its_column() {
    assert!(adyen(&[]).lines.is_empty());
    let damaged = "Company Account,Merchant Account,Psp Reference,Creation Date,Modification Reference,\
                   Gross Currency,Gross Debit (GC),Gross Credit (GC),Net Currency,Net Debit (NC),Net Credit (NC),\
                   Batch Number\n\
                   Acme,AcmeECOM,8812345678901234,2026-10-02 09:17:45,8812345678901234,USD,,100.00,USD,,96.80,7\n";
    let e = refused(Export::AdyenSettlement, damaged);
    assert!(
        e.starts_with("refusing this Adyen settlement details file: line 1: it has no Type column"),
        "{e}"
    );
    let twice = refused(
        Export::AdyenSettlement,
        &format!("{ADYEN}{BATCH_7}{BATCH_7}"),
    );
    assert!(
        twice.contains("line 3: a second MerchantPayout row"),
        "{twice}"
    );
}

// Invented rows in the layout Amazon documents for the settlement report flat file V2, a subset of its columns.
const AMAZON: &str = "settlement-id\tsettlement-start-date\tsettlement-end-date\tdeposit-date\ttotal-amount\tcurrency\t\
    transaction-type\torder-id\tadjustment-id\tamount-type\tamount-description\tamount\tposted-date\tposted-date-time\n";
const S1: &str = "71000000001";
const SOLD_AT: &str = "2026-10-02 15:14:17 UTC";
const LATER: &str = "2026-10-03 10:00:00 UTC";

fn tsv(cells: [&str; 14]) -> String {
    format!("{}\n", cells.join("\t"))
}

// A settlement's summary row: what it paid, in what currency, and when.
fn summary(id: &str, total: &str, currency: &str, deposit: &str) -> String {
    tsv([
        id,
        "2026-10-01T00:00:00+00:00",
        deposit,
        deposit,
        total,
        currency,
        "",
        "",
        "",
        "",
        "",
        "",
        "",
        "",
    ])
}

// A row of a settlement: its transaction-type, order-id, adjustment-id, amount-type, amount-description, amount and
// posted-date-time.
fn moved(
    settlement: &str,
    currency: &str,
    [
        kind,
        order,
        adjustment,
        amount_type,
        description,
        amount,
        at,
    ]: [&str; 7],
) -> String {
    tsv([
        settlement,
        "",
        "",
        "",
        "",
        currency,
        kind,
        order,
        adjustment,
        amount_type,
        description,
        amount,
        &at[..10],
        at,
    ])
}

fn sold(settlement: &str, order: &str, price: &str, commission: &str, at: &str) -> [String; 2] {
    [
        moved(
            settlement,
            "USD",
            ["Order", order, "", "ItemPrice", "Principal", price, at],
        ),
        moved(
            settlement,
            "USD",
            ["Order", order, "", "ItemFees", "Commission", commission, at],
        ),
    ]
}

fn other(settlement: &str, description: &str, amount: &str, at: &str) -> String {
    moved(
        settlement,
        "USD",
        [
            "other-transaction",
            "",
            "",
            "other-transaction",
            description,
            amount,
            at,
        ],
    )
}

fn amazon(rows: &[String]) -> Read {
    file(
        Export::AmazonSettlement,
        &format!("{AMAZON}{}", rows.concat()),
    )
}

fn plain_rows() -> Vec<String> {
    let mut rows = sold(S1, "111-2223334-4445556", "100.00", "-3.00", SOLD_AT).to_vec();
    rows.extend(sold(S1, "111-9998887-7776665", "50.00", "-1.95", LATER));
    rows
}

#[test]
fn an_amazon_settlement_gives_its_orders_their_commissions_and_its_summary_as_the_payout() {
    let mut rows = vec![summary(S1, "145.05", "USD", "2026-10-07T02:00:00+00:00")];
    rows.extend(plain_rows());
    let r = amazon(&rows);
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!((r.fees["USD"], r.not_proved.len()), (495, 0));
    let payout = json!([{"type": "payout", "external_id": "id_71000000001"}]);
    assert_eq!(
        record(&r, "payment", "id_111-2223334-4445556"),
        &json!({"type": "payment", "external_id": "id_111-2223334-4445556", "occurred_at": "2026-10-02T15:14:17Z",
                "amount_minor": 10000, "currency": "USD", "status": "posted", "refs": payout})
    );
    let commission = record(
        &r,
        "transfer",
        "order-commission_id_111-2223334-4445556_1790954057",
    );
    assert_eq!(
        (&commission["amount_minor"], &commission["refs"]),
        (&json!(-300), &payout)
    );
    assert_eq!(
        record(&r, "payout", "id_71000000001"),
        &json!({"type": "payout", "external_id": "id_71000000001", "occurred_at": "2026-10-07",
                "amount_minor": 14505, "currency": "USD", "status": "posted"})
    );
    assert_eq!(given_id("id_71000000001"), "71000000001");
}

#[test]
fn an_amazon_refund_cites_its_order_and_the_commission_it_returns_is_a_fee_credit() {
    let s2 = "71000000002";
    let mut rows = vec![summary(s2, "38.80", "USD", "2026-10-14T02:00:00+00:00")];
    rows.extend(sold(
        s2,
        "111-5554443-3332221",
        "80.00",
        "-2.40",
        "2026-10-09 08:00:00 UTC",
    ));
    let at = "2026-10-10 09:30:00 UTC";
    let order = "111-2223334-4445556";
    rows.push(moved(
        s2,
        "USD",
        [
            "Refund",
            order,
            "57000000000001",
            "ItemPrice",
            "Principal",
            "-40.00",
            at,
        ],
    ));
    rows.push(moved(
        s2,
        "USD",
        [
            "Refund",
            order,
            "57000000000001",
            "ItemFees",
            "Commission",
            "1.20",
            at,
        ],
    ));
    let r = amazon(&rows);
    assert_eq!(kinds(&r), [1, 1, 1, 2]);
    assert_eq!((r.fees["USD"], r.fee_credits["USD"]), (240, 120));
    assert_eq!(
        record(
            &r,
            "refund",
            "refund-principal_id_57000000000001_1791624600"
        ),
        &json!({"type": "refund", "external_id": "refund-principal_id_57000000000001_1791624600",
                "occurred_at": "2026-10-10T09:30:00Z", "amount_minor": 4000, "currency": "USD", "status": "posted",
                "refs": [{"type": "payment", "external_id": "id_111-2223334-4445556"},
                         {"type": "payout", "external_id": "id_71000000002"}]})
    );
    assert_eq!(record(&r, "payout", "id_71000000002")["amount_minor"], 3880);
}

#[test]
fn an_amazon_chargeback_and_its_reversal_cite_the_payment_and_its_fee_cites_nothing() {
    let s3 = "71000000003";
    let mut rows = vec![summary(s3, "179.00", "USD", "2026-10-14T02:00:00+00:00")];
    rows.extend(sold(
        s3,
        "111-7778889-9990001",
        "200.00",
        "-6.00",
        "2026-10-11 11:00:00 UTC",
    ));
    let at = "2026-10-12 12:00:00 UTC";
    rows.push(moved(
        s3,
        "USD",
        [
            "Chargeback Refund",
            "111-9998887-7776665",
            "57000000000002",
            "ItemPrice",
            "Principal",
            "-50.00",
            at,
        ],
    ));
    rows.push(other(s3, "Chargeback Fee", "-15.00", at));
    rows.push(other(
        s3,
        "Chargeback Reversal",
        "50.00",
        "2026-10-13 13:00:00 UTC",
    ));
    let r = amazon(&rows);
    assert_eq!(kinds(&r), [1, 0, 1, 4]);
    assert_eq!(r.fees["USD"], 600 + 1500);
    assert!(r.adjustments.is_empty());
    let chargeback = record(
        &r,
        "transfer",
        "chargeback-refund-principal_id_57000000000002_1791806400",
    );
    assert_eq!(chargeback["amount_minor"], -5000);
    assert_eq!(
        chargeback["refs"],
        json!([{"type": "payment", "external_id": "id_111-9998887-7776665"},
               {"type": "payout", "external_id": "id_71000000003"}])
    );
    let reversal = "other-transaction-chargeback-reversal_id_71000000003_1791896400";
    assert_eq!(record(&r, "transfer", reversal)["amount_minor"], 5000);
    assert_eq!(
        record(&r, "transfer", reversal)["refs"][0]["type"],
        "payment"
    );
    let fee = record(
        &r,
        "transfer",
        "other-transaction-chargeback-fee_id_71000000003_1791806400",
    );
    assert_eq!(
        fee["refs"],
        json!([{"type": "payout", "external_id": "id_71000000003"}])
    );
}

#[test]
fn amazon_fees_on_rows_of_their_own_are_fees_and_reserves_are_adjustments_citing_themselves() {
    let s4 = "71000000004";
    let mut rows = vec![summary(s4, "42.01", "USD", "2026-10-07T02:00:00+00:00")];
    rows.extend(sold(s4, "111-2223334-4445556", "100.00", "-3.00", SOLD_AT));
    rows.push(other(s4, "Subscription Fee", "-39.99", LATER));
    rows.push(other(s4, "Current Reserve Amount", "-20.00", LATER));
    rows.push(other(s4, "Previous Reserve Amount Balance", "10.00", LATER));
    rows.push(other(s4, "Balance Adjustment", "-5.00", LATER));
    let r = amazon(&rows);
    assert_eq!(kinds(&r), [1, 0, 1, 5]);
    assert_eq!(r.fees["USD"], 300 + 3999);
    for name in [
        "Current Reserve Amount",
        "Previous Reserve Amount Balance",
        "Balance Adjustment",
    ] {
        assert_eq!(r.adjustments[name], 1, "{name}");
    }
    let id = "other-transaction-current-reserve-amount_id_71000000004_1791021600";
    assert_eq!(
        record(&r, "transfer", id)["refs"],
        json!([{"type": "transfer", "external_id": id},
               {"type": "payout", "external_id": "id_71000000004"}])
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn amazon_settlements_in_two_currencies_and_a_decimal_comma_are_read_and_a_total_that_differs_is_refused()
 {
    let (usd, cad) = ("71000000005", "71000000006");
    let mut rows = vec![summary(usd, "100.00", "USD", "2026-10-07T02:00:00+00:00")];
    rows.extend(sold(usd, "111-2223334-4445556", "103.00", "-3.00", SOLD_AT));
    rows.push(summary(cad, "48.50", "CAD", "2026-10-07T02:00:00+00:00"));
    rows.push(moved(
        cad,
        "CAD",
        [
            "Order",
            "702-1112223-3334445",
            "",
            "ItemPrice",
            "Principal",
            "50.00",
            LATER,
        ],
    ));
    rows.push(moved(
        cad,
        "CAD",
        [
            "Order",
            "702-1112223-3334445",
            "",
            "ItemFees",
            "Commission",
            "-1.50",
            LATER,
        ],
    ));
    let r = amazon(&rows);
    assert_eq!(kinds(&r), [2, 0, 2, 2]);
    assert_eq!((r.fees["USD"], r.fees["CAD"]), (300, 150));
    let paid = record(&r, "payout", "id_71000000006");
    assert_eq!(
        (&paid["amount_minor"], &paid["currency"]),
        (&json!(4850), &json!("CAD"))
    );

    let eu = "72000000001";
    let r = file(
        Export::AmazonSettlement,
        &format!(
            "{AMAZON}{}{}{}",
            summary(eu, "92,15", "EUR", "2026-10-07T02:00:00+00:00"),
            moved(
                eu,
                "EUR",
                [
                    "Order",
                    "302-1112223-3334445",
                    "",
                    "ItemPrice",
                    "Principal",
                    "95,00",
                    SOLD_AT
                ]
            ),
            moved(
                eu,
                "EUR",
                [
                    "Order",
                    "302-1112223-3334445",
                    "",
                    "ItemFees",
                    "Commission",
                    "-2,85",
                    SOLD_AT
                ]
            ),
        ),
    );
    assert_eq!(
        record(&r, "payment", "id_302-1112223-3334445")["amount_minor"],
        9500
    );
    assert_eq!(record(&r, "payout", "id_72000000001")["amount_minor"], 9215);

    let mut short = vec![summary(S1, "99.00", "USD", "2026-10-07T02:00:00+00:00")];
    short.extend(plain_rows());
    let e = refused(
        Export::AmazonSettlement,
        &format!("{AMAZON}{}", short.concat()),
    );
    assert!(
        e.contains(
            "line 2: the amounts of the settlement's rows add up to 14505 in minor units, not its \
                    total-amount of 9900"
        ),
        "{e}"
    );
    let crossed = format!(
        "{AMAZON}{}{}",
        summary(cad, "50.00", "USD", "2026-10-07T02:00:00+00:00"),
        moved(
            cad,
            "CAD",
            [
                "Order",
                "702-1112223-3334445",
                "",
                "ItemPrice",
                "Principal",
                "50.00",
                LATER
            ]
        ),
    );
    let e = refused(Export::AmazonSettlement, &crossed);
    assert!(
        e.contains("line 3: the row's currency is not the one"),
        "{e}"
    );
}

#[test]
fn an_amazon_settlement_with_no_summary_row_is_paid_its_rows_sum_on_its_last_day_and_says_so() {
    let r = amazon(&plain_rows());
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!(
        record(&r, "payout", "id_71000000001"),
        &json!({"type": "payout", "external_id": "id_71000000001", "occurred_at": "2026-10-03",
                "amount_minor": 14505, "currency": "USD", "status": "posted"})
    );
    assert_eq!(r.not_proved.len(), 1);
    assert!(r.not_proved[0].to_string().contains("no summary row"));
}

#[test]
fn a_header_only_amazon_settlement_is_no_activity_and_a_damaged_one_names_its_column() {
    assert!(amazon(&[]).lines.is_empty());
    let header = AMAZON.replace("\tamount\t", "\t");
    let row = moved(
        S1,
        "USD",
        [
            "Order",
            "111-2223334-4445556",
            "",
            "ItemPrice",
            "Principal",
            "100.00",
            SOLD_AT,
        ],
    )
    .replace("\t100.00\t", "\t");
    let e = refused(Export::AmazonSettlement, &format!("{header}{row}"));
    assert!(
        e.starts_with(
            "refusing this Amazon settlement report file: line 1: it has no amount column"
        ),
        "{e}"
    );
    let s = summary(S1, "145.05", "USD", "2026-10-07T02:00:00+00:00");
    let twice = refused(Export::AmazonSettlement, &format!("{AMAZON}{s}{s}"));
    assert!(twice.contains("line 3: a second summary row"), "{twice}");
}

// Invented rows in the layout PayPal documents for the settlement report (STL), a subset of its CH columns.
const STL_CH: &str = "\"CH\",\"transaction_id\",\"invoice_id\",\"paypal_reference_id\",\"paypal_reference_id_type\",\
    \"transaction_event_code\",\"transaction_initiation_date\",\"transaction_completion_date\",\
    \"transaction_debit_or_credit\",\"gross_transaction_amount\",\"gross_transaction_currency\",\
    \"fee_debit_or_credit\",\"fee_amount\",\"fee_currency\",\"bank_reference_id\"\n";
const STL_SF: &str =
    "\"SF\",\"USD\",0,0,0,0,\"CR\",0,\"CR\",0,\"CR\",0,\"CR\",0,\"CR\",0,\"CR\",0,0\n";

// An SB row: transaction_id, paypal_reference_id, transaction_event_code, initiation date, CR or DR, gross,
// currency, the fee's CR or DR, and the fee.
fn sb(
    [
        id,
        reference,
        code,
        at,
        direction,
        gross,
        currency,
        fee_direction,
        fee,
    ]: [&str; 9],
) -> String {
    let kind = if reference.is_empty() { "" } else { "TXN" };
    format!(
        "\"SB\",\"{id}\",\"\",\"{reference}\",\"{kind}\",\"{code}\",\"{at}\",\"{at}\",\"{direction}\",{gross},\
         \"{currency}\",\"{fee_direction}\",{fee},\"{currency}\",\"\"\n"
    )
}

// A day's report around its SB rows; version 001 writes no FH, SC, RF or RC rows.
fn stl_text(version: &str, body: &[String]) -> String {
    let framed = version != "001";
    let mut text =
        format!("\"RH\",\"2026/10/08 02:00:00 -0700\",\"A\",\"ACCT00000000Q1\",\"{version}\"\n");
    if framed {
        text.push_str("\"FH\",1\n");
    }
    text.push_str("\"SH\",\"2026/10/07 00:00:00 -0700\",\"2026/10/07 23:59:59 -0700\",\"ACCT00000000Q1\",\"\"\n");
    text.push_str(STL_CH);
    text.push_str(&body.concat());
    text.push_str(STL_SF);
    if framed {
        text.push_str("\"SC\",0\n");
        text.push_str(&STL_SF.replacen("SF", "RF", 1));
        text.push_str("\"RC\",0\n");
    }
    text.push_str("\"FF\",0\n");
    text
}

fn stl(body: &[String]) -> Read {
    file(Export::PaypalSettlement, &stl_text("002", body))
}

fn sold_ada() -> String {
    sb([
        "5PA11111AA111111A",
        "",
        "T0006",
        "2026/10/01 09:15:00 -0700",
        "CR",
        "10000",
        "USD",
        "DR",
        "320",
    ])
}

fn sold_bo() -> String {
    sb([
        "5PA22222BB222222B",
        "",
        "T0006",
        "2026/10/02 10:00:00 -0700",
        "CR",
        "5000",
        "USD",
        "DR",
        "175",
    ])
}

fn withdrawn() -> String {
    sb([
        "7WD33333CC333333C",
        "",
        "T0400",
        "2026/10/07 02:00:00 -0700",
        "DR",
        "14505",
        "USD",
        "",
        "",
    ])
}

#[test]
fn a_paypal_settlement_report_gives_payments_their_fees_and_each_withdrawal_as_a_payout() {
    let r = stl(&[sold_ada(), sold_bo(), withdrawn()]);
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!((r.fees["USD"], r.not_proved.len()), (495, 1));
    assert_eq!(
        record(&r, "payment", "5PA11111AA111111A"),
        &json!({"type": "payment", "external_id": "5PA11111AA111111A", "occurred_at": "2026-10-01T09:15:00-07:00",
                "amount_minor": 10000, "currency": "USD", "status": "posted"})
    );
    assert_eq!(
        record(&r, "transfer", "fee_5PA11111AA111111A")["amount_minor"],
        -320
    );
    assert_eq!(
        record(&r, "payout", "7WD33333CC333333C"),
        &json!({"type": "payout", "external_id": "7WD33333CC333333C", "occurred_at": "2026-10-07",
                "amount_minor": 14505, "currency": "USD", "status": "posted"})
    );
}

#[test]
fn a_paypal_settlement_refund_cites_its_payment_and_the_fee_it_returns_is_a_fee_credit() {
    let refund = sb([
        "9RF44444DD444444D",
        "5PA11111AA111111A",
        "T1107",
        "2026/10/03 08:00:00 -0700",
        "DR",
        "4000",
        "USD",
        "CR",
        "120",
    ]);
    let r = stl(&[sold_ada(), refund]);
    assert_eq!(kinds(&r), [1, 1, 0, 2]);
    assert_eq!((r.fees["USD"], r.fee_credits["USD"]), (320, 120));
    assert_eq!(
        record(&r, "refund", "9RF44444DD444444D"),
        &json!({"type": "refund", "external_id": "9RF44444DD444444D", "occurred_at": "2026-10-03T08:00:00-07:00",
                "amount_minor": 4000, "currency": "USD", "status": "posted",
                "refs": [{"type": "payment", "external_id": "5PA11111AA111111A"}]})
    );
}

#[test]
fn a_paypal_settlement_chargeback_and_its_reversal_cite_the_payment_and_its_fee_cites_nothing() {
    let paid = "5PA22222BB222222B";
    let rows = [
        sold_bo(),
        sb([
            "4CB55555EE555555E",
            paid,
            "T1201",
            "2026/10/09 14:32:08 -0700",
            "DR",
            "5000",
            "USD",
            "",
            "",
        ]),
        sb([
            "4CF66666FF666666F",
            paid,
            "T0106",
            "2026/10/09 14:32:08 -0700",
            "DR",
            "1500",
            "USD",
            "",
            "",
        ]),
        sb([
            "4CR77777GG777777G",
            paid,
            "T1202",
            "2026/10/15 10:59:48 -0700",
            "CR",
            "5000",
            "USD",
            "",
            "",
        ]),
    ];
    let r = stl(&rows);
    assert_eq!(kinds(&r), [1, 0, 0, 4]);
    assert_eq!(r.fees["USD"], 175 + 1500);
    let payment = json!([{"type": "payment", "external_id": paid}]);
    assert_eq!(record(&r, "transfer", "4CB55555EE555555E")["refs"], payment);
    assert_eq!(
        record(&r, "transfer", "4CB55555EE555555E")["amount_minor"],
        -5000
    );
    assert_eq!(
        record(&r, "transfer", "4CR77777GG777777G")["amount_minor"],
        5000
    );
    assert_eq!(
        record(&r, "transfer", "4CF66666FF666666F")["refs"],
        Value::Null
    );
}

#[test]
fn paypal_settlement_fees_on_rows_of_their_own_are_fees_and_reserves_are_adjustments_citing_themselves()
 {
    let rows = [
        sb([
            "1FE88888HH888888H",
            "",
            "T0100",
            "2026/10/04 01:00:00 -0700",
            "DR",
            "999",
            "USD",
            "",
            "",
        ]),
        sb([
            "2RS99999JJ999999J",
            "",
            "T2103",
            "2026/10/04 02:00:00 -0700",
            "DR",
            "2000",
            "USD",
            "",
            "",
        ]),
        sb([
            "2RL00000KK000000K",
            "",
            "T2104",
            "2026/10/11 02:00:00 -0700",
            "CR",
            "2000",
            "USD",
            "",
            "",
        ]),
        sb([
            "3AD11111LL111111L",
            "",
            "T1900",
            "2026/10/12 09:00:00 -0700",
            "CR",
            "745",
            "USD",
            "",
            "",
        ]),
    ];
    let r = stl(&rows);
    assert_eq!(kinds(&r), [0, 0, 0, 4]);
    assert_eq!(r.fees["USD"], 999);
    for code in ["T2103", "T2104", "T1900"] {
        assert_eq!(r.adjustments[code], 1, "{code}");
    }
    assert_eq!(
        record(&r, "transfer", "2RS99999JJ999999J")["refs"],
        json!([{"type": "transfer", "external_id": "2RS99999JJ999999J"}])
    );
}

#[test]
fn a_paypal_settlement_report_in_two_currencies_keeps_each_row_in_its_own_and_version_001_is_read()
{
    let euro = sb([
        "5PA55555EE555555E",
        "",
        "T0006",
        "2026/10/02 11:00:00 -0700",
        "CR",
        "8000",
        "EUR",
        "DR",
        "262",
    ]);
    let out = sb([
        "7WD66666FF666666F",
        "",
        "T0400",
        "2026/10/07 02:00:00 -0700",
        "DR",
        "7738",
        "EUR",
        "",
        "",
    ]);
    let r = stl(&[sold_ada(), euro, out]);
    assert_eq!(kinds(&r), [2, 0, 1, 2]);
    assert_eq!((r.fees["USD"], r.fees["EUR"]), (320, 262));
    let paid = record(&r, "payout", "7WD66666FF666666F");
    assert_eq!(
        (&paid["amount_minor"], &paid["currency"]),
        (&json!(7738), &json!("EUR"))
    );

    let old = file(
        Export::PaypalSettlement,
        &stl_text("001", &[sold_ada(), withdrawn()]),
    );
    assert_eq!(kinds(&old), [1, 0, 1, 1]);
    assert_eq!(
        record(&old, "payout", "7WD33333CC333333C")["amount_minor"],
        14505
    );
}

#[test]
fn a_header_only_paypal_settlement_report_is_no_activity_and_a_damaged_one_names_its_column() {
    assert!(stl(&[]).lines.is_empty());
    assert!(
        file(Export::PaypalSettlement, &stl_text("001", &[]))
            .lines
            .is_empty()
    );
    let damaged = stl_text("002", &[sold_ada().replace(",10000,", ",")])
        .replace(",\"gross_transaction_amount\"", "");
    let e = refused(Export::PaypalSettlement, &damaged);
    assert!(
        e.starts_with(
            "refusing this PayPal settlement report file: line 4: it has no gross_transaction_amount column"
        ),
        "{e}"
    );
    let twice = refused(
        Export::PaypalSettlement,
        &stl_text("002", &[sold_ada(), sold_ada()]),
    );
    assert!(
        twice.contains("line 6: the transaction_id repeats the one on line 5"),
        "{twice}"
    );
    let headless = stl_text("002", &[sold_ada()]).replacen("\"RH\"", "\"XH\"", 1);
    let e = refused(Export::PaypalSettlement, &headless);
    assert!(
        e.contains("its first row is not an RH report header"),
        "{e}"
    );
    let early = format!(
        "\"RH\",\"2026/10/08 02:00:00 -0700\",\"A\",\"ACCT00000000Q1\",\"002\"\n{}",
        sold_ada()
    );
    let e = refused(Export::PaypalSettlement, &early);
    assert!(
        e.contains("line 2: an SB row comes before the CH row"),
        "{e}"
    );
}
