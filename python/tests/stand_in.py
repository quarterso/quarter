# SPDX-License-Identifier: Apache-2.0
"""A stand-in quarter-ingest binary for tests: it prints canned output, so the Python tests run without Rust."""

import json
import os
import stat
import sys
import tempfile
from pathlib import Path
from unittest import mock

CONTRACT = {
    "contract": "quarter-files-read/1",
    "tool_version": "0.1.0",
    "schema_version": "0.1.0",
    "schema_sha256": "0" * 64,
}


def lines(*items):
    return "".join(json.dumps(i) + "\n" for i in items)


class StandIn:
    """A fake quarter-ingest. `outputs` maps a file name to the stdout printed when that file is read."""

    def __init__(self, stdout="", stderr="", code=0, outputs=None):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "quarter-ingest"
        self.path.write_text(
            f"#!{sys.executable}\nimport os, sys\nouts = {outputs or {}!r}\n"
            f"name = os.path.basename(sys.argv[-1])\nsys.stdout.write(outs.get(name, {stdout!r}))\n"
            f"sys.stderr.write({stderr!r})\nsys.exit({code})\n"
        )
        self.path.chmod(self.path.stat().st_mode | stat.S_IXUSR)

    def __enter__(self):
        self.env = mock.patch.dict(os.environ, {"QUARTER_INGEST_BIN": str(self.path)})
        self.env.start()
        return self

    def __exit__(self, *exc):
        self.env.stop()
        self.dir.cleanup()
