# Quarter Watch fixtures (F5)

Fixed-clock scenarios that Quarter Watch v1 is built and tested against. They come before the engine, from the approved F5 spec. All data is made up. Nothing here runs by itself.

## Layout

- `inputs/`: synthetic payouts reports and bank CSVs, shared by the scenarios. Each pair was read through Quarter Flows (`quarter-money flows run` with the `payout_missing` and `payout_late` checks) when these fixtures were written. The pairs give:

  | Payouts file | Bank file | Answers |
  |---|---|---|
  | payouts | bank-missing | 1 landed, 1 late, 1 missing |
  | payouts | bank-all | 2 landed, 1 late |
  | payouts | bank-all-later | as bank-all, with different bytes |
  | payouts-two-late | bank-two-late | 2 late |
  | payouts-two-late | bank-one-late | 1 landed, 1 late |
  | payouts-six-missing | bank-none-of-six | 6 missing |
  | payouts | bank-refused | refused: the bank file has no date column |

- One folder per scenario:
  - `pipeline.toml`: the pipeline with its monitors and alert channels.
  - `scenario.toml`: the runs, each with a fixed clock (`at`, UTC) and the two input files to copy to `exports/payouts.csv` and `exports/bank.csv` before that run. Some scenarios also list mutes (`[[mute]]`), with `refused` naming what the refusal must say.
  - `expected-alerts.jsonl`: every line Watch must append to `alerts.jsonl`, in order, given as the fields that decide behaviour. The engine adds the rest: the format name, seq, prev_hash, hash, the rule hash, the inputs and the message.
  - `expected-runs.jsonl`: each monitor's state after each run.

## Fields in expected-alerts.jsonl

- `run`: the run (1-based) that writes the line.
- `status`:
  - `fired`: first sight;
  - `still_firing`: a new day while firing;
  - `resolved`: the one recovery notice;
  - `not_evaluated`;
  - `mute_ended`;
  - `delivery_failed`.
- `notify`:
  - `now`;
  - `digest`: a warning or info, or past the paging budget;
  - `muted`: evaluated, notice suppressed;
  - `none`.
- `dedup_key`: monitor:entity:day, lower-cased, as in Watch v0. A notice (`resolved`, `mute_ended`) adds its status, monitor:entity:day:status, so a recovery on a day the monitor also fired is not dropped as a repeat. Within one scenario no two lines share a key.
- The entity is a payout id for `check_failed`, the output path for `rows`, the source id for `stale_input`, and the pipeline name for `run_failed`.
- `fired_for_hours` and `cleared_by_run`: on a recovery notice.

## Scenarios

| Folder | What it pins |
|---|---|
| 01-check-failed | An event monitor fires on first sight. A repeat in the same day only counts. An error re-notifies every 24 hours, at most 3 times. One recovery notice. |
| 02-rows-threshold | A rows monitor fires after 2 breaching runs and resolves after 2 clean ones. A warning goes to the digest. |
| 03-stale-input | A source unchanged for 3 runs breaches; it fires after 2 breaching runs, and resolves after 2 clean ones once the file changes. |
| 04-not-evaluated | A refused source fails the run. The monitors that needed it are not evaluated, never passed, and are listed on the run_failed alert. |
| 05-mute | A mute keeps evaluating and ends with one notice. Over 30 days, or with no reason, a mute is refused. |
| 06-paging-budget | Six error alerts in one day: five notify, the sixth goes to the digest. |
| 07-secrets | A webhook URL, a password or an SMTP URL in the file is refused at its line, and the value is never printed. |
| 08-delivery | Email and Slack against local stand-ins. No amount or description leaves the machine unless `send_amounts = true`. A failed Slack delivery is recorded and alerted, and email still goes. |
| 09-chain | The alert chain verifies; a changed, removed or copied line fails it, naming the line. |

## Decided here, where the spec left room (for Engineering-PM's review)

1. **Re-notify and the daily dedup key.**
   - A firing monitor writes one `still_firing` line per new day.
   - Within a day, a repeat sighting writes no line. It only raises the count in `runs.jsonl`.
   - An error's daily line notifies when 24 hours have passed since its last notice, at most 3 times. After that its lines say `notify: none`.
   - Critical works the same way at 4 hours.
2. **A warning's recovery** goes to the digest, like the warning itself.
3. **stale_input's count includes the run that sees the file first.** So with `unchanged_runs = 3`, the third run with the same bytes is the first breach, and the alert fires on the fourth.
4. **A rows monitor's entity is the output path.** `observed` is the count of matching rows, and `threshold` is `more_than`.
5. **A mute's daily lines say `notify: muted`.** When the mute ends while the monitor still fires, the next run writes one `mute_ended` line, which notifies, in place of that day's `still_firing` line.
6. **The paging budget takes alerts in payout-file order** within a run.
7. **A failed delivery is a `delivery_failed` line** under the monitor id `watch-delivery`. It names the channel and the alert it was for, and it notifies no one, so a broken channel cannot loop.
8. **A notice has its own dedup key** (monitor:entity:day:status), so it never collides with the alert line it closes.
