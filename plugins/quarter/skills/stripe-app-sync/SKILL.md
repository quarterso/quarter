---
name: stripe-app-sync
description: Keep Stripe subscriptions and an app's own database in sync, so customers who pay get access and those who do not lose it. Use when building checkout, subscription or entitlement code, deciding who has access, or debugging "paid but no access" and "access but not paid".
---

# Stripe and your database, in sync

Part of Cent, Quarter's finance-engineering skills.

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
