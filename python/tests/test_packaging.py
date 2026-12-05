# SPDX-License-Identifier: Apache-2.0
"""The packages people install say the same thing: one version, one description, the Quarter logo.

Every Claude-facing manifest (the .mcpb bundle, the plugin's .mcpb, the Claude Code plugin, its marketplace entry, the
MCP registry entry) carries the release version; the marketplace entry describes the plugin in the plugin's own words;
the bundles and the plugin point at a 512 px square PNG of the Quarter mark that exists. Standard library only.
"""

import json
import struct
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "python"))

from quarter import VERSION


def _json(rel):
    return json.loads((ROOT / rel).read_text(encoding="utf-8"))


def _png_size(path: Path) -> tuple[int, int]:
    data = path.read_bytes()[:24]
    if data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise AssertionError(f"{path} is not a PNG")
    return struct.unpack(">II", data[16:24])


PLUGIN = "plugins/quarter/.claude-plugin/plugin.json"
MARKETPLACE = ".claude-plugin/marketplace.json"
BUNDLES = ["mcpb/manifest.json", "plugins/quarter/mcpb/manifest.json"]


class OneVersion(unittest.TestCase):
    def test_every_manifest_carries_the_release_version(self):
        for rel in [*BUNDLES, PLUGIN]:
            self.assertEqual(_json(rel)["version"], VERSION, rel)
        server = _json("server.json")
        self.assertEqual(server["version"], VERSION)
        for pkg in server["packages"]:
            self.assertEqual(pkg["version"], VERSION)
            self.assertIn(f"/v{VERSION}/quarter-mcp-v{VERSION}.mcpb", pkg["identifier"])


class OneDescription(unittest.TestCase):
    def test_the_marketplace_entry_describes_the_plugin_in_its_own_words(self):
        entry = next(p for p in _json(MARKETPLACE)["plugins"] if p["name"] == "quarter")
        self.assertEqual(entry["description"], _json(PLUGIN)["description"])

    def test_the_marketplace_entry_has_no_directory_only_fields(self):
        # icon is a plugin.json directory-listing field; claude plugin validate reports it as unknown in an entry.
        entry = next(p for p in _json(MARKETPLACE)["plugins"] if p["name"] == "quarter")
        self.assertNotIn("icon", entry)


class TheLogo(unittest.TestCase):
    def test_bundles_and_the_plugin_point_at_a_square_512_png_that_exists(self):
        for rel, key in [*((b, "icon") for b in BUNDLES), (PLUGIN, "icon")]:
            manifest = ROOT / rel
            base = manifest.parent.parent if rel == PLUGIN else manifest.parent
            icon = (base / _json(rel)[key]).resolve()
            self.assertTrue(icon.is_file(), f"{rel}: {icon}")
            self.assertEqual(_png_size(icon), (512, 512), rel)


if __name__ == "__main__":
    unittest.main()
