//! Port of tests/test_agent_mail_cli.sh (hiveflow mail) against the same fake backend.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use util::*;

const NEW: &str = "cccccccccccccccccc0b1c2f";

#[test]
fn mail_cli_suite() {
    let e = Env::new("mail");
    let tty = [("HF_MAIL_TTY", "1")];

    // ── inbox ──
    let o = e.run(&["mail", "Abeja"]);
    assert_eq!(o.rc, 0);
    has(&o, "✉ abeja@in.hiveflow.ai · 🤖 Abeja");
    has(&o, "5.5 MB of 2 GB · sent today 3/50 · 1 unread");
    has(&o, "[a00001] ● Ana — Invoice for November 2026-12-03 10:01 · 📎1");
    has(&o, "Invoice for November snippet");
    has(&o, "spam@x.io — You won 2026-12-03 10:02 · unverified");
    hasnt(&o, "Re: hello");
    has(&o, "--before cur1");
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/mail/messages?folder=inbox&limit=20"));
    let o = e.run(&["mail", "Abeja", "--sent", "--limit", "5"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/mail/messages?folder=sent&limit=5"));
    has(&o, "↗ Ana — Re: hello");
    e.run(&["mail", "Abeja", "--unread", "--before", "a b"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/mail/messages?folder=inbox&limit=20&unreadOnly=true&before=a%20b"));
    let o = e.run(&["mail", "Abeja", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["messages"][0]["subject"], "Invoice for November");
    let o = e.run(&["mail", "Nueva"]);
    assert_eq!(o.rc, 0);
    has(&o, "Suggested: nueva@in.hiveflow.ai");
    has(&o, "hiveflow mail \"Nueva\" setup [handle]");
    assert_eq!(e.last_mp(), format!("GET /api/agents/{NEW}/mail"));

    // ── read ──
    let o = e.run(&["mail", "Abeja", "read", "a00001"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_mp(), format!("GET /api/agents/{AGENT}/mail/messages/000000000000000000a00001"));
    has(&o, "From: Ana <ana@example.com>");
    has(&o, "Cc: bo@example.com");
    has(&o, "attached is the invoice.");
    hasnt(&o, "<script>");
    has(&o, "📎 [0] invoice.pdf application/pdf · 20 KB");
    has(&o, "https://s3.example.com/inv?sig=1");
    let o = e.run(&["mail", "Abeja", "read", "0000"]);
    assert_eq!(o.rc, 1);
    has(&o, "matches 3 emails");
    has(&e.run(&["mail", "Abeja", "read", "zzzzzz"]), "No email with id 'zzzzzz'");
    let o = e.run(&["mail", "Abeja", "read", "--json", "a00002"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert!(j.get("html").is_none());

    // ── send / reply ──
    let o = e.run(&["mail", "Abeja", "send", "--to", "a@b.co", "--to", "c@d.co", "--cc", "e@f.co", "--subject", "Hello", "--body", "Hi there"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_body(), r#"{"to":["a@b.co","c@d.co"],"cc":["e@f.co"],"subject":"Hello","text":"Hi there"}"#);
    has(&o, "Sent to a@b.co, c@d.co [b00003]");
    e.run_with(&["mail", "Abeja", "send", "--to", "a@b.co", "--subject", "S"], &[], Some("Line one\nLine two\n"));
    assert_eq!(e.last()["body"]["text"], "Line one\nLine two");
    assert_eq!(e.run(&["mail", "Abeja", "send", "--to", "a@b.co", "--subject", "S"]).rc, 1);
    assert_eq!(e.run(&["mail", "Abeja", "send", "--subject", "S", "--body", "x"]).rc, 1);
    let o = e.run(&["mail", "Abeja", "reply", "a00001", "--all", "Thanks, paid"]);
    assert_eq!(e.last_body(), r#"{"replyToMessageId":"000000000000000000a00001","text":"Thanks, paid","replyAll":true}"#);
    has(&o, "Reply sent to ana@example.com, bo@example.com");
    e.run(&["mail", "Abeja", "reply", "a00002", "OK"]);
    assert!(e.last()["body"]["replyAll"].is_null());
    e.mode("429");
    let o = e.run(&["mail", "Abeja", "send", "--to", "a@b.co", "--subject", "S", "--body", "x"]);
    assert_eq!(o.rc, 1);
    has(&o, "Daily sending limit reached");
    e.mode("503");
    has(&e.run(&["mail", "Abeja", "send", "--to", "a@b.co", "--subject", "S", "--body", "x"]), "Sending is not available yet");
    e.mode("502");
    has(&e.run(&["mail", "Abeja", "reply", "a00001", "x"]), "Could not send the email");
    e.mode("ok");

    // ── unread / rm ──
    e.run(&["mail", "Abeja", "unread", "a00001"]);
    assert_eq!(e.last_body(), r#"{"read":false}"#);
    let o = e.run(&["mail", "Abeja", "rm", "a00002"]);
    assert_eq!(o.rc, 1);
    has(&o, "Delete the email \"You won\"?");
    let o = e.run(&["mail", "Abeja", "rm", "a00002", "-y"]);
    assert_eq!(e.last_mp(), format!("DELETE /api/agents/{AGENT}/mail/messages/000000000000000000a00002"));
    has(&o, "Email deleted (2 KB freed)");

    // ── setup / on / off / wake ──
    let o = e.run_with(&["mail", "Nueva", "setup"], &[("HF_MAIL_TTY", "0")], None);
    assert_eq!(o.rc, 1);
    has(&o, "This address is permanent: it can't be changed later.");
    has(&o, "setup nueva --yes");
    assert_eq!(e.last_method(), "GET");
    let o = e.run_with(&["mail", "Nueva", "setup"], &tty, Some("n\n"));
    assert_eq!(o.rc, 1);
    has(&o, "! This address is permanent: it can't be changed later.");
    has(&o, "Create nueva@in.hiveflow.ai for Nueva? [y/N]");
    assert_eq!(e.last_method(), "GET");
    let o = e.run(&["mail", "Nueva", "setup", "taken", "-y"]);
    assert_eq!(o.rc, 1);
    has(&o, "That address is already taken");
    has(&e.run(&["mail", "Nueva", "setup", "bad handle", "-y"]), "Use letters and numbers only");
    let o = e.run_with(&["mail", "Nueva", "setup"], &tty, Some("s\n"));
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_body(), r#"{"handle":"nueva"}"#);
    has(&o, "Address ready: nueva@in.hiveflow.ai");
    let o = e.run(&["mail", "Nueva", "setup", "other", "-y"]);
    assert_eq!(o.rc, 1);
    has(&o, "The address of Nueva is permanent: nueva@in.hiveflow.ai.");
    assert_eq!(e.last_method(), "GET");
    let o = e.run(&["mail", "Nueva", "setup", "nueva@in.hiveflow.ai"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_method(), "GET");
    has(&o, "This address is permanent");
    e.mode("locked");
    let o = e.run(&["mail", "Tercera", "setup", "tercera", "-y"]);
    e.mode("ok");
    assert_eq!(o.rc, 1);
    let last_patch = e.requests().into_iter().filter(|r| r["method"] == "PATCH").last().unwrap();
    assert_eq!(last_patch["body"].to_string(), r#"{"handle":"tercera"}"#);
    has(&o, "The address of Tercera is permanent: race@in.hiveflow.ai.");
    hasnt(&o, "already taken");
    let es = [("HIVEFLOW_LANG", "es")];
    has(&e.run_with(&["mail", "Nueva", "setup", "otra", "-y"], &es, None), "La dirección de Nueva es permanente: nueva@in.hiveflow.ai.");
    has(&e.run_with(&["mail", "Nueva", "setup"], &[("HIVEFLOW_LANG", "es"), ("HF_MAIL_TTY", "0")], None), "La dirección es permanente: no se podrá cambiar después.");
    e.run(&["mail", "Abeja", "setup"]);
    assert_eq!(e.last_method(), "GET");
    let o = e.run(&["mail", "Abeja", "off"]);
    assert_eq!(e.last_body(), r#"{"enabled":false}"#);
    has(&o, "Mail off for 🤖 Abeja");
    e.run(&["mail", "Abeja", "on"]);
    assert_eq!(e.last_body(), r#"{"enabled":true}"#);
    let o = e.run(&["mail", "Abeja", "wake", "all"]);
    assert_eq!(e.last_body(), r#"{"wakeOn":"all"}"#);
    has(&o, "Careful");
    e.run(&["mail", "Abeja", "wake", "trusted"]);
    assert_eq!(e.last_body(), r#"{"wakeOn":"trusted"}"#);
    assert_eq!(e.run(&["mail", "Abeja", "wake", "maybe"]).rc, 1);

    // ── trusted senders ──
    has(&e.run(&["mail", "Abeja", "trust"]), "✓ jo@example.com  (your account · can't be removed)");
    let o = e.run_with(&["mail", "Abeja", "trust", "add", "pa@example.com"], &[], Some("123456\n"));
    assert_eq!(o.rc, 0);
    assert_eq!(e.last_body(), r#"{"email":"pa@example.com","code":"123456"}"#);
    has(&o, "We sent a 6-digit code to pa@example.com");
    has(&o, "pa@example.com is now a trusted sender");
    let o = e.run(&["mail", "Abeja", "trust", "add", "qa@example.com"]);
    assert_eq!(o.rc, 0);
    has(&o, "trust verify qa@example.com <code>");
    has(&e.run(&["mail", "Abeja", "trust"]), "… qa@example.com  (waiting for the code until 2026-12-03 11:00)");
    let o = e.run(&["mail", "Abeja", "trust", "verify", "qa@example.com", "000000"]);
    assert_eq!(o.rc, 1);
    has(&o, "Wrong code");
    has(&e.run(&["mail", "Abeja", "trust", "verify", "qa@example.com", "12"]), "The code has 6 digits");
    e.run(&["mail", "Abeja", "trust", "add", "qa@example.com", "--code", "123456"]);
    assert_eq!(e.last_mp(), format!("POST /api/agents/{AGENT}/mail/trusted-senders/verify"));
    e.run(&["mail", "Abeja", "trust", "rm", "pa+x@example.com"]);
    assert_eq!(e.last_path(), format!("/api/agents/{AGENT}/mail/trusted-senders/pa%2Bx%40example.com"));
    has(&e.run(&["mail", "Abeja", "trust", "rm", "jo@example.com"]), "can't be removed");
    assert_eq!(e.run(&["mail", "Abeja", "trust", "add", "notanemail"]).rc, 1);

    // ── misc ──
    assert_eq!(e.run(&["mail", "Abeja", "frobnicate"]).rc, 1);
    let o = e.run(&["mail", "help"]);
    has(&o, "/mail <agent> trust [add|rm|verify]");
    has(&o, "create its address (permanent");
    hasnt(&o, "change its address");
    has(&e.run(&["mail"]), "Which agent?");
    has(&e.run(&["mail", "bbbbbbbbbbbbbbbbbbbbbbbb"]), "only for the agent's owner");
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
    assert_eq!(e.run(&["mail", "Abeja"]).rc, 1, "without session");
    std::fs::write(e.path("cfg/config.json"), r#"{"auth":{"token":"hf_test"}}"#).unwrap();
    has(&e.run_with(&["mail", AGENT], &[("HF_TABS_IN_SESSION", "1")], None), "/mail read <id>");
}
