# Quarter Watch example

A monitor on a pipeline's outputs. The pipeline matches three payouts against a bank file and runs a
`payout_missing` check; the monitor raises an **error** alert when that check fails and clears it when
every payout has landed. All data is synthetic and nothing leaves the machine.

```sh
cargo build --locked
sh examples/watch/run.sh
```

`run.sh` does two runs at a fixed clock:

1. with `bank-missing.csv` in place, `po_1WatchMissing` is absent, the check fails, and the monitor
   fires (`payouts-missing=firing`);
2. with `bank-all.csv` in place, the payout has landed, the check passes, and the monitor resolves
   (`payouts-missing=clean`) with one recovery notice.

It then verifies the hash chain, shows that nothing is still open, and writes `dashboard.html`. A rerun
from an empty folder at the same clock is byte-identical.

## The commands

```sh
quarter-money watch check pipeline.toml              # check the file, its monitors and its schedule
quarter-money watch run pipeline.toml                # run on the [schedule] in the foreground, one line a run
quarter-money watch run pipeline.toml --at TIME      # run once at a fixed UTC instant (used here)
quarter-money watch alerts .                         # list the alerts beside the runs
quarter-money watch alerts . --open                  # only monitors still firing
quarter-money watch alerts verify .                  # re-check the chain; a changed or removed line fails it
quarter-money watch dashboard .                      # one static HTML page of what ran and what fired
quarter-money watch mute . payouts-missing --for 7d --why "vendor outage, tracked in OPS-123"
quarter-money watch unmute . payouts-missing
```

## Running it unattended

`quarter-money watch run` runs in the foreground and stops with Ctrl-C; nothing runs by itself. To drive it
on a timer, add a cron entry of your own, for example once a day at 06:00:

```cron
0 6 * * * cd /path/to/folder && QUARTER_INGEST_BIN=/path/to/quarter-ingest quarter-money watch run pipeline.toml --at "$(date -u +\%Y-\%m-\%dT\%H:00:00Z)" >> watch.log 2>&1
```

Hosted scheduled runs are Quarter Cloud, not this tool.
