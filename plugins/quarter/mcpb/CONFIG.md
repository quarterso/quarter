# Run the quarter MCP server in any client

The server is one command: `quarter mcp --root FOLDER`, read only and offline. Point each client at the `quarter`
command (the release bundle ships `quarter.pyz`), and set the folder it may read. The engine binaries
`quarter-ingest` and `quarter-receipt` must be on PATH or named by `QUARTER_INGEST_BIN` and `QUARTER_RECEIPT_BIN`.

These snippets are a starting point. Lane D owns the final per client exports; keep this file in step with them.

## Claude Desktop (.mcpb)

Install `quarter.mcpb` (built from `plugins/quarter/mcpb/manifest.json`). Claude Desktop asks for the files folder
and the command paths from `user_config`.

## Codex CLI, and any tool that reads a JSON mcpServers block (Cursor, VS Code, Windsurf)

```json
{
  "mcpServers": {
    "quarter": {
      "command": "quarter",
      "args": ["mcp", "--root", "/absolute/path/to/your/exports"],
      "env": {
        "QUARTER_INGEST_BIN": "quarter-ingest",
        "QUARTER_RECEIPT_BIN": "quarter-receipt"
      }
    }
  }
}
```

- Cursor: put it in `.cursor/mcp.json` in your project, or in the global Cursor MCP settings.
- VS Code: put it under the `mcp.servers` setting (or a `.vscode/mcp.json`), per your MCP extension.
- Windsurf: put it in the Windsurf MCP config (`mcp_config.json`).

## Zed

```json
{
  "context_servers": {
    "quarter": {
      "command": {
        "path": "quarter",
        "args": ["mcp", "--root", "/absolute/path/to/your/exports"],
        "env": {
          "QUARTER_INGEST_BIN": "quarter-ingest",
          "QUARTER_RECEIPT_BIN": "quarter-receipt"
        }
      }
    }
  }
}
```

## ChatGPT

ChatGPT needs a hosted server, not this local one. That is a Cloud plan, not this bundle.
