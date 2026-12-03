# Formats, and what each reader was tested on

**Real** means a file the provider's own product made, from a sandbox or demo company. **Sample** means a file a publisher or an open-source project offers, not confirmed as product output. **Ours** means a test file Quarter wrote. **Doc** means only the publisher's description was available.

Sample counts were measured on 2026-12-01 against an earlier build of these readers (Quarter engine 789c399), over a local collection of public sample files that is not part of this repository.

| `--as` | Format | Tested on | Result |
|---|---|---|---|
| bank-file | OFX and QFX | Sample (29), ours | 12 of 29 samples read, 2 more with rows skipped |
| bank-file | BAI2 | Sample (23), ours | 4 of 23 read |
| bank-file | camt.053 | Sample (19 run), ours | 7 of 19 read |
| bank-file | NACHA ACH | Sample (48, one per SEC code), ours | 30 of 48 read, 4 more with rows skipped |
| csv | Bank statement CSVs | Sample (20 run); common US bank layouts rebuilt from public descriptions | 4 of 20 samples read; our rebuilt layouts read |
| stripe | Balance change from activity, itemized payout reconciliation | Doc, 1 sample, ours | Our files and the sample read; no Stripe-made file tested |
| shopify-payouts | Shopify Payments payouts | Doc, 3 samples | Reader exists; sample results not recorded |
| shopify-payout-transactions | Shopify Payments payout transactions | Doc, ours | Ours read |
| paypal-activity | PayPal activity download | **Real** (one business sandbox download) | Reader exists; result on the real file not recorded |
| paypal-settlement | PayPal settlement report | Doc | Reader exists; no file to test |
| adyen-settlement-details | Adyen settlement details | Doc, 25 samples | Reader exists; sample results not recorded |
| amazon-settlement | Amazon flat file V2 settlement | Doc, 6 samples, ours | Reader exists; ours read |
| books | QuickBooks Online general ledger, account list, journal, trial balance | Ours, described by third parties | Ours read; no real file tested |
| books | Xero general ledger, journal, trial balance, chart of accounts | **Real** (Xero demo company), ours | Ours read; the real general ledger detail and chart of accounts exports are refused today |
| vendors | Vendor lists | Ours | Ours read |

Not read at all: MT940, QIF, camt.052 and camt.054, IIF, NetSuite, Square.

Before any number here is quoted anywhere, rerun it on this repository's build.
