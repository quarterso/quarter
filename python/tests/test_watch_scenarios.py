# SPDX-License-Identifier: Apache-2.0
"""Quarter Watch v1 (F5): the nine fixed-clock scenarios, written from the spec and the
fixtures/watch contract BEFORE the engine exists (test-first).

Every test asserts the engine's produced ``alerts.jsonl`` and ``runs.jsonl`` match the
scenario's ``expected-alerts.jsonl`` / ``expected-runs.jsonl`` under its fixed clock. The
expected files give only the fields that decide behaviour; the engine adds the rest (the
format name, seq, prev_hash, hash, the rule hash, the inputs and the message), so each
actual line is projected onto the keys the expected line pins and compared in order.

The engine does not exist yet. These tests therefore FAIL now, cleanly, with
"Quarter Watch engine ... not implemented yet" (see ``_watch``) -- not an import/collection
error. They become real passing assertions once ``quarter/watch`` is built.

The seam the engine must offer (what these tests drive), all in ``quarter.watch.engine``:

* ``Refused``                              -- exception raised when a pipeline file is refused.
* ``check(pipeline_path)``                 -- validate a watch pipeline file; raise ``Refused``
                                              (message, 1-based line) on a secret / bad key.
* ``run_once(pipeline_path, now)``         -- perform ONE scheduled run at the fixed clock
                                              ``now`` (aware UTC ``datetime``). The run's base
                                              folder is ``pipeline_path.parent``; it reads
                                              ``exports/`` through the reader, runs the
                                              checks/outputs, evaluates the monitors, appends
                                              the decided lines to ``<folder>/alerts.jsonl`` and
                                              one state line to ``<folder>/runs.jsonl``, and
                                              persists any cross-run state under ``<folder>``.
* ``mute(folder, monitor, duration, why, now)``
                                              -- register a mute; raise ``Refused`` for >30d or
                                              a missing reason.
* ``verify_chain(folder)``                 -- re-check ``alerts.jsonl``; return ``(ok: bool,
                                              detail: str)`` where ``detail`` names the first
                                              bad line when broken.

Delivery (08) reads QUARTER_SMTP_URL, QUARTER_ALERT_TO and QUARTER_SLACK_WEBHOOK from the
environment only, and is exercised against the local stand-ins below (never a real service).
"""

import json
import os
import re
import shutil
import socket
import sys
import tempfile
import threading
import unittest
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

try:  # tomllib is 3.11+; the quarter command already requires it.
    import tomllib
except ModuleNotFoundError:  # pragma: no cover
    tomllib = None

FIXTURES = Path(__file__).resolve().parents[2] / "fixtures" / "watch"


# --------------------------------------------------------------------------- helpers


def _watch(test):
    """Return the Watch engine, or fail the test cleanly if it is not built yet.

    Called first in every test, before any reader gate, so "engine not implemented yet"
    is a FAILURE (the intended test-first state) and never a skip.
    """
    try:
        from quarter.watch import engine
    except ImportError as e:
        test.fail(f"Quarter Watch engine (quarter.watch.engine) not implemented yet: {e}")
    return engine


def _require_reader(test):
    """Scenario runs read the synthetic CSVs through the real reader, as the fixtures were."""
    if not os.environ.get("QUARTER_INGEST_BIN"):
        test.skipTest("QUARTER_INGEST_BIN not set: the real reader is needed to run a scenario")


def _parse_clock(value):
    """A scenario clock string -> aware UTC datetime. Some fixtures use a 1-digit day."""
    s = value.replace("Z", "+00:00")
    # Zero-pad a 1-digit month/day, e.g. 2026-11-9T06:00:00 -> 2026-11-09T06:00:00.
    m = re.match(r"^(\d{4})-(\d{1,2})-(\d{1,2})T(.*)$", s)
    if m:
        y, mo, d, rest = m.groups()
        s = f"{y}-{int(mo):02d}-{int(d):02d}T{rest}"
    return datetime.fromisoformat(s).astimezone(UTC)


def _scenario(name):
    return tomllib.loads((FIXTURES / name / "scenario.toml").read_text())


def _expected(name, fname):
    text = (FIXTURES / name / fname).read_text().strip()
    return [json.loads(line) for line in text.splitlines() if line.strip()]


def _read_jsonl(path):
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def _project(actual, expected):
    """Keep only the keys the expected line pins; the engine may add more."""
    return {k: actual.get(k) for k in expected}


def _setup_folder(test, scenario_name, pipeline_name="pipeline.toml"):
    """A fresh working folder holding a copy of the scenario's pipeline, ready for runs."""
    tmp = tempfile.TemporaryDirectory()
    test.addCleanup(tmp.cleanup)
    folder = Path(tmp.name).resolve()
    (folder / "exports").mkdir()
    (folder / "out").mkdir()
    pipeline = folder / "pipeline.toml"
    shutil.copy(FIXTURES / scenario_name / pipeline_name, pipeline)
    return folder, pipeline


def _place_inputs(folder, scenario_name, run):
    base = FIXTURES / scenario_name
    shutil.copy((base / run["payouts"]).resolve(), folder / "exports" / "payouts.csv")
    shutil.copy((base / run["bank"]).resolve(), folder / "exports" / "bank.csv")


def _run_scenario(test, engine, folder, pipeline, scenario_name):
    """Drive every run at its fixed clock, interleaving any mutes by timestamp order."""
    sc = _scenario(scenario_name)
    runs = sc.get("run", [])
    events = [("run", i + 1, _parse_clock(r["at"]), r) for i, r in enumerate(runs)]
    for mu in sc.get("mute", []):
        if "refused" not in mu:  # refused mutes are checked separately, in the mute test
            events.append(("mute", None, _parse_clock(mu["at"]), mu))
    events.sort(key=lambda e: e[2])
    for kind, idx, now, payload in events:
        if kind == "run":
            _place_inputs(folder, scenario_name, payload)
            engine.run_once(pipeline, now=now)
        else:
            engine.mute(folder, payload["monitor"], payload["for"], payload.get("why"), now=now)


def _assert_alerts(test, folder, expected):
    actual = _read_jsonl(folder / "alerts.jsonl")
    test.assertEqual(
        len(actual),
        len(expected),
        f"expected {len(expected)} alert lines, got {len(actual)}:\n{json.dumps(actual, indent=1)}",
    )
    for got, want in zip(actual, expected):
        test.assertEqual(_project(got, want), want)


def _assert_runs(test, folder, expected):
    actual = _read_jsonl(folder / "runs.jsonl")
    test.assertEqual(len(actual), len(expected), "one runs.jsonl line per run")
    for got, want in zip(actual, expected):
        test.assertEqual(_project(got, want), want)


# ------------------------------------------------------------------- local stand-ins


class LocalSlack:
    """An HTTP stand-in for a Slack incoming webhook. Captures each POST body; answers `status`."""

    def __init__(self, status=200):
        self.status = status
        self.requests = []

    def __enter__(self):
        captured = self.requests
        status = lambda: self.status

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                length = int(self.headers.get("Content-Length", 0))
                captured.append(self.rfile.read(length).decode("utf-8", "replace"))
                self.send_response(status())
                self.end_headers()

            def log_message(self, *a):  # silence
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/webhook"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        return self

    def __exit__(self, *a):
        self.server.shutdown()
        self.server.server_close()


class LocalSMTP:
    """A minimal SMTP stand-in: enough of the protocol for smtplib to deliver one message."""

    def __init__(self):
        self.messages = []

    def __enter__(self):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(5)
        self.host, self.port = self.sock.getsockname()
        self.url = f"smtp://127.0.0.1:{self.port}"
        self.thread = threading.Thread(target=self._serve, daemon=True)
        self._running = True
        self.thread.start()
        return self

    def _serve(self):
        while self._running:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            with conn:
                self._session(conn)

    def _session(self, conn):
        f = conn.makefile("rb")
        conn.sendall(b"220 local stand-in\r\n")
        for raw in f:
            line = raw.decode("utf-8", "replace").strip()
            upper = line.upper()
            if upper.startswith(("EHLO", "HELO")):
                conn.sendall(b"250-local\r\n250 OK\r\n")
            elif upper.startswith("DATA"):
                conn.sendall(b"354 go\r\n")
                body = []
                for dl in f:
                    if dl.strip() == b".":
                        break
                    body.append(dl)
                self.messages.append(b"".join(body).decode("utf-8", "replace"))
                conn.sendall(b"250 queued\r\n")
            elif upper.startswith("QUIT"):
                conn.sendall(b"221 bye\r\n")
                return
            else:  # MAIL FROM, RCPT TO, RSET, NOOP, ...
                conn.sendall(b"250 OK\r\n")

    def __exit__(self, *a):
        self._running = False
        try:
            self.sock.close()
        except OSError:
            pass


# ------------------------------------------------------------------------- the tests


class Fixtures(unittest.TestCase):
    """A sanity check with no engine: the contract files are present and parse. Passes now."""

    def test_the_nine_scenarios_and_their_expected_files_are_present(self):
        self.assertIsNotNone(tomllib, "tomllib (Python 3.11+) is required")
        for name in (
            "01-check-failed",
            "02-rows-threshold",
            "03-stale-input",
            "04-not-evaluated",
            "05-mute",
            "06-paging-budget",
            "07-secrets",
            "08-delivery",
            "09-chain",
        ):
            self.assertTrue((FIXTURES / name).is_dir(), name)
        for name in (
            "01-check-failed",
            "02-rows-threshold",
            "03-stale-input",
            "04-not-evaluated",
            "05-mute",
            "06-paging-budget",
        ):
            self.assertTrue(_expected(name, "expected-alerts.jsonl"))
            self.assertTrue(_expected(name, "expected-runs.jsonl"))


class CheckFailed(unittest.TestCase):
    """01: an event monitor fires on first sight, dedups within a day, re-notifies an error every
    24h at most 3 times, and sends one recovery notice."""

    def test_event_fires_dedups_renotifies_three_times_then_resolves(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "01-check-failed")
        _run_scenario(self, engine, folder, pipeline, "01-check-failed")
        _assert_alerts(self, folder, _expected("01-check-failed", "expected-alerts.jsonl"))
        _assert_runs(self, folder, _expected("01-check-failed", "expected-runs.jsonl"))


class RowsThreshold(unittest.TestCase):
    """02: a rows monitor fires after 2 breaching runs and resolves after 2 clean ones; a warning
    and its recovery go to the digest, never notifying at once."""

    def test_fires_after_two_resolves_after_two_and_goes_to_digest(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "02-rows-threshold")
        _run_scenario(self, engine, folder, pipeline, "02-rows-threshold")
        _assert_alerts(self, folder, _expected("02-rows-threshold", "expected-alerts.jsonl"))
        _assert_runs(self, folder, _expected("02-rows-threshold", "expected-runs.jsonl"))


class StaleInput(unittest.TestCase):
    """03: a source unchanged for `unchanged_runs` runs breaches (the third run is the first
    breach), fires after 2 breaching runs, and resolves after 2 clean ones once the file changes."""

    def test_stale_source_threshold_fires_and_resolves(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "03-stale-input")
        _run_scenario(self, engine, folder, pipeline, "03-stale-input")
        _assert_alerts(self, folder, _expected("03-stale-input", "expected-alerts.jsonl"))
        _assert_runs(self, folder, _expected("03-stale-input", "expected-runs.jsonl"))


class NotEvaluated(unittest.TestCase):
    """04: a refused source fails the run; the monitors that needed it are recorded not_evaluated
    (never a pass) and listed on the run_failed alert; the next clean run resolves it."""

    def test_refused_source_fails_run_and_dependents_are_not_evaluated(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "04-not-evaluated")
        _run_scenario(self, engine, folder, pipeline, "04-not-evaluated")
        _assert_alerts(self, folder, _expected("04-not-evaluated", "expected-alerts.jsonl"))
        _assert_runs(self, folder, _expected("04-not-evaluated", "expected-runs.jsonl"))

    def test_not_evaluated_lines_never_say_notify_now_or_a_pass(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "04-not-evaluated")
        _run_scenario(self, engine, folder, pipeline, "04-not-evaluated")
        for line in _read_jsonl(folder / "alerts.jsonl"):
            if line.get("status") == "not_evaluated":
                self.assertEqual(line.get("notify"), "none")
                self.assertNotIn(line.get("status"), ("clean", "passed", "ok"))


class Mute(unittest.TestCase):
    """05: a mute keeps evaluating (daily lines say notify muted) and ends with exactly one
    mute_ended notice; a mute over 30 days or without a reason is refused."""

    def test_mute_keeps_evaluating_and_ends_with_one_notice(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "05-mute")
        _run_scenario(self, engine, folder, pipeline, "05-mute")
        _assert_alerts(self, folder, _expected("05-mute", "expected-alerts.jsonl"))
        _assert_runs(self, folder, _expected("05-mute", "expected-runs.jsonl"))

    def test_a_mute_over_30_days_or_without_a_reason_is_refused(self):
        engine = _watch(self)
        folder, _ = _setup_folder(self, "05-mute")
        for mu in _scenario("05-mute").get("mute", []):
            if "refused" not in mu:
                continue
            now = _parse_clock(mu["at"])
            with self.assertRaises(engine.Refused) as cm:
                engine.mute(folder, mu["monitor"], mu["for"], mu.get("why"), now=now)
            self.assertIn(mu["refused"], str(cm.exception))


class PagingBudget(unittest.TestCase):
    """06: six error alerts in one run; the first five (in payout-file order) notify, the sixth
    goes to the digest."""

    def test_sixth_error_of_the_day_goes_to_the_digest(self):
        engine = _watch(self)
        _require_reader(self)
        folder, pipeline = _setup_folder(self, "06-paging-budget")
        _run_scenario(self, engine, folder, pipeline, "06-paging-budget")
        expected = _expected("06-paging-budget", "expected-alerts.jsonl")
        _assert_alerts(self, folder, expected)
        _assert_runs(self, folder, _expected("06-paging-budget", "expected-runs.jsonl"))
        notifies = [a["notify"] for a in _read_jsonl(folder / "alerts.jsonl")]
        self.assertEqual(notifies, ["now", "now", "now", "now", "now", "digest"])


class Secrets(unittest.TestCase):
    """07: a webhook URL, a password or an SMTP URL in the file is refused at its line, and the
    value never appears in the refusal; the accepted form (env-only settings) loads."""

    def test_each_refused_file_is_refused_with_its_line_and_never_prints_the_secret(self):
        engine = _watch(self)
        expected = json.loads((FIXTURES / "07-secrets" / "expected-refusals.json").read_text())
        for fname, info in expected.items():
            path = FIXTURES / "07-secrets" / "refused" / fname
            with self.assertRaises(engine.Refused, msg=fname) as cm:
                engine.check(path)
            message = str(cm.exception)
            self.assertIn(info["says"], message, fname)
            self.assertNotIn(info["never_printed"], message, f"{fname}: the secret leaked into the refusal")
            self.assertIn(str(info["line"]), message, f"{fname}: the refusal must name the line")

    def test_the_accepted_form_with_env_only_channels_loads(self):
        engine = _watch(self)
        engine.check(FIXTURES / "07-secrets" / "pipeline.toml")  # must not raise


class Delivery(unittest.TestCase):
    """08: email and Slack against local stand-ins. No amount or description leaves the machine
    unless send_amounts = true. A failed Slack delivery is recorded and alerted; email still goes."""

    def _run(self, engine, pipeline_name, slack_status):
        folder, _ = _setup_folder(self, "08-delivery", pipeline_name)
        pipeline = folder / "pipeline.toml"
        sc = _scenario("08-delivery")
        _place_inputs(folder, "08-delivery", sc["run"][0])
        now = _parse_clock(sc["run"][0]["at"])
        with LocalSMTP() as smtp, LocalSlack(status=slack_status) as slack:
            env = {
                "QUARTER_SMTP_URL": smtp.url,
                "QUARTER_ALERT_TO": "ops@example.com",
                "QUARTER_SLACK_WEBHOOK": slack.url,
            }
            with mock.patch.dict(os.environ, env):
                engine.run_once(pipeline, now=now)
            return folder, smtp.messages, slack.requests

    def test_email_sends_slack_fails_and_nothing_sensitive_leaves_the_machine(self):
        engine = _watch(self)
        _require_reader(self)
        contract = json.loads((FIXTURES / "08-delivery" / "expected-delivery.json").read_text())
        folder, emails, slack_reqs = self._run(engine, "pipeline.toml", slack_status=500)

        self.assertTrue(emails, "email should have been delivered to the SMTP stand-in")
        body = "\n".join(emails)
        for token in contract["email"]["must_contain"]:
            self.assertIn(token, body)
        for token in contract["email"]["must_not_contain"]:
            self.assertNotIn(token, body)

        slack_body = "\n".join(slack_reqs)
        for token in contract["slack"]["must_not_contain_in_request"]:
            self.assertNotIn(token, slack_body)

        # alerts.jsonl keeps everything locally and records the failed Slack delivery as an alert.
        alerts = _read_jsonl(folder / "alerts.jsonl")
        want = contract["file_alerts_after_payouts_missing"]
        projected = [_project(a, w) for a, w in zip(alerts, want)]
        self.assertEqual(
            len(alerts),
            len(want),
            f"expected the fired alert and the delivery_failed line:\n{json.dumps(alerts, indent=1)}",
        )
        self.assertEqual(projected, want)

    def test_send_amounts_lets_the_amount_through_both_channels(self):
        engine = _watch(self)
        _require_reader(self)
        contract = json.loads((FIXTURES / "08-delivery" / "expected-delivery.json").read_text())
        _, emails, slack_reqs = self._run(engine, "pipeline-send-amounts.toml", slack_status=200)
        body = "\n".join(emails)
        for token in contract["email"]["with_send_amounts_must_contain"]:
            self.assertIn(token, body)
        slack_body = "\n".join(slack_reqs)
        for token in contract["slack"]["with_send_amounts_request_must_contain"]:
            self.assertIn(token, slack_body)


class Chain(unittest.TestCase):
    """09: the alert chain verifies; a changed, removed or copied line fails it, naming the line.
    Uses scenario 01's alerts.jsonl, produced by the engine at the fixed clock."""

    def _produce_scenario_01(self, engine):
        folder, pipeline = _setup_folder(self, "01-check-failed")
        _run_scenario(self, engine, folder, pipeline, "01-check-failed")
        return folder

    def test_intact_chain_verifies_then_tamper_delete_and_copy_each_fail(self):
        engine = _watch(self)
        _require_reader(self)
        folder = self._produce_scenario_01(engine)
        alerts = folder / "alerts.jsonl"
        original = alerts.read_text()
        lines = original.splitlines()
        self.assertEqual(len(lines), 6, "scenario 01 writes 6 alert lines")

        ok, detail = engine.verify_chain(folder)
        self.assertTrue(ok, detail)

        # A byte-identical rerun from an empty folder (fixed clock, same inputs).
        folder2 = self._produce_scenario_01(engine)
        self.assertEqual((folder2 / "alerts.jsonl").read_text(), original, "rerun must be byte-identical")

        # Change one character inside line 2's body -> verify fails, naming line 2.
        obj = json.loads(lines[1])
        obj["day"] = "2026-12-31"
        tampered = lines[:]
        tampered[1] = json.dumps(obj)
        alerts.write_text("\n".join(tampered) + "\n")
        ok, detail = engine.verify_chain(folder)
        self.assertFalse(ok)
        self.assertIn("2", detail, "the failure names line 2")

        # Restore, then delete line 3 -> verify fails, naming line 3.
        alerts.write_text(original)
        deleted = lines[:2] + lines[3:]
        alerts.write_text("\n".join(deleted) + "\n")
        ok, detail = engine.verify_chain(folder)
        self.assertFalse(ok)
        self.assertIn("3", detail, "the failure names line 3")

        # Restore, then append a copy of line 1 -> verify fails, naming the new line.
        alerts.write_text(original)
        with alerts.open("a") as fh:
            fh.write(lines[0] + "\n")
        ok, detail = engine.verify_chain(folder)
        self.assertFalse(ok)


if __name__ == "__main__":
    unittest.main()
