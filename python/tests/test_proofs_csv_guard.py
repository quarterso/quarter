# SPDX-License-Identifier: Apache-2.0
"""answers.csv guards against spreadsheet formulas without touching blank cells (Proofs webhooks)."""

import csv
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter import proofs
from quarter.nickel import webhooks


def answer(**over):
    a = {k: "" for k in webhooks.COLUMNS}
    a.update({"event_id": "evt_1", "status": "missed", "also": [], "log_lines": []}, **over)
    return a


class WebhooksCsvGuard(unittest.TestCase):
    def rows(self, a):
        with tempfile.TemporaryDirectory() as d:
            proofs._write_webhooks_csv(Path(d), {"answers": [a]})
            return list(csv.DictReader(io.StringIO((Path(d) / "answers.csv").read_text())))

    def test_a_blank_cell_stays_blank(self):
        (row,) = self.rows(answer())
        self.assertEqual((row["also"], row["newer_event_id"], row["why"]), ("", "", ""))

    def test_a_formula_looking_cell_is_quoted(self):
        (row,) = self.rows(answer(why="=HYPERLINK(1)", object_id="-1"))
        self.assertEqual((row["why"], row["object_id"]), ("'=HYPERLINK(1)", "'-1"))


if __name__ == "__main__":
    unittest.main()
