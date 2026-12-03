# Pulley exit check

Pulley shuts down on **8 December 2026**. Before then, every company on it needs to save its own records. Pulley's
help page lists four separate downloads: the Data Room, the cap table, share certificates and four reports. This
free check tells you which you have saved, which still open, and what is missing, with the exact place in Pulley to
get each one. It keeps a receipt of what you saved.

It runs on your computer. It sends nothing anywhere, needs no account and uploads nothing.

## Run it

Put everything you downloaded from Pulley in one folder, then:

```sh
python3 -I verify/pulley_exit.py ~/Downloads/pulley-exports --out ~/Downloads/pulley-exit-report
```

Python 3.9 or newer, standard library only. `--out` saves `report.txt`, `report.json` and `receipts.jsonl` into a new
folder. If a file's name does not say which export it is, add `--as "file name.xlsx=cap_table"` (the kinds are
`data_room`, `cap_table`, `certificates`, `granted_report`, `vesting_report`, `exercised_report` and
`cancelled_report`).

## What it says

On a synthetic folder with two exports missing and one that downloaded empty
(`python3 -I verify/tests/pulley_build.py /tmp/sample-exports` makes it):

```text
Pulley exit check, 2026-12-04: 4 day(s) until Pulley closes on 2026-12-08.

  saved    Data Room: data-room.zip
  EMPTY    Cap table (All Time): cap-table-all-time.xlsx
  OPTIONAL Share certificates
  saved    Granted Securities Report: Granted Securities Report.csv
  MISSING  Vesting Details Report
  saved    Exercised Options Report: Exercised Options Report.xlsx
  saved    Cancelled Securities Report: Cancelled Securities Report.csv
    cap-table-all-time.xlsx: empty. The file is 0 bytes: download it again.

Still to download from Pulley:
  - Cap table (All Time): Cap Table (or Dashboard), then Download Cap Table, keep All Time checked.
  - Share certificates: Certificates, then Download All Certificates (only if you issued electronic certificates through Pulley).
  - Vesting Details Report: Company, then Reports, then Vesting Details Report.

Receipts: 6, chained; the last one is edd3cd5ef7efbfa4. Save them with --out.

This only says whether your exports were saved and open. It is not legal or tax advice, and it does not check that your cap table is right. Check with your lawyer or accountant.
```

It exits 0 when every export is saved and opens, and 1 when something is missing or broken.

## What it checks

- **Present:** each of the seven downloads, matched by name and type. Share certificates are optional: you only have
  them if you issued electronic certificates through Pulley.
- **Opens:**
  - A ZIP is read and every file's checksum inside it is tested. It is never unpacked to disk, and very large
    archives are only indexed.
  - An Excel file must be a real workbook with at least one sheet.
  - A report that opens but has no rows is marked "header only". That can be right: a company may have cancelled
    nothing.
- **Receipts:** for each file, its name, kind, size, SHA-256 and the time it was checked. Then one receipt for the
  report, which names the hash of the receipts before it. Recompute a file's SHA-256 to confirm it is the file you
  saved. They are hashes, not signatures: anyone could rewrite the receipts, and the time comes from your own
  computer's clock. So they record what you saved; they do not prove it to someone who does not trust you.

## What it never does

- It gives no legal or tax advice, and it does not check that your cap table is correct. It only says whether your
  exports were saved and open. Check with your lawyer or accountant.
- It never uploads, contacts Pulley or anyone else, or opens a network connection.
- It never changes or moves your files.

## Sources

- Pulley, "Exporting your data from Pulley": help.pulley.com/en/articles/17154936 (read 2026-12-03). The menu paths
  above come from it.
- BPM, "Pulley Is Shutting Down: What to Do with Your Cap Table Before December 8" (read 2026-12-03):
  - wind-down announced 15 September 2026;
  - Carta opt-in closed 30 November;
  - limited data access expected to end 31 January 2027.

Not checked yet: the columns inside the cap table and reports (no public page lists them). Checks that the numbers
agree with each other (shares by class, the option pool, vesting) come only once a real export confirms the layout.
