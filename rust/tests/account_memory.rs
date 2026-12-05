//! Port of tests/test_memory_cli.sh (hiveflow memory / soul) against the same fake backend.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use util::*;

#[test]
fn memory_cli_suite() {
    let e = Env::new("memory");
    let reqs0 = || e.requests();

    // ── list (shared) ──
    let o = e.run(&["memory"]);
    assert_eq!(o.rc, 0);
    has(&o, "[f00001]");
    has(&o, "Prefers Spanish");
    has(&o, "you · 2026-12-01");
    has(&o, "agent Abeja · 2026-12-01 · edited 2026-12-02");
    has(&o, "2/200 notes · 28/16000 chars (0%)");
    assert_eq!(reqs0()[0]["auth"], "Bearer hf_test");
    assert!(e.last()["org"].is_null(), "no org header by default");

    let o = e.run(&["memory", "--soul"]);
    has(&o, "Warm and brief");
    let o = e.run(&["memory", "list", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["memory"]["entries"][0]["text"], "Prefers Spanish");
    // `hiveflow soul` = memory --soul
    let o = e.run(&["soul"]);
    has(&o, "Warm and brief");

    e.run_with(&["memory"], &[("HIVEFLOW_ORG_ID", "org123")], None);
    assert_eq!(e.last()["org"], "org123");

    // ── add / edit / rm (shared) ──
    let o = e.run(&["memory", "add", "Likes", "green", "tea"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "POST /api/agents/identity/memory/entries");
    assert_eq!(e.last()["body"]["text"], "Likes green tea");
    assert!(e.last()["body"]["agentId"].is_null());
    has(&o, "Saved to your Memory [f0000b]");
    let o = e.run(&["memory", "add", "Likes green tea"]);
    has(&o, "Already in your Memory");

    let o = e.run(&["memory", "edit", "f0000b", "Likes matcha"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "PATCH /api/agents/identity/memory/entries/f0000b");
    assert_eq!(e.last()["body"]["text"], "Likes matcha");
    let o = e.run(&["memory", "edit", "zzzzzz", "x"]);
    assert_eq!(o.rc, 1);
    has(&o, "Note not found");

    let o = e.run(&["memory", "rm", "f0000b"]);
    assert_eq!(o.rc, 1, "rm without -y and no answer cancels");
    has(&o, "Likes matcha");
    assert_eq!(e.last_method(), "GET");
    let o = e.run_with(&["memory", "rm", "f0000b"], &[], Some("y\n"));
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), "DELETE /api/agents/identity/memory/entries/f0000b");
    e.run(&["memory", "rm", "f00003", "--soul", "-y"]);
    assert_eq!(e.last_mp(), "DELETE /api/agents/identity/soul/entries/f00003");

    // ── per agent ──
    let o = e.run(&["memory", "--agent", "Abeja"]);
    has(&o, "Memory · 🤖 Abeja (its own)");
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/identity"));
    let o = e.run(&["memory", "--soul", "--agent", "Abeja"]);
    assert_eq!(o.rc, 0);
    has(&o, "Soul · 🤖 Abeja (uses the shared one)");
    has(&o, "memory mode \"Abeja\" --soul own");
    e.run(&["memory", "add", "Owns a bakery", "--agent", "abeja"]);
    assert_eq!(e.last()["body"]["agentId"], AGENT);
    let o = e.run(&["memory", "add", "Be formal", "--soul", "--agent", "0b1c2d"]);
    assert_eq!(o.rc, 1);
    has(&o, "uses the shared soul");
    has(&o, "memory mode <agent> --soul own");
    e.run(&["memory", "rm", "f0000c", "--agent", "Abeja", "-y"]);
    assert_eq!(e.last_path(), format!("/api/agents/identity/memory/entries/f0000c?agentId={AGENT}"));
    let o = e.run(&["memory", "--agent", "nobody"]);
    assert_eq!(o.rc, 1);
    has(&o, "No agent named 'nobody'");

    // ── mode ──
    let o = e.run(&["memory", "mode", "Abeja"]);
    assert_eq!(e.last_method(), "GET");
    has(&o, "shared");
    let o = e.run(&["memory", "mode", "Abeja", "--soul", "own", "--memory", "shared"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), format!("PATCH /api/agents/{AGENT}/identity"));
    assert_eq!(e.last_body(), r#"{"soul":"own","memory":"shared"}"#);
    e.run(&["memory", "mode", "--agent", "Abeja", "--memory", "own"]);
    assert_eq!(e.last_body(), r#"{"memory":"own"}"#);
    assert_eq!(e.run(&["memory", "mode", "Abeja", "--soul", "mine"]).rc, 1);
    assert_eq!(e.run(&["memory", "mode"]).rc, 1);

    // ── misc ──
    assert_eq!(e.run(&["memory", "frobnicate"]).rc, 1);
    let o = e.run(&["memory", "help"]);
    has(&o, "/memory mode <agent>");
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
    assert_eq!(e.run(&["memory"]).rc, 1, "without session");
    std::fs::write(e.path("cfg/config.json"), r#"{"auth":{"token":"hf_test"}}"#).unwrap();
    let o = e.run_with(&["memory"], &[("HIVEFLOW_API_URL", "http://127.0.0.1:1")], None);
    has(&o, "Could not reach");
}

#[test]
fn memory_spanish() {
    let e = Env::new("memory");
    let o = e.run_with(&["memory", "--agent", "Abeja"], &[("HIVEFLOW_LANG", "es")], None);
    has(&o, "Memoria · 🤖 Abeja (propia)");
    let o = e.run_with(&["memory", "frobnicate"], &[("HIVEFLOW_LANG", "es")], None);
    has(&o, "Subcomando desconocido 'frobnicate'");
}
