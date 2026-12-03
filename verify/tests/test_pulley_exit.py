# SPDX-License-Identifier: Apache-2.0
"""Pulley exit check: every export present and opening, missing ones listed with where to get them, receipts."""
import contextlib
import io
import json
import socket
import sys
import tempfile
import unittest
import zipfile
from datetime import date, datetime, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import pulley_build

import pulley_exit

NOW = datetime(2026, 12, 3, 22, 0, tzinfo=timezone.utc)
TODAY = date(2026, 12, 3)


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name) / "pulley"
        pulley_build.complete(self.dir)

    def run_check(self, **kw):
        return pulley_exit.run(self.dir, kw.pop("overrides", None), kw.pop("today", TODAY), NOW)

    def states(self, r):
        return {e["kind"]: e["state"] for e in r["exports"]}


class Complete(Base):
    def test_every_export_saved_and_open(self):
        r = self.run_check()
        self.assertTrue(r["complete"])
        self.assertEqual(set(self.states(r).values()), {"saved"})
        self.assertEqual({f["status"] for f in r["files"]}, {"ok"})
        room = next(f for f in r["files"] if f["kind"] == "data_room")
        self.assertIn("files in 2 top folders", room["detail"])
        self.assertEqual(r["days_left"], 5)
        self.assertIn("5 day(s) until Pulley closes on 2026-12-08", pulley_exit.text(r))
        self.assertIn("Every export is saved and opens.", pulley_exit.text(r))

    def test_the_report_never_advises(self):
        out = pulley_exit.text(self.run_check())
        self.assertIn("Check with your lawyer or accountant.", out)
        self.assertIn("does not check that your cap table is right", out)

    def test_receipts_per_file_and_one_chained_report(self):
        r = self.run_check()
        rows = r["receipts"]
        self.assertEqual(len(rows), len(r["files"]) + 1)
        self.assertEqual(rows[-1]["type"], "report")
        self.assertEqual(rows[0]["file"]["sha256"], r["files"][0]["sha256"])
        self.assertTrue(pulley_exit.verify(rows))
        bad = json.loads(json.dumps(rows))
        bad[0]["file"]["bytes"] += 1
        self.assertFalse(pulley_exit.verify(bad))

    def test_after_the_deadline_it_says_so(self):
        out = pulley_exit.text(self.run_check(today=date(2026, 12, 9)))
        self.assertIn("Pulley closed on 2026-12-08", out)
        self.assertIn("2027-01-31", out)


class Missing(Base):
    def test_missing_exports_are_listed_with_where_to_get_them(self):
        for name in ("Vesting Details Report.csv", "data-room.zip"):
            (self.dir / name).unlink()
        r = self.run_check()
        self.assertFalse(r["complete"])
        self.assertEqual((self.states(r)["vesting_report"], self.states(r)["data_room"]), ("missing", "missing"))
        out = pulley_exit.text(r)
        self.assertIn("  - Data Room: Company, then Data Room, then Download All.", out)
        self.assertIn("  - Vesting Details Report: Company, then Reports, then Vesting Details Report.", out)

    def test_certificates_are_optional(self):
        (self.dir / "share-certificates.zip").unlink()
        r = self.run_check()
        self.assertTrue(r["complete"])
        self.assertEqual(self.states(r)["certificates"],
                         "missing (skip if you never issued electronic certificates)")

    def test_an_empty_folder_lists_everything(self):
        for p in self.dir.iterdir():
            p.unlink()
        r = self.run_check()
        self.assertFalse(r["complete"])
        self.assertEqual(r["to_do"], 7)
        self.assertEqual(len(r["receipts"]), 1)  # the report alone


class Broken(Base):
    def test_an_empty_file(self):
        (self.dir / "cap-table-all-time.xlsx").write_bytes(b"")
        r = self.run_check()
        self.assertEqual(self.states(r)["cap_table"], "empty")
        self.assertFalse(r["complete"])
        self.assertIn("0 bytes", pulley_exit.text(r))

    def test_a_corrupt_zip_and_a_fake_workbook(self):
        (self.dir / "data-room.zip").write_bytes(b"PK\x03\x04 not really a zip")
        with zipfile.ZipFile(self.dir / "cap-table-all-time.xlsx", "w") as z:
            z.writestr("hello.txt", "not a workbook")
        r = self.run_check()
        st = self.states(r)
        self.assertEqual((st["data_room"], st["cap_table"]), ("saved but does not open", "saved but does not open"))
        self.assertIn("Not an Excel workbook", pulley_exit.text(r))

    def test_a_damaged_file_inside_the_archive(self):
        pulley_build.damage_member(self.dir / "data-room.zip")
        r = self.run_check()
        room = next(f for f in r["files"] if f["kind"] == "data_room")
        self.assertEqual(room["status"], "does_not_open")
        self.assertIn("is damaged", room["detail"])
        stored = next(f for f in r["files"] if f["kind"] == "certificates")  # stored, not compressed: CRC check
        self.assertEqual(stored["status"], "ok")
        pulley_build.damage_member(self.dir / "share-certificates.zip")
        certs = next(f for f in self.run_check()["files"] if f["kind"] == "certificates")
        self.assertEqual(certs["status"], "does_not_open")
        self.assertIn("is damaged", certs["detail"])

    def test_a_damaged_workbook_member(self):
        pulley_build.damage_member(self.dir / "cap-table-all-time.xlsx")
        r = self.run_check()
        self.assertEqual(self.states(r)["cap_table"], "saved but does not open")

    def test_a_header_only_report_opens_but_says_so(self):
        (self.dir / "Cancelled Securities Report.csv").write_text("Holder,Security,Shares\n")
        r = self.run_check()
        self.assertEqual(self.states(r)["cancelled_report"], "saved")
        f = next(f for f in r["files"] if f["kind"] == "cancelled_report")
        self.assertEqual(f["status"], "header_only")
        self.assertTrue(r["complete"])  # a company may have cancelled nothing

    def test_a_wrong_type_for_an_export(self):
        (self.dir / "Granted Securities Report.csv").unlink()
        (self.dir / "Granted Securities Report.pdf").write_bytes(b"%PDF-1.4")
        r = self.run_check(overrides={"Granted Securities Report.pdf": "granted_report"})
        self.assertEqual(self.states(r)["granted_report"], "saved but does not open")
        self.assertIn("should be .xlsx or .csv", pulley_exit.text(r))


class Naming(Base):
    def test_unrecognised_files_are_named_and_as_assigns_them(self):
        (self.dir / "data-room.zip").rename(self.dir / "download (3).zip")
        (self.dir / "cap-table-all-time.xlsx").rename(self.dir / "export.xlsx")
        r = self.run_check()
        self.assertEqual(self.states(r)["data_room"], "saved")  # any other ZIP is the data room
        self.assertEqual(self.states(r)["cap_table"], "saved")  # any other workbook is the cap table
        (self.dir / "notes.txt").write_text("x")
        r = self.run_check()
        self.assertEqual(r["ignored"], ["notes.txt"])
        self.assertIn("Not recognised (name them with --as FILE=KIND): notes.txt", pulley_exit.text(r))
        with self.assertRaisesRegex(pulley_exit.InputError, "kind must be"):
            self.run_check(overrides={"notes.txt": "nope"})
        with self.assertRaisesRegex(pulley_exit.InputError, "no file"):
            self.run_check(overrides={"absent.xlsx": "cap_table"})


class Cli(Base):
    def cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = pulley_exit.main([str(a) for a in args])
        return code, out.getvalue(), err.getvalue()

    def test_exit_codes_out_folder_and_no_network(self):
        def refuse(*a, **k):
            raise AssertionError("pulley_exit touched the network")
        with mock.patch.object(socket, "socket", refuse), mock.patch.object(socket, "getaddrinfo", refuse):
            code, out, _ = self.cli(self.dir, "--today", "2026-12-03", "--out", self.dir.parent / "report")
        self.assertEqual(code, 0)
        rows = [json.loads(x) for x in (self.dir.parent / "report/receipts.jsonl").read_text().splitlines()]
        self.assertTrue(pulley_exit.verify(rows))
        self.assertEqual((self.dir.parent / "report/report.txt").read_text().strip(), out.strip())
        (self.dir / "data-room.zip").unlink()
        self.assertEqual(self.cli(self.dir, "--today", "2026-12-03")[0], 1)
        code, _, err = self.cli(self.dir, "--out", self.dir.parent / "report")
        self.assertEqual((code, "not empty" in err), (2, True))
        self.assertEqual(self.cli(self.dir.parent / "nope")[0], 2)
        self.assertEqual(self.cli(self.dir, "--today", "Dec 3")[0], 2)
        self.assertEqual(self.cli(self.dir, "--as", "nokind")[0], 2)

    def test_it_never_writes_into_the_export_folder(self):
        before = sorted((p.name, p.read_bytes()) for p in self.dir.iterdir())
        self.cli(self.dir)
        self.assertEqual(sorted((p.name, p.read_bytes()) for p in self.dir.iterdir()), before)


if __name__ == "__main__":
    unittest.main()
