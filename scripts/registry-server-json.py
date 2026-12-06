#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Print server.json for one published release, ready for the MCP registry.

    python3 -I scripts/registry-server-json.py server.json vX.Y.Z SHA256SUMS

It refuses unless server.json's version, and its package's version and identifier, are this release's, then sets the
package's fileSha256 to the .mcpb's line in that release's SHA256SUMS. The hash is never typed in. Standard library
only.
"""

import json
import re
import sys


def main(argv: list[str]) -> int:
    path, tag, sums = argv
    if not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
        raise SystemExit(f"not a release tag: {tag}")
    version = tag[1:]
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    mcpb = f"quarter-mcp-{tag}.mcpb"
    if data["version"] != version:
        raise SystemExit(f"server.json says {data['version']}, the release is {version}")
    (pkg,) = [p for p in data["packages"] if p["registryType"] == "mcpb"]
    if pkg["version"] != version or not pkg["identifier"].endswith(f"/releases/download/{tag}/{mcpb}"):
        raise SystemExit(f"the mcpb package does not name {mcpb}: {pkg['identifier']}")
    hashes = {}
    with open(sums, encoding="utf-8") as f:
        for line in f:
            parts = line.split()
            if len(parts) == 2:
                hashes[parts[1].lstrip("*")] = parts[0]
    sha = hashes.get(mcpb, "")
    if not re.fullmatch(r"[0-9a-f]{64}", sha):
        raise SystemExit(f"{mcpb} has no SHA-256 in SHA256SUMS")
    pkg["fileSha256"] = sha
    print(json.dumps(data, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
