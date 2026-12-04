# SPDX-License-Identifier: Apache-2.0
"""`quarter watch ...`: the CLI, dashboard and chain surfaces over the Watch engine.

The run/alerts/dashboard tests drive a real pipeline, so they need the Rust reader
(QUARTER_INGEST_BIN) like the scenario tests; check/mute/unmute/secret tests do not.
"""

import contextlib
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter import cli
from quarter.watch import engine

FIXTURES = Path(__file__).resolve().parents[2] / "fixtures" / "watch"


def run_cli(*args):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = cli.main(["watch", *[str(a) for a in args]])
    return code, out.getvalue(), err.getvalue()


def _needs_reader(test):
    if not os.environ.get("QUARTER_INGEST_BIN"):
        test.skipTest("QUARTER_INGEST_BIN not set: the real reader is needed to run a pipeline")


class Folder:
    """A fresh working folder with scenario 01's pipeline and an inputs placer."""

    def __init__(self, test):
        tmp = tempfile.TemporaryDirectory()
        test.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name).resolve()
        (self.path / "exports").mkdir()
        (self.path / "out").mkdir()
        self.pipeline = self.path / "pipeline.toml"
        shutil.copy(FIXTURES / "01-check-failed" / "pipeline.toml", self.pipeline)

    def place(self, bank):
        shutil.copy(FIXTURES / "inputs" / "payouts.csv", self.path / "exports" / "payouts.csv")
        shutil.copy(FIXTURES / "inputs" / bank, self.path / "exports" / "bank.csv")


class Check(unittest.TestCase):
    def test_check_reports_the_monitors_and_schedule(self):
        f = Folder(self)
        code, out, _ = run_cli("check", f.pipeline)
        self.assertEqual(code, 0)
        self.assertEqual(out.strip(), "watch-scenario: 1 monitor, 1 alert channel, no schedule")

    def test_a_secret_in_the_file_is_refused_at_its_line_without_printing_it(self):
        path = FIXTURES / "07-secrets" / "refused"
        for name in os.listdir(path):
            code, _, err = run_cli("check", path / name)
            self.assertEqual(code, 2, name)
            self.assertIn("line", err)

    def test_an_unknown_subcommand_is_refused(self):
        self.assertEqual(run_cli()[0], 2)
        self.assertEqual(run_cli("nope")[0], 2)


class Mute(unittest.TestCase):
    def test_mute_then_unmute_and_their_refusals(self):
        f = Folder(self)
        code, _, err = run_cli("mute", f.path, "payouts-missing", "--for", "60d", "--why", "x")
        self.assertEqual((code, "at most 30 days" in err), (2, True))

        code, out, _ = run_cli("mute", f.pipeline, "payouts-missing", "--for", "7d", "--why", "vendor outage")
        self.assertEqual(code, 0)
        self.assertIn("muted payouts-missing", out)
        self.assertIn("payouts-missing", engine._load_state(f.path)["mutes"])

        code, out, _ = run_cli("unmute", f.path, "payouts-missing")
        self.assertEqual(code, 0)
        self.assertNotIn("payouts-missing", engine._load_state(f.path)["mutes"])

        code, _, err = run_cli("unmute", f.path, "payouts-missing")
        self.assertEqual((code, "not muted" in err), (2, True))


class RunAlertsDashboard(unittest.TestCase):
    def _fire_then_resolve(self, f):
        f.place("bank-missing.csv")
        run_cli("run", f.pipeline, "--at", "2026-11-09T06:00:00Z")
        f.place("bank-all.csv")
        run_cli("run", f.pipeline, "--at", "2026-11-10T06:00:00Z")

    def test_run_fires_then_resolves_and_the_chain_verifies(self):
        _needs_reader(self)
        f = Folder(self)
        f.place("bank-missing.csv")
        code, out, _ = run_cli("run", f.pipeline, "--at", "2026-11-09T06:00:00Z")
        self.assertEqual(code, 0)
        self.assertIn("payouts-missing=firing", out)
        f.place("bank-all.csv")
        _, out, _ = run_cli("run", f.pipeline, "--at", "2026-11-10T06:00:00Z")
        self.assertIn("payouts-missing=clean", out)

        code, out, _ = run_cli("alerts", "verify", f.path)
        self.assertEqual(code, 0)
        self.assertIn("chain intact", out)

    def test_open_lists_only_while_firing(self):
        _needs_reader(self)
        f = Folder(self)
        f.place("bank-missing.csv")
        run_cli("run", f.pipeline, "--at", "2026-11-09T06:00:00Z")
        _, out, _ = run_cli("alerts", f.path, "--open")
        self.assertIn("payouts-missing", out)
        f.place("bank-all.csv")
        run_cli("run", f.pipeline, "--at", "2026-11-10T06:00:00Z")
        _, out, _ = run_cli("alerts", f.path, "--open")
        self.assertIn("no open alerts", out)

    def test_dashboard_is_static_html_with_the_fired_and_resolved_lines(self):
        _needs_reader(self)
        f = Folder(self)
        self._fire_then_resolve(f)
        code, _, _ = run_cli("dashboard", f.path)
        self.assertEqual(code, 0)
        page = (f.path / "dashboard.html").read_text(encoding="utf-8")
        self.assertTrue(page.startswith("<!DOCTYPE html>"))
        self.assertNotIn("<script", page)
        self.assertIn(">fired<", page)
        self.assertIn(">resolved<", page)

    def test_a_tampered_chain_fails_verify_with_exit_1(self):
        _needs_reader(self)
        f = Folder(self)
        self._fire_then_resolve(f)
        alerts = f.path / "alerts.jsonl"
        lines = alerts.read_text().splitlines()
        obj = json.loads(lines[0])
        obj["day"] = "2026-12-31"  # change a line's body; its hash no longer matches
        lines[0] = json.dumps(obj)
        alerts.write_text("\n".join(lines) + "\n")
        code, out, _ = run_cli("alerts", "verify", f.path)
        self.assertEqual(code, 1)
        self.assertIn("line 1", out)


class RunRefusals(unittest.TestCase):
    def test_run_without_a_schedule_or_at_is_refused(self):
        f = Folder(self)  # scenario 01's pipeline has no [schedule]
        code, _, err = run_cli("run", f.pipeline)
        self.assertEqual(code, 2)
        self.assertIn("--at", err)

    def test_a_bad_at_is_refused(self):
        f = Folder(self)
        code, _, err = run_cli("run", f.pipeline, "--at", "yesterday")
        self.assertEqual((code, "--at" in err), (2, True))

    def test_instant_parses_utc(self):
        from quarter.watch import cli as watch

        self.assertEqual(watch._instant("2026-11-09T06:00:00Z"), datetime(2026, 11, 9, 6, 0, tzinfo=UTC))


class DeliveryTransport(unittest.TestCase):
    """Email and Slack are encrypted unless the server is on this machine (the test stand-ins are)."""

    def _env(self, **kw):
        base = {"QUARTER_ALERT_TO": "ops@example.test"}
        return mock.patch.dict("os.environ", {**base, **kw})

    def test_smtp_to_a_remote_server_upgrades_with_starttls_and_logs_in(self):
        from quarter.watch import engine

        with (
            self._env(QUARTER_SMTP_URL="smtp://user%40example.test:p%40ss@mail.example.test"),
            mock.patch("smtplib.SMTP") as smtp,
        ):
            ok, why = engine._send_email("hello")
        conn = smtp.return_value
        smtp.assert_called_once_with("mail.example.test", 587, timeout=10)
        conn.starttls.assert_called_once()
        conn.__enter__.return_value.login.assert_called_once_with("user@example.test", "p@ss")
        self.assertEqual((ok, why), (True, None))

    def test_smtps_is_tls_from_the_start(self):
        from quarter.watch import engine

        with self._env(QUARTER_SMTP_URL="smtps://mail.example.test"), mock.patch("smtplib.SMTP_SSL") as ssl_smtp:
            ok, _ = engine._send_email("hello")
        self.assertEqual(ssl_smtp.call_args.args[:2], ("mail.example.test", 465))
        self.assertTrue(ok)

    def test_a_server_without_starttls_is_refused(self):
        import smtplib

        from quarter.watch import engine

        with self._env(QUARTER_SMTP_URL="smtp://mail.example.test"), mock.patch("smtplib.SMTP") as smtp:
            smtp.return_value.starttls.side_effect = smtplib.SMTPNotSupportedError("no")
            ok, why = engine._send_email("hello")
        self.assertFalse(ok)
        self.assertIn("STARTTLS", why)
        smtp.return_value.send_message.assert_not_called()

    def test_a_plain_http_webhook_off_this_machine_is_refused(self):
        from quarter.watch import engine

        with self._env(QUARTER_SLACK_WEBHOOK="http://hooks.example.test/x"), mock.patch("urllib.request.urlopen") as op:
            ok, why = engine._send_slack("hello")
        self.assertEqual((ok, why), (False, "QUARTER_SLACK_WEBHOOK must be an https:// URL"))
        op.assert_not_called()


class AlertAmount(unittest.TestCase):
    def test_a_negative_amount_says_debit_and_a_positive_one_does_not(self):
        from quarter.watch import engine

        self.assertEqual(engine._amount({"amount_minor": -11146, "currency": "USD"}), "111.46 USD debit")
        self.assertEqual(engine._amount({"amount_minor": 31040, "currency": "USD"}), "310.40 USD")
        self.assertIsNone(engine._amount({"amount_minor": ""}))


if __name__ == "__main__":
    unittest.main()
