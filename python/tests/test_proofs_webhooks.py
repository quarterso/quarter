# SPDX-License-Identifier: Apache-2.0
"""Quarter Proofs webhooks, written from the F3 spec before the code: did the app process every event the processor
sent, once and in order?

    quarter-money proofs webhooks EVENTS LOG [--as-of TIME] [--out DIR]

EVENTS is the processor's event export (one JSON event per line, read as the reader kind stripe-events); LOG is the
app's processed-event log (CSV with event_id and processed_at, read as events-log). One answer per event:

  processed     in the export, processed once, and not before an older event for the same object
  pending       in the export, not processed, and the processor may still deliver it (its 3-day retries are running)
  missed        in the export, never processed, and the log runs past the end of the retries
  at_risk       missed, and 25 to 30 days old: soon the processor no longer holds it
  duplicate     processed more than once
  out_of_order  an older event for an object processed after a newer one for it was
  unknown       processed, and not in the export although the export covers when it was sent
  not_proved    the files do not cover the event, so nothing is said

The scenario is fixtures/events: its answers were worked out by hand in fixtures/events/expected.json. The reader is a
stand-in printing the records fixtures/events/*.expected.jsonl hold, which the Rust reader is tested against.
"""

import contextlib
import csv
import hashlib
import io
import json
import re
import socket
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stand_in import CONTRACT, StandIn, lines

from quarter import cli
from quarter.nickel import webhooks

FIXTURES = Path(__file__).resolve().parents[2] / "fixtures" / "events"
EXPECTED = json.loads((FIXTURES / "expected.json").read_text(encoding="utf-8"))
COMPARED = (
    "event_id",
    "event_type",
    "object_id",
    "created_at",
    "status",
    "also",
    "processed_count",
    "first_processed_at",
    "last_processed_at",
    "newer_event_id",
    "age_days",
    "export_line",
    "log_lines",
)
COLUMNS = list(COMPARED) + ["why"]
# Integration-correctness words only (D661): nothing an answer says reads as a security finding.
NOT_SAID = re.compile(r"attack|forg|spoof|malicious|exploit|vulnerab|severity|breach|threat|tamper", re.IGNORECASE)
PRIVATE = ("rosalind", "Featherstone", "welcome email")


def items(name: str) -> list[dict]:
    return [json.loads(x) for x in (FIXTURES / name).read_text(encoding="utf-8").splitlines()]


EVENTS = items("stripe-events.expected.jsonl")
LOG = items("processed-events.expected.jsonl")


def ev(eid, created, obj="sub_T1", line=1, etype="customer.subscription.updated"):
    rec = {"type": "event", "external_id": eid, "event_type": etype, "occurred_at": created, "livemode": False}
    if obj:
        rec.update(object_id=obj, object_type=obj.split("_")[0])
    return {"line": line, "kind": "stripe-events", "file": "events.jsonl", "record": rec}


def done(eid, at, line=2):
    rec = {"type": "processed_event", "external_id": eid, "occurred_at": at}
    return {"line": line, "kind": "events-log", "file": "log.csv", "record": rec}


def answer(result, eid):
    [a] = [a for a in result["answers"] if a["event_id"] == eid]
    return a


class Scenario(unittest.TestCase):
    """Every answer, from the fixtures, against the answers worked out by hand."""

    def setUp(self):
        self.result = webhooks.check(EVENTS, LOG)

    def test_every_answer_matches_the_hand_worked_one(self):
        got = [{k: a[k] for k in COMPARED} for a in self.result["answers"]]
        self.assertEqual(got, EXPECTED["answers"])

    def test_the_counts_ranges_and_as_of(self):
        r = self.result
        self.assertEqual(r["format"], EXPECTED["format"])
        self.assertEqual(r["counts"], EXPECTED["counts"])
        self.assertEqual(list(r["counts"]), list(webhooks.STATUSES))
        for key in ("as_of", "as_of_from", "export_from", "export_to", "log_from", "log_to", "export_repeats"):
            self.assertEqual(r[key], EXPECTED[key], key)

    def test_every_answer_says_why_in_integration_words(self):
        for a in self.result["answers"]:
            self.assertTrue(a["why"].strip(), a["event_id"])
            self.assertIsNone(NOT_SAID.search(a["why"]), a["why"])

    def test_a_rerun_is_identical_and_the_receipts_chain(self):
        again = webhooks.check(EVENTS, LOG)
        self.assertEqual(json.dumps(again, sort_keys=True), json.dumps(self.result, sort_keys=True))
        receipts = self.result["receipts"]
        self.assertEqual(len(receipts), len(self.result["answers"]))
        self.assertEqual([r["seq"] for r in receipts], list(range(1, len(receipts) + 1)))
        self.assertTrue(webhooks.verify_chain(receipts))
        changed = [dict(r) for r in receipts]
        changed[3] = {**changed[3], "answer": {**changed[3]["answer"], "status": "processed"}}
        self.assertFalse(webhooks.verify_chain(changed))

    def test_inputs_ride_on_every_receipt(self):
        inputs = {"events_sha256": "a" * 64, "log_sha256": "b" * 64}
        r = webhooks.check(EVENTS, LOG, inputs=inputs)
        self.assertEqual(r["inputs"], inputs)
        self.assertTrue(all(x["inputs"] == inputs for x in r["receipts"]))

    def test_nothing_but_ids_times_and_lines_is_copied_from_a_record(self):
        events = [dict(e) for e in EVENTS]
        events[0] = {**events[0], "record": {**events[0]["record"], "description": "Rosalind Featherstone"}}
        log = [dict(x) for x in LOG]
        log[0] = {**log[0], "record": {**log[0]["record"], "note": "welcome email for rosalind@example.com"}}
        text = json.dumps(webhooks.check(events, log))
        for word in PRIVATE:
            self.assertNotIn(word, text)


class Rules(unittest.TestCase):
    """The edges of each rule, one small case each."""

    START, END = "2026-10-01T00:00:00Z", "2026-12-01T00:00:00Z"

    def unprocessed(self, created):
        """The answer for one unprocessed event, with a log that runs from START to END."""
        log = [done("evt_Tfirst", self.START, 2), done("evt_Tlast", self.END, 3)]
        return answer(webhooks.check([ev("evt_T1", created)], log), "evt_T1")

    def test_at_risk_from_25_days_old_until_30(self):
        self.assertEqual(self.unprocessed("2026-11-06T00:00:01Z")["status"], "missed")  # 24 days 23:59:59
        self.assertEqual(self.unprocessed("2026-11-06T00:00:00Z")["status"], "at_risk")  # 25 days
        self.assertEqual(self.unprocessed("2026-11-01T00:00:01Z")["status"], "at_risk")  # 29 days 23:59:59
        past = self.unprocessed("2026-11-01T00:00:00Z")  # 30 days: the processor no longer holds it
        self.assertEqual((past["status"], past["age_days"]), ("missed", 30))

    def test_pending_while_the_retries_run_then_not_proved_when_the_log_stops_short(self):
        log = [done("evt_Tfirst", "2026-11-01T00:00:00Z", 2), done("evt_Tlast", "2026-11-30T00:00:00Z", 3)]
        events = [ev("evt_T1", "2026-11-29T00:00:00Z")]
        self.assertEqual(answer(webhooks.check(events, log), "evt_T1")["status"], "pending")
        later = webhooks.check(events, log, as_of="2026-12-10T00:00:00Z")
        self.assertEqual(later["as_of_from"], "flag")
        self.assertEqual(answer(later, "evt_T1")["status"], "not_proved")  # the log ends before the retries do

    def test_missed_needs_the_log_to_run_3_days_past_the_event(self):
        log = [done("evt_Tfirst", "2026-11-01T00:00:00Z", 2), done("evt_Tlast", "2026-11-13T00:00:00Z", 3)]
        just = [ev("evt_T1", "2026-11-10T00:00:00Z")]
        self.assertEqual(answer(webhooks.check(just, log), "evt_T1")["status"], "missed")
        short = [ev("evt_T1", "2026-11-10T00:00:01Z")]
        self.assertEqual(answer(webhooks.check(short, log), "evt_T1")["status"], "pending")

    def test_an_event_sent_before_the_log_starts_is_not_proved(self):
        self.assertEqual(self.unprocessed("2026-09-30T23:59:59Z")["status"], "not_proved")

    def test_no_log_lines_at_all_proves_nothing(self):
        result = webhooks.check([ev("evt_T1", "2026-11-01T00:00:00Z")], [])
        self.assertEqual(answer(result, "evt_T1")["status"], "not_proved")

    def test_an_older_event_processed_after_a_newer_one_is_out_of_order(self):
        events = [ev("evt_Tnew", "2026-11-10T10:00:01Z", line=1), ev("evt_Told", "2026-11-10T10:00:00Z", line=2)]
        log = [done("evt_Tnew", "2026-11-10T10:00:05Z", 2), done("evt_Told", "2026-11-10T10:00:06Z", 3)]
        result = webhooks.check(events, log)
        old = answer(result, "evt_Told")
        self.assertEqual((old["status"], old["newer_event_id"]), ("out_of_order", "evt_Tnew"))
        self.assertEqual(answer(result, "evt_Tnew")["status"], "processed")

    def test_ties_are_not_ordered(self):
        same_second = [ev("evt_Ta", "2026-11-10T10:00:00Z", line=1), ev("evt_Tb", "2026-11-10T10:00:00Z", line=2)]
        log = [done("evt_Tb", "2026-11-10T10:00:05Z", 2), done("evt_Ta", "2026-11-10T10:00:06Z", 3)]
        self.assertEqual({a["status"] for a in webhooks.check(same_second, log)["answers"]}, {"processed"})
        events = [ev("evt_Tnew", "2026-11-10T10:00:01Z", line=1), ev("evt_Told", "2026-11-10T10:00:00Z", line=2)]
        same_moment = [done("evt_Tnew", "2026-11-10T10:00:05Z", 2), done("evt_Told", "2026-11-10T10:00:05Z", 3)]
        self.assertEqual({a["status"] for a in webhooks.check(events, same_moment)["answers"]}, {"processed"})

    def test_events_for_other_objects_or_none_are_not_ordered(self):
        events = [ev("evt_Tnew", "2026-11-10T10:00:01Z", "sub_T2", 1), ev("evt_Told", "2026-11-10T10:00:00Z", None, 2)]
        log = [done("evt_Tnew", "2026-11-10T10:00:05Z", 2), done("evt_Told", "2026-11-10T10:00:06Z", 3)]
        self.assertEqual({a["status"] for a in webhooks.check(events, log)["answers"]}, {"processed"})

    def test_out_of_order_wins_over_duplicate_and_says_both(self):
        events = [ev("evt_Tnew", "2026-11-10T10:00:01Z", line=1), ev("evt_Told", "2026-11-10T10:00:00Z", line=2)]
        log = [
            done("evt_Told", "2026-11-10T10:00:02Z", 2),
            done("evt_Tnew", "2026-11-10T10:00:03Z", 3),
            done("evt_Told", "2026-11-10T10:00:04Z", 4),
        ]
        old = answer(webhooks.check(events, log), "evt_Told")
        self.assertEqual((old["status"], old["also"], old["processed_count"]), ("out_of_order", ["duplicate"], 2))

    def test_unknown_only_once_the_export_covers_3_days_before_the_processing(self):
        events = [ev("evt_T1", "2026-11-01T00:00:00Z", line=1), ev("evt_T2", "2026-11-20T00:00:00Z", line=2)]
        seen = [done("evt_T1", "2026-11-01T00:00:01Z", 2), done("evt_T2", "2026-11-20T00:00:01Z", 3)]
        at = webhooks.check(events, seen + [done("evt_Tx", "2026-11-04T00:00:00Z", 4)])
        self.assertEqual(answer(at, "evt_Tx")["status"], "unknown")
        before = webhooks.check(events, seen + [done("evt_Tx", "2026-11-03T23:59:59Z", 4)])
        self.assertEqual(answer(before, "evt_Tx")["status"], "not_proved")  # it may be older than the export
        after = webhooks.check(events, seen + [done("evt_Tx", "2026-11-20T00:00:02Z", 4)])
        self.assertEqual(answer(after, "evt_Tx")["status"], "not_proved")  # it may be newer than the export

    def test_a_repeated_export_line_counts_once_and_a_conflicting_one_is_refused(self):
        same = [ev("evt_T1", "2026-11-10T10:00:00Z", line=1), ev("evt_T1", "2026-11-10T10:00:00Z", line=2)]
        log = [done("evt_T1", "2026-11-10T10:00:05Z", 2)]
        result = webhooks.check(same, log)
        self.assertEqual(len(result["answers"]), 1)
        self.assertEqual(
            result["export_repeats"],
            [{"event_id": "evt_T1", "line": "events.jsonl line 2", "repeats": "events.jsonl line 1"}],
        )
        differ = [ev("evt_T1", "2026-11-10T10:00:00Z", line=1), ev("evt_T1", "2026-11-11T10:00:00Z", line=2)]
        with self.assertRaises(webhooks.Refused) as caught:
            webhooks.check(differ, log)
        self.assertIn("line 1", str(caught.exception))
        self.assertIn("line 2", str(caught.exception))

    def test_as_of_must_not_come_before_the_files_and_must_name_its_zone(self):
        events, log = [ev("evt_T1", "2026-11-10T10:00:00Z")], [done("evt_T1", "2026-11-10T10:00:05Z")]
        with self.assertRaises(webhooks.Refused):
            webhooks.check(events, log, as_of="2026-11-10T10:00:04Z")
        with self.assertRaises(webhooks.Refused):
            webhooks.check(events, log, as_of="2026-11-11T00:00:00")


class Command(unittest.TestCase):
    """`quarter-money proofs webhooks EVENTS LOG`, with a stand-in reader printing the fixtures' records."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name).resolve()
        (self.dir / "stripe-events.jsonl").write_text("event export bytes")
        (self.dir / "processed-events.csv").write_text("processed log bytes")

    def run_cli(self, *args, events=EVENTS, log=LOG, **reader):
        out, err = io.StringIO(), io.StringIO()
        canned = {"stripe-events.jsonl": lines(CONTRACT, *events), "processed-events.csv": lines(CONTRACT, *log)}
        with StandIn(outputs=canned, **reader), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(["proofs", "webhooks", *[str(a) for a in args]])
        return code, out.getvalue(), err.getvalue()

    def files(self):
        return self.dir / "stripe-events.jsonl", self.dir / "processed-events.csv"

    def test_summary_and_a_line_per_event_that_needs_a_look(self):
        code, out, _ = self.run_cli(*self.files())
        self.assertEqual(code, 1)
        self.assertEqual(
            out.splitlines()[0],
            "19 events against the processed-event log (as of 2026-11-30T12:00:05Z): 7 processed, 1 pending, "
            "2 missed, 1 at risk, 1 duplicate, 2 out of order, 2 unknown, 3 not proved.",
        )
        self.assertIn("- evt_1QaA03 invoice.paid, created 2026-11-03T08:00:00Z: at risk.", out)
        self.assertIn("- evt_1QaA05 customer.subscription.updated, created 2026-11-12T15:00:00Z: out of order.", out)
        self.assertIn("- evt_1QzZ01, processed 2026-11-16T10:00:00Z: unknown.", out)
        self.assertNotIn("- evt_1QaA01 ", out)  # processed: not listed
        self.assertNotIn("- evt_1QaA11 ", out)  # pending: not listed

    def test_answers_and_receipts_go_to_a_new_folder_beside_the_log(self):
        _, out, _ = self.run_cli(*self.files())
        folder = self.dir / "proofs"
        self.assertIn(f"Answers: {folder}", out)
        with (folder / "answers.csv").open(encoding="utf-8", newline="") as f:
            reader = csv.DictReader(f)
            rows = list(reader)
        self.assertEqual(reader.fieldnames, COLUMNS)
        self.assertEqual([r["status"] for r in rows], [a["status"] for a in EXPECTED["answers"]])
        dup = rows[[a["event_id"] for a in EXPECTED["answers"]].index("evt_1QaA13")]
        self.assertEqual(dup["also"], "duplicate")
        self.assertEqual(dup["log_lines"], "processed-events.csv line 14; processed-events.csv line 16")
        receipts = [json.loads(x) for x in (folder / "receipts.jsonl").read_text(encoding="utf-8").splitlines()]
        self.assertEqual(len(receipts), 19)
        self.assertTrue(webhooks.verify_chain(receipts))
        self.assertEqual(receipts[0]["inputs"]["events_sha256"], hashlib.sha256(b"event export bytes").hexdigest())

    def test_a_rerun_writes_the_same_bytes_and_never_over_an_input(self):
        before = {p.name: p.read_bytes() for p in self.dir.iterdir()}
        self.run_cli(*self.files())
        self.run_cli(*self.files())
        for name in ("answers.csv", "receipts.jsonl"):
            self.assertEqual((self.dir / "proofs" / name).read_bytes(), (self.dir / "proofs-2" / name).read_bytes())
        self.assertEqual({n: (self.dir / n).read_bytes() for n in before}, before)
        code, _, err = self.run_cli(*self.files(), "--out", self.dir / "proofs")
        self.assertEqual((code, "not empty" in err), (2, True))

    def test_nothing_private_reaches_the_screen_or_a_file(self):
        events = [dict(e) for e in EVENTS]
        events[0] = {**events[0], "record": {**events[0]["record"], "description": "Rosalind Featherstone"}}
        _, out, err = self.run_cli(*self.files(), events=events)
        written = "".join(p.read_text(encoding="utf-8") for p in (self.dir / "proofs").iterdir())
        for word in PRIVATE:
            self.assertNotIn(word, out + err + written)

    def test_exit_0_when_every_event_is_processed_or_pending(self):
        events = [e for e in EVENTS if e["record"]["external_id"] in ("evt_1QaA01", "evt_1QaA11", "evt_1QaA12")]
        log = [x for x in LOG if x["record"]["external_id"] in ("evt_1QaA01", "evt_1QaA12")]
        code, out, _ = self.run_cli(*self.files(), events=events, log=log)
        self.assertEqual(code, 0, out)
        self.assertIn("2 processed, 1 pending.", out.splitlines()[0])

    def test_as_of_from_the_command_line(self):
        code, out, _ = self.run_cli(*self.files(), "--as-of", "2026-12-03T00:00:00Z")
        self.assertEqual(code, 1)
        self.assertIn("(as of 2026-12-03T00:00:00Z)", out.splitlines()[0])
        self.assertIn("- evt_1QaA11 invoice.paid, created 2026-11-29T20:00:00Z: not proved.", out)
        code, _, err = self.run_cli(*self.files(), "--as-of", "2026-11-01T00:00:00Z")
        self.assertEqual(code, 2)
        self.assertIn("as of", err)

    def test_bad_input_is_exit_2_with_a_hint(self):
        events, log = self.files()
        code, _, err = self.run_cli(self.dir / "nope.jsonl", log)
        self.assertEqual((code, "nope.jsonl: no such file" in err), (2, True))
        code, _, err = self.run_cli(events, log, stderr="quarter-files: line 3: not a JSON object\n", code=1)
        self.assertEqual(code, 2)
        self.assertIn("stripe-events.jsonl: line 3: not a JSON object", err)
        payout = {"line": 2, "kind": "stripe", "file": "stripe-events.jsonl", "record": {"type": "payout"}}
        code, _, err = self.run_cli(events, log, events=[payout])
        self.assertEqual(code, 2)
        self.assertIn("one event per line", err)
        code, _, err = self.run_cli(events, log, log=[payout])
        self.assertEqual(code, 2)
        self.assertIn("event_id and processed_at", err)
        self.assertEqual(self.run_cli(events)[0], 2)

    def test_the_usage_names_the_job(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(["proofs"])
        self.assertEqual(code, 2)
        self.assertIn("quarter proofs webhooks EVENTS LOG", err.getvalue())

    def test_no_network(self):
        def refuse(*a, **k):
            raise AssertionError("proofs touched the network")

        with mock.patch.object(socket, "socket", refuse), mock.patch.object(socket, "getaddrinfo", refuse):
            code, _, _ = self.run_cli(*self.files())
        self.assertEqual(code, 1)


if __name__ == "__main__":
    unittest.main()
