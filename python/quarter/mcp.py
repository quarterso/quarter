# SPDX-License-Identifier: Apache-2.0
"""quarter mcp: one Python MCP server over the existing cores, started by `quarter mcp --root FOLDER`.

Standard library only. MCP over stdio, one JSON-RPC message a line, the protocol version quarter-ingest answers.
It holds no engine of its own:

  - the file tools (list_files, check_file, read_file) are served by the Rust quarter-ingest MCP server, run as a
    child over stdio, so their masking, record contracts and root rules are exactly the Rust server's; in what a
    tool shows, long digit runs, card numbers and email addresses are masked; names are not. An MCP client may send
    a tool's output to its model provider, so the names in the file pass through to the provider (emails are masked);
  - the money tool (proofs_payouts) calls the same functions the CLI does: quarter.files to read, and
    quarter.nickel.payouts to tie payouts to the bank.

Read only, and no network. It reads and writes nothing outside --root, and writes only when a tool is given an out
folder inside the root. A refusal comes back as the tool's error text, the same words the CLI prints.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
import sys
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

from quarter import VERSION, files, proofs
from quarter.nickel import payouts as nickel
from quarter.pipeline import execute, spec

# The protocol version quarter-ingest mcp answers; we answer the same so one host speaks to both.
PROTOCOL = "2025-06-18"
# The quarter-ingest read cap (MAX_READ in the Rust binary): a larger file is refused, not read in part.
MAX_BYTES = 64 << 20


class Refused(Exception):
    """The server cannot start; the message says why."""


class ToolError(Exception):
    """A tool refused; the message is returned as the tool's error text, as the CLI prints it."""


@dataclass(frozen=True)
class Tool:
    spec: dict
    run: Callable[[dict], dict]


PROOFS_PAYOUTS = {
    "name": "proofs_payouts",
    "description": "Did every processor payout reach the bank? Reads the Payouts report and the bank statement and "
    "gives one answer per payout, each with the file lines it rests on.",
    "inputSchema": {
        "type": "object",
        "required": ["payouts", "bank"],
        "properties": {
            "payouts": {"type": "string", "description": "The processor's Payouts report, relative to the folder."},
            "bank": {
                "type": "string",
                "description": "The bank statement (CSV, OFX, BAI2 or camt.053), relative to the folder.",
            },
            "date_format": {
                "type": "string",
                "description": "The date format of a bank CSV, when its dates are ambiguous.",
            },
            "out": {
                "type": "string",
                "description": "A new or empty folder inside the folder for answers.csv and receipts.jsonl.",
            },
        },
    },
    "annotations": {"readOnlyHint": True, "openWorldHint": False},
}


class Ingest:
    """The Rust quarter-ingest MCP server as a child: the file tools are served by it, not reimplemented here."""

    def __init__(self, root: Path) -> None:
        self.root = root
        self.proc: subprocess.Popen | None = None
        self.seq = 0

    def _start(self) -> subprocess.Popen:
        binary = files.find(files.BINARY, "QUARTER_INGEST_BIN")
        return subprocess.Popen(
            [binary, "mcp", "--root", str(self.root)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            encoding="utf-8",
        )

    def call(self, method: str, params: dict) -> dict:
        """Send one JSON-RPC request to the child and return its response message. Raises ToolError if it is gone."""
        if self.proc is None:
            try:
                self.proc = self._start()
            except files.BinaryMissing as e:
                raise ToolError(str(e)) from None
        self.seq += 1
        request = {"jsonrpc": "2.0", "id": self.seq, "method": method, "params": params}
        try:
            self.proc.stdin.write(json.dumps(request) + "\n")
            self.proc.stdin.flush()
        except (BrokenPipeError, ValueError):
            raise ToolError("the file reader stopped") from None
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise ToolError("the file reader stopped") from None
            line = line.strip()
            if not line:
                continue
            message = json.loads(line)
            if message.get("id") == self.seq:
                return message

    def close(self) -> None:
        if self.proc is None:
            return
        for stream in (self.proc.stdin, self.proc.stdout):
            if stream is not None:
                stream.close()
        self.proc.terminate()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()


class Server:
    FILE_TOOLS = ("list_files", "check_file", "read_file")

    def __init__(self, root: Path) -> None:
        self.root = root
        self.ingest = Ingest(root)
        # The money and watch tools this server serves itself. Register a later tool (e.g. Lane D's quarter_watch_alerts)
        # by adding a Tool here; nothing else changes.
        self.tools = [Tool(PROOFS_PAYOUTS, self.proofs_payouts)]

    def answer(self, msg: dict) -> dict | None:
        """The answer to one message; a notification (no id) has none."""
        if "id" not in msg:
            return None
        rid = msg["id"]
        method = msg.get("method", "")
        if method == "initialize":
            asked = msg.get("params", {}).get("protocolVersion", PROTOCOL)
            return _ok(
                rid,
                {
                    "protocolVersion": asked,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "quarter", "version": VERSION},
                    "instructions": "Reads finance exports in one folder and ties payouts to the bank. Read only: it "
                    "never sends or moves anything, and writes only into an out folder inside the folder.",
                },
            )
        if method == "ping":
            return _ok(rid, {})
        if method == "tools/list":
            try:
                child = self.ingest.call("tools/list", {})
            except ToolError as e:
                return _error(rid, -32603, str(e))
            file_tools = child.get("result", {}).get("tools", [])
            return _ok(rid, {"tools": file_tools + [t.spec for t in self.tools]})
        if method == "tools/call":
            return self._call(rid, msg.get("params", {}))
        return _error(rid, -32601, "unknown method")

    def _call(self, rid, params: dict) -> dict:
        name = params.get("name")
        args = params.get("arguments") or {}
        if name in self.FILE_TOOLS:
            try:
                child = self.ingest.call("tools/call", {"name": name, "arguments": args})
            except ToolError as e:
                return _ok(rid, _tool_error(str(e)))
            if "error" in child:
                return _error(rid, child["error"].get("code", -32603), child["error"].get("message", ""))
            return _ok(rid, child["result"])
        tool = next((t for t in self.tools if t.spec["name"] == name), None)
        if tool is None:
            return _error(rid, -32602, "unknown tool")
        try:
            value = tool.run(args)
        except ToolError as e:
            return _ok(rid, _tool_error(str(e)))
        return _ok(
            rid,
            {
                "content": [{"type": "text", "text": json.dumps(value)}],
                "structuredContent": value,
                "isError": False,
            },
        )

    def proofs_payouts(self, args: dict) -> dict:
        payouts_path = self._inside(args.get("payouts"))
        bank_path = self._inside(args.get("bank"))
        processor, payouts_sha = self._read(payouts_path, "stripe")
        if not any(r.type == "payout" for r in processor):
            raise ToolError(f"no payouts in {payouts_path.name}. {proofs.HINT_PAYOUTS}")
        bank, bank_sha = self._read(bank_path, None, args.get("date_format"))
        result = nickel.tie(processor, bank, {"payouts_sha256": payouts_sha, "bank_sha256": bank_sha})
        written = None
        if args.get("out") is not None:
            folder = self._out_folder(args["out"])
            folder.mkdir(parents=True, exist_ok=True)
            execute.write_output(spec.Output(folder / "answers.csv", "csv"), execute.rows(result))
            (folder / "receipts.jsonl").write_text(
                "".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n" for r in result["receipts"]),
                encoding="utf-8",
            )
            written = self._shown(folder)
        return {
            "summary": nickel.summary(result),
            "answers": result["answers"],
            "counts": result["counts"],
            "bank_from": result["bank_from"],
            "bank_to": result["bank_to"],
            "credits_citing_unknown_payouts": result["credits_citing_unknown_payouts"],
            "answers_written_to": written,
        }

    def _inside(self, rel) -> Path:
        """A path inside the root, or a refusal: no .., no absolute path out of it, no symlink out of it."""
        if not isinstance(rel, str) or not rel:
            raise ToolError("a path inside the folder is needed")
        given = Path(rel)
        candidate = given if given.is_absolute() else self.root / given
        real = candidate.resolve()
        if real != self.root and self.root not in real.parents:
            raise ToolError("that path is outside the folder")
        return real

    def _out_folder(self, rel: str) -> Path:
        folder = self._inside(rel)
        if folder.exists() and not folder.is_dir():
            raise ToolError(f"{self._shown(folder)}: is a file; give a new or empty folder for the answers")
        if folder.is_dir() and any(folder.iterdir()):
            raise ToolError(f"{self._shown(folder)}: not empty; give a new or empty folder")
        return folder

    def _read(self, path: Path, kind: str | None, date_format: str | None = None) -> tuple[list, str]:
        try:
            size = path.stat().st_size
        except FileNotFoundError:
            raise ToolError(f"{path.name}: no such file") from None
        if size > MAX_BYTES:
            raise ToolError(f"{path.name}: larger than {MAX_BYTES} bytes, not read") from None
        try:
            records = files.read(path, kind, date_format)
        except (files.ReadRefused, files.ContractUnknown, files.BinaryMissing) as e:
            raise ToolError(f"{path.name}: {e}") from None
        return records, hashlib.sha256(path.read_bytes()).hexdigest()

    def _shown(self, path: Path) -> str:
        try:
            return str(path.relative_to(self.root))
        except ValueError:
            return str(path)


def _ok(rid, result: dict) -> dict:
    return {"jsonrpc": "2.0", "id": rid, "result": result}


def _error(rid, code: int, message: str) -> dict:
    return {"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}}


def _tool_error(why: str) -> dict:
    return {"content": [{"type": "text", "text": why}], "isError": True}


def serve(root: str) -> int:
    """Read JSON-RPC messages from stdin and write answers to stdout until stdin closes."""
    folder = Path(root).resolve()
    if not folder.is_dir():
        raise Refused(f"{root}: not a folder")
    server = Server(folder)
    out = sys.stdout
    try:
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                answer = _error(None, -32700, "not JSON")
            else:
                answer = server.answer(msg)
            if answer is not None:
                out.write(json.dumps(answer) + "\n")
                out.flush()
    finally:
        server.ingest.close()
    return 0
