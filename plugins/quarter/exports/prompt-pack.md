# Quarter Guard prompt pack

Generated from the Quarter Guard money skills (plugins/quarter/skills) by export_skills.py. Edit the skills, not this file.

Paste one block at the start of a chat to give the assistant that skill.

## business-days-and-arrivals

````text
Follow these rules for this task (Compute US bank business days, Federal Reserve holidays and when a payout or ACH payment should arrive. Use when code adds "2 business days", schedules a payout, decides a payment is late, or checks a bank statement date.)

# Business days and arrivals

Part of Quarter Guard, Quarter's money skills.

## Rules

1. **A US bank business day is a weekday that is not a Federal Reserve holiday.** Weekends and holidays move no
   ACH money. Never add calendar days and call them business days.
2. **The Fed's holiday rules:**
   - A holiday on a Sunday closes the Fed the following Monday.
   - A holiday on a Saturday is not moved: the Reserve Banks are open the Friday before. Only the Board of
     Governors closes that Friday.
   - So in 2026, July 4 is a Saturday and July 3 is still a business day. In 2027, July 4 is a Sunday and July 5
     is not.
3. **The holidays:** New Year's Day, Martin Luther King Jr.'s Birthday, Washington's Birthday, Memorial Day,
   Juneteenth, Independence Day, Labor Day, Columbus Day, Veterans Day, Thanksgiving Day and Christmas Day.
   - 2026: Jan 1, Jan 19, Feb 16, May 25, Jun 19, Jul 4 (Sat), Sep 7, Oct 12, Nov 11, Nov 26, Dec 25.
   - 2027: Jan 1, Jan 18, Feb 15, May 31, Jun 19 (Sat), Jul 4 (Sun, so closed Jul 5), Sep 6, Oct 11, Nov 11,
     Nov 25, Dec 25 (Sat).
   - Use a tested calendar function and check it against the Fed's K.8 page each year. Do not paste a list and
     forget it.
4. **Keep dates and instants apart.**
   - A posting date, value date or payout arrival date is a calendar date with no time.
   - A timestamp is an instant in UTC.
   - Turn a timestamp into a business date in the bank's own time zone, not the server's.
5. **Stripe payouts carry an expected arrival date.**
   - It is `arrival_date` on the payout, and `payout_expected_arrival_date` in the Payouts report (a UTC date).
   - Compare the bank's posting date with that date. A credit a business day or two later is late, not missing.
   - Quarter's own rule looks from the expected date up to 3 business days after it. That is Quarter's choice, not
     a Stripe or Nacha rule.
6. **"Missing" needs evidence.** Call a payment missing only when the bank data covers the whole window. If the
   statement ends before the window closes, the honest answer is "not yet known".

## Python

```python
from datetime import date, timedelta

def business_days_after(day: date, n: int, holidays: set[date]) -> date:
    """The day n business days after day (holidays: the Fed's observed closures)."""
    while n:
        day += timedelta(days=1)
        if day.weekday() < 5 and day not in holidays:
            n -= 1
    return day
```

Quarter's open repository has a tested version: `verify/fedcal.py` (holidays, observed dates and business days)
and `verify/arrivals.py` (expected arrival times by bank).

## What this does not cover

- Same Day ACH submission windows and FedACH processing times. Take them from the Fed's FedACH schedule and your
  bank's own cutoffs, which can be earlier.
- Fedwire hours, card settlement timing, and RTP or FedNow (they run every day).
- Non-US calendars (TARGET2, UK bank holidays and others).

## Sources

- Federal Reserve, K.8 Holidays Observed by the Federal Reserve System 2026-2030.
  https://www.federalreserve.gov/aboutthefed/k8.htm (read 2026-12-03)
- Stripe, Payouts report columns (`payout_expected_arrival_date`: "Dates in UTC").
  https://docs.stripe.com/reports/report-types/balance (read 2026-12-03)
- Nacha, Same Day ACH. https://www.nacha.org/same-day-ach
````

## double-entry-ledger

````text
Follow these rules for this task (Design a small double-entry ledger in an app database (accounts, transactions and entries that always balance, append-only, with reversals instead of edits). Use when an app tracks balances, wallets, credits, payouts owed, or Stripe money movements in its own tables.)

# A simple double-entry ledger

Part of Quarter Guard, Quarter's money skills.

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
````

## money-in-minor-units

````text
Follow these rules for this task (Store, add, split, round and display money correctly, as integers in minor units (cents). Use whenever code handles prices, balances, Stripe amounts, invoices or currency, or someone reaches for a float, toFixed, or parseFloat on an amount.)

# Money in minor units

Part of Quarter Guard, Quarter's money skills. Read-only advice; it changes nothing by itself.

## Rules

1. **Keep every amount as an integer in the currency's minor unit**, with its currency code beside it:
   `{"amount": 1999, "currency": "usd"}` is $19.99. Never a float. `0.1 + 0.2 != 0.3` in binary floating point.
2. **The minor unit depends on the currency.** Most have two decimals. Stripe's API takes amounts in the minor
   unit: `1000` charges 10 USD, `10` charges 10 JPY. Stripe's zero-decimal currencies are BIF, CLP, DJF, GNF,
   JPY, KMF, KRW, MGA, PYG, RWF, UGX, VND, VUV, XAF, XOF and XPF. Look the exponent up; never assume 2.
3. **Stripe's special cases:**
   - ISK and UGX are sent as two-decimal values whose decimals are always 00 (5 ISK is `500`).
   - HUF and TWD charge with two decimals, but a manual payout must be divisible by 100.
4. **Outside Stripe, use the ISO 4217 minor-unit column.** Some currencies have three decimals, for example BHD,
   KWD, JOD, OMR and TND. On-chain tokens have their own `decimals` (USDC has 6); keep base units as integers.
5. **Parse text amounts exactly, and refuse what does not fit.** Use `Decimal` in Python, or split the string
   yourself in JavaScript. Never use `parseFloat` or `Number()`. An amount with more decimals than the currency
   allows is an error, not something to round silently.
6. **Round once, on purpose, and say which rule.** Half-even (banker's) and half-up give different cents. Tax and
   invoicing rules often name one. Round at the end of a line or total, not at every step.
7. **When you split an amount, the parts must add back to the total.** $100.00 in three is 3334, 3333 and 3333
   cents. Give the leftover cents to parts in a fixed order (largest remainder first, or first parts first).
8. **Never add amounts in different currencies.** Converting is a separate, dated step with a named rate.
9. **Format only for display, at the edge** (`Intl.NumberFormat`, `babel.numbers`), never in storage or maths.

## Python

```python
from decimal import Decimal

EXPONENT = {"jpy": 0, "krw": 0, "bhd": 3, "kwd": 3}  # default 2; fill from ISO 4217 or Stripe's list

def to_minor(text: str, currency: str) -> int:
    scaled = Decimal(text.strip()).scaleb(EXPONENT.get(currency.lower(), 2))
    if scaled != scaled.to_integral_value():
        raise ValueError(f"{text} has more decimals than {currency.upper()} allows")
    return int(scaled)

def split(total: int, parts: int) -> list[int]:
    base, left = divmod(total, parts)
    return [base + (1 if i < left else 0) for i in range(parts)]  # sums to total

assert split(10000, 3) == [3334, 3333, 3333]
```

## TypeScript

```ts
// Integers in minor units. Number is exact up to 2^53 - 1 (about 90 trillion dollars in cents); use bigint beyond.
function toMinor(text: string, exponent = 2): number {
  const m = /^(-?)(\d+)(?:\.(\d+))?$/.exec(text.trim());
  if (!m) throw new Error(`not an amount: ${text}`);
  const frac = m[3] ?? "";
  if (frac.length > exponent) throw new Error(`${text} has more than ${exponent} decimals`);
  const value = Number(m[2] + frac.padEnd(exponent, "0"));
  return m[1] ? -value : value;
}
```

## What this does not cover

- Exchange rates and currency conversion.
- Tax rounding rules for a given country or state.
- Accounting presentation (for example ASC 606 revenue recognition).

## Sources

- Stripe, Supported currencies: minor units, zero-decimal list and special cases. https://docs.stripe.com/currencies
  (read 2026-12-03)
- ISO 4217 currency codes and minor units, maintained by SIX for ISO.
  https://www.six-group.com/en/products-services/financial-information/data-standards.html
````

## reconcile-payouts

````text
Follow these rules for this task (Tie Stripe payouts to the transactions inside them and to the bank deposits they became, and say plainly which landed, which are late, short or missing, and which cannot be proved yet. Use for month-end, "did all my Stripe money arrive", payout reconciliation, or matching a bank statement to Stripe.)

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
````

## stripe-app-sync

````text
Follow these rules for this task (Keep Stripe subscriptions and an app's own database in sync, so customers who pay get access and those who do not lose it. Use when building checkout, subscription or entitlement code, deciding who has access, or debugging "paid but no access" and "access but not paid".)

# Stripe and your database, in sync

Part of Quarter Guard, Quarter's money skills.

## Rules

1. **Link one Stripe customer to one account.**
   - Store `stripe_customer_id` on your account row, with a unique constraint.
   - Create the customer once, with an `Idempotency-Key`, so a double click cannot make two.
2. **Grant access from subscription status, never from a redirect.**
   - A customer can pay and never reach your success page, so fulfil from webhooks.
   - Stripe says webhooks are required for subscriptions and for delayed payment methods.
3. **Map each status to access, in one function, on purpose:**

   | Status | Meaning (Stripe) | Usual access |
   |---|---|---|
   | `trialing` | in a trial; safe to provision | yes |
   | `active` | in good standing | yes |
   | `incomplete` | first payment pending; 23 hours to succeed | not yet |
   | `incomplete_expired` | first payment never succeeded; no billing | no |
   | `past_due` | latest invoice failed or not attempted; retries continue | your grace policy |
   | `unpaid` | retries ended; Stripe stopped trying | no |
   | `canceled` | ended | no |
   | `paused` | trial ended with no payment method; no invoices | no |

   `active` does not always mean every invoice is paid. Stripe can also keep Entitlements per feature; if you use
   them, read the active entitlements instead of this table.
4. **Update from these events, but treat each as a hint.**
   - Events: `checkout.session.completed`, `customer.subscription.created`, `.updated` and `.deleted`,
     `invoice.paid`, `invoice.payment_failed`.
   - On each one, fetch the subscription from the API and save its current status.
   - Events arrive out of order and more than once. See `stripe-webhooks-idempotent`.
5. **Reconcile on a schedule.**
   - Nightly, list subscriptions from Stripe and compare them with your access table by customer id.
   - Report the two bad cases: paid but no access, and access but not paid.
   - Webhooks get missed (an outage, a bad deploy). Reconciliation is what catches it.
6. **Keep personal data out of the comparison output** where you can: customer ids, not emails. Match on email
   only as a fallback, and say when you did.

## What this does not cover

- Usage-based billing meters and invoice line maths.
- Several subscriptions per customer, or seats.
- Tax, and Stripe Connect.

## Sources

- Stripe, How subscriptions work: statuses and their meanings, the 23-hour window, entitlements.
  https://docs.stripe.com/billing/subscriptions/overview (read 2026-12-03)
- Stripe, Fulfill orders: "Webhooks are required for fulfillment".
  https://docs.stripe.com/checkout/fulfillment (read 2026-12-03)
- Stripe, Receive Stripe events in your webhook endpoint. https://docs.stripe.com/webhooks (read 2026-12-03)
````

## stripe-webhooks-idempotent

````text
Follow these rules for this task (Build a Stripe webhook endpoint that verifies signatures, survives duplicates, retries and out-of-order events, and makes safe retried API calls with idempotency keys. Use when writing or reviewing a /webhook route, Stripe event handling, or any code that creates charges, refunds or payouts.)

# Idempotent Stripe webhooks

Part of Quarter Guard, Quarter's money skills.

## Rules

1. **Verify the signature against the raw request body.**
   - Stripe signs the exact bytes it sent. A framework that parses JSON first and re-serialises it breaks the
     check.
   - Express: `express.raw({ type: "application/json" })` on the webhook route only. Then
     `stripe.webhooks.constructEvent(req.body, req.headers["stripe-signature"], endpointSecret)`.
   - Python: `stripe.Webhook.construct_event(payload, sig_header, endpoint_secret)`, with `payload` as the raw
     bytes.
2. **Keep the timestamp check.**
   - The libraries reject events older than 5 minutes by default. Never set the tolerance to 0: that turns the
     recency check off.
   - Keep the server clock synced (NTP).
3. **Answer 2xx fast, then do the work.** Return before slow work (emails, accounting syncs). Put the event on a
   queue or table and process it after.
4. **Process each event once.**
   - Store `event.id` in a table with a unique constraint, in the same database transaction as the work.
   - If the insert conflicts, the event was already handled: return 2xx and stop.
   - Stripe can also send two separate Event objects for one change. Where that matters, deduplicate on
     `data.object.id` plus `event.type` too.
5. **Never depend on event order.**
   - Stripe does not guarantee delivery order. One subscription can produce `customer.subscription.created`,
     `invoice.created`, `invoice.paid` and `charge.created` in any order.
   - Do not use `created` to order events (distinct events can share a second).
   - When the current state matters, fetch the object from the API.
6. **Expect retries.** In live mode Stripe retries a failed delivery for up to three days with exponential
   backoff; a sandbox retries fewer times. A handler that is not idempotent will run again.
7. **Listen only to the event types you handle.** Fewer types means less to get wrong.
8. **Make your own writes retry-safe.**
   - Send an `Idempotency-Key` header on every POST that creates or changes something. Use a V4 UUID, or a key
     derived from your own record id. Keys are up to 255 characters.
   - Never put an email or other personal data in a key.
   - Reusing a key with different parameters is an error. Stripe may prune keys once they are at least 24 hours
     old, so a much later retry can create a new object.

## Sketch (Python, any framework)

```python
def handle(raw: bytes, sig: str) -> int:
    event = stripe.Webhook.construct_event(raw, sig, ENDPOINT_SECRET)  # raises on a bad signature
    with db.transaction() as tx:
        if not tx.insert_ignore("stripe_events", id=event["id"], type=event["type"]):
            return 200  # seen before
        tx.insert("jobs", kind=event["type"], object_id=event["data"]["object"]["id"])
    return 200  # a worker processes jobs and refetches objects from the API
```

## What this does not cover

- Stripe Connect specifics (events from connected accounts carry `account`).
- Event destinations other than webhook endpoints (for example Amazon EventBridge).
- Fulfilment and access decisions: see the `stripe-app-sync` skill.

## Sources

- Stripe, Receive Stripe events in your webhook endpoint: signatures, the 5-minute tolerance, raw body, retries,
  ordering, duplicates. https://docs.stripe.com/webhooks (read 2026-12-03)
- Stripe, Idempotent requests: key format, 255 characters, no personal data, pruning after 24 hours.
  https://docs.stripe.com/api/idempotent_requests (read 2026-12-03)
````
