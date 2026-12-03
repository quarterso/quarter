---
name: double-entry-ledger
description: Design a small double-entry ledger in an app database (accounts, transactions and entries that always balance, append-only, with reversals instead of edits). Use when an app tracks balances, wallets, credits, payouts owed, or Stripe money movements in its own tables.
---

# A simple double-entry ledger

Part of Cent, Quarter's finance-engineering skills.

## Rules

1. **Three tables:** accounts, transactions, and entries. A transaction is one business event. It has two or
   more entries, each moving an integer amount in minor units into or out of one account.
2. **Every transaction balances.** Per currency, its entries sum to zero (debits equal credits). Check this in
   the same database transaction that writes them, and refuse to commit otherwise.
3. **Append-only.** Never update or delete a posted entry. Fix a mistake with a new transaction that reverses the
   old one (same entries, opposite signs), then post the right one. The history is the audit trail.
4. **Balances come from entries.** An account's balance is the sum of its entries. If you cache balances, update
   the cache in the same transaction, and recompute it from entries on a schedule to prove it still matches.
5. **One currency per entry**, and no entry with amount 0.
6. **Every transaction carries an idempotency key and its source.** For example the Stripe balance transaction id
   `txn_...`, with a unique constraint, so replaying a webhook cannot post twice.
7. **Pending and posted are separate.** Keep money you expect apart from money that settled: a pending state, or
   separate accounts such as "payouts in transit".

## Schema sketch (SQL)

```sql
CREATE TABLE accounts (id TEXT PRIMARY KEY, name TEXT NOT NULL, currency TEXT NOT NULL,
                       kind TEXT NOT NULL CHECK (kind IN ('asset','liability','equity','income','expense')));
CREATE TABLE transactions (id TEXT PRIMARY KEY, idempotency_key TEXT NOT NULL UNIQUE, source_ref TEXT,
                           occurred_on DATE NOT NULL, description TEXT, posted_at TIMESTAMP NOT NULL);
CREATE TABLE entries (transaction_id TEXT NOT NULL REFERENCES transactions(id),
                      account_id TEXT NOT NULL REFERENCES accounts(id),
                      amount BIGINT NOT NULL CHECK (amount <> 0),   -- signed, minor units; debit positive
                      currency TEXT NOT NULL);
-- In application code, inside the same transaction: SUM(amount) GROUP BY currency must be 0 for the new
-- transaction_id, or roll back.
```

## Stripe money in a ledger (one common mapping)

| Event | Entries (debit +, credit -) |
|---|---|
| Charge succeeds | Stripe balance +gross; Revenue -gross |
| Stripe fee | Fees expense +fee; Stripe balance -fee |
| Refund | Revenue +amount (or Refunds +amount); Stripe balance -amount |
| Payout created | Payouts in transit +amount; Stripe balance -amount |
| Payout lands at the bank | Bank +amount; Payouts in transit -amount |

Stripe's balance transactions already list each movement with its `reporting_category`, so they are a good
source for these entries.

## What this does not cover

- Accounting standards: revenue recognition (ASC 606), accruals, deferred revenue.
- Multi-currency revaluation and FX gains or losses.
- Tax. Have an accountant review the chart of accounts before the books matter.

## Sources

- Standard double-entry bookkeeping (each transaction's debits equal its credits).
- Stripe, Balance transaction types and reporting categories.
  https://docs.stripe.com/reports/reporting-categories
