// SPDX-License-Identifier: Apache-2.0
// Each as its publisher documents it, with a row; wordings vary by store and by fields chosen.
const OTHERS: [(&str, &str); 5] = [
    (
        "Company Account,Merchant Account,Psp Reference,Merchant Reference,Payment Method,Creation Date,Type,\
         Modification Reference,Gross Currency,Gross Debit (GC),Gross Credit (GC),Exchange Rate,Net Currency,\
         Net Debit (NC),Net Credit (NC),Commission (NC),Batch Number\n\
         Acme,AcmeECOM,4410,R-1,mc,2026-03-02 10:00:00,Settled,4410,EUR,,20.00,1,EUR,,19.40,0.60,7\n",
        "Adyen settlement details",
    ),
    (
        "Payout Date,Status,Charges,Refunds,Adjustments,Reserved Funds,Fees,Retried Amount,Total,Currency\n\
         2026-03-04,paid,80.00,0.00,0.00,0.00,-2.62,0.00,77.38,CAD\n",
        "Shopify Payments payouts",
    ),
    (
        "Transaction Date,Type,Order,Card Brand,Payout Status,Payout Date,Payout ID,Available On,Amount,Fee,Net,\
         VAT,Currency\n2026-03-01 09:00:00 +0000,charge,#17,mastercard,paid,2026-03-04,55,2026-03-03,80.00,2.62,\
         77.38,0.00,GBP\n",
        "Shopify Payments transactions",
    ),
    (
        "Date,Time,Time Zone,Name,Type,Status,Currency,Gross,Fee,Net,Transaction ID,Balance Impact\n\
         03/01/2026,08:00:00,EST,Ren Oake,Website Payment,Completed,USD,30.00,-1.17,28.83,7XQ1,Credit\n",
        "PayPal activity download",
    ),
    (
        "\"Date\",\"Time\",\"TimeZone\",\"Name\",\"Type\",\"Status\",\"Currency\",\"Gross\",\"Fee\",\"Net\",\
         \"Transaction ID\"\n\"03/01/2026\",\"08:00:00\",\"PST\",\"Ren Oake\",\"Refund\",\"Completed\",\"USD\",\
         \"-30.00\",\"0.00\",\"-30.00\",\"7XQ2\"\n",
        "PayPal activity download",
    ),
];
