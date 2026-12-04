# Quarter Guard: money skills for your AI coding tool

Quarter Guard is six skills that teach an AI coder to handle money correctly: minor units, business days, Stripe webhooks,
Stripe and database sync, ledgers and payout reconciliation.

- Claude Code: `claude --plugin-dir plugins/quarter`.
- Cursor: copy `plugins/quarter/exports/cursor/.cursor/rules/` into your project.
- Codex and other tools that read AGENTS.md: copy `plugins/quarter/exports/AGENTS.md`.
- Any chat: paste `plugins/quarter/exports/prompt-pack.md`.

`run.sh` checks that those exports match the skills and that the plugin validates:

```sh
sh examples/guard/run.sh
```
