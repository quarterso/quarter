---
name: reconcile-payouts
description: Tie Stripe payouts to the transactions inside them and to the bank deposits they became, and say plainly which landed, which are late, short or missing, and which cannot be proved yet. Use for month-end, "did all my Stripe money arrive", payout reconciliation, or matching a bank statement to Stripe.
---

# Reconcile payouts

Part of Quarter Guard, Quarter's money skills. Quarter Proofs (`quarter-money proofs payouts`) checks payouts against the bank; until then
this skill walks through the same checks by hand.

## The three links

1. **Payout to its transactions.**
   - A payout's amount is the net of the balance transactions it settled: charges less refunds, fees, disputes and
     adjustments.
   - Get them from Stripe's payout reconciliation report, or by listing balance transactions filtered by payout.
   - The report covers automatic payouts only. With manual payouts, Stripe cannot say which transactions a payout
     held.
2. **Payout to the bank deposit.**
   - Match by the payout id when the bank line shows it.
   - Otherwise match only an exact amount in the same currency, posted on the expected arrival date or within a
     short window after it, and only when that bank credit is the one candidate for that payout and the payout is
     its one candidate.
   - Two payouts of the same amount in the same window cannot be told apart by amount. Say so; do not pick one.
3. **Deposit to the books.** A bookkeeping deposit or journal entry should cite the payout id, so the books link
   to it by id, not by amount.

## Answers to give, one per payout

| Answer | When |
|---|---|
| landed | the matching credit posted on or before the expected date |
| late | it posted after the expected date (say how many business days) |
| short or over | a credit cites the payout but the amount differs (say both amounts) |
| missing | no credit, and the bank data covers the whole window |
| not proved | the bank data ends before the window closes, or several credits fit |
| failed | Stripe marks it failed or canceled, or reversed it: no deposit is expected |

## Rules

- Use only figures from the files or the API. Never estimate a missing amount.
- Compare amounts in minor units and in one currency. A deposit converted by the bank cannot be compared to the
  payout amount; say it was converted.
- Business days follow the Fed calendar (see `business-days-and-arrivals`).
- Keep bank descriptions out of reports you share. They can name people. Dates, amounts and references are
  enough.

## What this does not cover

- Stripe Connect platforms paying out to many accounts.
- Instant payout fees and debit-card payouts.
- Books other than a simple deposit per payout.

## Sources

- Stripe, Payout reconciliation report (automatic payouts only).
  https://docs.stripe.com/reports/payout-reconciliation (read 2026-12-03)
- Stripe, Balance report types, including the Payouts report's columns.
  https://docs.stripe.com/reports/report-types/balance (read 2026-12-03)
