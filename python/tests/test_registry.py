# SPDX-License-Identifier: Apache-2.0
"""The MCP registry listing: server.json is filled from the release's own SHA256SUMS, and the publish workflow keeps
its guardrails (no pull request trigger, OIDC with read-only contents, a pinned publisher checked before it runs).
Standard library only."""

import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "registry-server-json.py"
WORKFLOW = (ROOT / ".github" / "workflows" / "registry.yml").read_text(encoding="utf-8")
sys.path.insert(0, str(ROOT / "python"))

from quarter import VERSION

SHA = "a" * 64


def fill(tag, sums_text):
    with tempfile.TemporaryDirectory() as tmp:
        sums = Path(tmp) / "SHA256SUMS"
        sums.write_text(sums_text, encoding="utf-8")
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), str(ROOT / "server.json"), tag, str(sums)],
            capture_output=True,
            text=True,
            check=False,
        )


class ServerJson(unittest.TestCase):
    def test_the_listing_uses_the_current_schema_and_a_short_description(self):
        data = json.loads((ROOT / "server.json").read_text(encoding="utf-8"))
        self.assertIn("/schemas/2025-12-11/", data["$schema"])
        self.assertLessEqual(len(data["description"]), 100)

    def test_the_mcpb_package_names_its_full_url_and_no_base_url(self):
        # The registry refuses an mcpb package with registryBaseUrl (400 on the first publish, 2026-12-05).
        data = json.loads((ROOT / "server.json").read_text(encoding="utf-8"))
        (pkg,) = data["packages"]
        self.assertNotIn("registryBaseUrl", pkg)
        self.assertTrue(pkg["identifier"].startswith("https://github.com/quarterso/quarter/releases/download/"))

    def test_the_mcpb_hash_comes_from_sha256sums(self):
        tag = f"v{VERSION}"
        done = fill(tag, f"{'b' * 64}  quarter.pyz\n{SHA}  quarter-mcp-{tag}.mcpb\n")
        self.assertEqual(done.returncode, 0, done.stderr)
        (pkg,) = json.loads(done.stdout)["packages"]
        self.assertEqual(pkg["fileSha256"], SHA)

    def test_another_release_is_refused(self):
        done = fill("v9.9.9", f"{SHA}  quarter-mcp-v9.9.9.mcpb\n")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("the release is 9.9.9", done.stderr)

    def test_a_missing_or_bad_hash_is_refused(self):
        tag = f"v{VERSION}"
        for sums in ("", f"nothex  quarter-mcp-{tag}.mcpb\n"):
            done = fill(tag, sums)
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("has no SHA-256", done.stderr)


class Workflow(unittest.TestCase):
    def test_it_never_runs_on_a_pull_request(self):
        self.assertNotIn("pull_request", WORKFLOW)
        self.assertIn("types: [published]", WORKFLOW)

    def test_permissions_are_oidc_and_read_only_contents(self):
        self.assertIn("permissions: {}", WORKFLOW)
        job = WORKFLOW.split("permissions:\n", 1)[1].split("env:", 1)[0]
        self.assertEqual(sorted(x.strip() for x in job.strip().splitlines()), ["contents: read", "id-token: write"])

    def test_by_hand_only_from_main(self):
        self.assertIn("github.ref == 'refs/heads/main'", WORKFLOW)

    def test_the_publisher_is_pinned_and_checked_before_it_runs(self):
        self.assertRegex(WORKFLOW, r"PUBLISHER_VERSION: v\d+\.\d+\.\d+\n")
        self.assertRegex(WORKFLOW, r"PUBLISHER_SHA256: [0-9a-f]{64}\n")
        check = WORKFLOW.index("sha256sum -c -")
        self.assertLess(check, WORKFLOW.index("./mcp-publisher --version"))
        self.assertNotRegex(WORKFLOW, r"\|\s*(ba)?sh\b")

    def test_every_action_is_pinned_to_a_commit(self):
        for ref in re.findall(r"uses: (\S+)", WORKFLOW):
            self.assertRegex(ref, r"@[0-9a-f]{40}$", ref)


if __name__ == "__main__":
    unittest.main()
