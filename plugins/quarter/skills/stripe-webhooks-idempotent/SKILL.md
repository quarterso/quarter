---
name: stripe-webhooks-idempotent
description: Build a Stripe webhook endpoint that verifies signatures, survives duplicates, retries and out-of-order events, and makes safe retried API calls with idempotency keys. Use when writing or reviewing a /webhook route, Stripe event handling, or any code that creates charges, refunds or payouts.
---

# Idempotent Stripe webhooks

Part of Cent, Quarter's finance-engineering skills.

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
