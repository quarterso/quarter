# SPDX-License-Identifier: Apache-2.0
"""scripts/check-mcpb.py: a packed bundle must hold exactly the staged files, byte for byte."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
import warnings
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "check-mcpb.py"


def check(stage: Path, bundle: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-I", str(SCRIPT), str(stage), str(bundle)], check=False, capture_output=True, text=True
    )


class CheckMcpb(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        self.stage = root / "stage"
        (self.stage / "server" / "bin").mkdir(parents=True)
        (self.stage / "manifest.json").write_text('{"name": "quarter"}\n')
        (self.stage / "server" / "bin" / "quarter-ingest").write_bytes(b"\x7fELF binary")
        self.bundle = root / "q.mcpb"

    def pack(self, extra: dict[str, bytes] | None = None, leave_out: str | None = None) -> None:
        with zipfile.ZipFile(self.bundle, "w") as z:
            for p in sorted(self.stage.rglob("*")):
                name = p.relative_to(self.stage).as_posix()
                if p.is_file() and name != leave_out:
                    z.write(p, name)
            for name, data in (extra or {}).items():
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore")
                    z.writestr(name, data)

    def test_a_bundle_of_exactly_the_staged_files_passes(self) -> None:
        self.pack()
        got = check(self.stage, self.bundle)
        self.assertEqual(got.returncode, 0, got.stdout)
        self.assertIn("2 files, 2 staged; matches", got.stdout)

    def test_a_file_that_was_not_staged_fails(self) -> None:
        self.pack(extra={"server/extra.py": b"print('x')\n"})
        got = check(self.stage, self.bundle)
        self.assertEqual(got.returncode, 1)
        self.assertIn("not staged, but in the bundle: server/extra.py", got.stdout)

    def test_a_missing_file_fails(self) -> None:
        self.pack(leave_out="server/bin/quarter-ingest")
        got = check(self.stage, self.bundle)
        self.assertEqual(got.returncode, 1)
        self.assertIn("missing from the bundle: server/bin/quarter-ingest", got.stdout)

    def test_a_changed_file_fails(self) -> None:
        self.pack()
        (self.stage / "manifest.json").write_text('{"name": "other"}\n')
        got = check(self.stage, self.bundle)
        self.assertEqual(got.returncode, 1)
        self.assertIn("SHA-256 differs: manifest.json", got.stdout)

    def test_two_entries_of_one_name_fail(self) -> None:
        self.pack(extra={"manifest.json": b"{}"})
        got = check(self.stage, self.bundle)
        self.assertEqual(got.returncode, 1)
        self.assertIn("two entries named 'manifest.json'", got.stdout + got.stderr)

    def test_an_unsafe_path_fails(self) -> None:
        self.pack(extra={"../outside.py": b"x"})
        got = check(self.stage, self.bundle)
        self.assertEqual(got.returncode, 1)
        self.assertIn("unsafe path", got.stdout + got.stderr)


if __name__ == "__main__":
    unittest.main()
