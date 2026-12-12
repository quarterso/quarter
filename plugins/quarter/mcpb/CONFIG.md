# Run the quarter MCP server in any client

The server is one command: `quarter-money mcp --root FOLDER`, read only and offline at runtime. Point each client at the
`quarter-money` command (the release archive ships `quarter-money.pyz`) and set the folder it may read.

## Engines: fetched and verified at install (the decision)

This bundle does not ship the engine binaries. On install you run, once, with network and the `gh` CLI:

```sh
python3 -I scripts/fetch-engines.py --engines <engines-folder>
```

It downloads each engine release asset pinned in `tools.lock` for your machine, checks its SHA-256 against the lock
and runs `gh attestation verify --repo quarterso/<tool> --signer-workflow quarterso/<tool>/.github/workflows/release.yml`,
then unpacks it. It fails closed on any mismatch. Point the server at that folder with `QUARTER_ENGINES`. The server
re-checks each engine's SHA-256 against `tools.lock` before it runs it, so a wrong or swapped version never answers.

(The alternative, bundling the verified engines for one target inside the `.mcpb`, is left to a per-target build; the
fetch-at-install path keeps one bundle correct for every machine and keeps the verification in the open.)

These snippets are a starting point. Lane D owns the final per client exports; keep this file in step with them.

## Claude Desktop (.mcpb)

Install `quarter.mcpb` (built from `plugins/quarter/mcpb/manifest.json`). It asks for the files folder, the `quarter`
command and the engines folder.

## Codex CLI, and any tool that reads a JSON mcpServers block (Cursor, VS Code, Windsurf)

```json
{
  "mcpServers": {
    "quarter": {
      "command": "quarter-money",
      "args": ["mcp", "--root", "/absolute/path/to/your/exports"],
      "env": {
        "QUARTER_ENGINES": "/absolute/path/to/engines"
      }
    }
  }
}
```

- Cursor: `.cursor/mcp.json` in your project, or the global Cursor MCP settings.
- VS Code: the `mcp.servers` setting (or a `.vscode/mcp.json`), per your MCP extension.
- Windsurf: the Windsurf MCP config (`mcp_config.json`).

## Zed

```json
{
  "context_servers": {
    "quarter": {
      "command": {
        "path": "quarter-money",
        "args": ["mcp", "--root", "/absolute/path/to/your/exports"],
        "env": {"QUARTER_ENGINES": "/absolute/path/to/engines"}
      }
    }
  }
}
```

## ChatGPT

ChatGPT needs a hosted server, not this local one. That is a Cloud plan, not this bundle.
