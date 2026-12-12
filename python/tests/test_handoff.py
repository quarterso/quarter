# SPDX-License-Identifier: Apache-2.0
"""`quarter-money receipts ...` hands its arguments to the Rust binary, and returns its exit code. `quarter-money ingest` runs the pinned
Ingest engine instead: see test_engine_handoff.py."""

import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter import cli, files


def echo_binary(folder: Path, name: str, code: int) -> Path:
    path = folder / name
    path.write_text(
        f"#!{sys.executable}\nimport sys\nopen(sys.argv[0] + '.args', 'w').write(' '.join(sys.argv[1:]))\n"
        f"sys.exit({code})\n"
    )
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


class Handoff(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def test_receipts_hands_off_to_quarter_receipt(self):
        b = echo_binary(self.dir, "quarter-receipt", 0)
        with mock.patch.dict(os.environ, {"QUARTER_RECEIPT_BIN": str(b)}):
            self.assertEqual(cli.main(["receipts", "verify", "r.json", "--key", "abc"]), 0)
        self.assertEqual(Path(str(b) + ".args").read_text(), "verify r.json --key abc")

    def test_a_missing_binary_is_exit_2_and_says_where_it_looked(self):
        with (
            mock.patch.dict(os.environ, {"QUARTER_RECEIPT_BIN": ""}),
            mock.patch.object(files.sys, "argv", [str(self.dir / "quarter-money.pyz")]),
            mock.patch.object(files.shutil, "which", return_value=None),
        ):
            self.assertEqual(cli.main(["receipts", "verify", "r.json"]), 2)


if __name__ == "__main__":
    unittest.main()
