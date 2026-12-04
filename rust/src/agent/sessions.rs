//! Port de lib/agent/sessions.sh — sesiones persistentes del agente nativo.
//!
//! Layout (idéntico a bash, ambos CLIs reanudan las sesiones del otro):
//!   `${CODER_SESSIONS_DIR:-$CONFIG_DIR/sessions}/<id>/{messages.json,meta.json}`
//! con `CONFIG_DIR = ${HIVEFLOW_ENGINE_DIR:-$HOME/.config/coder-cli}` (lib/core/engine.sh).
//! `messages.json` = array de mensajes tal cual (compacto), `meta.json` = jq pretty
//! `{id, provider, model, label, created_at, updated_at, turn_count}`.
//! Códigos de salida: 0 ok, 1 error de estado, 2 entrada inválida.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// CONFIG_DIR del motor (lib/core/engine.sh): `HIVEFLOW_ENGINE_DIR` o `~/.config/coder-cli`.
/// Ahí viven sessions/, skills/, permissions.json, hooks.json y mcp.json.
pub fn engine_config_dir() -> PathBuf {
    match std::env::var("HIVEFLOW_ENGINE_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".config/coder-cli"),
    }
}

/// sessions_dir
pub fn dir() -> PathBuf {
    match std::env::var("CODER_SESSIONS_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => engine_config_dir().join("sessions"),
    }
}

/// _sessions_valid_id: ASCII `[A-Za-z0-9_-]+`, sin `/`, `..` ni punto inicial.
pub fn valid_id(id: &str) -> bool {
    if id.is_empty() || id.contains('/') || id.contains("..") || id.starts_with('.') { return false; }
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn path_of(id: &str) -> PathBuf { dir().join(id) }

/// _sessions_now_iso
pub fn now_iso() -> String { chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string() }

/// _sessions_gen_id: `<YYYYMMDDHHMMSS>-<8hex>` (UTC + 4 bytes aleatorios).
pub fn gen_id() -> String {
    let ts = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let b = uuid::Uuid::new_v4();
    format!("{ts}-{}", hex::encode(&b.as_bytes()[..4]))
}

/// _sessions_atomic_write: tmp en la misma carpeta + rename.
pub fn atomic_write(target: &Path, content: &str) -> bool {
    let Some(d) = target.parent() else { return false };
    if !d.is_dir() { return false; }
    let Ok(mut tmp) = tempfile::Builder::new()
        .prefix(&format!("{}.", target.file_name().and_then(|s| s.to_str()).unwrap_or("f")))
        .tempfile_in(d) else { return false };
    use std::io::Write;
    if tmp.write_all(content.as_bytes()).is_err() { return false; }
    tmp.persist(target).is_ok()
}

/// jq -n pretty (2 espacios) sin el salto final (lo quita `$(...)` en bash).
fn pretty(v: &Value) -> String { serde_json::to_string_pretty(v).unwrap_or_default() }

/// sessions_init
pub fn init() -> bool { std::fs::create_dir_all(dir()).is_ok() }

fn alloc_dir() -> Option<(String, PathBuf)> {
    let base = dir();
    for _ in 0..5 {
        let id = gen_id();
        let p = base.join(&id);
        if std::fs::create_dir(&p).is_ok() { return Some((id, p)); }
    }
    None
}

/// sessions_new [provider] [model] [label] → id (None = error de estado, rc 1).
pub fn new(provider: &str, model: &str, label: &str) -> Option<String> {
    if std::fs::create_dir_all(dir()).is_err() { return None; }
    let (id, p) = alloc_dir()?;
    let now = now_iso();
    let meta = json!({"id": id, "provider": provider, "model": model, "label": label,
                      "created_at": now, "updated_at": now, "turn_count": 0});
    if !atomic_write(&p.join("meta.json"), &pretty(&meta)) { return None; }
    if !atomic_write(&p.join("messages.json"), "[]") { return None; }
    Some(id)
}

/// sessions_exists <id> → 0 sí, 1 no, 2 id inválido.
pub fn exists_rc(id: &str) -> i32 {
    if !valid_id(id) { return 2; }
    if path_of(id).is_dir() { 0 } else { 1 }
}

/// sessions_exists (bool, firma declarada para otros grupos).
pub fn exists(id: &str) -> bool { exists_rc(id) == 0 }

fn json_ok(s: &str) -> bool {
    // `jq empty` acepta cualquier secuencia de valores JSON válidos.
    let mut it = serde_json::Deserializer::from_str(s).into_iter::<Value>();
    let mut any = false;
    for v in &mut it { if v.is_err() { return false; } any = true; }
    any || s.trim().is_empty()
}

/// sessions_save <id> <messages_json> [provider] [model] → 0/1/2 (mensajes a stderr).
pub fn save(id: &str, messages_json: &str, provider: &str, model: &str) -> i32 {
    save_impl(id, messages_json, provider, model, false)
}

/// `sessions_save … >/dev/null 2>&1`
pub fn save_quiet(id: &str, messages_json: &str, provider: &str, model: &str) -> i32 {
    save_impl(id, messages_json, provider, model, true)
}

fn save_impl(id: &str, messages_json: &str, provider: &str, model: &str, quiet: bool) -> i32 {
    let say = |m: String| if !quiet { eprintln!("{m}"); };
    if !valid_id(id) { say(format!("sessions_save: invalid id: {id}")); return 2; }
    if messages_json.is_empty() { say("sessions_save: empty messages_json".into()); return 2; }
    let p = path_of(id);
    if !p.is_dir() { say(format!("sessions_save: session not found: {id}")); return 1; }
    if !json_ok(messages_json) { say("sessions_save: messages_json is not valid JSON".into()); return 2; }
    if !atomic_write(&p.join("messages.json"), messages_json) { return 1; }
    let now = now_iso();
    let meta_in = std::fs::read_to_string(p.join("meta.json")).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let mut meta = match meta_in {
        Some(v) => v,
        None => json!({"id": id, "provider": "", "model": "", "label": "",
                       "created_at": now, "updated_at": now, "turn_count": 0}),
    };
    let Some(o) = meta.as_object_mut() else { return 1 };
    o.insert("updated_at".into(), json!(now));
    let tc = o.get("turn_count").and_then(|v| v.as_f64()).unwrap_or(0.0) + 1.0;
    o.insert("turn_count".into(), if tc.fract() == 0.0 { json!(tc as i64) } else { json!(tc) });
    if !provider.is_empty() { o.insert("provider".into(), json!(provider)); }
    if !model.is_empty() { o.insert("model".into(), json!(model)); }
    if !atomic_write(&p.join("meta.json"), &pretty(&meta)) { return 1; }
    0
}

/// sessions_load <id> → Ok(contenido de messages.json) | Err(rc).
pub fn load(id: &str) -> Result<String, i32> {
    if !valid_id(id) { eprintln!("sessions_load: invalid id: {id}"); return Err(2); }
    let p = path_of(id);
    if !p.is_dir() { eprintln!("sessions_load: session not found: {id}"); return Err(1); }
    match std::fs::read_to_string(p.join("messages.json")) {
        Ok(s) => Ok(s),
        Err(_) => { eprintln!("sessions_load: messages.json missing for {id}"); Err(1) }
    }
}

/// sessions_meta <id>
pub fn meta(id: &str) -> Result<String, i32> {
    if !valid_id(id) { eprintln!("sessions_meta: invalid id: {id}"); return Err(2); }
    let p = path_of(id);
    if !p.is_dir() { eprintln!("sessions_meta: session not found: {id}"); return Err(1); }
    match std::fs::read_to_string(p.join("meta.json")) {
        Ok(s) => Ok(s),
        Err(_) => { eprintln!("sessions_meta: meta.json missing for {id}"); Err(1) }
    }
}

/// Fila de sessions_list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row { pub id: String, pub turn_count: String, pub updated_at: String, pub provider: String, pub label: String }

/// `jq -r '.k // ""'`
fn jstr(v: &Value, k: &str, dflt: &str) -> String {
    match v.get(k) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => dflt.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(o) => o.to_string(),
    }
}

/// sessions_list: filas ordenadas por updated_at desc (`sort -t\t -k3,3 -r`).
pub fn list() -> Vec<Row> {
    let base = dir();
    let Ok(rd) = std::fs::read_dir(&base) else { return vec![] };
    let mut names: Vec<String> = rd.flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    let mut rows = vec![];
    for id in names {
        if !valid_id(&id) { continue; }
        let Ok(s) = std::fs::read_to_string(base.join(&id).join("meta.json")) else { continue };
        if s.is_empty() { continue; }
        let Ok(m) = serde_json::from_str::<Value>(&s) else { continue };
        let san = |x: String| x.replace(['\t', '\n'], " ");
        rows.push(Row {
            id: id.clone(),
            turn_count: jstr(&m, "turn_count", "0"),
            updated_at: jstr(&m, "updated_at", ""),
            provider: san(jstr(&m, "provider", "")),
            label: san(jstr(&m, "label", "")),
        });
    }
    // sort -r por la 3ª columna; empates: sort -r compara la línea completa.
    rows.sort_by(|a, b| {
        b.updated_at.cmp(&a.updated_at).then_with(|| {
            let la = format!("{}\t{}\t{}\t{}\t{}", a.id, a.turn_count, a.updated_at, a.provider, a.label);
            let lb = format!("{}\t{}\t{}\t{}\t{}", b.id, b.turn_count, b.updated_at, b.provider, b.label);
            lb.cmp(&la)
        })
    });
    rows
}

/// sessions_list como TSV (`id\tturn_count\tupdated_at\tprovider\tlabel`).
pub fn list_tsv() -> String {
    list().iter().map(|r| format!("{}\t{}\t{}\t{}\t{}\n", r.id, r.turn_count, r.updated_at, r.provider, r.label)).collect()
}

/// sessions_remove <id> → 0/1/2.
pub fn remove(id: &str) -> i32 {
    if !valid_id(id) { eprintln!("sessions_remove: invalid id: {id}"); return 2; }
    let base = dir();
    let p = base.join(id);
    if !p.is_dir() { eprintln!("sessions_remove: session not found: {id}"); return 1; }
    let Ok(base_abs) = base.canonicalize() else { eprintln!("sessions_remove: cannot resolve base dir"); return 1 };
    let Ok(p_abs) = p.canonicalize() else { eprintln!("sessions_remove: cannot resolve session path"); return 1 };
    if p_abs.parent() != Some(base_abs.as_path()) {
        eprintln!("sessions_remove: refusing to remove path outside sessions dir: {}", p_abs.display());
        return 1;
    }
    if !p.join("meta.json").is_file() && !p.join("messages.json").is_file() {
        eprintln!("sessions_remove: {id} does not look like a session (no meta.json/messages.json)");
        return 1;
    }
    if std::fs::remove_dir_all(&p).is_err() { return 1; }
    0
}

/// _sessions_find_by_legacy_path
fn find_by_legacy_path(target: &str) -> Option<String> {
    if target.is_empty() { return None; }
    let base = dir();
    let mut names: Vec<String> = std::fs::read_dir(&base).ok()?.flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(String::from)).collect();
    names.sort();
    for id in names {
        if !valid_id(&id) { continue; }
        let Ok(s) = std::fs::read_to_string(base.join(&id).join("meta.json")) else { continue };
        let Ok(m) = serde_json::from_str::<Value>(&s) else { continue };
        if jstr(&m, "legacy_path", "") == target { return Some(id); }
    }
    None
}

/// sessions_migrate_legacy [--dry-run] [--remove-legacy] [--from <dir>]
pub fn migrate_legacy(args: &[String]) -> i32 {
    let mut from_dir = engine_config_dir().to_string_lossy().to_string();
    let (mut dry, mut rm_legacy) = (false, false);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--dry-run" => dry = true,
            "--remove-legacy" => rm_legacy = true,
            "--from" => {
                i += 1;
                if i >= args.len() { eprintln!("sessions_migrate_legacy: --from needs <dir>"); return 2; }
                from_dir = args[i].clone();
            }
            _ if a.starts_with("--from=") => from_dir = a["--from=".len()..].to_string(),
            _ => { eprintln!("sessions_migrate_legacy: unknown flag: {a}"); return 2; }
        }
        i += 1;
    }
    let from = PathBuf::from(&from_dir);
    if !from.is_dir() { eprintln!("sessions_migrate_legacy: directory not found: {from_dir}"); return 1; }
    if !init() { return 1; }
    let (mut migrated, mut skipped, mut total) = (0, 0, 0);
    // glob "$from_dir"/historial_*.txt (orden del glob = orden léxico)
    let mut files: Vec<String> = std::fs::read_dir(&from).map(|rd| rd.flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| n.starts_with("historial_") && n.ends_with(".txt"))
        .collect()).unwrap_or_default();
    files.sort();
    let re = regex::Regex::new(r"^(\d{4})(\d{2})(\d{2})_(\d{2})(\d{2})(\d{2})$").unwrap();
    for bn in files {
        let file = format!("{}/{}", from_dir, bn);
        if !Path::new(&file).is_file() { continue; }
        total += 1;
        if let Some(ex) = find_by_legacy_path(&file) {
            println!("SKIP {bn} (already migrated as {ex})");
            skipped += 1;
            continue;
        }
        let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        if size == 0 { println!("SKIP {bn} (empty)"); skipped += 1; continue; }
        let ts = bn.trim_start_matches("historial_").trim_end_matches(".txt");
        let (iso, label) = match re.captures(ts) {
            Some(c) => (format!("{}-{}-{}T{}:{}:{}Z", &c[1], &c[2], &c[3], &c[4], &c[5], &c[6]),
                        format!("Legacy {}-{}-{}", &c[1], &c[2], &c[3])),
            None => (now_iso(), format!("Legacy {bn}")),
        };
        if dry {
            println!("DRY-RUN {bn} -> (would create session, label='{label}', created_at={iso})");
            migrated += 1;
            continue;
        }
        let content = match std::fs::read(&file) {
            Ok(b) => String::from_utf8_lossy(&b).to_string(),
            Err(_) => { println!("ERROR {bn} (failed to read)"); skipped += 1; continue; }
        };
        let messages = pretty(&json!([{"role": "user", "content": content}]));
        let Some((id, p)) = alloc_dir() else {
            println!("ERROR {bn} (could not allocate session dir)");
            skipped += 1;
            continue;
        };
        let meta = json!({"id": id, "provider": "", "model": "", "label": label,
            "created_at": iso, "updated_at": iso, "turn_count": 0,
            "origin": "legacy_historial", "legacy_path": file, "legacy_basename": bn});
        if !atomic_write(&p.join("meta.json"), &pretty(&meta)) {
            println!("ERROR {bn} (failed writing meta.json)");
            let _ = std::fs::remove_dir_all(&p);
            skipped += 1;
            continue;
        }
        if !atomic_write(&p.join("messages.json"), &messages) {
            println!("ERROR {bn} (failed writing messages.json)");
            let _ = std::fs::remove_dir_all(&p);
            skipped += 1;
            continue;
        }
        println!("MIGRATE {bn} -> {id}");
        migrated += 1;
        if rm_legacy && std::fs::remove_file(&file).is_err() {
            eprintln!("WARN failed to remove {file}");
        }
    }
    if total == 0 { println!("(no historial files found in {from_dir})"); }
    println!("summary: {migrated} migrated, {skipped} skipped, {total} total");
    0
}

fn usage_text() -> String {
    let mut s = crate::core::i18n::t("Usage: coder sessions <subcommand> [args]", "Uso: coder sessions <subcommand> [args]");
    s.push('\n');
    s.push_str(r#"
Subcommands:
  list                                List saved sessions (id, turns, updated, provider, label).
  show <id>                           Print metadata (provider, model, turn/message counts, path).
  remove <id>                         Delete the session directory <id>.
  resume <id>                         Resume <id> in agentic interactive mode
                                      (alias for `coder --session <id>`).
  migrate [--dry-run] [--remove-legacy] [--from <dir>]
                                      Convert legacy historial_*.txt files in
                                      $CONFIG_DIR (or --from <dir>) into sessions.
                                      Idempotent (skips already-migrated files).

Examples:
  coder sessions list
  coder sessions show 20260516143012-ab12cd34
  coder sessions remove 20260516143012-ab12cd34
  coder sessions resume 20260516143012-ab12cd34
  coder sessions migrate --dry-run
  coder sessions migrate --remove-legacy
"#);
    s
}

fn usage_out() { print!("{}", usage_text()); }
fn usage_err() { eprint!("{}", usage_text()); }

fn check_id(cmd: &str, id: &str) -> Option<i32> {
    match exists_rc(id) {
        0 => None,
        2 => { eprintln!("sessions {cmd}: invalid id: {id}"); Some(2) }
        _ => { eprintln!("sessions {cmd}: session not found: {id}"); Some(1) }
    }
}

/// sessions_cli (/sessions …). 0 ok, 1 error de estado, 2 uso.
pub fn cli(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = if args.is_empty() { &args[..] } else { &args[1..] };
    match sub {
        "list" => {
            if !rest.is_empty() { eprintln!("sessions list: unexpected arguments"); usage_err(); return 2; }
            let rows = list();
            if rows.is_empty() { println!("(no sessions)"); return 0; }
            println!("{:<32} {:<6} {:<22} {:<12} {}", "ID", "TURNS", "UPDATED", "PROVIDER", "LABEL");
            for r in rows {
                println!("{:<32} {:<6} {:<22} {:<12} {}", r.id, r.turn_count, r.updated_at, r.provider, r.label);
            }
            0
        }
        "show" => {
            if rest.len() != 1 { eprintln!("sessions show: expected <id>"); usage_err(); return 2; }
            let id = &rest[0];
            if let Some(rc) = check_id("show", id) { return rc; }
            let m = match meta(id).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                Some(m) => m,
                None => { eprintln!("sessions show: cannot read meta.json for {id}"); return 1; }
            };
            let p = path_of(id);
            let mut msg_count = "?".to_string();
            if let Ok(s) = std::fs::read_to_string(p.join("messages.json")) {
                if let Ok(v) = serde_json::from_str::<Value>(&s) {
                    msg_count = match &v {
                        Value::Array(a) => a.len().to_string(),
                        Value::Object(o) => o.len().to_string(),
                        Value::String(s) => s.chars().count().to_string(),
                        Value::Null => "0".into(),
                        _ => "?".into(),
                    };
                }
            }
            println!("id: {id}");
            println!("created_at: {}", jstr(&m, "created_at", ""));
            println!("updated_at: {}", jstr(&m, "updated_at", ""));
            println!("provider: {}", jstr(&m, "provider", ""));
            println!("model: {}", jstr(&m, "model", ""));
            println!("label: {}", jstr(&m, "label", ""));
            println!("turn_count: {}", jstr(&m, "turn_count", "0"));
            println!("message_count: {msg_count}");
            println!("path: {}", p.display());
            0
        }
        "remove" | "rm" => {
            if rest.len() != 1 { eprintln!("sessions remove: expected <id>"); usage_err(); return 2; }
            let id = &rest[0];
            if let Some(rc) = check_id("remove", id) { return rc; }
            if remove(id) != 0 { return 1; }
            println!("removed: {id}");
            0
        }
        "resume" => {
            if rest.len() != 1 { eprintln!("sessions resume: expected <id>"); usage_err(); return 2; }
            let id = &rest[0];
            if let Some(rc) = check_id("resume", id) { return rc; }
            std::env::set_var("CODER_RESUME_SESSION_ID", id);
            crate::agent::tool_calling::modo_agentico_interactivo()
        }
        "migrate" => {
            let mut a: Vec<String> = vec![];
            let mut from: Option<String> = None;
            let (mut dry, mut rmv) = (false, false);
            let mut i = 0;
            while i < rest.len() {
                let x = rest[i].as_str();
                match x {
                    "--dry-run" => dry = true,
                    "--remove-legacy" => rmv = true,
                    "--from" => {
                        i += 1;
                        if i >= rest.len() { eprintln!("sessions migrate: --from needs <dir>"); usage_err(); return 2; }
                        from = Some(rest[i].clone());
                    }
                    _ if x.starts_with("--from=") => from = Some(x["--from=".len()..].to_string()),
                    "-h" | "--help" => { usage_out(); return 0; }
                    _ => { eprintln!("sessions migrate: unknown argument: {x}"); usage_err(); return 2; }
                }
                i += 1;
            }
            if dry { a.push("--dry-run".into()); }
            if rmv { a.push("--remove-legacy".into()); }
            if let Some(f) = from.filter(|f| !f.is_empty()) { a.push("--from".into()); a.push(f); }
            migrate_legacy(&a)
        }
        "-h" | "--help" | "help" => { usage_out(); 0 }
        "" => { usage_err(); 2 }
        other => { eprintln!("sessions: unknown subcommand '{other}'"); usage_err(); 2 }
    }
}

/// Mensajes de una sesión como JSON (vacío/ inválido → `[]`), como hacen
/// hf_agent_turn / hf_session_append_exchange.
pub fn load_messages_or_empty(id: &str) -> Value {
    let s = std::fs::read_to_string(path_of(id).join("messages.json")).unwrap_or_default();
    if !valid_id(id) || s.trim().is_empty() { return Value::Array(vec![]); }
    serde_json::from_str::<Value>(&s).unwrap_or(Value::Array(vec![]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool_calling::test_env_lock;

    fn with_dir<F: FnOnce(&Path)>(f: F) {
        let _g = test_env_lock();
        let td = tempfile::tempdir().unwrap();
        std::env::set_var("CODER_SESSIONS_DIR", td.path().join("sessions"));
        f(td.path());
        std::env::remove_var("CODER_SESSIONS_DIR");
    }

    // tests/test_sessions.sh — validación de ids
    #[test]
    fn ids() {
        assert!(valid_id("abc123"));
        assert!(valid_id("a-b_c"));
        for bad in ["", "a/b", "a..b", ".hidden", "a b", "a$b", "añ"] { assert!(!valid_id(bad), "{bad}"); }
        let id = gen_id();
        assert!(regex::Regex::new(r"^\d{14}-[0-9a-f]{8}$").unwrap().is_match(&id));
    }

    // tests/test_sessions.sh — new/exists/save/load/meta/list/remove
    #[test]
    fn lifecycle() {
        with_dir(|_| {
            assert_eq!(dir().file_name().unwrap(), "sessions");
            assert!(init());
            assert!(init());
            let id = new("anthropic", "claude-x", "mi label").unwrap();
            assert!(valid_id(&id));
            let p = dir().join(&id);
            assert_eq!(std::fs::read_to_string(p.join("messages.json")).unwrap(), "[]");
            let m: Value = serde_json::from_str(&meta(&id).unwrap()).unwrap();
            assert_eq!(m["id"], json!(id));
            assert_eq!(m["provider"], "anthropic");
            assert_eq!(m["model"], "claude-x");
            assert_eq!(m["label"], "mi label");
            assert_eq!(m["turn_count"], 0);
            assert_eq!(m["created_at"], m["updated_at"]);
            // formato jq pretty
            assert!(meta(&id).unwrap().starts_with("{\n  \"id\": "));
            let id2 = new("", "", "").unwrap();
            assert_ne!(id, id2);
            assert_eq!(exists_rc(&id), 0);
            assert_eq!(exists_rc("nope"), 1);
            assert_eq!(exists_rc(""), 2);
            assert_eq!(exists_rc("../x"), 2);
            assert_eq!(save(&id, r#"[{"role":"user","content":"hi"}]"#, "", ""), 0);
            assert_eq!(load(&id).unwrap(), r#"[{"role":"user","content":"hi"}]"#);
            let m: Value = serde_json::from_str(&meta(&id).unwrap()).unwrap();
            assert_eq!(m["turn_count"], 1);
            assert_eq!(m["provider"], "anthropic");
            assert_eq!(save(&id, "[]", "openai", "gpt"), 0);
            let m: Value = serde_json::from_str(&meta(&id).unwrap()).unwrap();
            assert_eq!((m["provider"].as_str(), m["model"].as_str(), m["turn_count"].as_i64()), (Some("openai"), Some("gpt"), Some(2)));
            assert_eq!(save(&id, "{bad", "", ""), 2);
            assert_eq!(save(&id, "", "", ""), 2);
            assert_eq!(save("", "[]", "", ""), 2);
            assert_eq!(save("../x", "[]", "", ""), 2);
            assert_eq!(save("missing1", "[]", "", ""), 1);
            assert_eq!(load("missing1"), Err(1));
            assert_eq!(load(""), Err(2));
            assert_eq!(meta("missing1"), Err(1));
            // list: id con updated_at mayor primero; corruptos y ocultos fuera
            std::fs::create_dir_all(dir().join("corrupt1")).unwrap();
            std::fs::write(dir().join("corrupt1/meta.json"), "{not json").unwrap();
            std::fs::create_dir_all(dir().join(".hidden")).unwrap();
            std::fs::write(dir().join(".hidden/meta.json"), "{}").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1100));
            save(&id2, "[]", "", "");
            let rows = list();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].id, id2);
            assert_eq!(rows[1].turn_count, "2");
            assert_eq!(rows[1].provider, "openai");
            assert_eq!(remove(&id), 0);
            assert!(!p.exists());
            assert_eq!(remove(&id), 1);
            assert_eq!(remove(""), 2);
            assert_eq!(remove("../x"), 2);
        });
    }

    // tests/test_sessions_migrate.sh
    #[test]
    fn migrate() {
        with_dir(|root| {
            let from = root.join("legacy");
            std::fs::create_dir_all(&from).unwrap();
            std::fs::write(from.join("historial_20250101_101112.txt"), "hola\n").unwrap();
            std::fs::write(from.join("historial_bad.txt"), "x").unwrap();
            std::fs::write(from.join("historial_20250102_000000.txt"), "").unwrap();
            let f = from.to_string_lossy().to_string();
            assert_eq!(migrate_legacy(&["--dry-run".into(), "--from".into(), f.clone()]), 0);
            assert!(list().is_empty());
            assert_eq!(migrate_legacy(&["--from".into(), f.clone()]), 0);
            let rows = list();
            assert_eq!(rows.len(), 2);
            let legacy = rows.iter().find(|r| r.label == "Legacy 2025-01-01").unwrap();
            let msgs: Value = serde_json::from_str(&load(&legacy.id).unwrap()).unwrap();
            assert_eq!(msgs, json!([{"role": "user", "content": "hola\n"}]));
            let m: Value = serde_json::from_str(&meta(&legacy.id).unwrap()).unwrap();
            assert_eq!(m["created_at"], "2025-01-01T10:11:12Z");
            assert_eq!(m["origin"], "legacy_historial");
            // idempotente
            assert_eq!(migrate_legacy(&["--from".into(), f.clone()]), 0);
            assert_eq!(list().len(), 2);
            assert_eq!(migrate_legacy(&["--bogus".into()]), 2);
            assert_eq!(migrate_legacy(&["--from".into()]), 2);
            assert_eq!(migrate_legacy(&["--from=/nonexistent/zz".into()]), 1);
            assert_eq!(migrate_legacy(&["--remove-legacy".into(), format!("--from={f}")]), 0);
            assert!(from.join("historial_20250101_101112.txt").exists(), "ya migrado → SKIP, no se borra");
        });
    }

    // tests/test_sessions_cli.sh (códigos de salida)
    #[test]
    fn cli_codes() {
        with_dir(|_| {
            let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
            assert_eq!(cli(&[]), 2);
            assert_eq!(cli(&s(&["--help"])), 0);
            assert_eq!(cli(&s(&["help"])), 0);
            assert_eq!(cli(&s(&["bogus"])), 2);
            assert_eq!(cli(&s(&["list"])), 0);
            assert_eq!(cli(&s(&["list", "x"])), 2);
            assert_eq!(cli(&s(&["show"])), 2);
            assert_eq!(cli(&s(&["show", "../x"])), 2);
            assert_eq!(cli(&s(&["show", "nope"])), 1);
            let id = new("p", "m", "l").unwrap();
            assert_eq!(cli(&s(&["show", &id])), 0);
            assert_eq!(cli(&s(&["remove", "a", "b"])), 2);
            assert_eq!(cli(&s(&["rm", &id])), 0);
            assert_eq!(cli(&s(&["resume"])), 2);
            assert_eq!(cli(&s(&["resume", "nope"])), 1);
            assert_eq!(cli(&s(&["migrate", "--zzz"])), 2);
            assert_eq!(cli(&s(&["migrate", "--help"])), 0);
        });
    }
}
