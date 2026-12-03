// SPDX-License-Identifier: Apache-2.0
use std::process::Command;

use serde_json::Value;

const README: &str = include_str!("../README.md");

// The text of the first fenced block with this tag, and the text after it.
fn fenced<'a>(text: &'a str, tag: &str) -> (&'a str, &'a str) {
    let open = format!("```{tag}\n");
    let start = text.find(&open).unwrap() + open.len();
    let end = start + text[start..].find("```").unwrap();
    (&text[start..end], &text[end..])
}

#[test]
fn the_command_in_the_readme_prints_what_the_readme_shows() {
    let (command, rest) = fenced(README, "sh");
    let (shown, _) = fenced(rest, "json");
    let words: Vec<&str> = command.split_whitespace().filter(|w| *w != "\\").collect();
    assert_eq!(words[..4], ["cargo", "run", "-q", "--"]);
    let out = Command::new(env!("CARGO_BIN_EXE_quarter-receipt"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(&words[4..])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(printed, serde_json::from_str::<Value>(shown).unwrap());
}
