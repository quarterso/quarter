# SPDX-License-Identifier: Apache-2.0
"""quarter mcp: one read-only MCP server over stdio, one front door to every Quarter engine, confined to one folder.

    quarter mcp --root FOLDER

One JSON-RPC 2.0 message a line. Every tool is read-only, confined to the folder (no ``..``, no absolute path, no
symlink that leads out), opens no network, and has its text masked (long digit runs, cards and e-mails keep at most
their last four). Each tool answers the same as the matching command line, byte for byte in its answer fields.

    list_files, check_file, read_file   Quarter Ingest   the quarter-ingest binary's own MCP, proxied here
    proofs_payouts                       Quarter Proofs    quarter proofs payouts
    receipts_verify                      Quarter Receipts  quarter-receipt verify
    proofs_gross_to_net                  Quarter Proofs    gross-to-net breakdown      (engine not bundled yet)
    proofs_webhooks                      Quarter Proofs    missed/double webhooks       (engine not bundled yet)
    guard_check                          Quarter Guard     money mistakes in code       (engine not bundled yet)
    watch_alerts                         Quarter Watch     what is firing now           (engine not bundled yet)

Standard library only. The engines are pinned by tools.lock at the repository root.
"""

from __future__ import annotations

import io
import json
import re
import subprocess
import sys
import tempfile
from contextlib import redirect_stdout
from pathlib import Path

from quarter import files

PROTOCOL = "2025-06-18"

# Masking the text a model is shown, the same rule the ingest reader uses: keep at most the last four.
MASK_FROM = 6
SHOWN = 4
_EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})")
# A card or account: 13 to 19 digits, grouped by single spaces or hyphens. Too long to be a date or a minor-unit
# amount, so this catches spaced card numbers without touching a 2026-11-02 date.
_CARD = re.compile(r"\d(?:[ -]?\d){12,18}")
# A plain run of six or more digits (a long account number, a minor-unit amount): kept to its last four.
_RUN = re.compile(r"\d{" + str(MASK_FROM) + r",}")


def _keep_last(match: re.Match[str]) -> str:
    digits = re.sub(r"\D", "", match.group(0))
    return "****" + digits[-SHOWN:]


def mask(text: str) -> str:
    """Mask e-mails to their domain, grouped card/account numbers and every six-or-more digit run to the last four."""
    text = _EMAIL.sub(lambda m: "****@" + m.group(1), text)
    text = _CARD.sub(_keep_last, text)
    return _RUN.sub(_keep_last, text)


def _mask_value(value):
    """Mask every string inside a JSON-shaped value, in place by rebuild."""
    if isinstance(value, str):
        return mask(value)
    if isinstance(value, list):
        return [_mask_value(v) for v in value]
    if isinstance(value, dict):
        return {k: _mask_value(v) for k, v in value.items()}
    return value


class Refused(Exception):
    """A tool refused the request; the message is the reason shown to the caller."""


def _error(msg_id, code: int, message: str) -> dict:
    return {"jsonrpc": "2.0", "id": msg_id, "error": {"code": code, "message": message}}


def _not_bundled(engine: str, version: str):
    def handler(_server, _args):
        raise Refused(
            f"Quarter {engine} is not in this bundle yet (engine {version} joins when it is released); see README."
        )

    return handler


# The tools the ingest engine serves itself; we advertise the same schemas and proxy the calls to it.
_KIND = {"type": "string", "description": "Read the file as this kind only."}
_FILE_TOOLS = [
    {
        "name": "list_files",
        "description": "List the files under the shared folder, with their sizes.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "A folder inside the shared folder; the shared folder when not given.",
                }
            },
        },
        "annotations": {"readOnlyHint": True, "openWorldHint": False},
    },
    {
        "name": "check_file",
        "description": "Say what a finance export is, which reader reads it, and every problem in it at once.",
        "inputSchema": {
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": {"type": "string", "description": "The file, relative to the shared folder."},
                "as": _KIND,
            },
        },
        "annotations": {"readOnlyHint": True, "openWorldHint": False},
    },
    {
        "name": "read_file",
        "description": "Read a finance export into records of one shape, each citing the line it came from. Text is masked.",
        "inputSchema": {
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": {"type": "string", "description": "The file, relative to the shared folder."},
                "as": _KIND,
                "offset": {"type": "integer", "minimum": 0, "description": "Records to skip."},
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 1000,
                    "description": "Records to return, 200 when not given.",
                },
            },
        },
        "annotations": {"readOnlyHint": True, "openWorldHint": False},
    },
]

_PROOFS_PAYOUTS = {
    "name": "proofs_payouts",
    "description": "Did every payout reach the bank? One answer per payout (landed, late, short, over, missing, "
    "not proved, failed).",
    "inputSchema": {
        "type": "object",
        "required": ["payouts", "bank"],
        "properties": {
            "payouts": {"type": "string", "description": "The processor's Payouts report, relative to the folder."},
            "bank": {"type": "string", "description": "The bank statement, relative to the folder."},
        },
    },
    "annotations": {"readOnlyHint": True, "openWorldHint": False},
}

_RECEIPTS_VERIFY = {
    "name": "receipts_verify",
    "description": "Is this answer's receipt chain intact? Verify a receipt offline against its result and log.",
    "inputSchema": {
        "type": "object",
        "required": ["receipt"],
        "properties": {
            "receipt": {"type": "string", "description": "The receipt JSON file, relative to the folder."},
            "result": {"type": "string", "description": "The result file the receipt was issued for."},
            "log": {"type": "string", "description": "The receipts log folder."},
            "key": {"type": "string", "description": "The public key (hex) the receipt must be signed by."},
        },
    },
    "annotations": {"readOnlyHint": True, "openWorldHint": False},
}

# Tools whose engines are not reachable in this bundle yet. They are advertised so tools/list is complete and
# readOnlyHint is honest; a call says plainly that the engine has not landed.
_PENDING = [
    (
        {
            "name": "proofs_gross_to_net",
            "description": "What makes up each payout: gross, fees and net. (Engine not in this bundle yet.)",
            "inputSchema": {"type": "object", "required": ["payouts"], "properties": {"payouts": {"type": "string"}}},
            "annotations": {"readOnlyHint": True, "openWorldHint": False},
        },
        _not_bundled("Proofs gross-to-net", "proofs 0.3.2"),
    ),
    (
        {
            "name": "proofs_webhooks",
            "description": "Did my app miss or double-process events? (Engine not in this bundle yet.)",
            "inputSchema": {"type": "object", "required": ["events"], "properties": {"events": {"type": "string"}}},
            "annotations": {"readOnlyHint": True, "openWorldHint": False},
        },
        _not_bundled("Proofs webhooks", "proofs 0.3.2"),
    ),
    (
        {
            "name": "guard_check",
            "description": "Money mistakes in this code (float money, unsigned webhooks, ...). (Engine not in this bundle yet.)",
            "inputSchema": {"type": "object", "required": ["path"], "properties": {"path": {"type": "string"}}},
            "annotations": {"readOnlyHint": True, "openWorldHint": False},
        },
        _not_bundled("Guard", "guard 0.3.0"),
    ),
    (
        {
            "name": "watch_alerts",
            "description": "What is firing now? (Engine not in this bundle yet.)",
            "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}},
            "annotations": {"readOnlyHint": True, "openWorldHint": False},
        },
        _not_bundled("Watch", "watch 0.3.2"),
    ),
]


class Server:
    """Serve the nine tools under one folder. Nothing is written in the folder and nothing leaves the machine."""

    def __init__(self, root: Path):
        self.root = root.resolve(strict=True)
        if not self.root.is_dir():
            raise NotADirectoryError(f"{self.root} is not a folder")
        self._ingest = None  # the proxied quarter-ingest mcp child, started on first file-tool call

    # --- confinement -------------------------------------------------------
    def inside(self, rel: str | None) -> Path:
        """A path inside the shared folder, or Refused; links that lead out of it are refused too."""
        if rel is None:
            return self.root
        candidate = (self.root / rel)
        try:
            found = candidate.resolve(strict=True)
        except (FileNotFoundError, RuntimeError):
            raise Refused("no such file in the shared folder") from None
        if found == self.root or self.root in found.parents:
            return found
        raise Refused("that path is outside the shared folder")

    # --- ingest engine proxy ----------------------------------------------
    def _ingest_child(self) -> subprocess.Popen:
        if self._ingest is None:
            binary = files.find(files.BINARY, "QUARTER_INGEST_BIN")
            child = subprocess.Popen(
                [binary, "mcp", "--root", str(self.root), "--ephemeral-key"],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
                bufsize=1,
            )
            self._handshake(child)
            self._ingest = child
        return self._ingest

    @staticmethod
    def _handshake(child: subprocess.Popen) -> None:
        req = {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": PROTOCOL}}
        child.stdin.write(json.dumps(req) + "\n")
        child.stdin.flush()
        child.stdout.readline()

    def _proxy(self, name: str, args: dict) -> dict:
        """Forward one tools/call to the ingest engine and return its result verbatim (already masked and confined)."""
        child = self._ingest_child()
        req = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}
        child.stdin.write(json.dumps(req) + "\n")
        child.stdin.flush()
        line = child.stdout.readline()
        if not line:
            raise Refused("the ingest engine stopped")
        return json.loads(line)["result"]

    # --- proofs ------------------------------------------------------------
    def proofs_payouts(self, args: dict) -> dict:
        payouts = self.inside(args.get("payouts"))
        bank = self.inside(args.get("bank"))
        from quarter import proofs

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "answers"
            buf = io.StringIO()
            with redirect_stdout(buf):
                code = proofs.payouts([str(payouts), str(bank), "--out", str(out)])
            # Drop the CLI's trailing "Answers: <folder> ..." line: it names our throwaway temp folder, which the
            # caller never sees and which would leak a path and break the match with the command line.
            summary = "".join(ln for ln in buf.getvalue().splitlines(keepends=True) if not ln.startswith("Answers:"))
            answers = (out / "answers.csv").read_text(encoding="utf-8") if (out / "answers.csv").exists() else ""
            receipts = (out / "receipts.jsonl").read_text(encoding="utf-8") if (out / "receipts.jsonl").exists() else ""
        return _mask_value({"exit": code, "summary": summary, "answers_csv": answers, "receipts_jsonl": receipts})

    # --- receipts ----------------------------------------------------------
    def receipts_verify(self, args: dict) -> dict:
        receipt = self.inside(args.get("receipt"))
        cmd = [files.find("quarter-receipt", "QUARTER_RECEIPT_BIN"), "verify", str(receipt)]
        if args.get("result"):
            cmd += ["--result", str(self.inside(args["result"]))]
        if args.get("log"):
            cmd += ["--log", str(self.inside(args["log"]))]
        if args.get("key"):
            if not re.fullmatch(r"[0-9a-fA-F]+", args["key"]):
                raise Refused("key must be hex")
            cmd += ["--key", args["key"]]
        done = subprocess.run(cmd, capture_output=True, text=True, check=False)
        return _mask_value({"exit": done.returncode, "stdout": done.stdout, "stderr": done.stderr})

    # --- dispatch ----------------------------------------------------------
    def tools(self) -> list[dict]:
        return [*_FILE_TOOLS, _PROOFS_PAYOUTS, _RECEIPTS_VERIFY, *[t for t, _ in _PENDING]]

    def _call(self, name: str, args: dict) -> dict:
        if name in {"list_files", "check_file", "read_file"}:
            return self._proxy(name, args)
        if name == "proofs_payouts":
            return self.proofs_payouts(args)
        if name == "receipts_verify":
            return self.receipts_verify(args)
        for tool, handler in _PENDING:
            if tool["name"] == name:
                return handler(self, args)
        raise Refused("unknown tool")

    def answer(self, msg: dict):
        """The answer to one message; a notification (no id) gets none."""
        if "id" not in msg:
            return None
        msg_id = msg["id"]
        method = msg.get("method", "")
        if method == "initialize":
            asked = msg.get("params", {}).get("protocolVersion", PROTOCOL)
            result = {
                "protocolVersion": asked,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "quarter", "version": _version()},
                "instructions": "One read-only front door to every Quarter engine, confined to one folder. "
                "It never writes, sends or moves anything.",
            }
        elif method == "ping":
            result = {}
        elif method == "tools/list":
            result = {"tools": self.tools()}
        elif method == "tools/call":
            name = msg.get("params", {}).get("name")
            args = msg.get("params", {}).get("arguments") or {}
            # A file-tool proxy already returns the engine's own result shape; wrap the rest ourselves.
            if name in {"list_files", "check_file", "read_file"}:
                try:
                    return {"jsonrpc": "2.0", "id": msg_id, "result": self._proxy(name, args)}
                except Refused as why:
                    return {"jsonrpc": "2.0", "id": msg_id, "result": _text_error(str(why))}
            try:
                value = self._call(name, args)
                result = {
                    "content": [{"type": "text", "text": json.dumps(value)}],
                    "structuredContent": value,
                    "isError": False,
                }
            except Refused as why:
                result = _text_error(str(why))
        else:
            return _error(msg_id, -32601, "unknown method")
        return {"jsonrpc": "2.0", "id": msg_id, "result": result}

    def close(self) -> None:
        if self._ingest is not None:
            child = self._ingest
            self._ingest = None
            for stream in (child.stdin, child.stdout):
                if stream is not None:
                    stream.close()
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()


def _text_error(message: str) -> dict:
    return {"content": [{"type": "text", "text": message}], "isError": True}


def _version() -> str:
    from quarter import VERSION

    return VERSION


def serve(root: Path, stdin=None, stdout=None) -> int:
    """Read one JSON-RPC message a line from stdin, write each answer to stdout."""
    stdin = stdin or sys.stdin
    stdout = stdout or sys.stdout
    server = Server(root)
    try:
        for line in stdin:
            if not line.strip():
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                stdout.write(json.dumps(_error(None, -32700, "not JSON")) + "\n")
                stdout.flush()
                continue
            answer = server.answer(msg)
            if answer is not None:
                stdout.write(json.dumps(answer) + "\n")
                stdout.flush()
    finally:
        server.close()
    return 0


def main(args: list[str]) -> int:
    """quarter mcp --root FOLDER."""
    if len(args) == 2 and args[0] == "--root":
        root = Path(args[1])
    elif len(args) == 1 and args[0] not in ("-h", "--help"):
        root = Path(args[0])
    else:
        print("usage: quarter mcp --root FOLDER", file=sys.stderr)
        return 2
    try:
        return serve(root)
    except (FileNotFoundError, NotADirectoryError) as e:
        print(f"quarter: {e}", file=sys.stderr)
        return 2
