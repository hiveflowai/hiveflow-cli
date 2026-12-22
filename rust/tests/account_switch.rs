//! `hiveflow switch` and the central handling of HTTP 423 master_switch_engaged, against
//! the fake backend tests/parity/cases/account/servers/switch.py.
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use util::*;

const ES: &[(&str, &str)] = &[("HIVEFLOW_LANG", "es")];

#[test]
fn switch_status_and_off() {
    let e = Env::new("switch");

    // ── status: every layer, the devices, and nothing blocking ──
    let o = e.run(&["switch"]);
    assert_eq!(o.rc, 0, "{}", o.all);
    assert_eq!(e.last_mp(), "GET /api/master-switch");
    assert_eq!(e.last()["auth"], "Bearer hf_test");
    has(&o, "Master switch");
    has(&o, "All of Hiveflow  On");
    has(&o, "Personal         On");
    has(&o, "Organizations you administer · 0 of 2 off");
    has(&o, "Acme  org1  owner  On");
    has(&o, "key   key00001  CLI            CLI: laptop  2026-12-21 09:00 UTC  On     ← this CLI");
    has(&o, "mcp   mcp00002  Connected app  Claude       never used            On");
    has(&o, "app   -         iPhone / iPad  iPhone       2026-12-19 12:00 UTC  On     cannot be turned off from here");
    has(&o, "Nothing is blocking this CLI.");
    hasnt(&o, "blocks this CLI");
    let o = e.run_with(&["switch", "status"], &[("HIVEFLOW_ORG_ID", "org1")], None);
    assert_eq!(e.last()["org"], "org1");
    has(&o, "Organization: Acme  On");
    let o = e.run(&["switch", "status", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(j["devices"][0]["id"], "key00001");
    assert_eq!(j["canRelease"], false);
    has(&e.run_with(&["switch", "status"], ES, None), "Nada frena a este CLI.");

    // ── off: asks first; without an answer nothing is sent ──
    let before = e.requests().len();
    let o = e.run(&["switch", "off"]);
    assert_eq!(o.rc, 1);
    has(&o, "Turn off your personal layer? [y/N]");
    has(&o, "This CLI stops working too.");
    has(&o, "only a signed-in person can");
    has(&o, "Cancelled");
    assert_eq!(e.requests().len(), before);
    let o = e.run_with(&["switch", "off", "personal"], &[], Some("n\n"));
    assert_eq!((o.rc, e.requests().len()), (1, before));

    let o = e.run_with(&["switch", "off", "personal", "--reason", "lost laptop"], &[], Some("y\n"));
    assert_eq!(o.rc, 0, "{}", o.all);
    assert_eq!(e.last_mp(), "POST /api/master-switch/engage");
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "personal", "reason": "lost laptop"}));
    has(&o, "Turned off: your personal layer.");
    has(&o, "This CLI is stopped by it too.");

    let o = e.run(&["switch", "off", "--yes"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "personal"}));
    hasnt(&o, "[y/N]");

    // ── off: the other layers ──
    let o = e.run(&["switch", "off", "org", "org1", "-y"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "organization", "organization_id": "org1"}));
    e.run_with(&["switch", "off", "org", "--yes"], &[("HIVEFLOW_ORG_ID", "org2")], None);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "organization", "organization_id": "org2"}));
    let before = e.requests().len();
    let o = e.run(&["switch", "off", "org", "--yes"]);
    assert_eq!((o.rc, e.requests().len()), (1, before));
    has(&o, "Which organization?");

    let o = e.run(&["switch", "off", "orgs", "--yes"]);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "organizations"}));
    has(&o, "Turned off: 2 organization(s).");

    let o = e.run(&["switch", "off", "device", "mcp", "mcp00002", "--yes", "--reason=old app"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "device", "device": {"kind": "mcp", "id": "mcp00002"}, "reason": "old app"}));
    hasnt(&o, "This CLI is stopped by it too.");
    let o = e.run(&["switch", "off", "device", "laptop", "x", "--yes"]);
    assert_eq!(o.rc, 1);
    has(&o, "Use: hiveflow switch off device <key|mcp|ext|app> <id>");

    // "this" = the device the backend marks as current
    let o = e.run(&["switch", "off", "this", "--yes"]);
    assert_eq!(o.rc, 0);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "device", "device": {"kind": "key", "id": "key00001"}}));
    has(&o, "Turned off: this CLI (CLI: laptop).");

    let o = e.run(&["switch", "off", "agent", AGENT, "--yes"]);
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "agent", "agent_id": AGENT}));
    has(&o, "Turned off: Ventas.");
    let o = e.run(&["switch", "off", "agent", "nope", "--yes"]);
    assert_eq!(o.rc, 1);
    has(&o, "Agent not found");

    let before = e.requests().len();
    assert_eq!(e.run(&["switch", "off", "platform", "--yes"]).rc, 1);
    assert_eq!(e.run(&["switch", "off", "everything", "--yes"]).rc, 1);
    assert_eq!(e.run(&["switch", "off", "--force"]).rc, 1);
    assert_eq!(e.run(&["switch", "wat"]).rc, 1);
    assert_eq!(e.requests().len(), before);

    // ── help ──
    let o = e.run(&["switch", "help"]);
    assert_eq!(o.rc, 0);
    has(&o, "hiveflow switch off device <kind> <id>");
    has(&o, "only a signed-in person can turn it");
    has(&e.run_with(&["switch", "help"], ES, None), "solo una persona con sesión");
    has(&e.run(&["--help"]), "hiveflow switch [status|off …]");

    // ── a backend without the feature ──
    let o = e.run_with(&["switch"], &[("HIVEFLOW_API_URL", "http://127.0.0.1:1")], None);
    assert_eq!(o.rc, 1);
    has(&o, "Could not reach");
}

#[test]
fn switch_on_is_only_for_a_person() {
    let e = Env::new("switch");

    // without a layer it only explains (no request)
    let o = e.run(&["switch", "on"]);
    assert_eq!(o.rc, 1);
    has(&o, "The CLI cannot turn a master switch back on.");
    has(&o, "Settings → Security");
    assert!(e.requests().is_empty());
    has(&e.run_with(&["switch", "on"], ES, None), "El CLI no puede encender un interruptor maestro.");

    // with a layer it tries, and shows what the backend answered
    let o = e.run(&["switch", "on", "personal"]);
    assert_eq!(o.rc, 1);
    assert_eq!(e.last_mp(), "POST /api/master-switch/release");
    assert_eq!(e.last()["body"], serde_json::json!({"scope": "personal"}));
    has(&o, "The CLI cannot turn a master switch back on.");
    has(&o, "Hiveflow answered (HTTP 403): Turning a master switch back on requires a signed-in person in Hiveflow");

    // while this access is blocked the release itself answers 423
    e.mode("user");
    let o = e.run(&["switch", "on", "personal"]);
    assert_eq!(o.rc, 4);
    has(&o, "Your personal master switch is off.");
    has(&o, "The CLI cannot turn a master switch back on.");
    has(&o, "Hiveflow answered (HTTP 423)");
}

#[test]
fn blocked_requests_explain_the_switch() {
    let e = Env::new("switch");

    // not blocked: the command works as always
    let o = e.run(&["brain", "ls"]);
    assert_eq!(o.rc, 0, "{}", o.all);
    hasnt(&o, "master switch");

    // one message per layer, in both languages, exit code 4 and no generic error
    let cases = [
        ("user", "Your personal master switch is off. Turn it back on in the Hiveflow app: Settings → Security.",
            "Tu interruptor maestro personal está apagado. Enciéndelo en la app de Hiveflow: Ajustes → Seguridad."),
        ("organization", "The master switch of this organization is off. An owner or admin must turn it back on in the Hiveflow app.",
            "El interruptor maestro de esta organización está apagado. Un dueño o admin debe encenderlo en la app de Hiveflow."),
        ("device", "This CLI is switched off from Hiveflow. Turn it back on in the Hiveflow app: Settings → Security.",
            "Este CLI está apagado desde Hiveflow. Enciéndelo en la app de Hiveflow: Ajustes → Seguridad."),
        ("platform", "Hiveflow is paused for security. Nothing runs until Hiveflow turns it back on.",
            "Hiveflow está en pausa por seguridad. Nada corre hasta que Hiveflow lo encienda."),
    ];
    for (mode, en, es) in cases {
        e.mode(mode);
        let o = e.run(&["brain", "ls"]);
        assert_eq!(o.rc, 4, "{mode}: {}", o.all);
        assert_eq!(o.stdout, "", "{mode}");
        assert_eq!(o.stderr.matches(en).count(), 1, "{mode}: {}", o.stderr);
        has(&o, "Only a signed-in person can turn it back on (web, mobile or desktop app); the CLI cannot. See the state: hiveflow switch status");
        hasnt(&o, "HTTP 423");
        hasnt(&o, "master switch of this organization is off. An owner or admin must turn it back on in Hiveflow.\n");
        let o = e.run_with(&["brain", "ls"], ES, None);
        assert_eq!(o.rc, 4);
        has(&o, es);
        has(&o, "Solo una persona con sesión iniciada puede encenderlo");
    }

    // every HTTP helper goes through the same check: memory (req), agents (get), tickets (api::call)
    e.mode("user");
    for args in [&["memory"][..], &["agents"][..], &["brain", "search", "x"][..]] {
        let o = e.run(args);
        assert_eq!(o.rc, 4, "{args:?}: {}", o.all);
        assert_eq!(o.stderr.matches("Your personal master switch is off.").count(), 1, "{args:?}: {}", o.stderr);
    }

    // status and off stay open while blocked, and say what blocks this CLI
    let o = e.run(&["switch", "status"]);
    assert_eq!(o.rc, 0, "{}", o.all);
    has(&o, "Personal         Off    since 2026-12-21 10:05 UTC · from the app · Reason: lost laptop  ← blocks this CLI");
    has(&o, "This CLI is blocked by: your personal layer.");
    has(&o, "Only a signed-in person can turn it back on");
    e.mode("device");
    let o = e.run(&["switch", "status"]);
    has(&o, "Off    ← this CLI (blocks it)");
    has(&o, "This CLI is blocked by: this device.");
    let o = e.run(&["switch", "off", "orgs", "--yes"]);
    assert_eq!(o.rc, 0, "{}", o.all);
    e.mode("organization");
    let o = e.run_with(&["switch"], ES, None);
    has(&o, "Organización: Acme  Apagado");
    has(&o, "← frena a este CLI");
    has(&o, "Organizaciones que administras · 1 de 2 apagadas");
    has(&o, "Este CLI está frenado por: la organización.");
}
