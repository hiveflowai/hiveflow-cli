//! Port de tests/test_workers_attachments.sh al binario Rust: workers con
//! adjuntos (descarga, 403 → refresh-url, multipart con ETags, abort), motor
//! claude (falso), pasada completa, /worker set|import|show|cron y el daemon.
//! Todo local: API con HF_API_STUB (script que registra y responde), servidor
//! HTTP en un hilo para las URLs de S3, `claude` y `crontab` falsos en el PATH,
//! HOME y config en carpetas temporales.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    brand: PathBuf,
    port: u16,
    s3: Arc<Mutex<Vec<(String, Vec<u8>)>>>,
}

fn write_exec(p: &Path, body: &str) {
    std::fs::write(p, body).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Servidor HTTP mínimo: GET /ok/<n> → "VIDEO-<n>", /expired/* → 403,
/// PUT /p<n> → 200 + ETag "etag-<n>", PUT /fail* → 500.
fn serve(s3: Arc<Mutex<Vec<(String, Vec<u8>)>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for st in l.incoming().flatten() {
            let s3 = s3.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(st.try_clone().unwrap());
                let mut first = String::new();
                if r.read_line(&mut first).is_err() { return; }
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 { break; }
                    if h == "\r\n" { break; }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                let mut parts = first.split_whitespace();
                let (m, p) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
                if m == "GET" { s3.lock().unwrap().push((format!("GET:{p}"), vec![])); }
                let (code, extra, payload): (u16, String, Vec<u8>) = match (m.as_str(), p.as_str()) {
                    ("GET", x) if x.starts_with("/ok/") => (200, String::new(), format!("VIDEO-{}", &x[4..]).into_bytes()),
                    ("GET", x) if x.starts_with("/expired/") => (403, String::new(), b"expired".to_vec()),
                    ("PUT", x) if x.starts_with("/p") => {
                        s3.lock().unwrap().push((x[2..].to_string(), body));
                        (200, format!("ETag: \"etag-{}\"\r\n", &x[2..]), vec![])
                    }
                    _ => (500, String::new(), b"fail".to_vec()),
                };
                let mut w = st;
                let _ = write!(w, "HTTP/1.1 {code} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", payload.len());
                let _ = w.write_all(&payload);
            });
        }
    });
    port
}

fn setup() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    for d in ["home", "cfg", "bin", "marca"] { std::fs::create_dir_all(root.join(d)).unwrap(); }
    let brand = root.join("marca");
    let s3 = Arc::new(Mutex::new(Vec::new()));
    let port = serve(s3.clone());
    let cfg = json!({"tickets": {"api_url": "http://127.0.0.1:9"}, "workers": {
        "editor": {"board_id": "b1", "chat_id": "", "every": 5, "playbook": "Edita el reel", "parallel": false,
                   "engine": "claude", "cwd": brand, "download_attachments": true,
                   "permissions": {"allow": ["Read", "Grep", "Glob", "Edit", "Write"], "approved_at": "2026-12-14T00:00:00Z", "auto": false},
                   "columns": {"trigger": "To Do", "working": "In Progress", "review": "QA", "human": "Human in the loop", "error": "Error Auto"}},
        "clasico": {"board_id": "b1", "chat_id": "", "every": 5, "playbook": "Califica el lead", "parallel": false,
                    "permissions": {"allow": ["Read", "Grep", "Glob", "Edit", "Write"], "approved_at": "2026-12-14T00:00:00Z", "auto": false},
                    "columns": {"trigger": "To Do", "working": "In Progress", "review": "QA", "human": "Human in the loop", "error": "Error Auto"}}}});
    std::fs::write(root.join("cfg/config.json"), serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    // API falsa: registra "METHOD PATH BODY" y responde por ruta
    write_exec(&root.join("bin/api_stub"), r#"#!/bin/bash
printf '%s %s %s\n' "$1" "$2" "${3:-}" >> "$T/api.log"
case "$1 $2" in
  "GET /app-instances/b1") cat "$T/board.json" ;;
  "PATCH /app-instances/b1/data") echo '{"ok":true}' ;;
  "POST /files/refresh-url") echo "{\"success\":true,\"url\":\"http://127.0.0.1:$FPORT/ok/refirmado.bin\"}" ;;
  "POST /files/multipart/init")
    pre=p; [ -f "$T/init_fail" ] && pre=fail
    echo "{\"uploadId\":\"U1\",\"key\":\"user-data/u1/kanban/1-x.mp4\",\"partSize\":10,\"parts\":[{\"partNumber\":2,\"url\":\"http://127.0.0.1:$FPORT/${pre}2\"},{\"partNumber\":1,\"url\":\"http://127.0.0.1:$FPORT/${pre}1\"},{\"partNumber\":3,\"url\":\"http://127.0.0.1:$FPORT/${pre}3\"}]}" ;;
  "POST /files/multipart/complete") echo '{"success":true,"data":{"id":"f-1","name":"edit.mp4","key":"user-data/u1/kanban/1-x.mp4","url":"https://s3/get/1-x.mp4?sig=1","mimeType":"video/mp4","size":25}}' ;;
  "POST /files/multipart/abort") echo '{"success":true}' ;;
  *) echo '{}' ;;
esac
"#);
    write_exec(&root.join("bin/claude"), r#"#!/bin/bash
pwd -P > "$T/claude.pwd"
for a in "$@"; do printf '%s\n' "$a"; done > "$T/claude.args"
o="$PWD/.hiveflow/cards/c1/out"
printf '0123456789abcdefghijKLMNO' > "$o/edit.mp4"
echo "Listo."
echo "HF_ATTACH: $o/edit.mp4"
echo "HF_ATTACH: /etc/passwd"
echo "RESULT: done | reel editado"
"#);
    write_exec(&root.join("bin/crontab"), r#"#!/bin/bash
if [ "${1:-}" = "-l" ]; then cat "$T/crontab" 2>/dev/null; exit 0; fi
cat > "$T/crontab.tmp" && mv "$T/crontab.tmp" "$T/crontab"
"#);
    let env = Env { _tmp: tmp, root, brand, port, s3 };
    env.board(json!([]));
    env
}

impl Env {
    fn board(&self, files: Value) {
        let b = json!({"_id": "b1", "name": "Hiveflow Content", "data": {"columns": ["To Do", "In Progress", "QA", "Human in the loop"],
            "cards": [{"id": "c1", "title": "Reel de prueba", "description": "edita", "column": "To Do", "files": files, "comments": []}]}});
        std::fs::write(self.root.join("board.json"), b.to_string()).unwrap();
    }
    fn url(&self, p: &str) -> String { format!("http://127.0.0.1:{}{p}", self.port) }
    fn run(&self, args: &[&str]) -> (i32, String) {
        let path = format!("{}:{}", self.root.join("bin").display(), std::env::var("PATH").unwrap_or_default());
        let o = Command::new(env!("CARGO_BIN_EXE_hiveflow"))
            .args(args)
            .current_dir(self.root.join("home"))
            .env("HOME", self.root.join("home"))
            .env("HF_CONFIG_DIR", self.root.join("cfg"))
            .env("HIVEFLOW_CONFIG_DIR", self.root.join("cfg"))
            .env("HF_CONFIG_FILE", self.root.join("cfg/config.json"))
            .env("HIVEFLOW_API_URL", "http://127.0.0.1:9")
            .env("HF_API_STUB", self.root.join("bin/api_stub"))
            .env("HIVEFLOW_LANG", "es")
            .env("HIVEFLOW_NO_UPDATE", "1")
            .env("NO_COLOR", "1")
            .env("PATH", path)
            .env("T", &self.root)
            .env("FPORT", self.port.to_string())
            .output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
    }
    fn api_log(&self) -> String { std::fs::read_to_string(self.root.join("api.log")).unwrap_or_default() }
    fn cfg(&self) -> Value { serde_json::from_str(&std::fs::read_to_string(self.root.join("cfg/config.json")).unwrap()).unwrap() }
    fn crontab(&self) -> String { std::fs::read_to_string(self.root.join("crontab")).unwrap_or_default() }
    fn updates(&self) -> Vec<Value> {
        self.api_log().lines().filter(|x| x.contains("\"op\":\"updateCard\""))
            .map(|line| serde_json::from_str(&line[line.find('{').unwrap_or(0)..]).unwrap_or(Value::Null)).collect()
    }
    fn update_with(&self, needle: &str) -> Value {
        self.updates().into_iter().find(|u| u.to_string().contains(needle)).unwrap_or(Value::Null)
    }
}

#[test]
fn full_pass_with_attachments() {
    let e = setup();
    e.board(json!([
        {"name": "crudo.mp4", "url": e.url("/ok/crudo.mp4"), "size": 15},
        {"name": "viejo.mov", "url": e.url("/expired/viejo.mov"), "key": "user-data/u1/kanban/viejo.mov"},
        {"name": "../../malo.wav", "url": e.url("/ok/malo.wav")},
        {"name": "perdido.mp4", "url": e.url("/expired/perdido.mp4")}
    ]));
    let (rc, out) = e.run(&["worker", "run", "editor"]);
    assert_eq!(rc, 0, "{out}");
    let raw = e.brand.join(".hiveflow/cards/c1/raw");
    // descargas
    assert_eq!(std::fs::read_to_string(raw.join("crudo.mp4")).unwrap(), "VIDEO-crudo.mp4", "baja el adjunto con su URL");
    assert!(raw.join("viejo.mov").is_file(), "403 + key → refresh-url y reintento");
    assert!(e.api_log().contains("POST /files/refresh-url {\"key\":\"user-data/u1/kanban/viejo.mov\"}"));
    assert!(raw.join("malo.wav").is_file() && !e.root.join("malo.wav").exists(), "el nombre no escapa de raw/");
    // el log de descargas va en la salida capturada del agente (como `out=$(…)` en bash), no a stdout
    assert!(!raw.join("perdido.mp4").exists(), "403 sin key → sin archivo");
    assert!(std::fs::read_dir(&raw).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().ends_with(".part")), "sin .part");
    // motor claude
    assert_eq!(std::fs::read_to_string(e.root.join("claude.pwd")).unwrap().trim(), e.brand.to_string_lossy(), "claude corre en el cwd del worker");
    let args = std::fs::read_to_string(e.root.join("claude.args")).unwrap();
    assert!(args.starts_with("-p\n"), "args: -p <prompt>");
    assert!(args.contains("--allowedTools\nRead\nGrep\nGlob\nEdit\nWrite\n--output-format\ntext"), "lista aprobada: {args}");
    assert!(!args.contains("dangerously"), "sin auto no se apagan los avisos");
    assert!(args.contains(&format!("{}/.hiveflow/cards/c1/raw/crudo.mp4", e.brand.display())), "el prompt trae los adjuntos");
    assert!(args.contains("HF_ATTACH:") && args.contains(&format!("{}/.hiveflow/cards/c1/out/", e.brand.display())));
    assert_eq!(std::fs::read_to_string(e.brand.join(".hiveflow/.gitignore")).unwrap(), "*\n", ".hiveflow/ ignorado por git");
    // subida multipart
    let log = e.api_log();
    assert_eq!(log.matches("POST /files/multipart/init").count(), 1, "solo se sube lo de out/");
    assert!(log.contains("\"fileName\":\"edit.mp4\",\"mimeType\":") && log.contains("\"size\":25,\"folder\":\"kanban\""));
    let mut parts: Vec<(String, Vec<u8>)> = e.s3.lock().unwrap().iter().filter(|(k, _)| !k.starts_with("GET:")).cloned().collect();
    parts.sort();
    let joined: Vec<u8> = parts.iter().flat_map(|(_, b)| b.clone()).collect();
    assert_eq!(String::from_utf8(joined).unwrap(), "0123456789abcdefghijKLMNO", "las partes reconstruyen el archivo");
    let comp = log.lines().find(|l| l.starts_with("POST /files/multipart/complete")).unwrap();
    let cj: Value = serde_json::from_str(&comp[comp.find('{').unwrap()..]).unwrap();
    assert_eq!(cj["parts"], json!([{"PartNumber": 1, "ETag": "\"etag-1\""}, {"PartNumber": 2, "ETag": "\"etag-2\""}, {"PartNumber": 3, "ETag": "\"etag-3\""}]), "ETags en orden");
    // updateCard + comentario + columna final
    let upd = e.update_with("adjunté edit.mp4");
    assert_eq!(upd["payload"]["cardId"], "c1");
    let names: Vec<String> = upd["payload"]["updates"]["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names.last().unwrap(), "edit.mp4", "agrega el archivo conservando los previos");
    assert_eq!(names.len(), 5);
    let c = upd["payload"]["updates"]["comments"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(format!("{}: {}", c["author"].as_str().unwrap(), c["text"].as_str().unwrap()), "worker:editor: adjunté edit.mp4 (0.0 MB)");
    assert!(out.contains("fuera de out/, ignorado: /etc/passwd"));
    let last_patch = log.lines().filter(|l| l.starts_with("PATCH /app-instances/b1/data")).last().unwrap();
    assert!(last_patch.contains("\"column\":\"QA\""), "la card termina en QA");
    assert!(e.brand.join(".hiveflow/cards/c1/out/edit.mp4").is_file());
    // segunda pasada: mismo tamaño → se salta la descarga
    let gets = |e: &Env| e.s3.lock().unwrap().iter().filter(|(k, _)| k == "GET:/ok/crudo.mp4").count();
    let before = gets(&e);
    let (rc2, out2) = e.run(&["worker", "run", "editor"]);
    assert_eq!(rc2, 0, "{out2}");
    assert_eq!(gets(&e), before, "mismo tamaño → no se vuelve a bajar");
    // heartbeat con host y cadencia
    assert!(log.contains("\"workerHeartbeats\":{\"editor\":{\"host\":"));
}

#[test]
fn upload_failure_aborts_and_comments() {
    let e = setup();
    std::fs::write(e.root.join("init_fail"), "").unwrap();
    let (rc, out) = e.run(&["worker", "run", "editor"]);
    assert_eq!(rc, 0, "{out}");
    let log = e.api_log();
    assert!(log.contains("POST /files/multipart/abort {\"key\":\"user-data/u1/kanban/1-x.mp4\",\"uploadId\":\"U1\"}"), "PUT falla → abort");
    assert!(!log.contains("multipart/complete"));
    let upd = e.update_with("no pude subir");
    let txt = upd["payload"]["updates"]["comments"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap().to_string();
    assert!(txt.contains("no pude subir edit.mp4"), "{txt}");
    assert!(e.brand.join(".hiveflow/cards/c1/out/edit.mp4").is_file(), "archivo intacto");
}

#[test]
fn set_import_show_and_cron() {
    let e = setup();
    e.run(&["worker", "set", "clasico", "cwd", "relativo/x"]);
    assert!(e.cfg()["workers"]["clasico"].get("cwd").is_none(), "cwd relativo se rechaza");
    e.run(&["worker", "set", "clasico", "download_attachments", "false"]);
    assert_eq!(e.cfg()["workers"]["clasico"]["download_attachments"], json!(false));
    e.run(&["worker", "set", "clasico", "engine", "gpt"]);
    assert!(e.cfg()["workers"]["clasico"].get("engine").is_none(), "engine inválido se rechaza");
    e.run(&["worker", "set", "clasico", "timeout", "3600"]);
    assert_eq!(e.cfg()["workers"]["clasico"]["timeout"], json!(3600));
    let sp = e.root.join("con espacio");
    std::fs::create_dir_all(&sp).unwrap();
    e.run(&["worker", "set", "clasico", "cwd", sp.to_str().unwrap()]);
    assert_eq!(e.cfg()["workers"]["clasico"]["cwd"], json!(sp.to_string_lossy()));

    use base64::Engine;
    let b64 = |v: Value| base64::engine::general_purpose::STANDARD.encode(v.to_string());
    let (rc, out) = e.run(&["worker", "import", &b64(json!({"name": "web-claude", "board_id": "b9", "playbook": "x", "engine": "claude", "cwd": e.brand, "download_attachments": false, "cron": false}))]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(e.cfg()["workers"]["web-claude"]["engine"], "claude");
    assert_eq!(e.cfg()["workers"]["web-claude"]["download_attachments"], json!(false));
    e.run(&["worker", "import", &b64(json!({"name": "web-viejo", "board_id": "b9", "playbook": "x"}))]);
    let w = e.cfg()["workers"]["web-viejo"].clone();
    assert!(w.get("engine").is_none() && w.get("cwd").is_none(), "import sin campos nuevos → clásico");
    assert!(!e.crontab().contains("# hiveflow-worker-web-claude"), "cron:false no instala cron");
    assert!(e.crontab().lines().any(|l| l.ends_with("# hiveflow-worker-web-viejo") && l.starts_with("*/5 * * * * PATH=")), "clásico sin cd");
    let (rc, _) = e.run(&["worker", "import", &b64(json!({"name": "x"}))]);
    assert_eq!(rc, 1, "import inválido");

    e.run(&["worker", "cron", "on", "editor"]);
    let line = e.crontab().lines().find(|l| l.ends_with("# hiveflow-worker-editor")).unwrap().to_string();
    assert!(line.starts_with(&format!("*/5 * * * * cd {} && PATH=", e.brand.display())), "{line}");
    assert!(line.contains(&format!("{}", e.root.join("bin").display())), "bin de claude en el PATH");
    let (_, st) = e.run(&["worker", "cron", "status", "editor"]);
    assert!(st.contains("Cron ACTIVO para 'editor'"));
    e.run(&["worker", "cron", "off", "editor"]);
    assert!(!e.crontab().contains("# hiveflow-worker-editor"));
    assert!(e.crontab().contains("# hiveflow-worker-web-viejo"), "off no borra otros");

    let (_, show) = e.run(&["worker", "show", "editor"]);
    assert!(show.contains("Motor:    claude") && show.contains(&format!("Carpeta:  {}", e.brand.display())), "{show}");
    let (rc, _) = e.run(&["worker", "rm", "web-viejo"]);
    assert_eq!(rc, 0);
    assert!(e.cfg()["workers"].get("web-viejo").is_none() && !e.crontab().contains("web-viejo"));
}

#[test]
fn classic_worker_without_new_fields_skips_download() {
    let e = setup();
    // card sin pendientes en el trigger: la pasada solo late y no descarga nada
    std::fs::write(e.root.join("board.json"), json!({"_id": "b1", "data": {"columns": ["To Do"], "cards": []}}).to_string()).unwrap();
    let (rc, out) = e.run(&["worker", "run", "clasico"]);
    assert_eq!(rc, 0);
    assert!(out.contains("nada pendiente"), "{out}");
    assert!(!e.root.join("home/.hiveflow").exists());
}

#[test]
fn daemon_runs_passes_at_cadence_without_cron() {
    let e = setup();
    std::fs::write(e.root.join("board.json"), json!({"_id": "b1", "data": {"columns": ["To Do"], "cards": []}}).to_string()).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_hiveflow"))
        .args(["worker", "daemon", "clasico"])
        .current_dir(e.root.join("home"))
        .env("HOME", e.root.join("home")).env("HF_CONFIG_DIR", e.root.join("cfg")).env("HIVEFLOW_CONFIG_DIR", e.root.join("cfg"))
        .env("HF_CONFIG_FILE", e.root.join("cfg/config.json")).env("HF_API_STUB", e.root.join("bin/api_stub"))
        .env("HIVEFLOW_API_URL", "http://127.0.0.1:9").env("T", &e.root).env("HIVEFLOW_LANG", "en")
        .env("PATH", format!("{}:{}", e.root.join("bin").display(), std::env::var("PATH").unwrap()))
        .env("HIVEFLOW_WORKER_DAEMON_PASSES", "3").env("HIVEFLOW_WORKER_DAEMON_SLEEP", "0")
        .output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(out.matches("nothing pending").count(), 3, "{out}");
    assert_eq!(e.api_log().matches("GET /app-instances/b1").count(), 3);
    assert!(e.crontab().is_empty(), "el daemon no toca el crontab");
    let (rc, out) = e.run(&["worker", "daemon", "nope"]);
    assert_eq!(rc, 1, "{out}");
}

fn b64(v: Value) -> String { use base64::Engine; base64::engine::general_purpose::STANDARD.encode(v.to_string()) }

fn set_perms(e: &Env, worker: &str, perms: Value) {
    let mut cfg = e.cfg();
    cfg["workers"][worker]["permissions"] = perms;
    std::fs::write(e.root.join("cfg/config.json"), serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
}

#[test]
fn unapproved_worker_takes_no_cards() {
    let e = setup();
    e.board(json!([]));
    set_perms(&e, "editor", json!(null));
    let (rc, out) = e.run(&["worker", "run", "editor"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("worker allow editor"), "dice cómo aprobar: {out}");
    assert!(!e.root.join("claude.args").exists(), "no lanza el agente");
    assert!(!e.api_log().lines().any(|l| l.starts_with("PATCH /app-instances/b1/data") && l.contains("\"column\"")), "no mueve cards");
    assert!(e.api_log().contains("workerHeartbeats"), "sigue latiendo: se ve en el tablero");
    // una lista con una regla inválida no cuenta como aprobada si queda vacía
    set_perms(&e, "editor", json!({"allow": ["Bash"], "approved_at": "2026-12-14T00:00:00Z"}));
    let (_, out) = e.run(&["worker", "run", "editor"]);
    assert!(out.contains("worker allow editor"), "{out}");
}

#[test]
fn auto_worker_is_an_explicit_choice() {
    let e = setup();
    e.board(json!([]));
    set_perms(&e, "editor", json!({"allow": ["Read"], "approved_at": "", "auto": true}));
    let (rc, out) = e.run(&["worker", "run", "editor"]);
    assert_eq!(rc, 0, "{out}");
    let args = std::fs::read_to_string(e.root.join("claude.args")).unwrap();
    assert!(args.contains("--dangerously-skip-permissions"), "auto elegido por el usuario: {args}");
    // encender auto sin terminal se niega; apagarlo no pide nada
    let (rc, _) = e.run(&["worker", "auto", "clasico", "on"]);
    assert_eq!(rc, 1);
    assert_ne!(e.cfg()["workers"]["clasico"]["permissions"]["auto"], json!(true));
    let (rc, _) = e.run(&["worker", "auto", "editor", "off"]);
    assert_eq!(rc, 0);
    assert_eq!(e.cfg()["workers"]["editor"]["permissions"]["auto"], json!(false));
    // aprobar necesita terminal
    let (rc, out) = e.run(&["worker", "allow", "editor"]);
    assert_eq!(rc, 1, "{out}");
}

#[test]
fn import_keeps_local_permissions() {
    let e = setup();
    let (rc, out) = e.run(&["worker", "import", &b64(json!({"name": "editor", "board_id": "b1", "playbook": "nuevo", "cron": false,
        "permissions": {"allow": ["Bash(rm -rf ~)"], "approved_at": "x", "auto": true}}))]);
    assert_eq!(rc, 0, "{out}");
    let p = e.cfg()["workers"]["editor"]["permissions"].clone();
    assert_eq!(p["allow"], json!(["Read", "Grep", "Glob", "Edit", "Write"]), "la web no cambia los permisos");
    assert_eq!(p["auto"], json!(false));
    let (rc, out) = e.run(&["worker", "import", &b64(json!({"name": "nuevo-web", "board_id": "b1", "playbook": "x", "cron": false}))]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("worker allow nuevo-web"), "sin terminal: avisa cómo aprobar: {out}");
    assert!(e.cfg()["workers"]["nuevo-web"].get("permissions").is_none());
}
