**What this changes and why.** One or two sentences. Link the issue or Discussion if there is one.

**How you tested it.**
- [ ] A test that fails without this change and passes with it
- [ ] `cargo test --workspace --locked`, clippy and fmt (Rust changes)
- [ ] `python3 -I verify/run_tests.py` and `python3 -I scripts/validate-plugin.py plugins/quarter` (Python, plugin)
- [ ] `sh examples/run-all.sh`

**Anything a reviewer should look at closely** (signed or hashed bytes, a new dependency, a changed output).

Commits are signed off (`git commit -s`), as CONTRIBUTING.md explains.
