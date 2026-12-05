---
description: Did my app miss or double-process Stripe events? Runs Quarter Proofs on a webhook log.
---

Call the `proofs_webhooks` tool from the quarter MCP server with the events file the user names, relative to the shared folder. Report any event the app missed or processed more than once.

If the tool answers that its engine is not in this bundle yet, say so plainly: webhook checks land with the next proofs release.
