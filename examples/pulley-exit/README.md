# Pulley exit check: is every export saved?

`run.sh` builds a synthetic export folder with two exports missing and one empty, then runs the check. The check
exits 1 and lists what is still to download, with the menu path in Pulley for each. Nothing leaves your machine.

```sh
sh examples/pulley-exit/run.sh
```

On your own downloads: `python3 -I verify/pulley_exit.py ~/Downloads/pulley-exports --out pulley-report`.
The full guide is `verify/PULLEY_EXIT.md`.
