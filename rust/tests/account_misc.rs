//! agents (list + conversation), blurb and the swarm engine passthrough. No bash suite
//! covered these; the cases follow lib/core/{agents,blurb,engine}.sh. Fake servers,
//! a fake serial "device" file and a fake `bash` only — never real hardware or engine.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use base64::Engine as _;
use std::path::Path;
use std::process::{Command, Stdio};
use util::*;

#[test]
fn agents_list_and_session() {
    let e = Env::new("agents");
    let o = e.run(&["agents"]);
    assert_eq!(o.rc, 0);
    has(&o, "  Abeja                      working     ● connected · mac-mini");
    has(&o, "0b1c2d");
    has(&o, "  Dormida                    idle        · not connected");
    has(&o, "/agents <name> opens its conversation");
    assert_eq!(e.last()["auth"], "Bearer hf_test");
    has(&e.run(&["agents", "help"]), "/agents <name|id>");
    let o = e.run_with(&["agents"], &[("HIVEFLOW_API_URL", "http://127.0.0.1:1")], None);
    assert_eq!(o.rc, 1);
    has(&o, "Could not reach http://127.0.0.1:1/api");

    let o = e.run(&["agents", "nobody"]);
    assert_eq!(o.rc, 1);
    has(&o, "No agent named 'nobody'");

    // conversation: history, attachments numbered, /open, chat, /feed inside, /back
    let script = "/open 3\n/open 1\nhello there\n/feed\n/ideas \"unclosed\n/back\n";
    let o = e.run_with(&["agents", "abeja"], &[("HF_AGENTS_POLL_SECS", "0"), ("PATH", "/nonexistent")], Some(script));
    assert_eq!(o.rc, 0, "{}", o.all);
    has(&o, "Conversation with 🤖 Abeja");
    has(&o, "👤 you\n     Hola");
    has(&o, "🤖 Abeja\n     Here is the report\n     see https://hf.ai/r/1\n     📎 [1] report.pdf application/pdf · 1200 B\n         https://files.example.com/report.pdf");
    has(&o, "No attachment 3");
    has(&o, "  https://files.example.com/report.pdf"); // no open/xdg-open: printed
    has(&o, "Got it: hello there");
    let chat = e.requests().into_iter().find(|r| r["method"] == "POST").unwrap();
    assert_eq!(chat["path"], format!("/api/agents/{AGENT}/chat"));
    assert_eq!(chat["body"].to_string(), r#"{"message":"hello there","sessionId":"sess1","files":[]}"#);
    assert!(e.requests().iter().any(|r| r["path"] == format!("/api/agents/{AGENT}/feed?limit=20")), "/feed runs on this agent");
    has(&o, "Unclosed quote in: \"unclosed");
}

struct Guard(std::process::Child);
impl Drop for Guard { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

fn bridge(e: &Env, rules: &str) -> (Guard, String) {
    let r = e.path("bridge_rules.json");
    std::fs::write(&r, rules).unwrap();
    let pf = e.path("bridge_port");
    let _ = std::fs::remove_file(&pf);
    let c = Command::new("python3").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity/mock_backend.py"))
        .args(["--log", e.path("bridge.jsonl").to_str().unwrap(), "--rules", r.to_str().unwrap(), "--port-file", pf.to_str().unwrap()])
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let c = Guard(c);
    for _ in 0..600 { if std::fs::read_to_string(&pf).map(|s| !s.is_empty()).unwrap_or(false) { break; } std::thread::sleep(std::time::Duration::from_millis(50)); }
    let url = format!("http://127.0.0.1:{}", std::fs::read_to_string(&pf).unwrap().trim());
    (c, url)
}

#[test]
fn blurb() {
    let e = Env::new("");
    let o = e.run(&["blurb", "list"]);
    has(&o, "emotions: normal happy");
    has(&o, "states:   idle running");
    has(&e.run(&["blurb"]), "Blurb — HiveFlow's physical mascot");
    let o = e.run(&["blurb", "emotion"]);
    assert_eq!(o.rc, 1);
    assert!(o.stderr.contains("usage: hiveflow blurb emotion <name> [ms]"));
    assert_eq!(e.run(&["blurb", "state"]).rc, 1);
    assert_eq!(e.run(&["blurb", "send"]).rc, 1);

    // no bridge, no board
    let nob = [("HIVEFLOW_BLURB_URL", "http://127.0.0.1:1"), ("HF_BLURB_DEVS", "")];
    let o = e.run_with(&["blurb", "emotion", "happy"], &nob, None);
    assert_eq!(o.rc, 1);
    has(&o, "blurb: no bridge on http://127.0.0.1:1 and no board on USB");
    // status without bridge: like `curl | jq .` with no input → nothing, rc 0
    let o = e.run_with(&["blurb", "status"], &nob, None);
    assert_eq!((o.rc, o.stdout.as_str()), (0, ""));

    // no bridge, a (fake) board: one JSON line to the device
    let dev = e.path("ttyACM0");
    std::fs::write(&dev, "").unwrap();
    let o = e.run_with(&["blurb", "state", "thinking"], &[("HIVEFLOW_BLURB_URL", "http://127.0.0.1:1"), ("HF_BLURB_DEVS", dev.to_str().unwrap())], None);
    assert_eq!(o.rc, 0);
    assert_eq!(o.stdout.trim(), format!("{{\"ok\":true,\"via\":\"{}\"}}", dev.display()));
    assert_eq!(std::fs::read_to_string(&dev).unwrap(), "{\"t\":\"state\",\"v\":\"thinking\"}\n");

    // bridge up
    let (c, url) = bridge(&e, r#"[{"path": "/status", "body": {"bridge": true, "board": "ok"}}, {"path": "/send", "body": {"ok": true}}]"#);
    let o = e.run_with(&["blurb", "status"], &[("HIVEFLOW_BLURB_URL", &url)], None);
    assert_eq!(o.stdout, "{\n  \"bridge\": true,\n  \"board\": \"ok\"\n}\n");
    let o = e.run_with(&["blurb", "emotion", "happy"], &[("HIVEFLOW_BLURB_URL", &url)], None);
    assert_eq!(o.stdout.trim(), r#"{"ok": true}"#);
    let log = std::fs::read_to_string(e.path("bridge.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(last["path"], "/send");
    assert_eq!(last["body"], serde_json::json!({"t": "emotion", "v": "happy", "ms": 3000}));
    drop(c);
}

fn fake_bash(e: &Env) -> String {
    let p = e.path("fakebash");
    std::fs::write(&p, "#!/bin/bash\ncase \"$2\" in *BASH_VERSINFO*) printf '5|5.2.21(1)-release'; exit 0 ;; esac\nexec /bin/bash \"$@\"\n").unwrap();
    Command::new("chmod").arg("+x").arg(&p).status().unwrap();
    p.to_str().unwrap().to_string()
}

#[test]
fn swarm_engine_passthrough() {
    let e = Env::new("");
    // bash 3.2 (or none 4+): the same error as bash
    let old = e.path("oldbash");
    std::fs::write(&old, "#!/bin/bash\nprintf '3|3.2.57(1)-release'\n").unwrap();
    Command::new("chmod").arg("+x").arg(&old).status().unwrap();
    let root = e.path("root");
    std::fs::create_dir_all(&root).unwrap();
    let base = [("HIVEFLOW_ROOT", root.to_str().unwrap().to_string())];
    let mut envs: Vec<(&str, &str)> = base.iter().map(|(k, v)| (*k, v.as_str())).collect();
    envs.push(("HIVEFLOW_BASH", old.to_str().unwrap()));
    let o = e.run_with(&["swarm", "status"], &envs, None);
    assert_eq!(o.rc, 1);
    has(&o, "The swarm engine needs bash 4+ (you have 3.2.57(1)-release). On macOS: brew install bash");

    // bash 4+, no engine: download from the backend (GET /api/cli/engine) into the cache
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let mut files = serde_json::Map::new();
    for m in ["swarm_common", "swarm_role", "swarm_enroll", "swarm_daemon", "swarm_bootstrap", "swarm_wizard", "device_manager", "worktree_manager", "project_swarm", "swarm_manager", "agent_comm", "swarm_ralph", "prd_generator", "swarm_project_wizard", "swarm_dashboard", "cli_orchestrator", "swarm_team"] {
        files.insert(format!("engine/{m}.sh"), b64(": loaded\n").into());
    }
    files.insert("engine/swarm_router.sh".into(), b64("swarm_router() { echo \"ROUTER [$*] cfg=$CONFIG_DIR ralph=${HF_RALPH_SRC##*/}\"; return 3; }\n").into());
    files.insert("assets/ralph.sh".into(), b64("echo ralph\n").into());
    files.insert("../evil.sh".into(), b64("x").into());
    let rules = serde_json::json!([{"path": "^/api/cli/engine$", "body": {"version": "7", "files": files}}]);
    let (c, url) = bridge(&e, &rules.to_string());
    let fb = fake_bash(&e);
    let mut envs: Vec<(&str, &str)> = base.iter().map(|(k, v)| (*k, v.as_str())).collect();
    envs.push(("HIVEFLOW_BASH", &fb));
    envs.push(("HIVEFLOW_API_URL", &url));
    let o = e.run_with(&["swarm", "status"], &envs, None);
    assert_eq!(o.rc, 1);
    has(&o, "Swarm/Ralph modules are not bundled — downloading from your Hiveflow account...");
    has(&o, "Engine downloaded. Restart hiveflow");
    let req: serde_json::Value = serde_json::from_str(std::fs::read_to_string(e.path("bridge.jsonl")).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!(req["path"], "/api/cli/engine");
    assert_eq!(req["headers"]["authorization"], "Bearer hf_test");
    assert_eq!(std::fs::read_to_string(e.path("cfg/engine/.version")).unwrap(), "7\n");
    assert!(e.path("cfg/engine/engine/swarm_router.sh").is_file());
    assert!(!e.path("cfg/evil.sh").exists());
    {
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(e.path("cfg/engine/engine/swarm_router.sh")).unwrap().permissions().mode();
        assert_eq!(m & 0o077, 0, "chmod -R go-rwx");
    }
    drop(c);

    // now cached: passthrough to swarm_router with the args and the engine env
    let o = e.run_with(&["swarm", "team", "run", "Add a feature"], &envs, None);
    assert_eq!(o.rc, 3, "{}", o.all);
    has(&o, &format!("ROUTER [team run Add a feature] cfg={}/.config/coder-cli ralph=ralph.sh", e.path("home").display()));

    // a module that fails to load
    std::fs::remove_file(e.path("cfg/engine/engine/swarm_team.sh")).unwrap();
    let o = e.run_with(&["swarm", "status"], &envs, None);
    assert_eq!(o.rc, 1);
    has(&o, "The swarm engine did not load correctly at startup.");

    // not logged in: the download fails
    std::fs::remove_dir_all(e.path("cfg/engine")).unwrap();
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
    has(&e.run_with(&["swarm", "status"], &envs, None), "Could not download the engine");
}

/// Login por dispositivo cuando el backend rechaza el inicio: el 429 sale en el idioma del
/// CLI y cualquier otro error muestra el motivo que manda el backend (`message`).
#[test]
fn device_login_start_errors() {
    let e = Env::new("");
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
    let run = |rules: &str, lang: &str| {
        let (_g, url) = bridge(&e, rules);
        e.run_with(&[], &[("HIVEFLOW_API_URL", &url), ("HIVEFLOW_LANG", lang), ("HF_NO_BROWSER", "1")], Some("2\n"))
    };
    let o = run(r#"[{"method":"POST","path":"^/api/auth/cli/device/start","status":429,"body":{"error":"Too many device starts, retry in a minute","message":"Too many device starts, retry in a minute"}}]"#, "es");
    has(&o, "Demasiados intentos de login desde esta red. Espera un minuto y vuelve a intentar.");
    // 503: todo en el idioma del CLI, sin el texto en inglés del backend
    let o = run(r#"[{"method":"POST","path":"^/api/auth/cli/device/start","status":503,"body":{"error":"Device queue full, retry shortly","message":"Device queue full, retry shortly"}}]"#, "es");
    has(&o, "El servicio de login está ocupado. Vuelve a intentar en unos segundos.");
    assert!(!o.all.contains("Device queue full"), "{}", o.all);
    // otro código: el motivo del backend, sin doble punto aunque termine en "."
    let o = run(r#"[{"method":"POST","path":"^/api/auth/cli/device/start","status":400,"body":{"error":"Scope no válido: x.","message":"Scope no válido: x."}}]"#, "en");
    has(&o, "(HTTP 400 from ");
    has(&o, "): Scope no válido: x. Use option 1 (API token).");
    assert!(!o.all.contains(".."), "{}", o.all);
}

/// Con un 401 del backend (`{success:false, message}`), /ask y el agente muestran el
/// `message` en vez de "respuesta inesperada" / "unexpected stop_reason: unknown".
#[test]
fn hiveflow_llm_401_shows_backend_message() {
    let e = Env::new("");
    std::fs::write(e.path("cfg/config.json"), r#"{"auth":{"token":"hf_test"},"llm":{"provider":"hiveflow"}}"#).unwrap();
    let (_g, url) = bridge(&e, r#"[{"method":"POST","path":"^/api/cli/llm","status":401,"body":{"success":false,"messageKey":"middleware.invalidToken","message":"Token inválido o expirado"}}]"#);
    let envs = [("HIVEFLOW_API_URL", url.as_str()), ("HIVEFLOW_LANG", "es")];
    let o = e.run_with(&["agent", "hola"], &envs, None);
    has(&o, "Token inválido o expirado");
    assert!(!o.all.contains("stop_reason"), "{}", o.all);
    let o = e.run_with(&[], &envs, Some("/ask hola\n/exit\n"));
    has(&o, "ERROR: Token inválido o expirado");
    assert!(!o.all.contains("respuesta inesperada"), "{}", o.all);
}
