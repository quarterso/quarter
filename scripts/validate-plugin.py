#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check a Claude Code plugin folder before release. Standard library only.

    python3 -I scripts/validate-plugin.py plugins/quarter

Fails (exit 1) when:
  - .claude-plugin/plugin.json or .mcp.json does not parse, or plugin.json lacks name, version, description or licence;
  - a userConfig entry lacks a type, title or description;
  - .mcp.json uses ${user_config.X} for a setting plugin.json does not declare, or a server has no command;
  - a skill has no SKILL.md, or its front matter lacks a name equal to its folder, or a description;
  - any file holds an em dash;
  - the Quarter Guard skill exports have drifted from the skills (export_skills.py --check).
It prints every problem at once, then "plugin check: passed" or "plugin check: failed".
"""
import json
import re
import subprocess
import sys
from pathlib import Path

EM_DASH = "\u2014"
NAME = re.compile(r"^[a-z0-9]+(-[a-z0-9]+)*$")
VERSION = re.compile(r"^\d+\.\d+\.\d+$")
SETTING = re.compile(r"\$\{user_config\.([A-Za-z0-9_]+)\}")


def front_matter(text):
    """The key: value lines between the opening and closing --- of a SKILL.md."""
    if not text.startswith("---\n"):
        return None
    end = text.find("\n---", 4)
    if end < 0:
        return None
    out = {}
    for line in text[4:end].splitlines():
        if ":" in line:
            key, value = line.split(":", 1)
            out[key.strip()] = value.strip()
    return out


def check(root):
    problems = []
    try:
        manifest = json.loads((root / ".claude-plugin" / "plugin.json").read_text())
    except (OSError, ValueError) as e:
        return [f".claude-plugin/plugin.json: {e}"]
    for key in ("name", "version", "description", "license"):
        if not manifest.get(key):
            problems.append(f"plugin.json: no {key}")
    if manifest.get("name") and not NAME.match(manifest["name"]):
        problems.append(f"plugin.json: name {manifest['name']!r} is not lowercase words joined by hyphens")
    if manifest.get("version") and not VERSION.match(manifest["version"]):
        problems.append(f"plugin.json: version {manifest['version']!r} is not MAJOR.MINOR.PATCH")
    settings = manifest.get("userConfig", {})
    for name, entry in settings.items():
        for key in ("type", "title", "description"):
            if not entry.get(key):
                problems.append(f"plugin.json: userConfig.{name} has no {key}")

    mcp_path = root / ".mcp.json"
    if mcp_path.exists():
        try:
            servers = json.loads(mcp_path.read_text()).get("mcpServers", {})
        except ValueError as e:
            problems.append(f".mcp.json: {e}")
            servers = {}
        if not servers:
            problems.append(".mcp.json: no servers")
        for name, server in servers.items():
            if not server.get("command"):
                problems.append(f".mcp.json: server {name} has no command")
            for used in SETTING.findall(json.dumps(server)):
                if used not in settings:
                    problems.append(f".mcp.json: server {name} uses user_config.{used}, which plugin.json does not declare")

    skills = root / "skills"
    folders = sorted(p for p in skills.iterdir() if p.is_dir()) if skills.is_dir() else []
    for folder in folders:
        skill = folder / "SKILL.md"
        if not skill.is_file():
            problems.append(f"skills/{folder.name}: no SKILL.md")
            continue
        meta = front_matter(skill.read_text())
        if meta is None:
            problems.append(f"skills/{folder.name}/SKILL.md: no front matter")
            continue
        if meta.get("name") != folder.name:
            problems.append(f"skills/{folder.name}/SKILL.md: name is {meta.get('name')!r}, not the folder name")
        if not meta.get("description"):
            problems.append(f"skills/{folder.name}/SKILL.md: no description")

    for path in sorted(root.rglob("*")):
        if path.is_file() and path.suffix in {".md", ".mdc", ".json", ".py"}:
            if EM_DASH in path.read_text(errors="replace"):
                problems.append(f"{path.relative_to(root)}: holds an em dash")

    exporter = root / "export_skills.py"
    if exporter.is_file():
        run = subprocess.run([sys.executable, "-I", str(exporter), "--check"], capture_output=True, text=True,
                             cwd=str(root))
        if run.returncode != 0:
            problems.append("Quarter Guard skill exports have drifted from the skills: " + (run.stdout + run.stderr).strip())
    return problems, len(folders), len(servers) if mcp_path.exists() else 0


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: python3 -I scripts/validate-plugin.py PLUGIN_FOLDER")
    result = check(Path(sys.argv[1]).resolve())
    if isinstance(result, list):
        problems, skills, servers = result, 0, 0
    else:
        problems, skills, servers = result
    for p in problems:
        print(p)
    print(f"skills {skills}, MCP servers {servers}")
    print("plugin check: failed" if problems else "plugin check: passed")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
