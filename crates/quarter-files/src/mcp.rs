// SPDX-License-Identifier: Apache-2.0
// MCP over stdio, one JSON-RPC message a line. An assistant may list, check and read files under one folder, and
// nothing else: no writes, no network, no path outside the folder. In what it is shown, long digit runs, card
// numbers and email addresses are masked; names are not.
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use readers::check::{Kind, NAMES};
use serde_json::{Value, json};
use time::Date;

use crate::{bytes_of, read};

const PROTOCOL: &str = "2025-06-18";
// Records one read_file call returns at most.
const MAX_LIMIT: u64 = 1000;
const DEFAULT_LIMIT: u64 = 200;
// Files list_files names at most.
const MAX_FILES: usize = 1000;

struct Server {
    root: PathBuf,
    today: Date,
    key: [u8; 32],
}

pub fn serve(root: &Path, today: Date, key: [u8; 32]) -> std::io::Result<()> {
    let root = root.canonicalize()?;
    if !root.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a folder",
            root.display()
        )));
    }
    let server = Server { root, today, key };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => server.answer(&msg),
            Err(_) => Some(error(&Value::Null, -32700, "not JSON")),
        };
        if let Some(a) = answer {
            writeln!(stdout, "{a}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tools() -> Value {
    let kind =
        json!({"type": "string", "enum": NAMES, "description": "Read the file as this kind only."});
    json!([
        {"name": "list_files", "description": "List the files under the shared folder, with their sizes.",
         "inputSchema": {"type": "object", "properties": {
             "path": {"type": "string", "description": "A folder inside the shared folder; the shared folder when not given."}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": false}},
        {"name": "check_file", "description": "Say what a finance export is, which reader reads it, and every problem in it at once.",
         "inputSchema": {"type": "object", "required": ["path"], "properties": {
             "path": {"type": "string", "description": "The file, relative to the shared folder."}, "as": kind}},
         "annotations": {"readOnlyHint": true, "openWorldHint": false}},
        {"name": "read_file", "description": "Read a finance export into records of one shape, each citing the line it came from; long digit runs, card numbers and email addresses are masked; names are not.",
         "inputSchema": {"type": "object", "required": ["path"], "properties": {
             "path": {"type": "string", "description": "The file, relative to the shared folder."}, "as": kind,
             "offset": {"type": "integer", "minimum": 0, "description": "Records to skip."},
             "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": "Records to return, 200 when not given."}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": false}}
    ])
}

impl Server {
    // The answer to one message; a notification has none.
    fn answer(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id")?.clone();
        let method = msg["method"].as_str().unwrap_or("");
        let result = match method {
            "initialize" => {
                let asked = msg["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or(PROTOCOL);
                json!({"protocolVersion": asked, "capabilities": {"tools": {}},
                       "serverInfo": {"name": "quarter-ingest", "version": env!("CARGO_PKG_VERSION")},
                       "instructions": "Reads finance export files in one shared folder. Read only: it never writes, sends or moves anything."})
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools()}),
            "tools/call" => {
                let args = &msg["params"]["arguments"];
                let out = match msg["params"]["name"].as_str() {
                    Some("list_files") => self.list(args),
                    Some("check_file") => self.check(args),
                    Some("read_file") => self.read(args),
                    _ => return Some(error(&id, -32602, "unknown tool")),
                };
                match out {
                    Ok(v) => {
                        json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": false})
                    }
                    Err(why) => {
                        json!({"content": [{"type": "text", "text": why}], "isError": true})
                    }
                }
            }
            _ => return Some(error(&id, -32601, "unknown method")),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    // A path inside the shared folder, or why not; links that lead out of it are refused too.
    fn inside(&self, rel: Option<&str>) -> Result<PathBuf, String> {
        let path = self.root.join(rel.unwrap_or("."));
        let found = path
            .canonicalize()
            .map_err(|_| "no such file in the shared folder".to_string())?;
        if found.starts_with(&self.root) {
            Ok(found)
        } else {
            Err("that path is outside the shared folder".into())
        }
    }

    fn shown(&self, p: &Path) -> String {
        p.strip_prefix(&self.root)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    }

    fn file(&self, args: &Value) -> Result<(PathBuf, Vec<u8>, Option<Kind>), String> {
        let path = self.inside(args["path"].as_str())?;
        if !path.is_file() {
            return Err("that path is not a file".into());
        }
        let bytes = bytes_of(&path).map_err(|_| "the file could not be read".to_string())?;
        let kind = match args["as"].as_str() {
            Some(k) => Some(Kind::named(k).ok_or("unknown kind")?),
            None => None,
        };
        Ok((path, bytes, kind))
    }

    fn list(&self, args: &Value) -> Result<Value, String> {
        let dir = self.inside(args["path"].as_str())?;
        let mut files = Vec::new();
        let mut todo = vec![dir];
        while let Some(d) = todo.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in entries.flatten() {
                let Ok(real) = e.path().canonicalize() else {
                    continue;
                };
                if !real.starts_with(&self.root) || e.file_name().to_string_lossy().starts_with('.')
                {
                    continue;
                }
                if real.is_dir() {
                    todo.push(real);
                } else if files.len() < MAX_FILES {
                    let bytes = real.metadata().map_or(0, |m| m.len());
                    files.push(json!({"path": self.shown(&real), "bytes": bytes}));
                }
            }
        }
        files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(json!({"files": files, "capped": files.len() >= MAX_FILES}))
    }

    fn check(&self, args: &Value) -> Result<Value, String> {
        let (path, bytes, kind) = self.file(args)?;
        let mut out = read::checked(&bytes, kind, self.today);
        read::masked(&mut out);
        out["path"] = self.shown(&path).into();
        Ok(out)
    }

    fn read(&self, args: &Value) -> Result<Value, String> {
        let (path, bytes, given) = self.file(args)?;
        let kind = read::kind_of(&bytes, given, self.today)?;
        let all = read::records(kind, &bytes, self.today, &self.key).map_err(|e| e.to_string())?;
        let offset = usize::try_from(args["offset"].as_u64().unwrap_or(0)).unwrap_or(usize::MAX);
        let limit = usize::try_from(
            args["limit"]
                .as_u64()
                .unwrap_or(DEFAULT_LIMIT)
                .clamp(1, MAX_LIMIT),
        )
        .unwrap_or(1);
        let mut records: Vec<Value> = all.iter().skip(offset).take(limit).cloned().collect();
        records.iter_mut().for_each(read::masked);
        Ok(
            json!({"path": self.shown(&path), "kind": kind.name(), "total": all.len(), "offset": offset,
                  "records": records, "more": offset.saturating_add(limit) < all.len()}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Server;
    use serde_json::{Value, json};
    use std::path::PathBuf;
    use time::macros::date;

    fn server() -> Server {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures"))
            .canonicalize()
            .unwrap();
        Server {
            root,
            today: date!(2026 - 12 - 01),
            key: [7; 32],
        }
    }

    fn call(s: &Server, name: &str, args: &Value) -> Value {
        s.answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}))
            .unwrap()["result"]
            .clone()
    }

    #[test]
    fn initialize_names_the_tools_capability_and_a_notification_gets_no_answer() {
        let s = server();
        let a = s
            .answer(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                                 "params": {"protocolVersion": "2025-06-18"}}))
            .unwrap();
        assert_eq!(a["result"]["capabilities"], json!({"tools": {}}), "{a}");
        assert!(
            s.answer(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                .is_none()
        );
        let tools = s
            .answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
            .unwrap();
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["list_files", "check_file", "read_file"]);
    }

    #[test]
    fn a_path_outside_the_shared_folder_is_refused() {
        let s = server();
        for path in ["../Cargo.toml", "/etc/hosts", "bankfiles/../../Cargo.toml"] {
            let r = call(&s, "read_file", &json!({"path": path}));
            assert_eq!(r["isError"], true, "{path}: {r}");
        }
    }

    #[test]
    fn a_bank_file_reads_into_records_each_citing_its_line() {
        let r = call(
            &server(),
            "read_file",
            &json!({"path": "bankfiles/operating.ofx", "limit": 5}),
        );
        assert_eq!(r["isError"], false, "{r}");
        let out = &r["structuredContent"];
        assert_eq!(out["kind"], "bank-file", "{out}");
        assert!(out["total"].as_u64().unwrap() > 0, "{out}");
        for rec in out["records"].as_array().unwrap() {
            assert!(rec["line"].as_u64().is_some_and(|n| n > 0), "{rec}");
        }
    }

    #[test]
    fn list_files_names_the_fixtures_relative_to_the_folder() {
        let r = call(&server(), "list_files", &json!({}));
        let paths: Vec<&str> = r["structuredContent"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"bankfiles/operating.ofx"), "{paths:?}");
        assert!(paths.iter().all(|p| !p.starts_with('/')), "{paths:?}");
    }
}
