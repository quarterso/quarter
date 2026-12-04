#!/bin/sh
# Quarter Guard: check that the exports for other AI tools (Cursor rules, AGENTS.md, the prompt pack) match the skills.
set -eu
(cd plugins/quarter && python3 -I export_skills.py --check)
python3 -I scripts/validate-plugin.py plugins/quarter
echo "guard: ok (exports match the skills; the plugin validates)"
