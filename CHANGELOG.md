# Changelog

Changes to the crates in this repository are listed here. Versions follow semantic versioning. While the version is below 1.0.0, a minor version may change the public API. The receipt format carries its own version in its signing prefix, `open-finance-receipt/1`. A change to the signed bytes will change that number.

## Unreleased

## 0.4.0 (2026-12-12)

- **If you use the Claude Code plugin with its default setting, change one thing first.** The plugin starts a command
  from your PATH. Its default name is now `quarter-money`, and it never falls back to `quarter`. Set the plugin's
  "Quarter command" to the full path of `quarter-money.pyz`, or put `quarter-money` on your PATH. Until you do, the
  plugin's server does not start.
- **The command is now `quarter-money`.** It was `quarter`. The release has `quarter-money.pyz`, and a clone has
  `python/bin/quarter-money`. The old `quarter.pyz` and `python/bin/quarter` still work: they print one warning on
  stderr and run the same command, with the same output and exit code. They go away in 0.5.0, at least 30 days after
  this release. Why: a separate Quarter tool is taking the name `quarter`.
- If a script, an alias or an MCP setting names `quarter.pyz`, change it to `quarter-money.pyz`. The Claude Desktop
  bundle needs no change.
- Not changed: every job, its output and its exit codes, the MCP server's name, tools and answers, `quarter-ingest`,
  `quarter-guard`, `quarter-receipt`, and the engines tools.lock pins.

## 0.3.19 (2026-12-09)

- **tools.lock pins Quarter Proofs 0.3.21 and Quarter Ingest 0.3.12.** `proofs_cash` now chains daily and weekly bank
  statements into months on their balances, and the ledger checks read Xero's General Ledger Detail and Account
  Transactions exports. `read_file` returns the read's head beside its records: the format, transactions whose other
  side is not in the file, entries whose lines the file does not tell apart, accounts whose opening or totals are not
  stated, and a bank file's statements with the account masked to its last four digits. Over MCP an agent now sees the
  same warnings the command line prints. No new tools (twenty-eight). The asset sums are the releases' SHA256SUMS;
  engine_sha256 is computed from the unpacked, attestation-verified archives.

## 0.3.18 (2026-12-09)

- **`quarter mcp`: `proofs_cash`, and tools.lock pins Proofs 0.3.20.** Reconciles one bank account's statements to the
  books, month by month, for your proof of cash: each month, fiscal year and the trailing 12 months, and the tax
  return figures you type in. Every figure cites its lines. The server now has twenty-eight tools. The asset sum is
  the release's SHA256SUMS; engine_sha256 is computed from the unpacked, attestation-verified archive.
- Cargo.lock: serde, serde_core and serde_derive move from 1.0.229, which was yanked, to 1.0.230. No code
  change; cargo-deny refused the yanked versions.
- Not run on a demo ledger: Quarter Ingest 0.3.8 and 0.3.9 refuse the Xero demo company's ledger exports (General
  Ledger Detail and Account Transactions), so `proofs_cash` was tested on synthetic files only.

## 0.3.17 (2026-12-07)

- **`quarter mcp`: `proofs_after_close`, and tools.lock pins Proofs 0.3.19.** Did a closed month change after you
  closed it? `closed` and `later` are two trial balances at the same day; the tool runs the pinned engine's
  after-close check and answers as the command line does: every account `changed`, `new`, `gone` or `same`, with
  both balances and both lines. Both exports must use the same basis (accrual or cash). The server now has
  twenty-seven tools. The asset sum is the release's SHA256SUMS; engine_sha256 is computed from the unpacked
  archive.
- **`quarter mcp`: the file tools check argument shapes too.** `read_file`, `check_file` and `list_files` pass to the
  Ingest engine; a list given as `path` was answered "that path is not a file", and `list_files` ignored it and listed
  the whole shared folder. They now answer `path takes one string, not a list`, as every other tool does.
- **`quarter mcp` says when an argument has the wrong shape.** A string where a tool takes a list (`"books":
  "ledger.csv"`) was read letter by letter and refused as "no such file in the shared folder". It now says
  `books takes a list, even for one: write ["ledger.csv"], not "ledger.csv"`. A list where one file belongs, and a
  non-object where an object belongs, are refused the same way, before any path is looked up.

## 0.3.16 (2026-12-07)

- **tools.lock pins Ingest 0.3.9.** 0.3.9 reads every file as 0.3.8 did (its release ran a byte-for-byte comparison of
  the native binaries and the new wasm32-wasip1 build, and both answer as 0.3.8 on real demo-company exports); it adds
  that WebAssembly build and moves serde_json to 1.0.157 for RUSTSEC-2026-0649. The asset sums are the release's
  SHA256SUMS; each engine_sha256 is computed from the unpacked archive; fetch-engines verifies all three targets.
- **serde_json 1.0.157**, for RUSTSEC-2026-0649 (deserializing a `RawValue` from a `Map` skipped JSON validation). The
  crates here never build a `RawValue`, so no output changes; the dependency check fails on the advisory, so the lock
  moves.

## 0.3.15 (2026-12-07)

- **`quarter mcp`: `proofs_ap_aging` and `proofs_review`, and `accounts` on every ledger tool.** The server now has
  twenty-six tools. `proofs_ap_aging` runs the pinned engine's ap-aging check: does the payables aging summary tie to
  the A/P account, in total and by vendor, on the aging's own day? It takes books, aging, account and an optional
  opening trial balance, like `proofs_aging`. `proofs_review` runs the review check on a trial balance, with optional
  `suspense`, `undeposited` and `opening` account names. Every proofs tool that reads a general ledger (books_bank,
  feed, tie_out, close, flux, anomalies, 1099, schedule, payroll, aging and ap_aging) takes an optional `accounts`:
  the QuickBooks Online Account List, inside the folder, passed as `--accounts`. Each answers the same as the command
  line and refuses in its words. Through the tool, the QuickBooks Online sample company's real general ledger, read
  with its Account List, ties to its trial balance on all 46 accounts (run locally; the files are not in this
  repository). Before, that ledger was refused.
- **tools.lock pins Proofs 0.3.18, Ingest 0.3.8 and Guard 0.3.3.** Proofs 0.3.18 adds ap-aging and `--accounts`, uses
  a ledger's own opening balances, never ties an income or expense account across different periods, and reads
  through Ingest 0.3.8, which reads QuickBooks Online's current general ledger with its Account List, Xero Account
  Transactions, a Xero US trial balance and both A/P agings. Guard 0.3.3 finds money turned into a float inside an
  expression (`float(order.total) * 0.08`). The asset sums are each release's SHA256SUMS; each engine_sha256 is
  computed from the unpacked archive; fetch-engines verifies all three targets. The Proofs files this repository
  carries are the same in 0.3.18.

## 0.3.14 (2026-12-06)

- **A release cannot be cut on pins that lag.** `scripts/release-check.py --strict` now asks GitHub for each
  `tools.lock` engine's latest published release and fails when the pin is older, unless the entry says why in a
  `"held_back"` field, which it prints. If GitHub cannot be reached it fails rather than pass. Without `--strict` it
  skips that check and says so. Watch sat at 0.3.2 for three releases because nothing asked.
- **`scripts/verify-release.py` runs Quarter Watch from the downloaded archive.** It fetches quarterso/watch's
  `examples/watch-personal` at the tag the archive pins and checks that `quarter.pyz watch run` fires
  `new-subscriptions`.
- The two vendor demo-company aging exports added to python/tests/fixtures/ar in this release cycle are removed (their redistribution terms were not checked). Invented files in the same exact layouts take their place, the same as quarterso/ingest's fixtures; the real files are read only when QUARTER_REAL_EXPORTS names a folder holding them.

- **Every hub command runs its pinned engine.** Through 0.3.13, `quarter watch` and `quarter flows` ran copies kept
  inside this repository, not the pinned releases. The Watch copy (`python/quarter/watch/`) was Quarter Watch v0.3.2
  byte for byte, so `quarter watch run` refused the personal-statements monitor Watch added later ("unknown section
  statements"). The Flows copy (`python/quarter/pipeline/`) matched no Flows tag: nearest is v0.3.2, whose runner,
  spec and package files it matched, while its `execute.py` wrote the output table its own way. And `quarter ingest`
  ran the archive's own `quarter-ingest`, built from this repository's crates, which took the QuickBooks A/R aging
  CSV for a PayPal export and refused it, and refused the Xero aging workbook as "save it as CSV". Now `quarter ingest`, `quarter watch` and `quarter flows` hand
  their arguments to the release `tools.lock` pins, after checking its SHA-256, as `quarter proofs` already did. A
  missing or changed engine is refused with exit 2; `QUARTER_INGEST_BIN` no longer chooses what `quarter ingest`
  runs. The copies are deleted.
- **The bundle pins Quarter Watch 0.3.5 and Quarter Flows 0.3.3.** Watch 0.3.5 adds the personal-statements monitor
  (new subscriptions, price rises, duplicate charges over a folder of statements). Flows is now fetched and verified
  with the other engines and ships in the release archive's `engines/`.
- **The bundle now runs Quarter Proofs 0.3.17**, and so do `quarter proofs` and every proofs tool in `quarter mcp`.
  Its fixes: before, two different files with the same name could drop or double amounts in twelve checks (ap,
  spend, recurring, books-bank, feed, tie-out, flux, anomalies, schedule, aging, payroll and 1099). `close` could
  call a month ready with files that stop before it. `1099` dropped a payment that names no one. `journal` left out
  reconciliation rows that no entry holds. `recurring` told only part of a price rise, and one refund of several.
  `flux` called a month whose lines cancel out empty. Quarter Ingest stays 0.3.7. The Proofs files this repository
  carries did not change in 0.3.17.

## 0.3.13 (2026-12-06)

- **`quarter mcp` serves twenty-four tools: `proofs_aging` on Proofs 0.3.16.** Does the receivables aging summary tie
  to the A/R control account, in total and by customer, on the aging's own day? Equal totals that only offset are
  `total_offset` and never a tie; a customer on one side only, and ledger lines that name no customer, are their own
  answers. The account must be a name that does not start with a dash. The tool refuses what the command line refuses,
  in its words: an aging with no as-of day is refused by Quarter Ingest. The bundle now pins Proofs 0.3.16 and Quarter
  Ingest 0.3.7, which reads the aging summary. `quarter proofs` runs the same release, so it gains `aging` too. The
  Proofs files this repository carries are unchanged in 0.3.16.

## 0.3.12 (2026-12-06)

- **`quarter proofs` is the pinned Quarter Proofs release, with every check it has.** The command here was an older
  copy with three jobs (payouts, gross-to-net, webhooks). It now runs the release `tools.lock` pins, after checking
  its SHA-256, with the same arguments and exit code: seventeen jobs, among them books-bank, feed, tie-out, close,
  verify-pack, schedule, payroll and 1099. There is one Proofs command, not two, so a fix in Quarter Proofs reaches
  `quarter proofs` when the pin moves. A `quarter.pyz` with no `tools.lock` and `engines/` beside it refuses and says
  where they must be; it never falls back to another copy. The Flows pipeline steps still import the payouts and
  gross-to-net jobs in process; a test keeps those files byte for byte the pinned release's.

## 0.3.11 (2026-12-06)

- **0.3.10 was tagged and never published.** Its release build stopped at the new test that the Proofs copy is the
  pinned release's: the release workflow ran the tests without fetching the pinned engines, so that test could not
  run, and it no longer passes by skipping. The release build now fetches and verifies the engines before the
  tests. Release builds through 0.3.9 skipped 73 engine tests in that job without saying so; they run now. What
  0.3.10 held ships in 0.3.11.

## 0.3.10 (2026-12-06)

- **Fixed: `quarter proofs payouts` and a Quarter Flows payouts step called a converted payout landed.** This
  repository carries its own copy of three Quarter Proofs jobs, which `quarter proofs` and Flows' pipeline steps run
  in process, and nothing kept that copy in step with Quarter Proofs. So the fix in Proofs 0.3.15 (a bank credit in
  another currency that cites a payout is `not_proved`, never `landed`) had not reached them: both gave the old
  verdict through 0.3.9. The copy is now the 0.3.15 files, and a test fails if any shared file differs from the
  pinned release's. `quarter mcp` was not affected: it runs the pinned release itself.
- **`quarter mcp` serves twenty-three tools: `proofs_verify_pack` on Proofs 0.3.15.** Is a close pack exactly what
  was written: every file, the seal and the index against each other. The bundle now pins Proofs 0.3.15, which also
  stops a part-month bank statement from giving a clear month and counts gross-to-net rows that cite no payout.
- The gross-to-net example's check that no customer name reaches `answers.csv` was written `! grep`, which cannot
  stop a `set -e` script. It is an `if` now, and the release check refuses that pattern.

## 0.3.9 (2026-12-06)

- **`quarter mcp` serves twenty-two tools: `proofs_payroll` on Proofs 0.3.13.** Does the payroll register tie to the
  ledger? Gross pay, each tax and net pay are each answered on their own side; a total that matches beside a reversal
  is tied on one side only, not tied. The tool refuses what the command line refuses: a blank amount, an amount with
  more decimals than its currency has, and a payments waiver on an expense. The bundle now pins Proofs 0.3.13.

## 0.3.8 (2026-12-06)

- **`quarter mcp` serves twenty-one tools: `proofs_schedule` on Proofs 0.3.12.** Does a schedule you keep (prepaids,
  accruals, fixed assets, deferred revenue) tie to the ledger balance on one day? The schedule names the side of each
  balance, and a balance on the other side never ties. The bundle now pins Proofs 0.3.12.

## 0.3.7 (2026-12-06)

- **`quarter mcp` serves twenty tools: `proofs_1099` on Proofs 0.3.11.** Which vendors were paid at or over a
  threshold you give in a calendar year, and which are not on your W-9 list. Card and processor payments are left out
  and listed. It prepares the list; it does not decide what is reportable. The bundle now pins Proofs 0.3.11.

## 0.3.6 (2026-12-06)

- **`quarter mcp` serves nineteen tools.** New on Proofs 0.3.10: `proofs_feed` (did the bank feed drop out, or post
  entries twice?), `proofs_tie_out` (does the ledger tie to the trial balance, each difference explained or shown?),
  `proofs_anomalies` (which ledger entries would a reviewer ask about?) and `proofs_close` (is the month ready to
  close? every check that applies to one folder; the tool answers with the index and writes nothing in the folder).
  `proofs_flux` (what changed in the books this month, each account against another month, with the entries behind
  it) takes `top` to rank the top movers.
- **The bundle pins Ingest 0.3.6, Proofs 0.3.10 and Guard 0.3.2.** Ingest reads Excel .xlsx, reads a trial balance as
  records, cites the row of every ledger line and names who a ledger line was with.
- **Listed in the public MCP registry, from the release itself.** `.github/workflows/registry.yml` runs when a release is
  published (or by hand from main for a published tag): it signs in with GitHub Actions OIDC (no stored credential),
  fills `server.json`'s `.mcpb` SHA-256 from that release's SHA256SUMS (`scripts/registry-server-json.py`), runs
  mcp-publisher 1.8.21 after checking its pinned SHA-256, and checks the registry lists the version. `server.json` moves
  to the 2025-12-11 schema with a current, 100-character description. `python/tests/test_registry.py` keeps the
  workflow's guardrails.

## 0.3.5 (2026-12-05)

- **Fixed: card purchases written positive now read as money out.** `tools.lock` pins Quarter Ingest 0.3.3 and Quarter
  Proofs 0.3.8 (asset and engine SHA-256 from the verified releases). With Ingest 0.3.2, a card export that writes
  purchases positive with a Sale/Return `Type` column read every purchase as money in, so `proofs_spend` in 0.3.3 and
  0.3.4 counted them as money in; run it again on such files. `proofs_recurring` answers now carry `direction`, `in` or
  `out`.

## 0.3.4 (2026-12-05)

- **The Quarter logo on every Claude-facing package.** Both `.mcpb` manifests gain `icon` (`icon.png`, the 512 px
  Quarter mark, shipped in the bundle; Claude Desktop shows a local icon), and the release copies it into the bundle.
  The Claude Code plugin gains `icon` (`./logo.png`), which Anthropic's plugin directory shows and Claude Code itself
  does not read. The marketplace entry's description, which still said "Quarter Ingest over MCP ... and the Quarter
  Guard money skills", now matches the plugin's. `python/tests/test_packaging.py` checks one version across the
  manifests and server.json, one description for the plugin and its entry, and a 512 x 512 PNG behind every icon.

## 0.3.3 (2026-12-05)

- **`quarter mcp` serves fourteen tools: four new Quarter Proofs tools on Proofs 0.3.7.** `proofs_spend` (money out by the categories in your own rules file, against the month before), `proofs_books_bank` (the bank account's lines in a general ledger export against its statements; without `account`, the refusal lists the ledger's accounts), `proofs_ap` (a vendor paid twice, or paid into a new bank account, from the bank's NACHA files) and `proofs_journal` (balanced journal entries for each payout that ties gross to net, in `journal` and `journal_csv`). `tools.lock` pins Proofs 0.3.7 (asset and engine SHA-256 from the verified release). Each tool answers byte for byte as its command does. Journal `debit` and `credit` amounts are kept whole like the `*_minor` fields, and journal's `Entries:` line, which names a throwaway folder, is dropped like `Answers:`. The bundle manifests, the plugin description and docs/MCP.md list the new tools.

## 0.3.2 (2026-12-04)

- **`quarter mcp`: one read-only server over every Quarter tool.** Ten tools for one folder: `list_files`, `check_file`, `read_file`, `proofs_payouts`, `proofs_gross_to_net`, `proofs_webhooks`, `proofs_recurring`, `guard_check`, `receipts_verify` and `watch_alerts`. Its engines are the published tool releases pinned in `tools.lock` per target (Ingest 0.3.2, Proofs 0.3.4, Receipts 0.3.2, Guard 0.3.0, Watch 0.3.2); `scripts/fetch-engines.py` fetches this machine's, checks each SHA-256 and build attestation and fails closed, and the server checks an engine again before it runs it. In what a tool shows, long digit runs, card numbers and e-mails are masked; names and amounts are not. No network at answer time.
- **An MCP bundle for one-click install, and archives that serve `quarter mcp`.** `mcpb/manifest.json` describes all ten tools, and the release builds `quarter-mcp-v<version>.mcpb` holding the verified engines for macOS (arm64, x64) and Linux (x64); each per-target archive holds `tools.lock` and `engines/` beside `quarter.pyz`. The engines are fetched in a release job with read-only permissions, and both layouts are smoke-tested over MCP, one tool per engine, before the draft is made. A repository `server.json` names it `io.github.quarterso/quarter` for the MCP registry. README gains a "Use it in Claude, Cursor, VS Code" section.
- **`quarter-ingest check` names a format it has no reader for, instead of blaming the closest reader.** A file no reader reads whole, but which plainly is an MT940 statement, a camt.052 or camt.054 message, a pain.001, pain.002 or pain.008 file, a QuickBooks IIF or Quicken QIF export, a SAP MultiCash export or a BRS statement, is now refused with "this looks like ...; Quarter Ingest has no ... reader yet", and `check` gives `"detected"` beside `reads_as`. Before, most of these were refused with an unrelated reader's complaint, such as a PayPal download missing its Date column. Files a reader reads are unchanged, and a file with no known signature keeps the old message. On the public sample files, 97 refusals now name their format (IIF 40, camt.054 21, MT940 17, camt.052 10, QIF 5, pain.001 4).
- **Quarter Proofs proves a payout gross to net**: `quarter proofs gross-to-net RECON.csv [PAYOUTS.csv] [BANK.csv]` reads a processor's itemized payout reconciliation report and, per payout, sorts its rows into charges, refunds, disputes, fees and other, adds them up, and answers whether they tie to the Payouts report's amount (ties, off with the rows' lines named, or not proved when there are no rows). Rows whose payout the report does not hold are listed apart, never dropped. Amounts stay in minor units with the currency's own exponent; a negative payout is a debit; no customer name, email or description reaches an output. Writes `answers.csv`, `answers.json` and a hash-chained `receipts.jsonl`. Also a Quarter Flows step (`use = "gross_to_net"`) with a `payout_off` check. Exit 0, 1 or 2.
- **`quarter proofs webhooks EVENTS LOG` checks the processed-event log against the processor's event export**: one answer per event (processed, pending, missed, at_risk, duplicate, out_of_order, unknown, not_proved), each citing the lines it rests on, with hash-chained receipts. It reads both files through quarter-ingest (reader kinds `stripe-events` and `events-log`), never over the network, and never writes an event's payload. Exit 0 when every event is processed or pending, 1 when any needs a look, 2 on a bad input or a `--as-of` before the files end.
- **A Stripe Payouts report row whose payout id is not a payout is refused at its line.** A payout row whose id does not start `po_` (a charge id, say) was read before as a payout. It never changed a Quarter Proofs answer to landed or failed, but it was not a payout Stripe wrote. Test-mode and connected-account payouts start `po_` too and read as before. A payout with a positive gross is a negative payout, a debit from the bank, and still reads.
- **Quarter Watch v1**: monitors on a pipeline's outputs, run from your own machine. Watch a pipeline with `[[monitor]]` and `[[alert]]` tables in its file, then `quarter watch run PIPELINE` on its `[schedule]` in the foreground: each run evaluates the monitors and appends alerts to `alerts.jsonl` (hash-chained, like the run receipts). `quarter watch alerts FOLDER [--open]` lists them, `quarter watch alerts verify FOLDER` re-checks the chain, `quarter watch mute`/`unmute` silence a monitor with a reason (at most 30 days, evaluation never stops), and `quarter watch dashboard FOLDER` writes one static HTML page of what ran and what fired. It reads only and moves no money; email and Slack alerts carry no amount or counterparty unless an `[[alert]]` sets `send_amounts = true`, and a secret in the file is refused at its line. Example in `examples/watch/`. Email goes over TLS (smtps://, or smtp:// upgraded with STARTTLS) with the login from QUARTER_SMTP_URL, and a Slack webhook must be https; only a server on this machine may be plain.
- **`read --mask` and the MCP read now mask email addresses in the text shown.** An email (a local part, an `@`, and a domain whose last label is at least two letters, with a dot between two non-empty labels) is shown as its first character, `***` and the domain kept: `jane.doe@example.com` becomes `j***@example.com`. This is on the display path only, on top of `schema::mask`; receipts and record bytes are unchanged, and names are never masked. `@handle`, `a@b` with no dot, `10@12.50` (a quantity at a price), a trailing-dot domain, a non-ASCII local part, amounts and dates are left alone, and masking twice changes nothing.
- **Corrected:** the `read_file` MCP tool said "Text is masked", but it masked long digit runs and card numbers only. Its description, the `--mask` help and the docs now say what is masked (long digit runs, card numbers and email addresses) and that names are not.

## 0.3.1 (2026-12-04)

A default Stripe Payouts report with a reversal now reads. In short, for sharing:

- **A Stripe Payouts report with a reversal reads.** 0.2.0 and 0.3.0 refused it, so `quarter proofs payouts` stopped with exit 2 on such a file. Update if you read Stripe Payouts reports.
- **What Quarter Ingest reads today:** 38 of the 83 public BAI2, camt.053, bank CSV and Stripe sample files we test against (133 of all 332). Each of the other 45 is refused with its reason, 42 of them naming the line.

### All changes

- **A Stripe Payouts report with a reversal now reads. 0.2.0 and 0.3.0 refused it**, so `quarter proofs payouts` stopped with exit 2 on such a file. Stripe's itemized Payouts report leaves `balance_transaction_id` out by default, so a payout and its reversal share the payout id, and the file was refused as a repeat. Rows are now told apart by the payout id and the reporting category. The reversal is a transfer record citing its payout, with the id `<payout id>:payout_reversal`, and Quarter Proofs answers failed for that payout, since the reversal brought the money back. A second payout row or a second reversal for one payout is still refused.

## 0.3.0 (2026-12-04)

Quarter Ingest gives the same ids on every run and keeps the balances. In short, for sharing:

- **Stable bank-file ids**: read a bank file twice and each line keeps its id. The key behind the ids sits in a file only you can read.
- **Balances beside the records**: each account's closing balance, and each bank CSV line's running balance.
- **A bank CSV's reference** is now the record's bank reference.
- **Read a bank CSV by the columns you name**: `--date`, `--amount`, `--balance` and six more.
- **38 of the public sample files we test against now read**, up from 25. A books ledger is refused as a bank CSV.

### All changes

- **Bank-file record ids are now stable across runs, by default.** A bank file's account fingerprints are made with a key file, `$XDG_CONFIG_HOME/quarter/ingest.key` or `~/.config/quarter/ingest.key`, made the first time a bank file is read: 32 random bytes, in a folder and a file only you can read. While the key stays the same, the same line keeps its id, so a store keyed by id does not duplicate a file read twice. Losing or replacing the key changes every bank-file id from then on; outputs made before stay valid. `--key-file FILE` uses another key; `--ephemeral-key` keeps the old behaviour, a fresh key for each run and nothing on disk. A key file others can read, or one inside a git work tree with no ignore rule covering it, is refused. Reading any other kind of file needs no key.
- **`quarter-ingest read` gives more beside each record**, outside the record shape, so the contract and its schema hash are unchanged: with `--schema-version`, the head line lists each account a bank file holds with its closing balance (`"statements"`), and a bank CSV line with a balance column carries its running balance (`"balance_minor"`). A bank CSV's reference column (transaction id, bank reference) is now the record's bank reference, so the record changes for such files. New options read a bank CSV by the columns you name: `--date`, `--description`, `--amount`, `--credit`, `--debit`, `--balance`, `--id`, `--currency-column` and `--currency`.
- **Quarter Ingest reads 13 more of the public sample files we test against** (38, up from 25): a BAI2 account record whose summary fields are blank; a camt.053 batch entry whose transactions do not sum to it (kept as one record that cites each transaction, where before it was refused); and a bank CSV whose dates are not year-month-day, when the whole date column decides the format: every way of reading it must give the same days, and each line then names the format beside its record (`"date_format": "%m/%d/%Y (deduced from the column)"`). `read --date-format` sets the format and always wins. A BAI2 file that names no currency in its group or account record reads as USD, the format's default, and each such line says so beside its record (`"currency": "USD (BAI2 default: no currency in 02 or 03)"`). A file whose balances or totals do not add up is refused naming the difference, since it may be incomplete or a sample. A books report (a QuickBooks or Xero general ledger or journal) is refused as a bank CSV, naming `--as books`, so its lines never read as bank lines. A Payouts report's expected arrival written as a time with a UTC offset keeps the date it states.

## 0.2.0 (2026-12-04)

The product names, one `quarter` command, and the first built release. In short, for sharing:

- **Quarter Proofs** answers whether every payout reached the bank: `quarter proofs payouts PAYOUTS BANK`, each answer citing the lines in both files.
- **Quarter Flows** runs money pipelines from one file: read each source once, match payouts to the bank, run checks, write rows that name their file lines.
- **Quarter Ingest** (was Quarter Files) reads bank and payment exports as before; the binary is now `quarter-ingest`.
- **Quarter Guard** (was Cent) is the six money skills for AI coders. **Quarter Receipts** is unchanged.
- **One download per system**: an archive with `quarter.pyz`, `quarter-ingest` and `quarter-receipt`, checked against SHA256SUMS, with build attestations.

### All changes

- **Renamed before any announcement**, with one `quarter` command: Quarter Ingest (was Quarter Files), Quarter Guard (the money skills, was Cent), Quarter Flows (pipelines), Quarter Proofs (payout checks), Quarter Receipts. No aliases: nobody used the old names yet.
- **Quarter Proofs**: `quarter proofs payouts PAYOUTS BANK` answers, for every payout, whether it reached the bank (landed, late, short, over, missing, failed or not proved yet), citing the lines in both files, with hash-chained receipts. Exit 0, 1 or 2.
- **Quarter Flows v0**: `quarter flows run pipeline.toml` reads each source once through Quarter Ingest, matches processor payouts to the bank (the Quarter Proofs match, open under D664), runs checks that fail with their rows, and writes CSV, JSON lines or SQLite, every row naming the file lines it came from. Reruns write the same bytes. Each run keeps a record whose receipt names the run before it (hash-chained, not signed yet). Python 3.11 or newer, standard library only.
- **The command is `quarter-ingest`** (it was `quarter-files`): the binary, its messages and its MCP server name. The crate keeps its internal name, and the record contract keeps its name, `quarter-files-read/1`. In the Claude Code plugin the settings are `ingest_root` and `ingest_bin` (they were `files_root` and `files_bin`), so set them again after updating.
- **Payout status and expected arrival**: a payout read from a processor's Payouts report carries `payout_status` (the processor's own word: paid, failed, canceled, in_transit or pending; an unknown word is left out) and `expected_arrival` (a date, YYYY-MM-DD), each only when the file has that column. Quarter Proofs uses both: a failed payout answers failed, and the arrival window starts on the expected arrival. The schema's SHA-256 in the record contract changes; the contract's name does not.
- **Quarter Ingest**: `read --format jsonl --schema-version` prints the record contract first (`quarter-files-read/1`, the schema version and its SHA-256), so programs that read through the tool refuse a record shape they do not know.

## 0.1.0 (2026-12)

The first public release. In short, for sharing:

- **Quarter Files** reads bank and payment exports (OFX, QFX, BAI2, camt.053, NACHA, bank CSV, Stripe, PayPal, Shopify, Adyen, Amazon) into one record shape, every record citing its line. `clean` turns a file into a typed CSV with a report.
- **Cent** is six skills that teach AI coders to handle money correctly, for Claude Code, Cursor, AGENTS.md tools and any chat.
- **Quarter Receipts** signs a result and the records it rests on with Ed25519, and anyone can check it offline in Rust or Python.
- **The Pulley exit check** lists which exports you still need before your equity platform closes.

### schema

- The record: `Record`, `Body` and their parts, with one canonical JSON spelling and a SHA-256 version hash.
- `json_schema()`: the JSON Schema (draft 2020-12) for a record.
- `mask`, `cards`, `luhn`: masking of long digit runs and of card numbers written in groups.
- `iso`, `parse_time`, `parse_utc`: fixed-width UTC time text and a reader for a subset of ISO 8601.
- `State`, `Coverage`: how fresh and how complete a read of a source is.
- `FDX_TRANSACTION`, `FDX_STATUS`: field names for FDX API v6 transactions.
- `read_private`: read a file that only its owner can read.
- `Reference`, `ReferenceKind`, `MAX_REFERENCES`: up to 4 references a source gives a record (bank, customer, end-to-end, check), as ids.

### receipt

- `Statement`, `Receipt`, `Signer`: Ed25519 receipts over a result hash and the hashes of the records it cites.
- `Receipt::verify`: offline verification, with an optional pinned key and an optional log.
- `Log`: an append-only daily log with RFC 9162 inclusion proofs and a signed head.
- `quarter-receipt`: a command line program with `keygen`, `issue` and `verify`.
- Test vectors under `crates/receipt/vectors`.

### quarter-files

- `check`, `read`, `clean` and `mcp`. `clean` writes a typed CSV, JSON lines and a report, guards formula cells and refuses an existing folder.

### Repository

- A second verifier in Python under `verifiers/python`, checked against the Rust crate by the test run.
- The Quarter plugin (`plugins/quarter`): the quarter-files MCP server and the six Cent skills, with exports for other clients.
- The Pulley exit check (`verify/pulley_exit.py`).
- Known limits: Linux and macOS only. No independent security review has been done.
