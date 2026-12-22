//! Port de lib/core/remote.sh — `/remote` y `hiveflow remote …`:
//!   · nodos que corren el pipeline de tickets (local o por SSH saliente)
//!   · Remote Control: refleja ESTA sesión del CLI en la web/app. El CLI se registra
//!     y hace long-poll saliente a un relay (`.remote.relay`: `local:<dir>` o
//!     `http:<url>`; con cuenta conectada, `http:{api}/api/rc`), ejecuta lo que pide
//!     la web en local y devuelve la respuesta (con adjuntos y progreso en vivo).
//!
//! [-] Diferencias de proceso (no de comportamiento): lo que bash corre en subshells
//! en segundo plano (`( _hf_rc_daemon ) &`, la tarea de la web, el runner de un nodo)
//! aquí son procesos hijos del mismo binario con subcomandos ocultos
//! (`remote __rc-daemon`, `remote __rc-exec`, `remote __run-node`); los envíos
//! "fire and forget" (`( _hf_rc_append … ) &`) son hilos que se esperan al salir.
use crate::core::{agent, auth, config, i18n::{is_es, t}, intake, metrics, repl, ui, update};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

const B: &str = ui::BOLD;
const R: &str = ui::RESET;

fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn env_or(k: &str, d: &str) -> String { let v = env(k); if v.is_empty() { d.to_string() } else { v } }
fn env_num(k: &str, d: i64) -> i64 { env(k).trim().parse().unwrap_or(d) }
fn tr2(en: &str, es: &str) -> String { t(en, es) }

// ── Segundo plano ─────────────────────────────────────────────

static BG: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// `( … ) &`: envío en segundo plano (se espera con `join_bg` antes de salir).
pub fn bg<F: FnOnce() + Send + 'static>(f: F) {
    let h = std::thread::spawn(f);
    BG.lock().unwrap().push(h);
}

/// Espera los envíos pendientes (bash los deja vivos tras salir; aquí morirían con el proceso).
pub fn join_bg() {
    let hs: Vec<_> = std::mem::take(&mut *BG.lock().unwrap());
    for h in hs { let _ = h.join(); }
}

/// `{ …; } > /dev/tty 2>/dev/null || true`
pub fn tty_write(s: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(crate::core::sys::TTY) {
        let _ = f.write_all(s.as_bytes());
        let _ = f.flush();
    }
}

/// `$HOSTNAME`: el del entorno, o el de la máquina (como lo fija bash).
pub fn hostname() -> String { crate::core::sys::hostname() }

fn user() -> String { crate::core::sys::user() }
fn pwd() -> String { crate::logical_cwd() }
fn now() -> i64 { chrono::Utc::now().timestamp() }

/// `jq -r` de un valor (vacío para null/false con `// empty`).
fn jr(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(o) => o.to_string(),
    }
}

fn parse(s: &str) -> Value { serde_json::from_str(s.trim()).unwrap_or(Value::Null) }

// ── Nodos ─────────────────────────────────────────────────────

/// hf_remote_nodes
pub fn nodes() -> Vec<Value> {
    config::get(".remote.nodes").and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// hf_runs_dir
pub fn runs_dir() -> PathBuf {
    let d = env("HF_RUNS_DIR");
    if d.is_empty() { config::dir().join("runs") } else { PathBuf::from(d) }
}

fn set_nodes(list: Vec<Value>) {
    let mut root = config::load();
    config::set_in(&mut root, ".remote.nodes", Value::Array(list));
    let _ = config::save(&root);
}

fn ssh_ok(target: &str, timeout: u32, remote_cmd: &str) -> bool {
    Command::new("ssh").args(["-o", &format!("ConnectTimeout={timeout}"), "-o", "BatchMode=yes", target, remote_cmd])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// hf_remote_add <nombre> [local|user@host] [repo-root]
pub fn remote_add(args: &[String]) -> i32 {
    let name = args.first().cloned().unwrap_or_default();
    let target = args.get(1).cloned().filter(|s| !s.is_empty()).unwrap_or_else(|| "local".into());
    let mut repo_root = args.get(2).cloned().unwrap_or_default();
    if name.is_empty() {
        ui::err(&t("Usage: /remote add <name> [local|user@host] [repo-root]", "Uso: /remote add <nombre> [local|user@host] [repo-root]"));
        return 1;
    }
    let ty;
    if target == "local" {
        ty = "local";
        if repo_root.is_empty() { repo_root = config::get_str(".tickets.repo_root"); }
    } else if target.contains('@') {
        ty = "ssh";
        ui::info(&tr2(&format!("Testing SSH to {target} ..."), &format!("Probando SSH a {target} ...")));
        if !ssh_ok(&target, 8, "command -v hiveflow >/dev/null") {
            ui::warn(&tr2(&format!("Could not confirm 'hiveflow' on {target} (installed? SSH key?). Registering anyway."), &format!("No se pudo confirmar 'hiveflow' en {target} (¿instalado? ¿clave SSH?). Se registra igual.")));
        } else {
            ui::ok(&tr2(&format!("{target} responds and has hiveflow"), &format!("{target} responde y tiene hiveflow")));
        }
    } else {
        ui::err(&t("Invalid target: use 'local' or 'user@host'", "Target inválido: usa 'local' o 'usuario@host'"));
        return 1;
    }
    let mut list: Vec<Value> = nodes().into_iter().filter(|n| jr(n.get("name")) != name).collect();
    list.push(json!({"name": name, "target": target, "type": ty, "repo_root": repo_root}));
    set_nodes(list);
    let repos = if repo_root.is_empty() { String::new() } else { format!(", repos: {repo_root}") };
    ui::ok(&tr2(&format!("Node '{name}' registered ({ty}{repos})"), &format!("Nodo '{name}' registrado ({ty}{repos})")));
    0
}

/// hf_remote_remove <nombre>
pub fn remote_remove(args: &[String]) -> i32 {
    let name = args.first().cloned().unwrap_or_default();
    if name.is_empty() { ui::err(&t("Usage: /remote remove <name>", "Uso: /remote remove <nombre>")); return 1; }
    let list: Vec<Value> = nodes().into_iter().filter(|n| jr(n.get("name")) != name).collect();
    set_nodes(list);
    ui::ok(&tr2(&format!("Node '{name}' removed"), &format!("Nodo '{name}' eliminado")));
    0
}

fn pad(s: &str, w: usize) -> String { crate::core::tickets::pad(s, w) }

/// hf_remote_list
pub fn remote_list() -> i32 {
    let ns = nodes();
    if ns.is_empty() {
        ui::warn(&t("No nodes. Register one: /remote add <name> [local|user@host]", "Sin nodos. Registra uno: /remote add <nombre> [local|user@host]"));
        ui::dim(&t("The 'local' node runs tickets on this very machine.", "El nodo 'local' corre los tickets en esta misma máquina."));
        return 0;
    }
    println!();
    println!("  {} {} {} {}", pad(&t("NODE", "NODO"), 14), pad(&t("TYPE", "TIPO"), 8), pad(&t("TARGET", "DESTINO"), 24), t("STATUS", "ESTADO"));
    for n in ns {
        let (name, ty, target) = (jr(n.get("name")), n.get("type").map(|v| jr(Some(v))).unwrap_or_else(|| "null".into()), n.get("target").map(|v| jr(Some(v))).unwrap_or_else(|| "null".into()));
        if name.is_empty() { continue; }
        let st = if ty == "local" { t("ready", "listo") } else if ssh_ok(&target, 5, "true") { t("reachable", "alcanzable") } else { t("unreachable", "sin conexión") };
        println!("  {} {} {} {st}", pad(&name, 14), pad(&ty, 8), pad(&target, 24));
    }
    println!();
    0
}

fn node_field(node: &str, f: &str) -> String {
    nodes().iter().find(|n| jr(n.get("name")) == node).map(|n| jr(n.get(f))).unwrap_or_default()
}

/// _hf_run_id: determinista (md5 de ticket+nodo).
pub fn run_id(ticket: &str, node: &str) -> String {
    format!("run-{}", &intake::md5_hex(format!("{ticket}{node}").as_bytes())[..10])
}

fn exe() -> PathBuf { std::env::current_exe().unwrap_or_else(|_| PathBuf::from("hiveflow")) }

/// Proceso hijo desacoplado del grupo de la terminal (Ctrl+C no lo mata), sin auto-update.
/// unix: líder de su propio grupo (`process_group(0)`); Windows: grupo nuevo, sin ventana.
fn detached(cmd: &mut Command) -> &mut Command {
    crate::core::sys::detach(cmd.env("HF_AUTO_UPDATED", "1"))
}

/// hf_remote_run <ticket> [nodo]
pub fn remote_run(args: &[String]) -> i32 {
    let ticket = args.first().cloned().unwrap_or_default();
    let mut node = args.get(1).cloned().unwrap_or_default();
    if ticket.is_empty() { ui::err(&t("Usage: /remote run <ticket-id> [node]", "Uso: /remote run <ticket-id> [nodo]")); return 1; }
    if node.is_empty() {
        node = nodes().first().map(|n| jr(n.get("name"))).unwrap_or_default();
        if node.is_empty() {
            // `hf_remote_add local local >/dev/null`
            let mut list: Vec<Value> = nodes().into_iter().filter(|n| jr(n.get("name")) != "local").collect();
            list.push(json!({"name": "local", "target": "local", "type": "local", "repo_root": config::get_str(".tickets.repo_root")}));
            set_nodes(list);
            node = "local".into();
        }
    }
    let ty = node_field(&node, "type");
    let target = node_field(&node, "target");
    if ty.is_empty() { ui::err(&tr2(&format!("Node '{node}' does not exist (/remote list)"), &format!("Nodo '{node}' no existe (/remote list)"))); return 1; }
    let id = run_id(&ticket, &node);
    let d = runs_dir();
    let _ = std::fs::create_dir_all(&d);
    let log = d.join(format!("{id}.log"));
    let meta = d.join(format!("{id}.json"));
    let _ = write_atomic(&meta, format!("{}\n", json!({"run_id": id, "ticket": ticket, "node": node, "type": ty, "status": "running"})));
    metrics::metric("remote_run_started", &ticket, &[("run_id", id.clone()), ("node", node.clone())]);
    ui::ok(&tr2(&format!("Run {id} → ticket {ticket} on node '{node}' ({ty})"), &format!("Run {id} → ticket {ticket} en nodo '{node}' ({ty})")));
    let mut c = Command::new(exe());
    c.args(["remote", "__run-node"]).arg(&meta).arg(&log).arg("--");
    if ty == "local" {
        // RUNNER local: el pipeline ya aísla en worktree; HF_RUN_ID viaja al entorno.
        c.arg(exe()).args(["tickets", "fix", &ticket]);
    } else {
        c.args(["ssh", "-o", "ConnectTimeout=10", &target, &format!("HF_RUN_ID='{id}' hiveflow tickets fix '{ticket}'")]);
    }
    c.env("HF_RUN_ID", &id).env("HIVEFLOW_ROOT", crate::resource_root()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let _ = detached(&mut c).spawn();
    if ty == "local" {
        ui::dim(&tr2(&format!("running in the background · /remote logs {id} · /remote status"), &format!("corriendo en segundo plano · /remote logs {id} · /remote status")));
    } else {
        ui::dim(&tr2(&format!("dispatched via SSH to {target} · /remote logs {id}"), &format!("despachado por SSH a {target} · /remote logs {id}")));
    }
    0
}

/// `remote __run-node <meta> <log> -- <cmd…>`: corre el run y luego _hf_run_finish.
fn run_node(args: &[String]) -> i32 {
    if args.len() < 4 { return 2; }
    let (meta, log) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]));
    let argv = &args[3..];
    let rc = match std::fs::File::create(&log) {
        Ok(f) => {
            let e = f.try_clone().ok();
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::from(f));
            if let Some(e) = e { c.stderr(Stdio::from(e)); }
            c.status().ok().and_then(|s| s.code()).unwrap_or(127)
        }
        Err(_) => 1,
    };
    run_finish(&meta, rc);
    0
}

/// _hf_run_finish <meta> <rc>
pub fn run_finish(meta: &Path, rc: i32) {
    let status = if rc != 0 { "failed" } else { "done" };
    let mut m = std::fs::read_to_string(meta).map(|s| parse(&s)).unwrap_or(Value::Null);
    if let Value::Object(o) = &mut m {
        o.insert("status".into(), json!(status));
        o.insert("exit".into(), json!(rc));
    }
    let _ = write_atomic(meta, format!("{}\n", serde_json::to_string_pretty(&m).unwrap_or_default()));
    let tid = jr(m.get("ticket"));
    metrics::metric("remote_run_finished", &tid, &[("run_id", jr(m.get("run_id"))), ("status", status.into())]);
}

/// hf_remote_status
pub fn remote_status() -> i32 {
    let d = runs_dir();
    if !d.is_dir() { ui::warn(&t("No runs yet", "Sin runs todavía")); return 0; }
    println!();
    println!("  {} {} {} {}", pad("RUN", 18), pad("TICKET", 24), pad(&t("NODE", "NODO"), 10), t("STATUS", "ESTADO"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&d).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "json").unwrap_or(false) && p.is_file()).collect()).unwrap_or_default();
    files.sort();
    let mut lines: Vec<String> = vec![];
    for f in files {
        let m = std::fs::read_to_string(&f).map(|s| parse(&s)).unwrap_or(Value::Null);
        let s = |k: &str| match m.get(k) { None | Some(Value::Null) => "null".to_string(), v => jr(v) };
        let exit = match m.get("exit") {
            Some(v) if !matches!(v, Value::Null | Value::Bool(false)) && *v != json!(0) => format!(" (exit {})", jr(Some(v))),
            _ => String::new(),
        };
        lines.push(format!("  {}\t{}\t{}\t{}{exit}", s("run_id"), s("ticket"), s("node"), s("status")));
    }
    lines.sort();
    for l in lines {
        let mut it = l.splitn(4, '\t');
        let (r, tk, n, st) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
        println!("  {} {} {} {st}", pad(r, 18), pad(tk, 24), pad(n, 10));
    }
    println!();
    ui::dim(&t("logs for a run: /remote logs <run-id>", "logs de un run: /remote logs <run-id>"));
    0
}

/// hf_remote_logs <run-id>
pub fn remote_logs(args: &[String]) -> i32 {
    let run = args.first().cloned().unwrap_or_default();
    if run.is_empty() { ui::err(&t("Usage: /remote logs <run-id>", "Uso: /remote logs <run-id>")); return 1; }
    let log = runs_dir().join(format!("{run}.log"));
    let Ok(b) = std::fs::read(&log) else {
        ui::err(&tr2(&format!("No log for {run}"), &format!("No hay log para {run}")));
        return 1;
    };
    let s = String::from_utf8_lossy(&b);
    let lines: Vec<&str> = s.split_inclusive('\n').collect();
    let from = lines.len().saturating_sub(40);
    print!("{}", lines[from..].concat());
    0
}

// ══ Remote Control ════════════════════════════════════════════

/// hf_remote_relay: el configurado o, con cuenta, `http:{api}/api/rc`.
pub fn relay() -> String {
    let r = config::get_str(".remote.relay");
    if r.is_empty() && auth::is_ok() {
        let api = auth::api_url();
        return format!("http:{}/api/rc", api.strip_suffix('/').unwrap_or(&api));
    }
    r
}

fn http_url() -> Option<String> { relay().strip_prefix("http:").map(String::from) }
fn local_dir() -> String { let r = relay(); r.strip_prefix("local:").unwrap_or(&r).to_string() }

/// HF_RC_SESSION_SEED: fijada una vez por proceso (y exportada a los hijos).
pub fn session_seed() -> String {
    let s = env("HF_RC_SESSION_SEED");
    if !s.is_empty() { return s; }
    let s = format!("{}-{}", std::process::id(), now());
    std::env::set_var("HF_RC_SESSION_SEED", &s);
    s
}

/// hf_remote_session <pwd>: cada arranque de hiveflow = una sesión nueva.
pub fn remote_session(p: &str) -> String {
    let seed = session_seed();
    format!("sess-{}", &intake::md5_hex(format!("{p}{}{}{seed}", user(), hostname()).as_bytes())[..10])
}

/// _hf_rc_state_dir: estado POR sesión (HF_RC_SID).
pub fn state_dir() -> PathBuf { config::dir().join("rc").join(env_or("HF_RC_SID", "default")) }

fn read_trim(p: &Path) -> String { std::fs::read_to_string(p).unwrap_or_default() }

fn pid_alive(pid: &str) -> bool {
    match pid.trim().parse::<u32>() {
        Ok(p) if p > 0 => crate::core::sys::pid_alive(p),
        _ => false,
    }
}

/// hf_rc_mirror_active
pub fn mirror_active() -> bool {
    let p = state_dir().join("daemon.pid");
    p.is_file() && pid_alive(&read_trim(&p))
}

/// Respuesta HTTP como la deja curl: cuerpo y código (`000` sin respuesta).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Http { pub body: String, pub code: String }

fn http(method: &str, url: &str, body: Option<&Value>, timeout: u64) -> Http {
    let c = crate::core::api::client(timeout);
    let mut rq = match method { "POST" => c.post(url), _ => c.get(url) };
    rq = crate::core::api::with_tz(rq.header("Authorization", format!("Bearer {}", auth::token())));
    if let Some(b) = body { rq = rq.header("Content-Type", "application/json").body(b.to_string()); }
    match rq.send() {
        Ok(r) => {
            let status = r.status().as_u16();
            let body = r.text().unwrap_or_default();
            crate::core::api::check_switch(status, &body);
            Http { body, code: format!("{status:03}") }
        }
        Err(_) => Http { body: String::new(), code: "000".into() },
    }
}

/// _hf_rc_split_status: separa "cuerpo\n<código>" (curl -w '\n%{http_code}').
pub fn split_status(raw: &str) -> (String, String) {
    let last = raw.rsplit('\n').next().unwrap_or(raw);
    let is3 = |s: &str| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit());
    if is3(last) && last != raw {
        (raw[..raw.len() - last.len() - 1].to_string(), last.to_string())
    } else if is3(raw) {
        (String::new(), raw.to_string())
    } else {
        (raw.to_string(), String::new())
    }
}

/// _hf_rc_note_status: el código de la última llamada viaja por archivo.
fn note_status(code: &str) {
    let d = state_dir();
    if d.is_dir() { let _ = write_atomic(d.join("last_status"), code); }
}
/// _hf_rc_last_status
pub fn last_status() -> String { read_trim(&state_dir().join("last_status")) }
/// _hf_rc_is_auth_rejection: 401/403 = credenciales rechazadas.
pub fn is_auth_rejection(code: &str) -> bool { code == "401" || code == "403" }

/// Estado que deja _hf_relay_register (HF_RC_*).
#[derive(Debug, Clone, Default)]
pub struct Reg { pub agent_err: String, pub conv_id: String, pub conv_title: String, pub conv_msgs: String, pub registered: bool, pub register_err: String }

static REG: Mutex<Option<Reg>> = Mutex::new(None);
pub fn reg() -> Reg { REG.lock().unwrap().clone().unwrap_or_default() }
fn set_reg(r: Reg) { *REG.lock().unwrap() = Some(r); }

/// Cuerpo de POST /register.
pub fn register_body(sid: &str, conv: &str, new: bool) -> Value {
    let mut o = Map::new();
    o.insert("session_id".into(), json!(sid));
    o.insert("operator".into(), json!(user()));
    o.insert("cwd".into(), json!(pwd()));
    o.insert("host".into(), json!(hostname()));
    if let Some(p) = permissions_arg() { o.insert("permissions".into(), p); }
    if !conv.is_empty() { o.insert("conversation_id".into(), json!(conv)); }
    let th = agent::repl_session();
    if !th.is_empty() { o.insert("thread_id".into(), json!(th)); }
    let ag = env("HF_RC_AGENT_ID");
    if !ag.is_empty() { o.insert("agent_id".into(), json!(ag)); }
    let rq = env("HF_RC_REQUEST_ID");
    if !rq.is_empty() { o.insert("request_id".into(), json!(rq)); }
    if new { o.insert("new_conversation".into(), json!(true)); }
    Value::Object(o)
}

/// _hf_relay_register <sid> [conversation_id] [new]
pub fn relay_register(sid: &str, conv: &str, new: bool) {
    let r = relay();
    if r.starts_with("local:") {
        let dir = PathBuf::from(local_dir());
        for s in ["sessions", "inbox", "outbox"] { let _ = std::fs::create_dir_all(dir.join(s)); }
        let v = json!({"session_id": sid, "operator": user(), "cwd": pwd(), "host": hostname(), "status": "connected", "last_seen": now()});
        let _ = write_atomic(dir.join("sessions").join(format!("{sid}.json")), format!("{v}\n"));
    } else if let Some(url) = r.strip_prefix("http:") {
        let resp = http("POST", &format!("{url}/register"), Some(&register_body(sid, conv, new)), 10).body;
        let v = parse(&resp);
        std::env::set_var("HF_RC_AGENT_NAME", jr(v.get("agent_name")));
        let msgs = match v.get("conversation_messages") { None | Some(Value::Null) | Some(Value::Bool(false)) => "0".to_string(), o => jr(o) };
        let mut reg = Reg {
            agent_err: jr(v.get("agent_error")),
            conv_id: jr(v.get("conversation_id")),
            conv_title: jr(v.get("conversation_title")),
            conv_msgs: if v.is_null() { String::new() } else { msgs },
            registered: !jr(v.get("session_id")).is_empty(),
            register_err: { let m = jr(v.get("message")); if m.is_empty() { jr(v.get("error")) } else { m } },
        };
        if resp.is_empty() { reg.register_err = t("no response from the relay", "el relay no respondió"); }
        set_reg(reg);
    }
}

/// _hf_relay_start_ack <requestId> <ok> [error]
pub fn relay_start_ack(rid: &str, ok: bool, err: &str) {
    if rid.is_empty() { return; }
    if let Some(url) = http_url() {
        let mut o = json!({"requestId": rid, "ok": ok});
        if !err.is_empty() { o["error"] = json!(err); }
        http("POST", &format!("{url}/start-ack"), Some(&o), 8);
    }
}

/// _hf_rc_resolve_agent <nombre|id>: GET /api/agents → HF_RC_AGENT_ID / HF_RC_AGENT_NAME.
pub fn resolve_agent(r: &str) -> bool {
    if r.is_empty() { return false; }
    let Some(url) = http_url() else { return false };
    let api = format!("{}/agents", url.strip_suffix("/rc").unwrap_or(&url));
    let v = parse(&http("GET", &api, None, 15).body);
    let lr = r.to_ascii_lowercase();
    let hit = v.get("data").and_then(Value::as_array).and_then(|a| a.iter().find(|x| {
        jr(x.get("_id")) == r && x.get("_id").map(|i| !i.is_null()).unwrap_or(false)
            || jr(x.get("name")).to_ascii_lowercase() == lr
    }).cloned());
    let Some(h) = hit else { return false };
    std::env::set_var("HF_RC_AGENT_ID", jr(h.get("_id")));
    std::env::set_var("HF_RC_AGENT_NAME", jr(h.get("name")));
    true
}

/// _hf_rc_auth_stop <sid> <código>: el backend rechazó las credenciales → parar.
fn auth_stop(sid: &str, code: &str) {
    let d = state_dir();
    let _ = write_atomic(d.join("stopped"), format!("auth_rejected:{code}"));
    let _ = std::fs::remove_file(d.join("daemon.pid"));
    println!("[rc {}] {}", crate::core::tickets::date_ft(), tr2(&format!("stopped: the backend rejected this terminal's credentials (HTTP {code})"), &format!("detenido: el backend rechazó las credenciales de esta terminal (HTTP {code})")));
    let _ = std::io::stdout().flush();
    tty_write(&format!("\n  \x1b[31m✗\x1b[0m {}\n  \x1b[2m{}\x1b[0m\n\n{}",
        tr2(&format!("Remote Control stopped: the backend rejected this terminal's credentials (HTTP {code})."), &format!("Remote Control se detuvo: el backend rechazó las credenciales de esta terminal (HTTP {code}).")),
        t("Your API key was revoked or expired. Run /login and then /remote control to reconnect.", "Tu API key fue revocada o caducó. Ejecuta /login y después /remote control para volver a conectar."),
        repl::prompt_label()));
    metrics::metric("rc_auth_stop", "", &[("session", sid.to_string()), ("code", code.to_string())]);
}

/// _hf_rc_update_due: servicio libre con versión nueva (solo HF_RC_RESTART_ON_UPDATE=1).
fn update_due(last: &mut i64) -> bool {
    if env("HF_RC_RESTART_ON_UPDATE") != "1" { return false; }
    let n = now();
    if *last == 0 { *last = n; return false; }
    if n - *last < env_num("HF_RC_UPDATE_CHECK_SECS", 1800) { return false; }
    *last = n;
    update::hf_auto_update_enabled() && update::hf_update_refresh() && update::hf_update_available().is_some()
}

/// _hf_rc_update_stop
fn update_stop() {
    let d = state_dir();
    let _ = write_atomic(d.join("stopped"), "update");
    let _ = std::fs::remove_file(d.join("daemon.pid"));
    println!("[rc {}] {}", crate::core::tickets::date_ft(), t("stopped to load a new version of the CLI", "detenido para cargar una versión nueva del CLI"));
    let _ = std::io::stdout().flush();
}

// ── Carpetas protegidas de macOS (TCC) ───────────────────────

pub const TCC_FOLDERS: [&str; 3] = ["desktop", "documents", "downloads"];

/// _hf_rc_tcc_enabled
pub fn tcc_enabled() -> bool { env("HF_RC_TCC_FORCE") == "1" || cfg!(target_os = "macos") }

/// _hf_rc_tcc_dir
pub fn tcc_dir(k: &str) -> String {
    let h = env_or("HF_RC_TCC_HOME", &env("HOME"));
    match k { "desktop" => format!("{h}/Desktop"), "documents" => format!("{h}/Documents"), "downloads" => format!("{h}/Downloads"), _ => String::new() }
}

/// _hf_rc_tcc_label
pub fn tcc_label(k: &str) -> String {
    match k { "desktop" => t("Desktop", "Escritorio"), "documents" => t("Documents", "Documentos"), "downloads" => t("Downloads", "Descargas"), _ => String::new() }
}

/// _hf_rc_probe_folder: ok | blocked (se queda esperando) | denied
pub fn probe_folder(dir: &str) -> &'static str {
    if !Path::new(dir).is_dir() { return "ok"; }
    let secs = env_num("HF_RC_TCC_PROBE_SECS", 3).max(0) as u64;
    let Ok(mut c) = Command::new("ls").arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return "denied" };
    let mut i = 0;
    loop {
        if let Ok(Some(st)) = c.try_wait() { return if st.success() { "ok" } else { "denied" }; }
        if i >= secs * 10 { break; }
        std::thread::sleep(Duration::from_millis(100));
        i += 1;
    }
    let _ = c.kill();
    let _ = c.wait();
    "blocked"
}

/// _hf_rc_probe_permissions: las tres en paralelo → <estado>/permissions.json
pub fn probe_permissions() {
    if !tcc_enabled() { return; }
    let sdir = state_dir();
    let _ = std::fs::create_dir_all(&sdir);
    let hs: Vec<_> = TCC_FOLDERS.iter().map(|k| { let d = tcc_dir(k); std::thread::spawn(move || probe_folder(&d)) }).collect();
    let r: Vec<&str> = hs.into_iter().map(|h| h.join().unwrap_or("ok")).collect();
    let v = json!({"desktop": r[0], "documents": r[1], "downloads": r[2]});
    let _ = write_atomic(sdir.join("permissions.json"), format!("{v}\n"));
}

/// _hf_rc_permissions_json
pub fn permissions_json() -> String { read_trim(&state_dir().join("permissions.json")).trim_end_matches('\n').to_string() }

/// _hf_rc_permissions_arg: el JSON (objeto) o None
pub fn permissions_arg() -> Option<Value> {
    let v = parse(&permissions_json());
    if v.is_object() { Some(v) } else { None }
}

/// _hf_rc_permissions_missing: claves sin acceso ("desktop documents")
pub fn permissions_missing() -> String {
    match parse(&permissions_json()) {
        Value::Object(o) => o.iter().filter(|(_, v)| v.as_str() != Some("ok")).map(|(k, _)| k.clone()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// _hf_rc_permissions_mark <clave>
pub fn permissions_mark(k: &str) {
    let f = state_dir().join("permissions.json");
    let mut v = if f.is_file() { parse(&read_trim(&f)) } else { json!({}) };
    if let Value::Object(o) = &mut v {
        o.insert(k.into(), json!("blocked"));
        let _ = write_atomic(&f, format!("{v}\n"));
    }
}

/// _hf_rc_tcc_app: a quién darle el permiso.
pub fn tcc_app() -> String {
    match env("TERM_PROGRAM").as_str() {
        "Apple_Terminal" => "Terminal".into(),
        "iTerm.app" => "iTerm".into(),
        "vscode" => "Visual Studio Code".into(),
        "" => "/bin/bash".into(),
        o => o.to_string(),
    }
}

/// _hf_rc_tcc_labels "desktop documents" → "Escritorio, Documentos"
pub fn tcc_labels(keys: &str) -> String { keys.split_whitespace().map(tcc_label).collect::<Vec<_>>().join(", ") }

/// _hf_rc_tcc_hint
pub fn tcc_hint(keys: &str) -> String {
    let labels = tcc_labels(keys);
    let h = hostname();
    let host = h.split('.').next().unwrap_or("");
    let app = tcc_app();
    tr2(&format!("⚠️ macOS blocked access to {labels} on {host}: the command was waiting for a permission prompt that can't be accepted remotely. To allow it, on that Mac: System Settings → Privacy & Security → Full Disk Access, add {app}, and restart the Remote Control."),
        &format!("⚠️ macOS bloqueó el acceso a {labels} en {host}: el comando se quedó esperando un permiso que no se puede aceptar a distancia. Para darlo, en esa Mac: Configuración del Sistema → Privacidad y seguridad → Acceso total al disco, agrega {app} y reinicia el Remote Control."))
}

/// _hf_rc_tcc_mentioned: carpetas sin acceso que la tarea menciona.
pub fn tcc_mentioned(text: &str) -> String {
    let low = text.to_lowercase();
    let mut hit: Vec<&str> = vec![];
    for k in permissions_missing().split_whitespace() {
        let words: &[&str] = match k { "desktop" => &["desktop", "escritorio"], "documents" => &["documents", "documentos"], "downloads" => &["downloads", "descargas"], _ => continue };
        if words.iter().any(|w| low.contains(w)) {
            hit.push(match k { "desktop" => "desktop", "documents" => "documents", _ => "downloads" });
        }
    }
    hit.join(" ")
}

/// _hf_rc_tcc_warn: aviso en la terminal al conectar.
pub fn tcc_warn() {
    let missing = permissions_missing();
    if missing.is_empty() { return; }
    let app = tcc_app();
    let labels = tcc_labels(&missing);
    ui::warn(&tr2(&format!("macOS is not letting HiveFlow read: {labels}. Requests that touch those folders will fail."), &format!("macOS no deja que HiveFlow lea: {labels}. Lo que pidan sobre esas carpetas va a fallar.")));
    ui::dim(&tr2(&format!("Allow it: System Settings → Privacy & Security → Full Disk Access → add {app}"), &format!("Para darlo: Configuración del Sistema → Privacidad y seguridad → Acceso total al disco → agrega {app}")));
    ui::dim(&t("open it: open \"x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles\"", "ábrelo: open \"x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles\""));
}

/// `[[dd-]hh:]mm:ss` → segundos
pub fn etime_secs(t: &str) -> i64 {
    let (d, rest) = match t.split_once('-') { Some((d, r)) => (d.parse::<i64>().unwrap_or(0), r), None => (0, t) };
    let a: Vec<i64> = rest.split(':').map(|x| x.parse().unwrap_or(0)).collect();
    let s = match a.len() { 3 => a[0] * 3600 + a[1] * 60 + a[2], 2 => a[0] * 60 + a[1], 1 => a[0], _ => 0 };
    d * 86400 + s
}

/// Descendientes de `root` a partir de la salida de `ps -A -o pid=,ppid=,etime=,command=`:
/// (pid, segundos, tiene_hijos, comando).
pub fn descendants_of(ps: &str, root: &str) -> Vec<(String, i64, bool, String)> {
    let mut parent = std::collections::HashMap::new();
    let mut kids: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let mut rows = vec![];
    for line in ps.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 { continue; }
        parent.insert(f[0].to_string(), f[1].to_string());
        *kids.entry(f[1].to_string()).or_insert(0) += 1;
        rows.push((f[0].to_string(), etime_secs(f[2]), f[3..].join(" ")));
    }
    let mut out = vec![];
    for (p, el, cmd) in rows {
        let mut q = parent.get(&p).cloned().unwrap_or_default();
        let mut hops = 0;
        while !q.is_empty() && q != root && q.parse::<i64>().unwrap_or(0) > 1 && hops < 50 {
            q = parent.get(&q).cloned().unwrap_or_default();
            hops += 1;
        }
        if q == root { out.push((p.clone(), el, kids.get(&p).copied().unwrap_or(0) > 0, cmd)); }
    }
    out
}

/// _hf_rc_tcc_watch <pid>: corta comandos hoja atorados sobre una carpeta sin acceso.
pub fn tcc_watch(root: u32) -> String {
    if !tcc_enabled() { return String::new(); }
    let wait = env_num("HF_RC_TCC_WAIT", 15);
    let ps = Command::new("ps").args(["-A", "-o", "pid=,ppid=,etime=,command="]).stderr(Stdio::null()).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let mut hit: Vec<String> = vec![];
    for (pid, el, has_kids, cmd) in descendants_of(&ps, &root.to_string()) {
        if !(el >= wait && !has_kids) { continue; }
        let first = cmd.split(' ').next().unwrap_or("");
        let base = first.rsplit('/').next().unwrap_or(first);
        if matches!(base, "claude" | "node" | "bash" | "zsh" | "sh" | "hiveflow" | "ruby" | "perl") || base.starts_with("python") { continue; }
        for k in TCC_FOLDERS {
            let dir = tcc_dir(k);
            let short = format!("~/{}", dir.rsplit('/').next().unwrap_or(""));
            if !(cmd.contains(&dir) || cmd.contains(&short)) { continue; }
            if probe_folder(&dir) == "ok" { continue; }
            if let Ok(p) = pid.parse::<u32>() { crate::core::sys::terminate(p); }
            permissions_mark(k);
            if !hit.iter().any(|h| h == k) { hit.push(k.to_string()); }
        }
    }
    hit.join(" ")
}

/// _hf_relay_heartbeat <sid>: renueva last_seen; ok:false → re-registrarse.
pub fn relay_heartbeat(sid: &str) {
    let r = relay();
    if r.starts_with("local:") {
        let f = PathBuf::from(local_dir()).join("sessions").join(format!("{sid}.json"));
        if !f.is_file() { return; }
        let mut v = parse(&read_trim(&f));
        if let Value::Object(o) = &mut v {
            o.insert("last_seen".into(), json!(now()));
            o.insert("status".into(), json!("connected"));
        }
        let _ = write_atomic(&f, format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default()));
    } else if let Some(url) = r.strip_prefix("http:") {
        let mut o = json!({"session_id": sid});
        if let Some(p) = permissions_arg() { o["permissions"] = p; }
        let h = http("POST", &format!("{url}/heartbeat"), Some(&o), 8);
        if h.code != "000" || !h.body.is_empty() { note_status(&h.code); }
        if is_auth_rejection(&h.code) { return; }
        // `.ok` tal cual: `false // empty` daría vacío.
        if parse(&h.body).get("ok") == Some(&Value::Bool(false)) {
            relay_register(sid, "", false);
            tty_write(&format!("  \x1b[2m{}\x1b[0m\n", t("relay restarted — session re-registered", "el relay se reinició — sesión re-registrada")));
        }
    }
}

/// _hf_relay_disconnect <sid>
pub fn relay_disconnect(sid: &str) {
    let r = relay();
    if r.starts_with("local:") {
        let f = PathBuf::from(local_dir()).join("sessions").join(format!("{sid}.json"));
        if !f.is_file() { return; }
        let mut v = parse(&read_trim(&f));
        if let Value::Object(o) = &mut v { o.insert("status".into(), json!("disconnected")); }
        let _ = write_atomic(&f, format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default()));
    } else if let Some(url) = r.strip_prefix("http:") {
        http("POST", &format!("{url}/disconnect"), Some(&json!({"session_id": sid})), 8);
    }
}

/// Mensaje pendiente del relay.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending { pub mid: String, pub kind: String, pub name: String, pub text: String }

impl Pending {
    /// `msg_id<TAB>origen<TAB>nombre<TAB>texto`
    pub fn line(&self) -> String { format!("{}\t{}\t{}\t{}", self.mid, self.kind, self.name, self.text) }
}

/// Interpreta la respuesta de /poll (None = nada que hacer o no es un mensaje).
pub fn parse_poll(body: &str) -> Option<Pending> {
    if body.is_empty() || body == "{}" { return None; }
    let v = parse(body);
    let mid = jr(v.get("msg_id"));
    let text = jr(v.get("text"));
    if mid.is_empty() || text.is_empty() { return None; }
    let kind = { let k = jr(v.pointer("/origin/kind")); if k == "agent" { "agent" } else { "web" } };
    let name: String = jr(v.pointer("/origin/name")).chars().filter(|c| *c != '\t' && *c != '\n').collect();
    Some(Pending { mid, kind: kind.into(), name, text: text.trim_end_matches('\n').to_string() })
}

/// _hf_relay_poll <sid>
pub fn relay_poll(sid: &str) -> Option<Pending> {
    let r = relay();
    if r.starts_with("local:") {
        let inbox = PathBuf::from(local_dir()).join("inbox");
        let mut names: Vec<String> = std::fs::read_dir(&inbox).ok()?.flatten().filter_map(|e| e.file_name().to_str().map(String::from)).collect();
        names.sort();
        let f = names.into_iter().next()?;
        let mid = f.strip_suffix(".json").unwrap_or(&f).to_string();
        let text = jr(parse(&read_trim(&inbox.join(&f))).get("text"));
        let _ = std::fs::remove_file(inbox.join(&f));
        return Some(Pending { mid, kind: "web".into(), name: String::new(), text: text.trim_end_matches('\n').to_string() });
    }
    let url = r.strip_prefix("http:")?;
    let h = http("GET", &format!("{url}/poll?session={sid}"), None, 35);
    if h.code != "000" || !h.body.is_empty() { note_status(&h.code); }
    parse_poll(&h.body)
}

/// _hf_rc_strip_send: las líneas `HF_SEND:` nunca viajan al backend.
pub fn strip_send(s: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^[[:space:]]*HF_SEND:").unwrap());
    let input = format!("{s}\n");
    let kept: Vec<&str> = input.split_terminator('\n').filter(|l| !re.is_match(l)).collect();
    kept.join("\n").trim_end_matches('\n').to_string()
}

fn files_or_empty(files: &str) -> Value {
    match serde_json::from_str::<Value>(files.trim()) { Ok(v) => v, Err(_) => json!([]) }
}

/// _hf_relay_respond <sid> <mid> <salida> [files]
pub fn relay_respond(sid: &str, mid: &str, output: &str, files: &str) {
    let output = strip_send(output);
    let f = files_or_empty(files);
    let r = relay();
    if r.starts_with("local:") {
        let v = json!({"msg_id": mid, "output": output, "files": f, "status": "done"});
        let _ = write_atomic(PathBuf::from(local_dir()).join("outbox").join(format!("{mid}.json")), format!("{v}\n"));
    } else if let Some(url) = r.strip_prefix("http:") {
        http("POST", &format!("{url}/respond"), Some(&json!({"session_id": sid, "msg_id": mid, "output": output, "files": f})), 30);
    }
}

/// _hf_relay_progress <mid> <texto>: avance en vivo de un prompt web.
pub fn relay_progress(mid: &str, chunk: &str) {
    let Some(url) = http_url() else { return };
    let chunk = strip_send(repl::strip_ansi_cr(chunk).trim_end_matches('\n'));
    if chunk.is_empty() { return; }
    let lines: Vec<&str> = chunk.split('\n').collect();
    http("POST", &format!("{url}/progress"), Some(&json!({"msg_id": mid, "lines": lines})), 8);
}

fn session_file_sid() -> String { read_trim(&state_dir().join("session")).trim_end_matches('\n').to_string() }

/// _hf_rc_activity <1|0>: la terminal trabaja un turno local (los visores pintan "pensando").
pub fn rc_activity(busy: bool) {
    if !mirror_active() { return; }
    let sid = session_file_sid();
    if sid.is_empty() { return; }
    if let Some(url) = http_url() {
        http("POST", &format!("{url}/activity"), Some(&json!({"session_id": sid, "busy": busy})), 6);
    }
}

// ── Adjuntos ──────────────────────────────────────────────────

pub const MEDIA_EXT: &str = "png|jpe?g|gif|webp|avif|svg|heic|pdf|mp4|mov|webm|m4v|mp3|wav|csv|xlsx?|docx?|pptx?|zip|json|md|txt|log";

/// _hf_rc_resolve_path: ruta absoluta, ~, o nombre suelto buscado en los sitios obvios.
pub fn resolve_path(p: &str) -> Option<String> {
    let mut p = p.to_string();
    for suf in [&[',', '.', ';', ':'][..], &[')'], &['"'], &['\'']] {
        if let Some(c) = p.chars().last() { if suf.contains(&c) { p.pop(); } }
    }
    let home = env("HOME");
    if let Some(r) = p.strip_prefix("~/") { p = format!("{home}/{r}"); }
    if p.starts_with('/') { return if Path::new(&p).is_file() { Some(p) } else { None }; }
    for d in [pwd(), format!("{home}/Desktop"), format!("{home}/Escritorio"), format!("{home}/Downloads"), format!("{home}/Documents"), home.clone()] {
        let c = format!("{d}/{p}");
        if Path::new(&c).is_file() { return Some(c); }
    }
    None
}

/// _hf_rc_upload_one <archivo>: sube y devuelve `{name,url,type,size}` (compacto) o None.
pub fn upload_one(f: &str) -> Option<String> {
    if !Path::new(f).is_file() { return None; }
    let url = http_url()?;
    let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    let max = env_num("HF_RC_UPLOAD_MAX_BYTES", 26214400).max(0) as u64;
    if size > max {
        let mb = size / 1048576;
        tty_write(&format!("  {}!{R} {}\n", ui::YELLOW, tr2(&format!("Too big to send ({mb} MB): {f}"), &format!("Muy grande para enviar ({mb} MB): {f}"))));
        return None;
    }
    let sid = session_file_sid();
    let form = reqwest::blocking::multipart::Form::new().text("session_id", sid).file("file", f).ok()?;
    let resp = crate::core::api::client(180).post(format!("{url}/upload"))
        .header("Authorization", format!("Bearer {}", auth::token())).multipart(form).send().ok()?.text().unwrap_or_default();
    let v = parse(&resp);
    if v.get("ok") == Some(&Value::Bool(true)) { v.get("file").map(|x| x.to_string()) } else { None }
}

fn mtime(p: &str) -> Option<i64> {
    std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Candidatos a adjunto de una salida (marcadores HF_SEND, o rutas de medios).
pub fn file_candidates(out: &str) -> (bool, Vec<String>) {
    use std::sync::OnceLock;
    static RES: OnceLock<(regex::Regex, regex::Regex, regex::Regex)> = OnceLock::new();
    let (mark, quoted, bare) = RES.get_or_init(|| (
        regex::Regex::new(r"^[[:space:]]*HF_SEND:[[:space:]]*").unwrap(),
        regex::Regex::new(&format!(r#"["'`][^"'`]+\.({MEDIA_EXT})["'`]"#)).unwrap(),
        regex::Regex::new(&format!(r"[~/]?[A-Za-z0-9._/-]+\.({MEDIA_EXT})")).unwrap(),
    ));
    let lines: Vec<&str> = out.split('\n').collect();
    let marked: Vec<String> = lines.iter().filter_map(|l| mark.find(l).map(|m| l[m.end()..].to_string())).collect();
    let marked_mode = lines.iter().any(|l| mark.is_match(l));
    if !marked.is_empty() && marked.iter().any(|m| !m.is_empty()) {
        return (marked_mode, marked);
    }
    let mut c = vec![];
    for l in &lines { for m in quoted.find_iter(l) { let s = m.as_str(); c.push(s[1..s.len() - 1].to_string()); } }
    for l in &lines { for m in bare.find_iter(l) { c.push(m.as_str().to_string()); } }
    (marked_mode, c)
}

/// _hf_rc_collect_files <salida> [epoch_inicio]: sube los archivos del turno → array JSON.
pub fn collect_files(out: &str, since: Option<i64>) -> String {
    let (marked_mode, cands) = file_candidates(out);
    if !marked_mode && since.is_none() { return "[]".into(); }
    let max = if marked_mode { env_num("HF_RC_MAX_FILES_MARKED", 30) } else { env_num("HF_RC_MAX_FILES", 3) } as usize;
    let mut items: Vec<Value> = vec![];
    let mut seen: Vec<String> = vec![];
    for cand in cands {
        if cand.is_empty() { continue; }
        if items.len() >= max { break; }
        let Some(res) = resolve_path(&cand) else { continue };
        if seen.contains(&res) { continue; }
        if !marked_mode {
            let since = since.unwrap_or(0);
            match mtime(&res) { Some(m) if m >= since - 1 => {}, _ => continue }
        }
        seen.push(res.clone());
        let Some(item) = upload_one(&res) else { continue };
        if item.is_empty() { continue; }
        if let Ok(v) = serde_json::from_str::<Value>(&item) { items.push(v); }
    }
    Value::Array(items).to_string()
}

/// _hf_rc_instructions <web|agent> [nombre]: skills + nota del marcador HF_SEND.
pub fn rc_instructions(origin: &str, name: &str) -> String {
    let mut s = String::new();
    let skills = agent::skills_prompt_block();
    if !skills.is_empty() { s.push_str(&skills); s.push_str("\n\n"); }
    if origin == "agent" {
        let who = if name.is_empty() { "agent" } else { name };
        s.push_str(&tr2(
            &format!("[Hiveflow Remote Control] You are answering the HiveFlow agent \"{who}\", an autonomous agent — NOT a person. It delegated this task to this computer and will read your output as a tool result. Do the task, then return RESULTS: what you did, findings, paths, errors — concise and factual, no greetings or questions. If a file is part of the result (image, video, PDF, document, report), print at the end one line per file, exactly: HF_SEND: /absolute/path. The bridge uploads it and hands it to the agent. Never claim a file was delivered without that line."),
            &format!("[Hiveflow Remote Control] Le respondes al agente de HiveFlow \"{who}\", un agente autónomo — NO una persona. Te delegó esta tarea y leerá tu salida como el resultado de una herramienta. Haz la tarea y devuelve RESULTADOS: qué hiciste, hallazgos, rutas, errores — conciso y factual, sin saludos ni preguntas. Si un archivo forma parte del resultado (imagen, video, PDF, documento, reporte), imprime al final una línea por archivo, exactamente así: HF_SEND: /ruta/absoluta. El puente lo sube y se lo entrega al agente. Nunca digas que entregaste un archivo sin esa línea."),
        ));
        return s;
    }
    s.push_str(&t(
        "[Hiveflow Remote Control] You are answering someone who is NOT at this terminal: they read you in a web chat and cannot see this screen. If the answer involves a file (image, video, PDF, document) — because they asked to see it, or you produced it — print at the end one line per file, exactly: HF_SEND: /absolute/path. The bridge uploads it and shows it in the chat. Never claim a file was shown without that line.",
        "[Hiveflow Remote Control] Le respondes a alguien que NO está en esta terminal: te lee en un chat web y no ve esta pantalla. Si la respuesta involucra un archivo (imagen, video, PDF, documento) — porque pidió verlo, o porque lo generaste — imprime al final una línea por archivo, exactamente así: HF_SEND: /ruta/absoluta. El puente lo sube y lo muestra en el chat. Nunca digas que mostraste un archivo sin esa línea.",
    ));
    // `printf '%s' "$(…)"`: sin saltos finales
    s.trim_end_matches('\n').to_string()
}

/// _hf_rc_prompt_with_files <tarea> [origen] [nombre]
pub fn prompt_with_files(task: &str, origin: &str, name: &str) -> String {
    format!("{task}\n\n{}", rc_instructions(if origin.is_empty() { "web" } else { origin }, if name.is_empty() { "agent" } else { name }))
}

/// hf_rc_send <ruta>: manda un archivo a la conversación de Genius.
pub fn rc_send(arg: &str) -> i32 {
    if arg.is_empty() { ui::err(&t("Usage: /send <path>  (image, video, PDF, document)", "Uso: /send <ruta>  (imagen, video, PDF, documento)")); return 1; }
    if !mirror_active() { ui::err(&t("Remote Control is not mirroring. Connect it with /remote control", "Remote Control no está reflejando. Conéctalo con /remote control")); return 1; }
    let Some(f) = resolve_path(arg) else { ui::err(&tr2(&format!("File not found: {arg}"), &format!("Archivo no encontrado: {arg}"))); return 1 };
    let base = Path::new(&f).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    ui::info(&tr2(&format!("Sending {base} ..."), &format!("Enviando {base} ...")));
    let item = upload_one(&f).unwrap_or_default();
    if item.is_empty() { ui::err(&t("Could not upload the file", "No se pudo subir el archivo")); return 1; }
    rc_append("assistant", &base, &format!("[{item}]"));
    ui::ok(&t("Sent — it now shows in the Genius conversation", "Enviado — ya se ve en la conversación de Genius"));
    0
}

/// _hf_rc_append <role> <contenido> [files]: añade un mensaje a la conversación del espejo.
pub fn rc_append(role: &str, content: &str, files: &str) {
    if !mirror_active() { return; }
    let files_s = if serde_json::from_str::<Value>(files.trim()).is_ok() { files.to_string() } else { "[]".into() };
    // Turno que pidió la web: la respuesta ya la guarda /respond (solo pasan adjuntos).
    if !env("HF_RUN_FROM_RC").is_empty() && files_s == "[]" { return; }
    let content = strip_send(content);
    if content.is_empty() && files_s == "[]" { return; }
    let sid = session_file_sid();
    if sid.is_empty() { return; }
    let Some(url) = http_url() else { return };
    let content = repl::strip_ansi_cr(&content).trim_end_matches('\n').to_string();
    let body = json!({"session_id": sid, "role": role, "content": content, "files": files_or_empty(&files_s)});
    let resp = http("POST", &format!("{url}/append"), Some(&body), 30).body;
    if parse(&resp).get("recreated") == Some(&Value::Bool(true)) {
        // Primero la historia completa, luego el mensaje que disparó el renacer.
        backfill(&sid);
        http("POST", &format!("{url}/append"), Some(&body), 30);
    }
}

/// _hf_rc_backfill <sid>: vuelca el historial LOCAL del hilo a la conversación de Genius.
pub fn backfill(sid: &str) {
    let th = agent::repl_session();
    if th.is_empty() { return; }
    let Ok(msgs) = crate::agent::sessions::load(&th) else { return };
    if msgs.trim().is_empty() || msgs.trim() == "[]" { return; }
    let Some(url) = http_url() else { return };
    let v = parse(&msgs);
    let re = regex::Regex::new(r"^\s*HF_SEND:").unwrap();
    for m in v.as_array().into_iter().flatten() {
        let role = jr(m.get("role"));
        if role != "user" && role != "assistant" { continue; }
        let c = repl::message_text(m);
        let c = c.split('\n').filter(|l| !re.is_match(l)).collect::<Vec<_>>().join("\n");
        if c.is_empty() { continue; }
        http("POST", &format!("{url}/append"), Some(&json!({"session_id": sid, "role": role, "content": c})), 10);
    }
}

/// hf_rc_attach_thread: /new o /resume con el espejo activo → la nube sigue al hilo.
pub fn attach_thread() {
    if !mirror_active() { return; }
    let sdir = state_dir();
    let sid = session_file_sid();
    if sid.is_empty() { return; }
    set_reg(Reg::default());
    relay_register(&sid, "", false);
    let r = reg();
    if !r.conv_id.is_empty() {
        let _ = write_atomic(sdir.join("conversation"), &r.conv_id);
        let title = if r.conv_title.is_empty() { "CLI".to_string() } else { r.conv_title.clone() };
        ui::dim(&tr2(&format!("cloud: Genius conversation {title} ({})", r.conv_id), &format!("nube: conversación de Genius {title} ({})", r.conv_id)));
        if (r.conv_msgs.is_empty() || r.conv_msgs == "0") && !agent::repl_session().is_empty() {
            let s = sid.clone();
            bg(move || backfill(&s));
        }
    }
}

/// hf_rc_stop: detiene el espejo de esta terminal. `quiet` = `>/dev/null 2>&1`.
pub fn rc_stop(quiet: bool) -> i32 {
    let sdir = state_dir();
    let p = sdir.join("daemon.pid");
    if p.is_file() {
        if let Ok(pid) = read_trim(&p).trim().parse::<u32>() {
            if pid > 0 {
                // unix: SIGTERM al daemon. Windows: taskkill /T /F (daemon y sus hijos).
                crate::core::sys::terminate(pid);
                // Esperar a que el daemon muera (máx. 3 s): si sigue vivo, un latido
                // en vuelo puede escribir "connected" después de la desconexión.
                for _ in 0..60 {
                    // Si es hijo nuestro (lanzado desde este REPL), lo cosechamos
                    // para que no quede zombie.
                    crate::core::sys::reap(pid);
                    if !crate::core::sys::pid_alive(pid) { break; }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        let sid = session_file_sid();
        if !sid.is_empty() {
            relay_disconnect(&sid);
            metrics::metric("rc_session_end", "", &[("session", sid)]);
        }
        let _ = std::fs::remove_file(&p);
        std::env::remove_var("HF_RC_SID");
        if !quiet { ui::ok(&t("Mirroring stopped — the web now sees this terminal as disconnected.", "Espejo detenido — la web ya ve esta terminal como desconectada.")); }
    } else if !quiet {
        ui::dim(&t("Remote Control is not mirroring.", "Remote Control no está reflejando."));
    }
    0
}

/// hf_remote_control [<conversation_id>|new] [--agent <nombre|id>]
pub fn remote_control(args: &[String]) -> i32 {
    let rl = relay();
    if rl.is_empty() {
        ui::err(&t("No relay available. Log in first (/login) or set one manually:", "Sin relay disponible. Haz login primero (/login) o configura uno a mano:"));
        ui::dim(&t("Local (desktop/testing):  /remote relay local:~/.config/hiveflow/relay", "Local (desktop/pruebas):  /remote relay local:~/.config/hiveflow/relay"));
        ui::dim(&t("Web:  /remote relay http:https://api.hiveflow.ai/api/rc", "Web:  /remote relay http:https://api.hiveflow.ai/api/rc"));
        return 1;
    }
    let sid = remote_session(&pwd());
    std::env::set_var("HF_RC_SID", &sid);
    let sdir = state_dir();
    let pidfile = sdir.join("daemon.pid");
    let thread = repl::thread_suffix(&agent::repl_session());
    if pidfile.is_file() && pid_alive(&read_trim(&pidfile)) {
        let conv = read_trim(&sdir.join("conversation"));
        ui::ok(&tr2(&format!("This terminal is already connected — thread {B}🧵 {thread}{R}"), &format!("Esta terminal ya está conectada — hilo {B}🧵 {thread}{R}")));
        if !conv.is_empty() { ui::dim(&tr2(&format!("conversation: {conv} — follow it in Genius"), &format!("conversación: {conv} — síguela en Genius"))); }
        ui::dim(&t("/new starts a new conversation (also in the web) · /remote stop disconnects", "/new abre otra conversación (también en la web) · /remote stop desconecta"));
        return 0;
    }
    let _ = std::fs::create_dir_all(&sdir);
    probe_permissions();
    agent::repl_session_ensure("");
    let (mut conv_arg, mut agent_ref) = (String::new(), String::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--agent" { i += 1; agent_ref = args.get(i).cloned().unwrap_or_default(); }
        else if let Some(r) = a.strip_prefix("--agent=") { agent_ref = r.to_string(); }
        else if conv_arg.is_empty() { conv_arg = a.clone(); }
        i += 1;
    }
    // Servicio: al reiniciarse retoma SU conversación.
    if conv_arg.is_empty() && env("HF_RC_RESTART_ON_UPDATE") == "1" {
        let c = read_trim(&sdir.join("conversation"));
        if !c.is_empty() { conv_arg = c; }
    }
    if !agent_ref.is_empty() && !resolve_agent(&agent_ref) {
        ui::err(&tr2(&format!("Agent not found: {agent_ref} (check the name in the Agents tab)"), &format!("No encontré el agente: {agent_ref} (revisa el nombre en la pestaña Agentes)")));
        return 1;
    }
    set_reg(Reg::default());
    if conv_arg == "new" { relay_register(&sid, "", true); } else { relay_register(&sid, &conv_arg, false); }
    let r = reg();
    if rl.starts_with("http:") && !r.registered {
        let rq = env("HF_RC_REQUEST_ID");
        let e = if r.register_err.is_empty() { "register_failed".to_string() } else { r.register_err.clone() };
        if !rq.is_empty() { relay_start_ack(&rq, false, &e); }
        let tag = auth::env_tag();
        let unk = if r.register_err.is_empty() { None } else { Some(r.register_err.clone()) };
        ui::err(&tr2(&format!("Could not connect to the relay ({tag}): {}", unk.clone().unwrap_or_else(|| "unknown error".into())), &format!("No se pudo conectar al relay ({tag}): {}", unk.unwrap_or_else(|| "error desconocido".into()))));
        ui::dim(&t("Your token may belong to ANOTHER environment. Check the statusline tag and run /login against this one.", "Tu token puede ser de OTRO ambiente. Mira la etiqueta de la statusline y haz /login contra este."));
        return 1;
    }
    let _ = write_atomic(sdir.join("session"), &sid);
    let _ = write_atomic(sdir.join("conversation"), &r.conv_id);
    let thread = repl::thread_suffix(&agent::repl_session());
    println!();
    ui::ok(&tr2(&format!("Remote Control active — thread {B}🧵 {thread}{R}"), &format!("Remote Control activo — hilo {B}🧵 {thread}{R}")));
    let an = env("HF_RC_AGENT_NAME");
    if !an.is_empty() && r.agent_err.is_empty() {
        ui::ok(&tr2(&format!("Connected to agent {B}🤖 {an}{R} — it can now delegate tasks to this computer"), &format!("Conectada al agente {B}🤖 {an}{R} — ya puede delegarle tareas a esta computadora")));
    } else if !env("HF_RC_AGENT_ID").is_empty() {
        let e = if r.agent_err.is_empty() { None } else { Some(r.agent_err.clone()) };
        ui::warn(&tr2(&format!("Could not link this session to the agent ({})", e.clone().unwrap_or_else(|| "unknown".into())), &format!("No se pudo vincular esta sesión al agente ({})", e.unwrap_or_else(|| "desconocido".into()))));
    }
    if rl.starts_with("local:") {
        let d = local_dir();
        ui::dim(&tr2(&format!("local relay: {d} — the desktop and the (local) web can now send it requests"), &format!("relay local: {d} — el desktop y la web (local) ya pueden pedirle cosas")));
    } else if rl.starts_with("http:") {
        if !r.conv_id.is_empty() {
            let title = if r.conv_title.is_empty() { "CLI".to_string() } else { r.conv_title.clone() };
            ui::dim(&tr2(&format!("conversation: {title} ({})", r.conv_id), &format!("conversación: {title} ({})", r.conv_id)));
            if (r.conv_msgs.is_empty() || r.conv_msgs == "0") && !agent::repl_session().is_empty() {
                ui::dim(&t("syncing this terminal's conversation history to the web…", "sincronizando el historial de esta terminal a la web…"));
                let s = sid.clone();
                bg(move || backfill(&s));
            }
            ui::dim(&tr2(&format!("follow it in Genius, or resume later: /remote control {} · new thread: /remote control new", r.conv_id), &format!("síguela en Genius, o retómala luego: /remote control {} · hilo nuevo: /remote control new", r.conv_id)));
        } else {
            ui::dim(&t("open it in the web/app; you'll see this session mirrored and can ask it anything", "ábrela en la web/app; verás esta sesión reflejada y podrás pedirle cualquier cosa"));
        }
    }
    tcc_warn();
    ui::dim(&t("keep using the CLI normally — web prompts will show up here · /remote stop to stop mirroring", "sigue usando el CLI normal — lo que pidan desde la web aparecerá aquí · /remote stop para detener"));
    println!();
    metrics::metric("rc_session_start", "", &[("session", sid.clone())]);
    spawn_daemon(&sid, &sdir);
    0
}

/// `( _hf_rc_daemon "$sid" ) </dev/null >> daemon.log 2>&1 & ; echo $! > daemon.pid`
fn spawn_daemon(sid: &str, sdir: &Path) {
    let log = std::fs::OpenOptions::new().create(true).append(true).open(sdir.join("daemon.log"));
    let mut c = Command::new(exe());
    c.args(["remote", "__rc-daemon", sid]).stdin(Stdio::null())
        .env("HF_RC_SID", sid).env("HF_RC_SESSION_SEED", session_seed()).env("HF_REPL_SESSION", agent::repl_session());
    match log {
        Ok(f) => { let e = f.try_clone().ok(); c.stdout(Stdio::from(f)); match e { Some(e) => { c.stderr(Stdio::from(e)); } None => { c.stderr(Stdio::null()); } } }
        Err(_) => { c.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    if let Ok(mut child) = detached(&mut c).spawn() {
        let _ = write_atomic(sdir.join("daemon.pid"), child.id().to_string());
        // Sin zombis mientras viva este proceso (bash recoge sus jobs).
        std::thread::spawn(move || { let _ = child.wait(); });
    }
}

// ── Daemon ────────────────────────────────────────────────────

/// `trap '_hf_relay_disconnect "$sid"; exit 0' INT TERM`
fn trap_disconnect(sid: &str) {
    let sid = sid.to_string();
    crate::core::sys::on_terminate(move || relay_disconnect(&sid));
}

fn count_newlines(p: &Path) -> usize { std::fs::read(p).map(|b| b.iter().filter(|&&c| c == b'\n').count()).unwrap_or(0) }

fn lines_range(p: &Path, from: usize, to: usize) -> String {
    let s = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    s.split('\n').skip(from - 1).take(to + 1 - from).collect::<Vec<_>>().join("\n").trim_end_matches('\n').to_string()
}

/// Corre en un proceso hijo lo que pidió la web, con la salida a `outf`.
// stderr va aparte: herramientas como `claude` escriben ahí avisos (sesión por vencer,
// deprecaciones) que no son la respuesta y aparecían pegados al chat de la web.
fn spawn_task(text: &str, kind: &str, name: &str, outf: &Path, errf: &Path) -> Option<std::process::Child> {
    let f = std::fs::File::create(outf).ok()?;
    let e = std::fs::File::create(errf).ok()?;
    let mut c = Command::new(exe());
    c.arg("remote").arg("__rc-exec");
    c.env("HIVEFLOW_NO_SPINNER", "1").env("HF_RUN_FROM_RC", "1").env("HF_AUTO_UPDATED", "1")
        .stdin(Stdio::null()).stdout(Stdio::from(f)).stderr(Stdio::from(e));
    if text.starts_with('/') {
        c.arg("slash").arg(text);
    } else {
        c.env("HF_RUN_INSTRUCTIONS", rc_instructions(kind, name)).arg("run").arg(text);
    }
    c.spawn().ok()
}

/// La respuesta es stdout. stderr solo entra si la tarea falló o no dijo nada:
/// así un error real (comando inexistente, credenciales) sigue llegando a la web.
fn reply_with_stderr(out: String, err: &str, ok: bool) -> String {
    if err.is_empty() || (ok && !out.trim().is_empty()) { return out; }
    if out.trim().is_empty() { err.to_string() } else { format!("{out}\n\n{err}") }
}

/// _hf_rc_daemon <sid>: latido + poll + ejecutar + responder.
fn daemon(sid: &str) -> i32 {
    let sdir = state_dir();
    let _ = std::fs::remove_file(sdir.join("stopped"));
    let _ = std::fs::remove_file(sdir.join("last_status"));
    trap_disconnect(sid);
    let auth_max = env_num("HF_RC_AUTH_FAIL_MAX", 3);
    let (mut beats, mut auth_fails, mut net_fails) = (0i64, 0i64, 0i64);
    let mut upd_last = 0i64;
    loop {
        beats += 1;
        if beats % 5 == 1 { relay_heartbeat(sid); }
        let pending = relay_poll(sid);
        let code = last_status();
        if is_auth_rejection(&code) {
            auth_fails += 1;
            if auth_fails >= auth_max { auth_stop(sid, &code); return 0; }
        } else {
            auth_fails = 0;
            let net = code == "000" || (code.len() == 3 && code.starts_with('5') && code.bytes().all(|b| b.is_ascii_digit()));
            if net { net_fails += 1; } else { net_fails = 0; }
        }
        if let Some(p) = pending {
            handle_pending(sid, &p);
        } else {
            if update_due(&mut upd_last) { update_stop(); return 0; }
            let rb = env_num("HF_RC_TCC_REPROBE_BEATS", 150).max(1);
            if beats % rb == 0 && !permissions_missing().is_empty() { probe_permissions(); }
            let mut wait = env_num("HF_RC_POLL", 2);
            if net_fails > 0 { wait *= net_fails + 1; if wait > 30 { wait = 30; } }
            std::thread::sleep(Duration::from_secs(wait.max(0) as u64));
        }
    }
}

/// Un prompt de la web (o de un agente): ejecutar con salida progresiva y responder.
fn handle_pending(sid: &str, p: &Pending) {
    if p.kind == "agent" {
        let who = if p.name.is_empty() { "agent" } else { &p.name };
        tty_write(&format!("\n  \x1b[38;5;213m🤖 {who} ❯\x1b[0m {}\n", ui::linkify(&p.text)));
    } else {
        tty_write(&format!("\n  \x1b[38;5;51m🌐 web ❯\x1b[0m {}\n", ui::linkify(&p.text)));
    }
    let tag = format!("hf-rc-{}-{}", std::process::id(), uuid::Uuid::new_v4());
    let outf = std::env::temp_dir().join(format!("{tag}.out"));
    let errf = std::env::temp_dir().join(format!("{tag}.err"));
    let mut ok = false;
    let turn_start = now();
    let mut sent = 0usize;
    let mut tcc_hit: Vec<String> = vec![];
    if let Some(mut child) = spawn_task(&p.text, &p.kind, &p.name, &outf, &errf) {
        let root = child.id();
        let mut ticks = 0u64;
        while matches!(child.try_wait(), Ok(None)) {
            ticks += 1;
            if ticks % 10 == 0 { relay_heartbeat(sid); }
            if ticks % 5 == 0 {
                let new = tcc_watch(root);
                if !new.is_empty() {
                    for k in new.split_whitespace() { if !tcc_hit.iter().any(|h| h == k) { tcc_hit.push(k.to_string()); } }
                    relay_progress(&p.mid, &tcc_hint(&new));
                    tty_write(&format!("  {}\n", tcc_hint(&new)));
                    relay_heartbeat(sid);
                }
            }
            let total = count_newlines(&outf);
            if total > sent {
                let new = lines_range(&outf, sent + 1, total);
                tty_write(&format!("{new}\n"));
                relay_progress(&p.mid, &new);
                sent = total;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        ok = child.wait().map(|s| s.success()).unwrap_or(false);
    }
    let total = count_newlines(&outf);
    if total > sent {
        let new = lines_range(&outf, sent + 1, total);
        tty_write(&format!("{new}\n"));
        relay_progress(&p.mid, &new);
    }
    let raw = std::fs::read(&outf).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let _ = std::fs::remove_file(&outf);
    let err_raw = std::fs::read(&errf).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let _ = std::fs::remove_file(&errf);
    let err = repl::strip_ansi_cr(&err_raw).trim().to_string();
    if !err.is_empty() { tty_write(&format!("{err}\n")); }
    let mut out = repl::strip_ansi_cr(&raw).trim_end_matches('\n').to_string();
    out = reply_with_stderr(out, &err, ok);
    let files = collect_files(&out, Some(turn_start));
    out = strip_send(&out);
    let mut hit = tcc_hit.join(" ");
    if hit.is_empty() && tcc_enabled() { hit = tcc_mentioned(&format!("{}\n{out}", p.text)); }
    if !hit.is_empty() {
        let h = tcc_hint(&hit);
        out = if out.is_empty() { format!("\n{h}") } else { format!("{out}\n\n{h}") };
    }
    if files != "[]" {
        let n = serde_json::from_str::<Value>(&files).ok().and_then(|v| v.as_array().map(|a| a.len())).unwrap_or(0);
        tty_write(&format!("  \x1b[38;5;51m📎\x1b[0m {}\n", tr2(&format!("sent {n} file(s) to the web"), &format!("enviado(s) {n} archivo(s) a la web"))));
    }
    relay_respond(sid, &p.mid, &out, &files);
    tty_write(&format!("  \x1b[32m✓\x1b[0m {}\n\n{}", t("answered to the web", "respondido a la web"), repl::prompt_label()));
    metrics::metric("rc_message", "", &[("session", sid.to_string())]);
}

/// `remote __rc-exec slash|run <texto>`: la tarea de la web en su propio proceso.
fn rc_exec(args: &[String]) -> i32 {
    let mode = args.first().cloned().unwrap_or_default();
    let text = args.get(1).cloned().unwrap_or_default();
    agent::set_repl_session(&env("HF_REPL_SESSION"));
    let rc = if mode == "slash" { repl::handle_slash(&text) } else { repl::run_request_inner(&text) };
    join_bg();
    rc
}

/// hf_remote_sessions: sesiones del operador (local: estado por antigüedad del latido).
pub fn remote_sessions() -> Value {
    let stale = env_num("HF_RC_STALE_SECS", 30);
    let r = relay();
    if r.starts_with("local:") {
        let dir = PathBuf::from(local_dir()).join("sessions");
        if !dir.is_dir() { return json!([]); }
        let n = now();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "json").unwrap_or(false) && p.is_file()).collect()).unwrap_or_default();
        files.sort();
        let mut out = vec![];
        for f in files {
            let mut v = parse(&read_trim(&f));
            let ls = v.get("last_seen").and_then(Value::as_i64).unwrap_or(0);
            let st = if jr(v.get("status")) == "disconnected" || n - ls > stale { "disconnected" } else { "connected" };
            if let Value::Object(o) = &mut v { o.insert("status".into(), json!(st)); }
            out.push(v);
        }
        return Value::Array(out);
    }
    if let Some(url) = r.strip_prefix("http:") {
        let h = http("GET", &format!("{url}/sessions"), None, 10);
        if h.code == "000" { return json!([]); }
        // cuerpo vacío: jq no recibe nada y no imprime (Null)
        return parse(&h.body);
    }
    json!([])
}

/// Líneas de `/remote sessions` (`jq -r '.[] | …'`). Err = jq falla (sale 5): p. ej.
/// un objeto de error del backend. [-] El backend responde `{sessions:[…]}`, que en
/// bash también hace fallar a jq; aquí esa forma se recorre como la lista.
pub fn sessions_lines(v: &Value) -> Result<Vec<String>, String> {
    let items: Vec<Value> = match v {
        Value::Null => return Ok(vec![]),
        Value::Object(o) => match o.get("sessions") {
            Some(Value::Array(a)) => a.clone(),
            _ => o.values().cloned().collect(),
        },
        Value::Array(a) => a.clone(),
        o => return Err(format!("jq: error (at <stdin>:0): Cannot iterate over {}", jq_type(o))),
    };
    let (c, d) = (t("connected", "conectada"), t("disconnected", "desconectada"));
    let mut out = vec![];
    for s in items {
        if !(s.is_object() || s.is_null()) {
            return Err(format!("jq: error (at <stdin>:0): Cannot index {} with string \"status\"", jq_type(&s)));
        }
        let on = jr(s.get("status")) == "connected";
        let host = { let h = jr(s.get("host")); if h.is_empty() { "?".into() } else { h } };
        let cwd = { let h = jr(s.get("cwd")); if h.is_empty() { "?".into() } else { h } };
        out.push(format!("  {} {}  {host}:{cwd}  {}", if on { "\u{25cf}" } else { "\u{25cb}" }, jr(s.get("session_id")), if on { &c } else { &d }));
    }
    Ok(out)
}

fn jq_type(v: &Value) -> &'static str {
    match v { Value::Null => "null", Value::Bool(_) => "boolean", Value::Number(_) => "number", Value::String(_) => "string", Value::Array(_) => "array", Value::Object(_) => "object" }
}

/// `hiveflow remote sessions`
fn sessions_cmd() -> i32 {
    match sessions_lines(&remote_sessions()) {
        Ok(ls) => { for l in ls { println!("{l}"); } 0 }
        Err(e) => { eprintln!("{e}"); 5 }
    }
}

fn help() {
    println!();
    if is_es() {
        println!("  🖥️  /remote — reflejar el CLI en web/app y correr tickets en nodos");
        println!();
        println!("  {B}Remote Control{R} (pedirle cualquier cosa al CLI desde web/app):");
        println!("    /remote relay <local:dir|http:url>  Dónde se refleja la sesión");
        println!("    /remote control                     Reflejar ESTA sesión y escuchar");
        println!("    /remote control --agent <nombre|id> Además, vincularla a un agente (usa esta computadora)");
        println!();
        println!("  {B}Nodos{R} (correr tickets en otra máquina):");
        println!("    /remote add <nombre> [local|user@host]  Registrar un nodo");
        println!("    /remote list                     Nodos y su estado");
        println!("    /remote run <ticket> [nodo]      Despachar un ticket a un nodo");
        println!("    /remote status · logs <run-id>   Runs en curso y sus logs");
        println!();
        ui::dim("Remote Control refleja tu sesión (solo saliente, autenticado como tú).");
    } else {
        println!("  🖥️  /remote — mirror the CLI in web/app and run tickets on nodes");
        println!();
        println!("  {B}Remote Control{R} (ask the CLI anything from web/app):");
        println!("    /remote relay <local:dir|http:url>  Where the session is mirrored");
        println!("    /remote control                     Mirror THIS session and listen");
        println!("    /remote control --agent <name|id>   Also link it to an agent (it can use this computer)");
        println!();
        println!("  {B}Nodes{R} (run tickets on another machine):");
        println!("    /remote add <name> [local|user@host]  Register a node");
        println!("    /remote list                     Nodes and their status");
        println!("    /remote run <ticket> [node]      Dispatch a ticket to a node");
        println!("    /remote status · logs <run-id>   Running runs and their logs");
        println!();
        ui::dim("Remote Control mirrors your session (outbound-only, authenticated as you).");
        ui::dim("See REMOTE.md for the relay contract the web implements.");
    }
    println!();
}

/// hf_remote_cmd: `hiveflow remote …` y `/remote …`.
pub fn cmd(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("help");
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    let rc = match sub {
        "add" => remote_add(&rest),
        "sessions" => sessions_cmd(),
        "remove" | "rm" => remote_remove(&rest),
        "list" | "ls" => remote_list(),
        "relay" => {
            match rest.first().filter(|s| !s.is_empty()) {
                None => ui::dim(&tr2(&format!("current relay: {}", relay()), &format!("relay actual: {}", relay()))),
                Some(r) => {
                    let mut root = config::load();
                    config::set_in(&mut root, ".remote.relay", json!(r));
                    let _ = config::save(&root);
                    ui::ok(&format!("Relay: {r}"));
                }
            }
            0
        }
        "control" | "serve" => remote_control(&rest),
        "stop" => rc_stop(false),
        "run" => remote_run(&rest),
        "status" => remote_status(),
        "logs" => remote_logs(&rest),
        "__rc-daemon" => { std::env::set_var("HF_RC_SID", rest.first().cloned().unwrap_or_default()); agent::set_repl_session(&env("HF_REPL_SESSION")); daemon(&rest.first().cloned().unwrap_or_default()) }
        "__rc-exec" => rc_exec(&rest),
        "__run-node" => run_node(&rest),
        _ => { help(); 0 }
    };
    join_bg();
    rc
}


/// Escritura atómica (temporal en la misma carpeta + rename), como el
/// `jq … > "$tmp" && mv "$tmp" "$f"` de bash: el daemon y la terminal leen y
/// escriben los mismos archivos de estado, y un lector nunca debe ver el
/// archivo truncado a medias (en Linux pasaba: la sesión salía como `?:?`).
fn write_atomic(path: impl AsRef<std::path::Path>, content: impl AsRef<[u8]>) -> std::io::Result<()> {
    let path = path.as_ref();
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut tmp, content.as_ref())?;
    tmp.persist(path).map(|_| ()).map_err(|e| e.error)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reply_ignores_stderr_warnings_when_the_task_answered() {
        let warn = "Warning: this sign-in can end at any time";
        assert_eq!(super::reply_with_stderr("tu escritorio".into(), warn, true), "tu escritorio");
        assert_eq!(super::reply_with_stderr("".into(), "claude: command not found", false), "claude: command not found");
        assert_eq!(super::reply_with_stderr("parcial".into(), "error: x", false), "parcial\n\nerror: x");
        assert_eq!(super::reply_with_stderr("".into(), warn, true), warn);
        assert_eq!(super::reply_with_stderr("ok".into(), "", false), "ok");
    }

    use super::*;

    #[test]
    fn split_status_cases() {
        assert_eq!(split_status("{\"a\":1}\n200"), ("{\"a\":1}".into(), "200".into()));
        assert_eq!(split_status("\n401"), ("".into(), "401".into()));
        assert_eq!(split_status("{\"a\":1}"), ("{\"a\":1}".into(), "".into()));
        assert_eq!(split_status("línea 1\nlínea 2\n500"), ("línea 1\nlínea 2".into(), "500".into()));
        assert_eq!(split_status(""), ("".into(), "".into()));
        assert_eq!(split_status("404"), ("".into(), "404".into()));
        assert!(is_auth_rejection("401") && is_auth_rejection("403"));
        assert!(!is_auth_rejection("500") && !is_auth_rejection("200") && !is_auth_rejection(""));
    }

    #[test]
    fn poll_parsing() {
        let p = parse_poll(r#"{"msg_id":"m1","text":"lista los archivos","origin":{"kind":"agent","agentId":"64a","name":"Cobranza"}}"#).unwrap();
        assert_eq!(p.line(), "m1\tagent\tCobranza\tlista los archivos");
        assert_eq!(parse_poll(r#"{"msg_id":"m2","text":"hola","origin":{"kind":"web"}}"#).unwrap().line(), "m2\tweb\t\thola");
        assert_eq!(parse_poll(r#"{"msg_id":"m3","text":"legacy"}"#).unwrap().line(), "m3\tweb\t\tlegacy");
        assert_eq!(parse_poll("{}"), None);
        assert_eq!(parse_poll(r#"{"error":"unauthorized"}"#), None);
        assert_eq!(parse_poll(""), None);
        assert_eq!(parse_poll(r#"{"msg_id":"m4","text":"x","origin":{"kind":"raro","name":"a\tb"}}"#).unwrap().line(), "m4\tweb\tab\tx");
    }

    #[test]
    fn strip_send_lines() {
        assert_eq!(strip_send("Listo, aquí está.\nHF_SEND: /Users/a/x.pdf\n  HF_SEND: /tmp/x.png"), "Listo, aquí está.");
        assert_eq!(strip_send("HF_SEND: /tmp/solo.png"), "");
        assert_eq!(strip_send("a\n\nb\n"), "a\n\nb");
    }

    #[test]
    fn etime_and_descendants() {
        assert_eq!(etime_secs("05"), 5);
        assert_eq!(etime_secs("01:05"), 65);
        assert_eq!(etime_secs("02:01:05"), 7265);
        assert_eq!(etime_secs("1-00:00:01"), 86401);
        let ps = "  10     1   10:00 /bin/bash root\n  20    10   00:30 cat   /x/Desktop/espera\n  30    10   00:30 bash -c sub\n  40    30   00:20 ls ~/Downloads\n  50     1   00:05 other\n";
        let d = descendants_of(ps, "10");
        assert_eq!(d.len(), 3);
        assert!(d.contains(&("20".into(), 30, false, "cat /x/Desktop/espera".into())));
        assert!(d.contains(&("30".into(), 30, true, "bash -c sub".into())));
        assert!(d.contains(&("40".into(), 20, false, "ls ~/Downloads".into())));
    }

    #[test]
    fn candidates() {
        let (m, c) = file_candidates("Listo\nHF_SEND: /a b/c.pdf\nHF_SEND: /x.png\n/otra/foto.png");
        assert!(m);
        assert_eq!(c, vec!["/a b/c.pdf", "/x.png"]);
        let (m, c) = file_candidates("mira \"mi foto.png\" y /tmp/a.mp4, más reporte.md");
        assert!(!m);
        assert_eq!(c, vec!["mi foto.png", "foto.png", "/tmp/a.mp4", "reporte.md"]);
        assert_eq!(collect_files("sin marcadores ni inicio /tmp/x.png", None), "[]");
    }

    #[test]
    fn sessions_both_shapes() {
        let arr = json!([{"session_id":"s1","host":"h","cwd":"/c","status":"connected"},{"session_id":"s2","status":"disconnected"}]);
        let l = sessions_lines(&arr).unwrap();
        assert_eq!(l, vec!["  \u{25cf} s1  h:/c  connected", "  \u{25cb} s2  ?:?  disconnected"]);
        assert_eq!(sessions_lines(&json!({"sessions": arr})).unwrap(), l);
        assert!(sessions_lines(&json!({})).unwrap().is_empty());
        assert!(sessions_lines(&json!({"error":"boom"})).is_err());
        assert!(sessions_lines(&Value::Null).unwrap().is_empty());
    }

    #[test]
    fn run_ids() {
        assert_eq!(run_id("T-1", "local"), format!("run-{}", &intake::md5_hex(b"T-1local")[..10]));
    }

    /// Entorno aislado para las pruebas de TCC (port de tests/test_rc_tcc_permissions.sh).
    #[cfg(unix)]
    struct TccEnv { _g: std::sync::MutexGuard<'static, ()>, dir: tempfile::TempDir, old: Vec<(String, Option<String>)> }
    #[cfg(unix)]
    impl TccEnv {
        fn new() -> TccEnv {
            let g = crate::agent::tool_calling::test_env_lock();
            let dir = tempfile::tempdir().unwrap();
            let keys = ["HF_CONFIG_DIR", "HF_LANG", "HIVEFLOW_LANG", "HF_RC_TCC_FORCE", "HF_RC_TCC_HOME", "HF_RC_TCC_PROBE_SECS", "HF_RC_TCC_WAIT", "HF_RC_SID", "HOSTNAME", "TERM_PROGRAM", "PATH"];
            let old = keys.iter().map(|k| (k.to_string(), std::env::var(k).ok())).collect();
            let h = dir.path().join("home");
            for d in ["Desktop", "Documents", "Downloads"] { std::fs::create_dir_all(h.join(d)).unwrap(); }
            std::fs::create_dir_all(dir.path().join("cfg")).unwrap();
            std::fs::write(dir.path().join("cfg/config.json"), r#"{"remote":{"relay":"http:http://127.0.0.1:1/api/rc"},"auth":{"token":"tok"}}"#).unwrap();
            // `ls` colgado sobre el Escritorio (como cuando macOS espera el permiso)
            let bin = dir.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let desk = h.join("Desktop");
            std::fs::write(bin.join("ls"), format!("#!/bin/sh\ncase \"$*\" in *'{}'*) sleep 30 ;; *) exec /bin/ls \"$@\" ;; esac\n", desk.display())).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(bin.join("ls"), std::fs::Permissions::from_mode(0o755)).unwrap();
            std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
            std::env::set_var("HF_CONFIG_DIR", dir.path().join("cfg"));
            std::env::set_var("HF_RC_TCC_FORCE", "1");
            std::env::set_var("HF_RC_TCC_HOME", &h);
            std::env::set_var("HF_RC_TCC_PROBE_SECS", "1");
            std::env::set_var("HF_RC_TCC_WAIT", "1");
            std::env::set_var("HF_RC_SID", "s-tcc");
            std::env::set_var("HOSTNAME", "mini.local");
            std::env::remove_var("TERM_PROGRAM");
            TccEnv { _g: g, dir, old }
        }
        fn home(&self) -> PathBuf { self.dir.path().join("home") }
    }
    #[cfg(unix)]
    impl Drop for TccEnv {
        fn drop(&mut self) {
            for (k, v) in &self.old { match v { Some(v) => std::env::set_var(k, v), None => std::env::remove_var(k) } }
        }
    }

    #[cfg(unix)]
    #[test]
    fn tcc_probe_permissions_hint_and_watch() {
        let e = TccEnv::new();
        let h = e.home();
        // prueba de acceso
        assert_eq!(probe_folder(&h.join("Downloads").to_string_lossy()), "ok");
        assert_eq!(probe_folder(&h.join("Desktop").to_string_lossy()), "blocked");
        let docs = h.join("Documents");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(0o000)).unwrap();
        if unsafe { libc::getuid() } != 0 { assert_eq!(probe_folder(&docs.to_string_lossy()), "denied"); }
        std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(probe_folder(&e.dir.path().join("nope").to_string_lossy()), "ok");

        // permisos de la sesión: las tres en paralelo
        let t0 = std::time::Instant::now();
        probe_permissions();
        assert!(t0.elapsed().as_secs() <= 3);
        assert_eq!(permissions_json(), r#"{"desktop":"blocked","documents":"ok","downloads":"ok"}"#);
        assert_eq!(permissions_missing(), "desktop");
        assert_eq!(permissions_arg().unwrap(), json!({"desktop":"blocked","documents":"ok","downloads":"ok"}));
        // viaja en register (el latido se prueba contra el relay falso en tests/shell_remote.rs)
        assert_eq!(register_body("s-tcc", "", false)["permissions"]["desktop"], "blocked");
        let _ = std::fs::remove_file(state_dir().join("permissions.json"));
        assert!(register_body("s-tcc", "", false).get("permissions").is_none());
        probe_permissions();

        // vigilante: corta el cat sobre el Escritorio, no el de Descargas
        let desk = h.join("Desktop/espera");
        let dl = h.join("Downloads/espera");
        for f in [&desk, &dl] { assert!(Command::new("mkfifo").arg(f).status().unwrap().success()); }
        let mut bgc = Command::new("sh").arg("-c").arg(format!("cat '{}' & cat '{}' & wait", desk.display(), dl.display())).spawn().unwrap();
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(tcc_watch(bgc.id()), "desktop");
        std::thread::sleep(Duration::from_millis(500));
        let alive = |p: &Path| Command::new("pgrep").arg("-f").arg(format!("cat {}", p.display())).stdout(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        assert!(!alive(&desk), "el cat del Escritorio ya no existe");
        assert!(alive(&dl), "el de Descargas (con acceso) sigue");
        assert_eq!(parse(&permissions_json())["desktop"], "blocked");
        std::env::set_var("HF_RC_TCC_WAIT", "999");
        assert_eq!(tcc_watch(bgc.id()), "");
        let _ = Command::new("pkill").arg("-P").arg(bgc.id().to_string()).status();
        let _ = bgc.kill(); let _ = bgc.wait();

        // ayuda
        let hint = tcc_hint("desktop documents");
        // El idioma es global del proceso (otras pruebas corren en paralelo): se
        // comprueba en inglés; el español sale del mismo `tr2` y lo cubre la paridad.
        for s in ["Desktop, Documents", "on mini:", "Full Disk Access", "add /bin/bash"] { assert!(hint.contains(s), "{s}: {hint}"); }
        std::env::set_var("TERM_PROGRAM", "Apple_Terminal");
        assert!(tcc_hint("desktop").contains("add Terminal"));
        std::env::remove_var("TERM_PROGRAM");

        // negado de inmediato: la tarea menciona la carpeta
        std::fs::write(state_dir().join("permissions.json"), "{\"desktop\":\"denied\",\"documents\":\"ok\",\"downloads\":\"denied\"}\n").unwrap();
        assert_eq!(tcc_mentioned("¿Qué hay en el Escritorio?"), "desktop");
        assert_eq!(tcc_mentioned("ls: /Users/x/Desktop: Operation not permitted"), "desktop");
        assert_eq!(tcc_mentioned("abre Documentos"), "");
        assert_eq!(tcc_mentioned("open Documents"), "");
        assert_eq!(tcc_mentioned("mueve de Descargas al escritorio"), "desktop downloads");
        assert_eq!(tcc_mentioned("corre los tests"), "");
        assert_eq!(tcc_labels("desktop downloads"), "Desktop, Downloads");
    }

    #[cfg(unix)]
    #[test]
    fn instructions_by_origin() {
        let _e = TccEnv::new();
        let p = prompt_with_files("haz X", "agent", "Cobranza");
        for s in ["HiveFlow agent \"Cobranza\"", "RESULTS", "HF_SEND: /absolute/path", "autonomous agent"] { assert!(p.contains(s), "{s}"); }
        assert!(p.starts_with("haz X\n\n"));
        assert!(prompt_with_files("haz X", "web", "").contains("web chat"));
    }

}
