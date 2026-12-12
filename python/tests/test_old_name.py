# SPDX-License-Identifier: Apache-2.0
"""The old name, quarter.pyz and python/bin/quarter, until 0.5.0: one warning on stderr, and the same stdout, stdin and
exit code as quarter-money. These need no engines, so they always run."""

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "python"))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_pyz import _builder

from quarter import old_name

WARNING = "quarter.pyz is now quarter-money.pyz. This name stops working in 0.5.0. Nothing else changes.\n"
MCP = "".join(
    json.dumps(m) + "\n"
    for m in (
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_files", "arguments": {}}},
    )
)


class OldName(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.dir = Path(cls.tmp.name).resolve()
        cls.new = _builder().build(cls.dir / "quarter-money.pyz")
        cls.old = _builder().build(cls.dir / "quarter.pyz", old_name=True)
        shutil.copyfile(ROOT / "tools.lock", cls.dir / "tools.lock")  # beside the command, as in the release archive
        (cls.dir / "shared").mkdir()
        (cls.dir / "shared" / "bank.csv").write_text("Date,Description,Amount\n2026-11-02,TEST,1.00\n")

    def both(self, *args, stdin="", new=None, old=None):
        """Run one command under both names, from the same folder."""
        return [
            subprocess.run(
                [sys.executable, "-I", str(program), *args],
                input=stdin.encode(),
                capture_output=True,
                check=False,
                cwd=self.dir,
                env={k: v for k, v in os.environ.items() if not k.startswith("QUARTER_")},
            )
            for program in (new or self.new, old or self.old)
        ]

    def same(self, *args, stdin="", code=None):
        new, old = self.both(*args, stdin=stdin)
        self.assertEqual(old.stdout, new.stdout)  # bytes, not text
        self.assertEqual(old.returncode, new.returncode)
        self.assertEqual(old.stderr.decode(), WARNING + new.stderr.decode())
        if code is not None:
            self.assertEqual(new.returncode, code)
        return new

    def test_usage_and_refusals_are_the_same_after_one_warning(self):
        self.assertIn(b"quarter-money proofs", self.same(code=2).stderr)
        self.same("no-such-product", code=2)
        self.same("mcp", code=2)
        self.same("proofs", "payouts", "a.csv", "b.csv", code=2)
        self.same("ingest", "check", "missing.ofx", code=2)

    def test_mcp_stdout_is_byte_for_byte_the_same(self):
        """The warning must never reach stdout: a client reads JSON-RPC there."""
        done = self.same("mcp", "--root", "shared", stdin=MCP, code=0)
        answers = [json.loads(line) for line in done.stdout.splitlines()]
        self.assertEqual([a["id"] for a in answers], [1, 2, 3])
        self.assertEqual(answers[0]["result"]["serverInfo"]["name"], "quarter")  # the server keeps its name

    def test_the_clone_wrapper_warns_with_its_own_path(self):
        new, old = self.both("mcp", new=ROOT / "python/bin/quarter-money", old=ROOT / "python/bin/quarter")
        self.assertEqual((old.stdout, old.returncode), (new.stdout, new.returncode))
        self.assertTrue(old.stderr.decode().startswith("python/bin/quarter is now python/bin/quarter-money. "))

    def test_no_stderr_at_all_keeps_stdout_clean(self):
        out = io.StringIO()
        with (
            mock.patch.object(sys, "stderr", None),
            mock.patch.object(old_name, "run", return_value=0),
            contextlib.redirect_stdout(out),
        ):
            self.assertEqual(old_name.main(), 0)
        self.assertEqual(out.getvalue(), "")

    def test_the_new_name_never_warns(self):
        new, _ = self.both("mcp", "--root", "shared", stdin=MCP)
        self.assertEqual(new.stderr, b"")


if __name__ == "__main__":
    unittest.main()
