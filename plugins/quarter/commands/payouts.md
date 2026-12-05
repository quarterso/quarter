---
description: Did every payout reach the bank? Runs Quarter Proofs on a payouts report and a bank statement.
---

Call the `proofs_payouts` tool from the quarter MCP server with the payouts report and the bank statement the user names, both relative to the shared folder.

Read the answer by its state: landed (arrived on time), late (with how many business days), short, over, missing, not proved (the bank file ends before it could arrive) or failed (the processor could not pay in). Give the one line summary first, then list only the payouts that need a look, each with the amount, the expected date and the reason. Exit 1 means at least one needs a look. The tool is read only and writes nothing in the folder.
