//! Port of tests/test_agent_tabs_cli.sh (hiveflow feed / ideas / goals / proactive).
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use util::*;

fn oid(prefix: &str, i: u64) -> String { format!("{prefix}{i:019x}") }

#[test]
fn tabs_cli_suite() {
    let e = Env::new("tabs");

    // ── feed ──
    let o = e.run(&["feed", "Abeja"]);
    assert_eq!(o.rc, 0);
    has(&o, "Daily summary");
    has(&o, "daily summary · 2026-12-03 · new");
    has(&o, "Call Ana");
    has(&o, "↗ https://hf.ai/b/1  Board");
    has(&o, "📌 Stock low");
    assert!(o.all.find("Stock low").unwrap() < o.all.find("Daily summary").unwrap(), "pinned first");
    let feed_q: Vec<String> = e.requests().iter().filter_map(|r| r["path"].as_str().filter(|p| p.contains("/feed?")).map(String::from)).collect();
    assert_eq!(feed_q.last().unwrap(), &format!("/api/agents/{AGENT}/feed?limit=20"));
    assert_eq!(e.last_mp(), format!("POST /api/agents/{AGENT}/feed/read-all"));
    assert_eq!(e.last()["auth"], "Bearer hf_test");
    e.run(&["feed", "Abeja", "--limit", "1"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/feed?limit=1"));
    let o = e.run(&["feed", "Abeja", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["posts"][1]["title"], "Stock low");
    assert_eq!(e.last_method(), "GET");
    assert_eq!(e.run(&["feed", "Abeja", "--limit", "x"]).rc, 1);

    let pid1 = oid("p0001", 1);
    let suf = &pid1[pid1.len() - 6..];
    let o = e.run(&["feed", "Abeja", "--pin", suf]);
    assert_eq!(e.last_mp(), format!("PATCH /api/agents/{AGENT}/feed/{pid1}"));
    assert_eq!(e.last_body(), r#"{"pinned":true}"#);
    has(&o, "Pinned: Daily summary");
    e.run(&["feed", "Abeja", "--unpin", "p0001"]);
    assert_eq!(e.last_body(), r#"{"pinned":false}"#);
    let o = e.run(&["feed", "Abeja", "--pin", "p000"]);
    assert_eq!(o.rc, 1);
    has(&o, "matches 2");
    let o = e.run(&["feed", "Abeja", "--rm", "zzzzzz"]);
    assert_eq!(o.rc, 1);
    has(&o, "No post with id 'zzzzzz'");
    let o = e.run(&["feed", "Abeja", "--rm", suf]);
    assert_eq!(o.rc, 1);
    assert_eq!(e.last_method(), "GET");
    let o = e.run_with(&["feed", "Abeja", "--rm", suf], &[], Some("y\n"));
    assert_eq!(e.last_mp(), format!("DELETE /api/agents/{AGENT}/feed/{pid1}"));
    has(&o, "Post deleted: Daily summary");

    // ── ideas ──
    let o = e.run(&["ideas", "abeja"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/ideas?status=new"));
    has(&o, "Send the weekly report");
    has(&o, "[abc123]");
    has(&o, "mail · 2026-12-03");
    hasnt(&o, "Old idea");
    has(&o, "hiveflow ideas \"Abeja\" accept <id>");
    let o = e.run(&["ideas", "Abeja", "--dismissed"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/ideas?status=dismissed"));
    has(&o, "dismissed 2026-12-02");
    e.run(&["ideas", "Abeja", "--all"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/ideas?status=all"));

    let iid = oid("i0001", 0xabc123);
    let o = e.run(&["ideas", "Abeja", "accept", "abc123", "do", "it", "on", "Monday"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), format!("POST /api/agents/{AGENT}/ideas/{iid}/accept"));
    assert_eq!(e.last()["body"]["note"], "do it on Monday");
    has(&o, "Accepted: Send the weekly report");
    has(&o, "Abeja is working on it in its chat");
    has(&o, "hiveflow agents \"Abeja\"");
    let o = e.run(&["ideas", "Abeja", "dismiss", "abc124"]);
    assert_eq!(e.last_mp(), format!("POST /api/agents/{AGENT}/ideas/{}/dismiss", oid("i0002", 0xabc124)));
    has(&o, "Dismissed: Plan the launch");
    let o = e.run(&["ideas", "Abeja", "accept", "i000"]);
    assert_eq!(o.rc, 1);
    has(&o, "matches 3");
    assert_eq!(e.run(&["ideas", "Abeja", "accept"]).rc, 1);
    let o = e.run(&["ideas", "Abeja", "think"]);
    assert_eq!(e.last_mp(), format!("POST /api/agents/{AGENT}/ideas/generate"));
    has(&o, "Abeja is thinking of ideas in its chat");
    let o = e.run(&["ideas", "Dormida", "think"]);
    assert_eq!(o.rc, 1);
    has(&o, "The agent is off. Turn it on first.");
    assert_eq!(e.run(&["ideas", "Abeja", "frobnicate"]).rc, 1);
    let o = e.run_with(&["ideas", AGENT, "accept", "111111"], &[("HF_TABS_IN_SESSION", "1")], None);
    has(&o, "/refresh in a moment");
    let o = e.run(&["ideas"]);
    assert_eq!(o.rc, 1);
    has(&o, "Which agent?");

    // ── goals ──
    let o = e.run(&["goals", "Abeja"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/goals?status=tracking"));
    has(&o, "[d00001] ☐ Launch the store work · due 2026-12-20 · by Abeja");
    has(&o, "Waiting on photos");
    let o = e.run(&["goals", "Abeja", "--done"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/goals?status=done"));
    has(&o, "☑ Run 5k health · done 2026-12-02");

    let o = e.run(&["goals", "Abeja", "add", "Learn", "French", "--note", "B1 by summer", "--category", "learning", "--due", "2027-06-01", "--plan"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), format!("POST /api/agents/{AGENT}/goals"));
    assert_eq!(e.last_body(), r#"{"title":"Learn French","detail":"B1 by summer","category":"learning","dueAt":"2027-06-01","plan":true}"#);
    has(&o, "Goal added: Learn French [d00003]");
    has(&o, "Abeja is planning it in its chat");
    let o = e.run(&["goals", "Abeja", "add", "Learn French"]);
    has(&o, "Already tracking: Learn French [d00003]");
    assert_eq!(e.last_body(), r#"{"title":"Learn French"}"#);
    assert_eq!(e.run(&["goals", "Abeja", "add", "X", "--category", "money2"]).rc, 1);
    assert_eq!(e.run(&["goals", "Abeja", "add", "X", "--due", "tomorrow"]).rc, 1);
    assert_eq!(e.run(&["goals", "Abeja", "add"]).rc, 1);

    let o = e.run(&["goals", "Abeja", "done", "d00003"]);
    assert_eq!(e.last_mp(), format!("PATCH /api/agents/{AGENT}/goals/d00003"));
    assert_eq!(e.last_body(), r#"{"status":"done"}"#);
    has(&o, "Done: Learn French");
    e.run(&["goals", "Abeja", "drop", "d00001"]);
    assert_eq!(e.last_body(), r#"{"status":"dropped"}"#);
    let o = e.run(&["goals", "Abeja", "edit", "d00001", "--title", "Open the store", "--note", "Photos ready", "--due", "none"]);
    assert_eq!(e.last_body(), r#"{"title":"Open the store","detail":"Photos ready","dueAt":null}"#);
    has(&o, "Goal updated: Open the store");
    assert_eq!(e.run(&["goals", "Abeja", "edit", "d00001"]).rc, 1);
    assert_eq!(e.run(&["goals", "Abeja", "done"]).rc, 1);
    let o = e.run(&["goals", "Abeja", "rm", "d00002"]);
    assert_eq!(o.rc, 1);
    has(&o, "Delete the goal \"Run 5k\"?");
    e.run(&["goals", "Abeja", "rm", "d00002", "-y"]);
    assert_eq!(e.last_mp(), format!("DELETE /api/agents/{AGENT}/goals/d00002"));
    let o = e.run(&["goals", "Abeja", "done", "zzzzzz"]);
    has(&o, "Goal not found");

    // ── proactive ──
    let o = e.run(&["proactive", "Abeja"]);
    assert_eq!(e.last_mp(), format!("GET /api/agents/{AGENT}/spaces"));
    has(&o, "Ideas every morning: on · 08:00 (America/Mexico_City) · included in your plan");
    has(&o, "Feed: 0 unread · Ideas: 0 new · Goals: 0 tracking");
    let o = e.run_with(&["proactive", "Abeja", "off", "--hour", "7"], &[("TZ", "Europe/Madrid")], None);
    assert_eq!(e.last_mp(), format!("PATCH /api/agents/{AGENT}/proactive"));
    assert_eq!(e.last_body(), r#"{"enabled":false,"hour":7,"timezone":"Europe/Madrid"}"#);
    has(&o, "Ideas every morning: off · 07:00 (Europe/Madrid)");
    e.run_with(&["proactive", "Abeja", "on"], &[("TZ", "Europe/Madrid")], None);
    assert_eq!(e.last_body(), r#"{"enabled":true,"timezone":"Europe/Madrid"}"#);
    assert_eq!(e.run(&["proactive", "Abeja", "--hour", "24"]).rc, 1);
    e.run_with(&["proactive", "Abeja", "on"], &[("TZ", ":Asia/Tokyo")], None);
    assert_eq!(e.last()["body"]["timezone"], "Asia/Tokyo", "TZ with a leading colon");

    // ── misc ──
    let o = e.run(&["feed", "nobody"]);
    assert_eq!(o.rc, 1);
    has(&o, "No agent named 'nobody'");
    let o = e.run(&["goals", "bbbbbbbbbbbbbbbbbbbbbbbb"]);
    has(&o, "only for the agent's owner");
    has(&e.run(&["goals", "help"]), "/goals <agent> add");
    has(&e.run(&["ideas", "help"]), "/ideas <agent> accept <id>");
    has(&e.run(&["feed", "--help"]), "/feed <agent> --pin <id>");
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
    assert_eq!(e.run(&["goals", "Abeja"]).rc, 1, "without session");
    std::fs::write(e.path("cfg/config.json"), r#"{"auth":{"token":"hf_test"}}"#).unwrap();
    let o = e.run_with(&["ideas", "Abeja"], &[("HIVEFLOW_API_URL", "http://127.0.0.1:1")], None);
    has(&o, "Could not reach");
}
