# What is not in this repository, and why

Quarter is open core. The tools that run on your own machine and read your own files are here, under Apache 2.0. The parts below are not.

| Not here | What it is | Status |
|---|---|---|
| The advanced matcher behind Quarter Proofs | The full tie-out engine: payouts to bank lines and books, month by month, with every difference named | Closed. Quarter Proofs' basic matching of payouts against your bank file is open, in `python/quarter/nickel` (D664); its other jobs are coming: see ROADMAP.md. |
| Quarter Watch | Monitoring: rules over your money data, alerts with receipts | Coming, open locally; hosted later. |
| The Quarter Data MCP | Public US bank, enforcement, Treasury and stablecoin data for AI assistants, each answer with its source | Coming. It is not packaged yet, so the plugin here does not include it. |
| Proofs for regulated firms | The daily FBO and reserve proofs, the month report and its receipts | Closed. |
| The difference library and evaluation set | Known differences between export layouts and their causes, used to measure the engine | Closed. Some of its sources do not allow redistribution. |
| The sample-file collection | Public sample files used to learn layouts | Not redistributed: some state no licence. Only test files Quarter wrote are in `fixtures/`. |
| The hosted API and store | The REST API, the database, keys, access review, retention and the audit log | Closed. They hold customer data. |
| Live provider clients | API clients for payment and banking providers | Closed. They handle provider credentials. Reading exports needs none, and nothing here sends a credential anywhere. |

The readers here were copied from Quarter's private engine with those parts removed. The readers' shared Stripe record helpers were kept without the network code (`crates/readers/src/stripe.rs`).
