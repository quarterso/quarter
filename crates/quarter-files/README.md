# quarter-ingest

Check and read finance export files on your own machine, and serve a folder of them to an AI assistant over MCP. It reads only: no network, no writes, nothing stored.

## Commands

- `quarter-ingest check FILE [--as KIND]`: what the file is, which reader reads it, and every problem in it at once, as JSON.
- `quarter-ingest read FILE [--as KIND] [--mask] [--schema-version]`: the file's records as JSON lines. With `--schema-version` the first line is the record contract, `{"contract": "quarter-files-read/1", "tool_version", "schema_version", "schema_sha256"}`, so a program reading through this tool can refuse a record shape it does not know. A refusal prints nothing on stdout and exits 1, with the reason on stderr. Each line holds `line` (the source line it came from), `record` (the record in one shape), `file` and `kind`. Books postings carry no line, because the books reader keeps none. Vendor lists are not printed, because they hold bank details; `check` reads them.
- `quarter-ingest clean FILE --out NEW_FOLDER [--as KIND] [--mask]`: writes three files into a new folder. `records.csv` is one typed row per record, with `line` first, money as integers in minor units, and nested fields as dotted columns such as `counterparty.name`. `records.jsonl` is the same records as `read` prints them. `report.json` says what the file is (kind, size, SHA-256), what each column holds (type, filled, empty), how many cells were guarded, and what `check` found. A text cell a spreadsheet would run as a formula starts with an apostrophe in the CSV only. An existing folder is refused, so nothing is overwritten. Vendor lists are refused, as `read` refuses them. A bank file's reference that is not a valid id (a space in it, say) is never kept in a record, and never dropped silently: `check` lists it as `dropped_references` (line, kind and why, never the value) and `report.json` counts it. Parquet output is not written yet.
- `quarter-ingest mcp --root FOLDER`: MCP on stdio with three read-only tools: `list_files`, `check_file` and `read_file`. Paths outside the folder are refused, links that lead out of it too. In what the assistant is shown, long digit runs, card numbers and email addresses are masked; names are not.

`KIND` is one of: bank-file, stripe, paypal-activity, shopify-payout-transactions, shopify-payouts, adyen-settlement-details, amazon-settlement, paypal-settlement, books, vendors, csv. Some refusal messages name `quarter import KIND`; here that is `quarter-ingest read --as KIND`.

## An MCP client entry

```json
{"mcpServers": {"quarter-ingest": {"command": "quarter-ingest", "args": ["mcp", "--root", "/path/to/exports"]}}}
```

## Limits

See the repository README and FORMATS.md for what each reader was tested on.

## The fingerprint key

Bank account numbers in a bank file (BAI2, camt.053, OFX, NACHA) become fingerprints, and a bank file's record ids carry them. The fingerprints are made with a key, so nobody without it can link them to an account or work a number back out.

- The key lives in `$XDG_CONFIG_HOME/quarter/ingest.key`, or `~/.config/quarter/ingest.key`. `quarter-ingest` makes it the first time it reads a bank file: 32 random bytes, in a folder and a file only you can read. `--key-file FILE` uses another file.
- While the key stays the same, a bank file's ids stay the same from run to run, so a store keyed by id does not duplicate a file read twice.
- **Losing or replacing the key changes every bank-file id from then on.** Outputs made before stay valid; they just no longer match ids made after. Back the key up with your other private keys.
- A key file that your group or others can read is refused, and so is one inside a git work tree unless an ignore rule covers it.
- `--ephemeral-key` makes a fresh key for one run and keeps nothing on disk, as every run did before. Ids then match within that run only.
- Reading a CSV, a processor export or a books report needs no key, and makes no file.
