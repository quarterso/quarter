# Quarter Proofs webhooks: did the app process every event, once and in order?

Export your processor's events (JSON lines from its CLI or API) and your app's processed-event log (CSV with
`event_id` and `processed_at`), then:

```sh
quarter-money proofs webhooks events.jsonl processed-events.csv
```

Every event gets one answer: processed, pending (the processor's retries may still deliver it), missed, at risk
(missed and 25 to 30 days old, before the processor's 30-day window closes), duplicate, out of order (an older event
for an object processed after a newer one for it), unknown (processed but not in the export), or not proved when the
files do not cover the event. The answers, each citing the lines in both files, go to `answers.csv` in a new folder
next to the log, with hash-chained receipts. Nothing from an event's payload is written, and nothing leaves your
machine. Exit 0 when every event is processed or pending, 1 when any needs a look, 2 when a file cannot be read.

`run.sh` runs it on the synthetic files in `../../fixtures/events/`: 19 answers across every outcome, and a customer
email in the payload that never reaches an answer.
