//! Remote Control (lib/core/remote.sh) contra un relay HTTP falso en proceso.
//! Port de tests/test_remote_agent.sh, test_remote_auth_stop.sh,
//! test_remote_web_output.sh y test_rc_service_resume.sh: en bash se reemplaza `curl`
//! por una función; aquí el binario habla con un servidor local que registra cada
//! petición y responde según el caso. HOME, config y PATH son temporales; nunca se
//! toca ~/.config/hiveflow ni el backend real.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
struct Req { method: String, path: String, body: Value, raw: String }

type Handler = Box<dyn FnMut(&Req) -> (u16, String) + Send>;

struct Relay { url: String, log: Arc<Mutex<Vec<Req>>>, handler: Arc<Mutex<Handler>> }

impl Relay {
    fn new() -> Relay {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let log: Arc<Mutex<Vec<Req>>> = Arc::new(Mutex::new(vec![]));
        let handler: Arc<Mutex<Handler>> = Arc::new(Mutex::new(Box::new(|_| (200, "{}".into()))));
        let (lg, h) = (log.clone(), handler.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (lg, h) = (lg.clone(), h.clone());
                std::thread::spawn(move || serve(s, lg, h));
            }
        });
        Relay { url, log, handler }
    }
    fn on<F: FnMut(&Req) -> (u16, String) + Send + 'static>(&self, f: F) { *self.handler.lock().unwrap() = Box::new(f); }
    fn reqs(&self) -> Vec<Req> { self.log.lock().unwrap().clone() }
    fn count(&self, suffix: &str) -> usize { self.reqs().iter().filter(|r| r.path.split('?').next().unwrap_or("").ends_with(suffix)).count() }
    fn bodies(&self, suffix: &str) -> Vec<Value> {
        self.reqs().into_iter().filter(|r| r.path.split('?').next().unwrap_or("").ends_with(suffix)).map(|r| r.body).collect()
    }
    fn clear(&self) { self.log.lock().unwrap().clear(); }
}

fn serve(s: TcpStream, log: Arc<Mutex<Vec<Req>>>, h: Arc<Mutex<Handler>>) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 { return; }
    let mut it = line.split_whitespace();
    let (method, path) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
    let mut len = 0usize;
    loop {
        let mut hl = String::new();
        if r.read_line(&mut hl).unwrap_or(0) == 0 { break; }
        let t = hl.trim_end();
        if t.is_empty() { break; }
        if let Some((k, v)) = t.split_once(':') { if k.eq_ignore_ascii_case("content-length") { len = v.trim().parse().unwrap_or(0); } }
    }
    let mut b = vec![0u8; len];
    let _ = r.read_exact(&mut b);
    let raw = String::from_utf8_lossy(&b).to_string();
    let req = Req { method, path, body: serde_json::from_str(&raw).unwrap_or(Value::Null), raw };
    log.lock().unwrap().push(req.clone());
    let (code, body) = (h.lock().unwrap())(&req);
    let mut s = s;
    let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

struct Env { dir: tempfile::TempDir, relay: Relay, kids: Vec<Child> }

impl Drop for Env {
    fn drop(&mut self) {
        for c in &mut self.kids { let _ = c.kill(); let _ = c.wait(); }
        // daemons lanzados por `remote control`
        for p in glob_pids(&self.path("cfg/rc")) { unsafe { libc::kill(p, libc::SIGKILL); } }
    }
}

fn glob_pids(rc: &Path) -> Vec<i32> {
    std::fs::read_dir(rc).into_iter().flatten().flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("daemon.pid")).ok())
        .filter_map(|s| s.trim().parse().ok()).collect()
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        for d in ["home", "cfg", "bin", "work"] { std::fs::create_dir_all(dir.path().join(d)).unwrap(); }
        let relay = Relay::new();
        std::fs::write(dir.path().join("cfg/config.json"),
            json!({"remote": {"relay": format!("http:{}/api/rc", relay.url)}, "auth": {"token": "tok"}, "lang": "es"}).to_string()).unwrap();
        Env { dir, relay, kids: vec![] }
    }
    fn path(&self, p: &str) -> PathBuf { self.dir.path().join(p) }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hiveflow"));
        c.args(args).env_clear()
            .env("PATH", format!("{}:{}", self.path("bin").display(), std::env::var("PATH").unwrap_or_default()))
            .env("HOME", self.path("home")).env("PWD", self.path("work"))
            .env("HF_CONFIG_DIR", self.path("cfg")).env("HIVEFLOW_CONFIG_DIR", self.path("cfg"))
            .env("HIVEFLOW_API_URL", &self.relay.url)
            .env("HF_LINKS", "0").env("NO_COLOR", "1")
            .env("HIVEFLOW_NO_AUTO_UPDATE", "1").env("HIVEFLOW_NO_UPDATE_CHECK", "1")
            .env("USER", "tester").env("HOSTNAME", "mini.local").env("HF_RC_SESSION_SEED", "servicio-fijo")
            .env("HF_RC_TCC_HOME", self.path("home")).env("HF_RC_POLL", "1")
            .current_dir(self.path("work"));
        c
    }
    fn run(&self, args: &[&str], envs: &[(&str, &str)]) -> (i32, String) {
        let mut c = self.cmd(args);
        for (k, v) in envs { c.env(k, v); }
        let o = c.stdin(Stdio::null()).output().unwrap();
        let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        (o.status.code().unwrap_or(-1), regex::Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap().replace_all(&all, "").to_string())
    }
    /// `remote __rc-daemon <sid>`, como lo lanza `/remote control`.
    fn daemon(&mut self, sid: &str, envs: &[(&str, &str)]) -> usize {
        std::fs::create_dir_all(self.path(&format!("cfg/rc/{sid}"))).unwrap();
        std::fs::write(self.path(&format!("cfg/rc/{sid}/session")), sid).unwrap();
        let log = std::fs::File::create(self.path(&format!("cfg/rc/{sid}/daemon.log"))).unwrap();
        let mut c = self.cmd(&["remote", "__rc-daemon", sid]);
        c.env("HF_RC_SID", sid).env("HF_AUTO_UPDATED", "1");
        for (k, v) in envs { c.env(k, v); }
        let ch = c.stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap();
        std::fs::write(self.path(&format!("cfg/rc/{sid}/daemon.pid")), ch.id().to_string()).unwrap();
        self.kids.push(ch);
        self.kids.len() - 1
    }
    fn wait_exit(&mut self, k: usize, secs: u64) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(secs) {
            if let Ok(Some(_)) = self.kids[k].try_wait() { return true; }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
    fn alive(&mut self, k: usize) -> bool { matches!(self.kids[k].try_wait(), Ok(None)) }
    fn stop_all_daemons(&self) {
        for p in glob_pids(&self.path("cfg/rc")) { unsafe { libc::kill(p, libc::SIGTERM); } }
        for e in std::fs::read_dir(self.path("cfg/rc")).into_iter().flatten().flatten() { let _ = std::fs::remove_file(e.path().join("daemon.pid")); }
        std::thread::sleep(Duration::from_millis(300));
    }
    fn sid_dir(&self) -> PathBuf {
        std::fs::read_dir(self.path("cfg/rc")).unwrap().flatten().map(|e| e.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("sess-")).expect("sdir")
    }
    fn fake(&self, name: &str, script: &str) {
        let p = self.path(&format!("bin/{name}"));
        std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn wait_for<F: FnMut() -> bool>(secs: u64, mut f: F) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) { if f() { return true; } std::thread::sleep(Duration::from_millis(100)); }
    false
}

// ── test_remote_agent.sh ──────────────────────────────────────

#[test]
fn agent_link_and_start_ack() {
    let e = Env::new();
    e.relay.on(|r| match r.path.as_str() {
        "/api/agents" => (200, r#"{"success":true,"data":[{"_id":"64a","name":"Cobranza"},{"_id":"64b","name":"Otro"}]}"#.into()),
        "/api/rc/register" => (200, json!({"session_id":"x","agent_name":"Cobranza","conversation_id":"c1","conversation_title":"CLI","conversation_messages":2}).to_string()),
        _ => (200, "{}".into()),
    });
    // --agent <nombre>: resuelve por nombre (sin mayúsculas) y registra con agent_id
    let (rc, out) = e.run(&["remote", "control", "--agent", "cobranza"], &[("HF_RC_REQUEST_ID", "rq-9")]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("Conectada al agente 🤖 Cobranza"), "{out}");
    assert!(out.contains("Remote Control activo"), "{out}");
    assert_eq!(e.relay.count("/api/agents"), 1);
    let reg = e.relay.bodies("/register").pop().unwrap();
    assert_eq!(reg["agent_id"], "64a");
    assert_eq!(reg["request_id"], "rq-9");
    assert_eq!(reg["operator"], "tester");
    assert_eq!(reg["host"], "mini.local");
    assert!(reg["session_id"].as_str().unwrap().starts_with("sess-"));
    assert!(reg["thread_id"].as_str().is_some_and(|s| !s.is_empty()), "registra el hilo del REPL");
    assert_eq!(e.relay.count("/start-ack"), 0, "registro bueno: el backend confirma por su lado");
    let sdir = e.sid_dir();
    assert_eq!(std::fs::read_to_string(sdir.join("conversation")).unwrap(), "c1");
    assert!(sdir.join("daemon.pid").is_file());
    // ya conectada: no registra otra vez
    e.relay.clear();
    let (_, out) = e.run(&["remote", "control"], &[]);
    assert!(out.contains("Esta terminal ya está conectada"), "{out}");
    assert_eq!(e.relay.count("/register"), 0);
    // el daemon late y escucha
    assert!(wait_for(5, || e.relay.count("/poll") >= 1), "el daemon hace poll");
    e.stop_all_daemons();
    assert!(wait_for(5, || e.relay.count("/disconnect") >= 1), "al detenerse avisa disconnect");

    // agente desconocido: no registra
    let e2 = Env::new();
    e2.relay.on(|r| if r.path == "/api/agents" { (200, r#"{"data":[]}"#.into()) } else { (200, "{}".into()) });
    let (rc, out) = e2.run(&["remote", "control", "--agent", "Nadie"], &[]);
    assert_eq!(rc, 1);
    assert!(out.contains("No encontré el agente: Nadie"), "{out}");
    assert_eq!(e2.relay.count("/register"), 0);
}

#[test]
fn register_failure_acks_the_request() {
    let e = Env::new();
    e.relay.on(|r| if r.path.ends_with("/register") { (401, r#"{"message":"token inválido"}"#.into()) } else { (200, "{}".into()) });
    let (rc, out) = e.run(&["remote", "control"], &[("HF_RC_REQUEST_ID", "rq-1")]);
    assert_eq!(rc, 1);
    assert!(out.contains("No se pudo conectar al relay"), "{out}");
    assert!(out.contains("token inválido"), "{out}");
    let ack = e.relay.bodies("/start-ack");
    assert_eq!(ack, vec![json!({"requestId":"rq-1","ok":false,"error":"token inválido"})]);
    // sin HF_RC_REQUEST_ID no hay start-ack
    e.relay.clear();
    let (rc, _) = e.run(&["remote", "control"], &[]);
    assert_eq!(rc, 1);
    assert_eq!(e.relay.count("/start-ack"), 0);
    assert_eq!(e.relay.count("/register"), 1);
}

// ── test_rc_service_resume.sh ─────────────────────────────────

#[test]
fn service_resumes_its_conversation() {
    let e = Env::new();
    e.relay.on(|r| if r.path.ends_with("/register") { (200, r#"{"session_id":"x","conversation_id":"conv-nueva","conversation_messages":1}"#.into()) } else { (200, "{}".into()) });
    let (rc, _) = e.run(&["remote", "control"], &[]);
    assert_eq!(rc, 0);
    let sdir = e.sid_dir();
    let conv_pedida = |e: &Env| e.relay.bodies("/register").pop().unwrap().get("conversation_id").and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "ninguna".into());
    let reset = |with_conv: bool| {
        e.stop_all_daemons();
        if with_conv { std::fs::write(sdir.join("conversation"), "conv-de-antes").unwrap(); } else { let _ = std::fs::remove_file(sdir.join("conversation")); }
    };
    reset(true);
    e.run(&["remote", "control"], &[("HF_RC_RESTART_ON_UPDATE", "1")]);
    assert_eq!(conv_pedida(&e), "conv-de-antes", "servicio reiniciado: retoma su conversación");
    reset(true);
    e.run(&["remote", "control", "new"], &[("HF_RC_RESTART_ON_UPDATE", "1")]);
    assert_eq!(e.relay.bodies("/register").pop().unwrap()["new_conversation"], true, "servicio con 'new': abre otra");
    reset(true);
    e.run(&["remote", "control"], &[("HF_RC_RESTART_ON_UPDATE", "0")]);
    assert_eq!(conv_pedida(&e), "ninguna", "REPL: no fuerza la guardada");
    reset(false);
    e.run(&["remote", "control"], &[("HF_RC_RESTART_ON_UPDATE", "1")]);
    assert_eq!(conv_pedida(&e), "ninguna", "sin conversación guardada: el backend decide");
    assert_eq!(std::fs::read_to_string(sdir.join("conversation")).unwrap(), "conv-nueva");
    e.stop_all_daemons();
}

// ── test_remote_auth_stop.sh ──────────────────────────────────

fn codes(e: &Env, seq: Vec<u16>, then: u16) {
    let mut i = 0usize;
    e.relay.on(move |r| {
        if r.path.starts_with("/api/rc/poll") || r.path.ends_with("/heartbeat") {
            if r.path.ends_with("/heartbeat") { return (if i < seq.len() { seq[i] } else { then }, r#"{"ok":true}"#.into()); }
            let c = if i < seq.len() { seq[i] } else { then };
            i += 1;
            return (c, if c == 200 { "{}".into() } else { r#"{"error":"x"}"#.into() });
        }
        (200, "{}".into())
    });
}

#[test]
fn auth_rejection_stops_the_daemon() {
    let mut e = Env::new();
    codes(&e, vec![], 401);
    let k = e.daemon("sess-a", &[]);
    assert!(e.wait_exit(k, 12), "termina por sí mismo en pocos segundos");
    let sd = e.path("cfg/rc/sess-a");
    assert_eq!(std::fs::read_to_string(sd.join("stopped")).unwrap(), "auth_rejected:401");
    assert!(!sd.join("daemon.pid").exists(), "borra su pid");
    assert!(std::fs::read_to_string(sd.join("daemon.log")).unwrap().contains("rechazó las credenciales de esta terminal (HTTP 401)"));
    assert!(std::fs::read_to_string(e.path("cfg/metrics.jsonl")).unwrap().contains("rc_auth_stop"));
    assert_eq!(e.relay.count("/poll"), 3, "umbral por defecto: 3 rechazos seguidos");

    // 403 (permisos / lista de IPs): también
    let mut e = Env::new();
    codes(&e, vec![], 403);
    let k = e.daemon("sess-b", &[]);
    assert!(e.wait_exit(k, 12));
    assert_eq!(std::fs::read_to_string(e.path("cfg/rc/sess-b/stopped")).unwrap(), "auth_rejected:403");

    // HF_RC_AUTH_FAIL_MAX=1
    let mut e = Env::new();
    codes(&e, vec![], 401);
    let k = e.daemon("sess-c", &[("HF_RC_AUTH_FAIL_MAX", "1")]);
    assert!(e.wait_exit(k, 8));
    assert_eq!(e.relay.count("/poll"), 1);
}

#[test]
fn transient_failures_keep_it_alive() {
    // un rechazo aislado no lo detiene
    let mut e = Env::new();
    codes(&e, vec![401, 401, 200], 200);
    let k = e.daemon("sess-d", &[]);
    std::thread::sleep(Duration::from_secs(4));
    assert!(e.alive(k), "sigue vivo tras 401, 401, 200…");
    assert!(e.relay.count("/poll") >= 3, "y sigue preguntando");
    assert!(!e.path("cfg/rc/sess-d/stopped").exists());

    // backend caído (500): no se detiene y espera más (backoff)
    let mut e5 = Env::new();
    codes(&e5, vec![], 500);
    let k5 = e5.daemon("sess-e", &[]);
    std::thread::sleep(Duration::from_secs(7));
    assert!(e5.alive(k5), "sigue vivo con 500");
    let n = e5.relay.count("/poll");
    assert!(n <= 4, "pregunta menos que una vez por segundo: {n} en 7 s");

    // sin red: tampoco se detiene
    let mut en = Env::new();
    std::fs::write(en.path("cfg/config.json"), r#"{"remote":{"relay":"http:http://127.0.0.1:9/api/rc"},"auth":{"token":"tok"}}"#).unwrap();
    let kn = en.daemon("sess-f", &[]);
    std::thread::sleep(Duration::from_secs(3));
    assert!(en.alive(kn), "sigue vivo sin red");
}

// ── test_remote_web_output.sh ─────────────────────────────────

fn web_message(e: &Env, text: &'static str) {
    let mut sent = false;
    e.relay.on(move |r| {
        if r.path.starts_with("/api/rc/poll") {
            if !sent { sent = true; return (200, json!({"msg_id":"m1","text":text,"origin":{"kind":"web"}}).to_string()); }
            return (200, "{}".into());
        }
        if r.path.ends_with("/upload") { return (200, r#"{"ok":true,"file":{"name":"foto.png","url":"https://f/x","type":"image/png","size":4}}"#.into()); }
        (200, "{}".into())
    });
}

#[test]
fn web_prompt_runs_and_responds() {
    let mut e = Env::new();
    let img = e.path("work/foto.png");
    std::fs::write(&img, "png!").unwrap();
    let prompt_log = e.path("prompt.log");
    e.fake("claude", &format!("printf '%s' \"$*\" > '{}'\necho 'En el escritorio hay 3 archivos.'\necho 'HF_SEND: {}'", prompt_log.display(), img.display()));
    web_message(&e, "que hay en el escritorio?");
    e.daemon("sess-w", &[("HF_RC_TCC_FORCE", "0")]);
    assert!(wait_for(30, || e.relay.count("/respond") >= 1), "responde a la web");
    let resp = e.relay.bodies("/respond").pop().unwrap();
    assert_eq!(resp["msg_id"], "m1");
    assert_eq!(resp["session_id"], "sess-w");
    let out = resp["output"].as_str().unwrap();
    assert_eq!(out.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>(), vec!["En el escritorio hay 3 archivos."], "la web recibe solo la respuesta del motor: {out}");
    for no in ["Router", "HF_SEND", "[Hiveflow Remote Control]", "exit 0", "/dev/tty"] { assert!(!out.contains(no), "{no} en {out}"); }
    assert_eq!(resp["files"][0]["name"], "foto.png", "sube el archivo marcado");
    assert_eq!(e.relay.count("/upload"), 1);
    let prompt = std::fs::read_to_string(&prompt_log).unwrap();
    assert!(prompt.contains("que hay en el escritorio?"), "el motor recibe la pregunta");
    assert!(prompt.contains("HF_SEND: /ruta/absoluta"), "el motor recibe la nota de Remote Control");
    // progreso en vivo, nunca con la línea HF_SEND
    let prog = e.relay.bodies("/progress");
    assert!(!prog.is_empty());
    assert!(!prog.iter().any(|p| p.to_string().contains("HF_SEND")));
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(e.relay.count("/append"), 0, "la respuesta no se manda también por /append");
}

#[test]
fn web_prompt_engine_failure_and_slash() {
    let mut e = Env::new();
    e.fake("claude", "echo 'Failed to authenticate'\nexit 1");
    web_message(&e, "que hay en el escritorio?");
    e.daemon("sess-x", &[("HF_RC_TCC_FORCE", "0")]);
    assert!(wait_for(30, || e.relay.count("/respond") >= 1));
    let out = e.relay.bodies("/respond").pop().unwrap()["output"].as_str().unwrap().to_string();
    assert!(out.contains("Failed to authenticate"), "llega el error del motor: {out}");
    assert!(out.contains("código 1"), "llega el código de salida: {out}");

    // un slash desde la web corre en el CLI y su salida vuelve
    let mut e = Env::new();
    web_message(&e, "/remote relay");
    e.daemon("sess-y", &[("HF_RC_TCC_FORCE", "0")]);
    assert!(wait_for(30, || e.relay.count("/respond") >= 1));
    let out = e.relay.bodies("/respond").pop().unwrap()["output"].as_str().unwrap().to_string();
    assert!(out.contains("relay actual: http:"), "{out}");
    assert_eq!(e.relay.count("/append"), 0);
}

#[test]
fn heartbeat_reregisters_and_carries_permissions() {
    let e = Env::new();
    let sd = e.path("cfg/rc/sess-h");
    std::fs::create_dir_all(&sd).unwrap();
    std::fs::write(sd.join("permissions.json"), "{\"desktop\":\"blocked\",\"documents\":\"ok\",\"downloads\":\"ok\"}\n").unwrap();
    e.relay.on(|r| if r.path.ends_with("/heartbeat") { (200, r#"{"ok":false}"#.into()) } else { (200, r#"{"session_id":"sess-h"}"#.into()) });
    // el daemon late al arrancar; un ok:false del relay obliga a re-registrarse
    let mut e = e;
    let k = e.daemon("sess-h", &[("HF_RC_TCC_FORCE", "0")]);
    assert!(wait_for(5, || e.relay.count("/register") >= 1));
    let hb = e.relay.bodies("/heartbeat");
    assert_eq!(hb[0]["permissions"]["desktop"], "blocked", "el latido lleva permissions");
    assert_eq!(e.relay.bodies("/register")[0]["permissions"]["desktop"], "blocked", "register también");
    assert!(e.alive(k));
    // `remote stop` con el sid de la sesión: SIGTERM + disconnect
    let (rc, out) = e.run(&["remote", "stop"], &[("HF_RC_SID", "sess-h")]);
    assert_eq!(rc, 0);
    assert!(out.contains("Espejo detenido"), "{out}");
    assert!(e.wait_exit(k, 5));
    assert!(e.relay.count("/disconnect") >= 1);
    assert!(e.relay.reqs().iter().all(|r| r.raw.is_empty() || r.body.is_object()), "cuerpos JSON");
}

#[test]
fn local_turn_is_mirrored_with_append() {
    // turno tecleado en la terminal con el espejo activo: sí se manda /append (sin HF_SEND)
    let e = Env::new();
    e.fake("claude", "echo 'Hecho.'\necho 'HF_SEND: /no/existe.png'");
    let sd = e.path("cfg/rc/sess-m");
    std::fs::create_dir_all(&sd).unwrap();
    std::fs::write(sd.join("session"), "sess-m").unwrap();
    // un "daemon" vivo: al salir, el REPL lo detiene (hf_rc_stop) y avisa disconnect
    let mut fake_daemon = Command::new("sleep").arg("60").spawn().unwrap();
    std::fs::write(sd.join("daemon.pid"), fake_daemon.id().to_string()).unwrap();
    let mut c = e.cmd(&[]);
    c.env("HF_RC_SID", "sess-m").env("HF_RC_TCC_FORCE", "0");
    let mut ch = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    ch.stdin.take().unwrap().write_all("arregla el login\n".as_bytes()).unwrap();
    let o = ch.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let st = fake_daemon.wait().unwrap();
    assert!(!st.success(), "el REPL detiene el espejo al salir");
    assert!(!sd.join("daemon.pid").exists());
    assert_eq!(e.relay.count("/disconnect"), 1);
    let ap = e.relay.bodies("/append");
    assert!(ap.iter().any(|b| b["role"] == "user" && b["content"] == "arregla el login"), "{ap:?}");
    let asst: Vec<_> = ap.iter().filter(|b| b["role"] == "assistant").collect();
    assert_eq!(asst.len(), 1, "{ap:?}");
    assert!(asst[0]["content"].as_str().unwrap().contains("Hecho."));
    assert!(!asst[0].to_string().contains("HF_SEND"));
    assert!(e.relay.reqs().iter().filter(|r| r.path.ends_with("/append")).all(|r| r.method == "POST"));
    let act = e.relay.bodies("/activity");
    // sin TTY no hay spinner: bash solo manda el busy=1 en esa rama; al terminar, busy=0
    assert_eq!(act, vec![json!({"session_id":"sess-m","busy":false})]);
}

#[test]
fn local_relay_inbox_to_outbox() {
    let mut e = Env::new();
    let rel = e.path("relay");
    std::fs::write(e.path("cfg/config.json"), json!({"remote":{"relay": format!("local:{}", rel.display())},"lang":"es"}).to_string()).unwrap();
    for d in ["sessions", "inbox", "outbox"] { std::fs::create_dir_all(rel.join(d)).unwrap(); }
    std::fs::write(rel.join("sessions/sess-l.json"), r#"{"session_id":"sess-l","status":"connected","last_seen":1}"#).unwrap();
    std::fs::write(rel.join("inbox/m1.json"), r#"{"text":"/remote relay"}"#).unwrap();
    let k = e.daemon("sess-l", &[("HF_RC_TCC_FORCE", "0")]);
    let out = rel.join("outbox/m1.json");
    assert!(wait_for(30, || out.is_file()), "responde en outbox/");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(v["msg_id"], "m1");
    assert_eq!(v["status"], "done");
    assert_eq!(v["files"], json!([]));
    assert!(v["output"].as_str().unwrap().contains("relay actual: local:"), "{v}");
    assert!(!rel.join("inbox/m1.json").exists(), "consume el mensaje");
    // el latido renueva last_seen
    let s: Value = serde_json::from_str(&std::fs::read_to_string(rel.join("sessions/sess-l.json")).unwrap()).unwrap();
    assert!(s["last_seen"].as_i64().unwrap() > 1);
    // SIGTERM → disconnected
    unsafe { libc::kill(e.kids[k].id() as i32, libc::SIGTERM); }
    assert!(e.wait_exit(k, 5));
    let s: Value = serde_json::from_str(&std::fs::read_to_string(rel.join("sessions/sess-l.json")).unwrap()).unwrap();
    assert_eq!(s["status"], "disconnected");
}
