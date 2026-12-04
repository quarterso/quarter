# SPDX-License-Identifier: Apache-2.0
"""The pipeline file: TOML or JSON, strict, and refused whole before anything is read."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter.pipeline import spec

GOOD = """
[pipeline]
name = "payouts-vs-bank"

[[source]]
id = "payouts"
file = "exports/payouts.csv"
as = "stripe"

[[source]]
id = "bank"
file = "exports/statement.bai"

[[step]]
use = "match"
payouts = "payouts"
bank = "bank"

[[check]]
rule = "payout_missing"

[[check]]
rule = "payout_late"
after_business_days = 2

[[output]]
to = "out/payouts.csv"

[[output]]
to = "out/payouts.sqlite"
"""


class PipelineFile(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name).resolve()

    def write(self, text, name="pipeline.toml"):
        path = self.dir / name
        path.write_text(text)
        return path

    def refused(self, text, name="pipeline.toml"):
        with self.assertRaises(spec.Refused) as caught:
            spec.load(self.write(text, name))
        return str(caught.exception)

    def test_a_good_file_loads_with_paths_under_its_folder(self):
        p = spec.load(self.write(GOOD))
        self.assertEqual(p.name, "payouts-vs-bank")
        self.assertEqual([s.id for s in p.sources], ["payouts", "bank"])
        self.assertEqual(p.sources[0].path, self.dir / "exports/payouts.csv")
        self.assertEqual(p.sources[0].kind, "stripe")
        self.assertIsNone(p.sources[1].kind)
        self.assertEqual(p.steps[0].use, "match")
        self.assertEqual(p.steps[0].args, {"payouts": "payouts", "bank": "bank"})
        self.assertEqual([c.rule for c in p.checks], ["payout_missing", "payout_late"])
        self.assertEqual(p.checks[1].args, {"after_business_days": 2})
        self.assertEqual([o.format for o in p.outputs], ["csv", "sqlite"])

    def test_json_says_the_same(self):
        as_json = {
            "pipeline": {"name": "p"},
            "source": [{"id": "payouts", "file": "a.csv"}, {"id": "bank", "file": "b.bai"}],
            "step": [{"use": "match", "payouts": "payouts", "bank": "bank"}],
            "output": [{"to": "out/r.jsonl"}],
        }
        p = spec.load(self.write(json.dumps(as_json), "pipeline.json"))
        self.assertEqual(p.outputs[0].format, "jsonl")

    def test_unknown_names_are_refused_before_any_read(self):
        cases = {
            GOOD.replace('use = "match"', 'use = "shell"'): "step shell is not known",
            GOOD.replace('rule = "payout_missing"', 'rule = "anything"'): "check anything is not known",
            GOOD.replace('to = "out/payouts.csv"', 'to = "out/payouts.xlsx"'): "output out/payouts.xlsx",
            GOOD.replace('as = "stripe"', 'as = "stripe"\nrun = "rm -rf /"'): "source payouts: unknown key run",
            GOOD.replace('bank = "bank"', 'bank = "nope"'): "no source nope",
            GOOD + '\n[hooks]\npre = "x"\n': "unknown section hooks",
        }
        for text, words in cases.items():
            self.assertIn(words, self.refused(text))

    def test_paths_stay_inside_the_folder(self):
        for bad in ("/etc/passwd", "../secrets.csv", "exports/../../x.csv"):
            self.assertIn("inside the pipeline's folder", self.refused(GOOD.replace("exports/payouts.csv", bad)))
        self.assertIn("inside the pipeline's folder", self.refused(GOOD.replace("out/payouts.csv", "../out.csv")))

    def test_shape_errors_name_what_is_wrong(self):
        self.assertIn("pipeline needs a name", self.refused(GOOD.replace('name = "payouts-vs-bank"', "")))
        self.assertIn("name", self.refused(GOOD.replace("payouts-vs-bank", "Payouts vs Bank!")))
        self.assertIn("twice", self.refused(GOOD.replace('id = "bank"', 'id = "payouts"')))
        self.assertIn(
            "after_business_days", self.refused(GOOD.replace("after_business_days = 2", "after_business_days = -1"))
        )
        self.assertIn("at least one step", self.refused(GOOD.split("[[step]]")[0] + "[[output]]\nto = 'out/x.csv'\n"))
        self.assertIn("not TOML", self.refused("this is = = not toml"))
        self.assertIn(".toml or .json", self.refused(GOOD, "pipeline.yaml"))


if __name__ == "__main__":
    unittest.main()
