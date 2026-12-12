# 09: the alert chain verifies, and a changed or removed line fails it

No input files of its own: it uses scenario 01's alerts.jsonl, made by the engine at the fixed clock.

1. Run scenario 01. `quarter-money watch alerts verify FOLDER` exits 0 and says the chain is intact (6 lines).
2. Run scenario 01 again from an empty folder: alerts.jsonl is byte-identical (fixed clock, same inputs).
3. Change one character inside line 2's body (for example its count or day). verify exits 1 and names line 2.
4. Restore it, then delete line 3. verify exits 1 and names line 3, the first line whose prev_hash does not match.
5. Append a line copied from line 1. verify exits 1 and names the new line.

These steps are the test; they cannot be written as fixed files until the engine writes the first alerts.jsonl, because each line's hash covers the exact bytes the engine writes.
