# SPDX-License-Identifier: Apache-2.0
"""Export the Quarter Guard money skills (skills/) for clients other than Claude Code. Standard library only.

    python3 export_skills.py [--check]

Writes, next to this file:
  exports/cursor/.cursor/rules/<skill>.mdc   one Cursor project rule per skill (description, not always applied)
  exports/AGENTS.md                          every skill in one file, for clients that read AGENTS.md
  exports/prompt-pack.md                     every skill as a copy-paste prompt, for chat apps
--check exits 1 when a written file differs from what the skills would produce, so the copies never drift.
"""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE / "exports"
NOTE = ("Generated from the Quarter Guard money skills (plugins/quarter/skills) by export_skills.py. "
        "Edit the skills, not this file.")


def skills():
    for d in sorted(p for p in (HERE / "skills").iterdir() if (p / "SKILL.md").is_file()):
        text = (d / "SKILL.md").read_text(encoding="utf-8")
        m = re.match(r"---\n(.*?)\n---\n(.*)", text, re.S)
        if not m:
            raise SystemExit(f"{d.name}: SKILL.md has no frontmatter")
        meta = dict(line.split(": ", 1) for line in m.group(1).splitlines() if ": " in line)
        yield d.name, meta["description"].strip(), m.group(2).strip()


def files():
    out, agents, pack = {}, [f"# Quarter Guard: handling money correctly\n\n{NOTE}\n"], [
        f"# Quarter Guard prompt pack\n\n{NOTE}\n\nPaste one block at the start of a chat to give the assistant that "
        "skill.\n"]
    for name, desc, body in skills():
        out[f"cursor/.cursor/rules/{name}.mdc"] = (f"---\ndescription: {desc}\nglobs:\nalwaysApply: false\n---\n\n"
                                                   f"<!-- {NOTE} -->\n\n{body}\n")
        agents.append(f"\n## {name}\n\nWhen: {desc}\n\n" + re.sub(r"^(#+) ", r"#\1 ", body, flags=re.M) + "\n")
        pack.append(f"\n## {name}\n\n````text\nFollow these rules for this task ({desc})\n\n{body}\n````\n")
    out["AGENTS.md"] = "".join(agents)
    out["prompt-pack.md"] = "".join(pack)
    return out


def main(argv=None):
    check = "--check" in (argv if argv is not None else sys.argv[1:])
    stale = []
    for rel, text in files().items():
        path = OUT / rel
        if check:
            if not path.is_file() or path.read_text(encoding="utf-8") != text:
                stale.append(rel)
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
    if stale:
        print("out of date: " + ", ".join(stale) + " (run python3 export_skills.py)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
