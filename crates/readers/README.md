# readers

Quarter's file readers. Each reads one kind of finance export into records of the `schema` crate's one shape, and each record from a line-based file carries the line it came from.

- `files`: bank files: OFX and QFX, BAI2, camt.053 and NACHA, told apart by their first bytes.
- `csv`: bank statement CSVs, with the columns found from the header.
- `files::processor`: Stripe balance change and payout reconciliation reports.
- `files::seller`: Shopify payouts and payout transactions, PayPal activity and settlement, Adyen settlement details and Amazon settlement reports.
- `books`: QuickBooks and Xero general ledger, journal, trial balance and account list exports.
- `vendors`: vendor lists.
- `check`: what a file is and every problem in it at once.

A reader refuses a file it cannot read whole, and the refusal names the line and the reason. What a file cannot prove (for example, a Shopify export without its Order column cannot tie a refund to its sale) is returned as `not_proved`, never guessed.

Quarter's API clients for live providers are not in this crate. See EXCLUDED.md at the repository root.
