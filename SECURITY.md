# Security policy

No independent security review of this code has been done.

## Reporting a problem

Send an email to hello@quarterfi.com with the word Security in the subject. Please do not open a public issue for a problem that could put someone at risk.

Say what you found, the commit you tested, and the smallest input or steps that show it. A failing test is the most useful report.

There is no bug bounty. We do not promise a response time.

## In scope

- The signature check: a receipt that verifies when it should not, under a pinned key or without one.
- Canonical bytes: two different statements, results or records that give the same bytes or the same hash, or one value that gives different bytes in two runs of this code.
- The receipt log: an edit, removal or reorder of a day's receipts by someone without the key that a check against the log does not catch.
- Key files: a signing key written or read with wider permissions than the code states.
- Masking: text where `mask` leaves a run of six or more digits, or shows a card number that the stated rules say it hides. The rules and their limits are in `docs/threat-model.md`.
- The Python verifier disagreeing with the Rust verifier on any receipt.

## Out of scope

- The limits already listed in `docs/threat-model.md` and in the crate READMEs, such as what masking does not catch and what a receipt does not show.
- Problems that need the attacker to hold the signing key.
- Problems in dependencies. Report those to their maintainers; tell us too if they change what this code can promise.

## Supported versions

Only the latest commit on the main branch. There is no released version yet.
