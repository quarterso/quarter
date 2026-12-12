# Gross to net: scenarios

Synthetic files for Quarter Proofs' gross-to-net job (F3, `quarter-money proofs gross-to-net`), written before the code. Every company, customer and id is
invented. `payout-reconciliation.csv` is the processor's itemized payout reconciliation report; `payouts.csv` is its
payouts report. `expected.json` holds the answer for each payout, worked out by hand in minor units.

| Payout | What it shows | Answer |
|---|---|---|
| po_GTN1Ties | Three charges and a refund; the fees come off each charge | ties: 399.00 gross, 25.00 refunded, 12.47 in fees, 361.53 paid out |
| po_GTN2Dispute | A charge disputed in full, with its 15.00 dispute fee, and one more charge | ties: 47.58, after the 500.00 dispute and 32.42 in fees |
| po_GTN3Off | Two charges add up to 310.12, but the payout is 300.12 | off by 10.00, with both rows named |
| po_GTN4NoRows | A payout with no itemized rows in the reconciliation report | not proved: no rows to add up |
| po_GTN5NoPayout | Itemized rows for a payout the payouts report does not hold | listed under rows without a payout |
| po_GTN6Yen | A yen charge: zero-decimal currency, so 12000 is 12000 yen | ties: 11568 yen after 432 in fees |
| po_GTN7Adjust | A charge and a 1.00 balance adjustment (the other bucket) | ties: 290.00 |
| po_GTN8Negative | Refunds and fees exceed charges, so the payout is a debit of 111.46 from the bank | ties: -111.46 |
| po_GTN9DisputeWon | A charge, its dispute (with the 15.00 fee) and the dispute won back, all in one payout; the fee is not assumed returned | ties: 198.32, disputes net to zero |

Rules the job must keep: amounts stay in minor units, with the currency's own exponent; the payout amount is what reaches the bank, so a negative payout is a debit; a row's net is its gross
less its fee; refunds, disputes and other categories are counted apart from charges; a description or customer name
never reaches an output.
