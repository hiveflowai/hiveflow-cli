//! Port de lib/agent/permissions.sh: permisos de las tools agentic que mutan.
//!
//!   check(tool, resource)          → 0 allow, 1 deny, 2 needs-confirm (+ last_reason())
//!   confirm(tool, resource, yes)   → true = aprobado
//!   init / allow / deny / remove / list, y cli (/permissions …)
//!
//! Archivo: `$PERMISSIONS_CONFIG` (default `$CONFIG_DIR/permissions.json`, con
//! CONFIG_DIR = `${HIVEFLOW_ENGINE_DIR:-$HOME/.config/coder-cli}` como en
//! lib/core/engine.sh). Mismo formato que bash (jq con 2 espacios).
use crate::agent::tools::util::{glob_match, mktemp_file};
use crate::core::i18n::t;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::io::{IsTerminal, Write};

/// CONFIG_DIR del motor agentic (compartido con el swarm): permisos, hooks,
/// MCP, backups y sesiones. `${HIVEFLOW_ENGINE_DIR:-$HOME/.config/coder-cli}`.
pub fn coder_config_dir() -> String {
    match std::env::var("HIVEFLOW_ENGINE_DIR") {
        Ok(d) if !d.is_empty() => d,
        _ => format!("{}/.config/coder-cli", std::env::var("HOME").unwrap_or_default()),
    }
}

/// `$PERMISSIONS_CONFIG`
pub fn config_path() -> String {
    match std::env::var("PERMISSIONS_CONFIG") {
        Ok(p) if !p.is_empty() => p,
        _ => format!("{}/permissions.json", coder_config_dir()),
    }
}

/// _PERMISSIONS_READ_ONLY_TOOLS
pub const READ_ONLY_TOOLS: &[&str] = &["read_file", "grep_search", "glob_files"];

/// _PERMISSIONS_HARD_DENY_PATTERNS (relevante para seguridad: auditar cambios).
pub const HARD_DENY_PATTERNS: &[&str] = &[
    "*rm -rf /*",
    "*sudo rm -rf*",
    "*dd *of=/dev/sd*",
    "*dd *of=/dev/nvme*",
    "*dd *of=/dev/disk*",
    "*mkfs.*",
    "*:(){:|:&};:*",
    "*> /dev/sd*",
    "*>/dev/sd*",
    "*> /dev/nvme*",
    "*>/dev/nvme*",
    "*> /dev/disk*",
    "*>/dev/disk*",
    "*chmod -R 777 /*",
];

thread_local! {
    static REASON: RefCell<String> = const { RefCell::new(String::new()) };
}

fn set_reason(r: impl Into<String>) { REASON.with(|x| *x.borrow_mut() = r.into()); }

/// PERMISSION_REASON del último `check` en este hilo.
pub fn last_reason() -> String { REASON.with(|x| x.borrow().clone()) }

fn check_hard_deny(tool: &str, resource: &str) -> bool {
    if tool != "bash_exec" && tool != "shell_exec" { return false; }
    for p in HARD_DENY_PATTERNS {
        if glob_match(p, resource) {
            set_reason(format!("hard denylist match: {p}"));
            return true;
        }
    }
    false
}

/// `jq -r` de un valor escalar dentro de una interpolación / salida -r.
fn jq_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(o) => o.to_string(),
    }
}

fn load_json(path: &str) -> Option<Value> {
    let s = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&s).ok()
}

/// `_permissions_check_user_list <allowlist|denylist> <tool> <resource>`
fn check_user_list(list: &str, tool: &str, resource: &str) -> bool {
    let cfg = config_path();
    let Some(root) = load_json(&cfg) else { return false };
    // jq: `.[$list][]? | select(.tool == $tool) | .pattern` (-r, una por línea)
    let Some(entries) = root.get(list).and_then(|l| l.as_array()) else { return false };
    let mut lines = Vec::new();
    for e in entries {
        if e.get("tool").and_then(|t| t.as_str()) == Some(tool) {
            lines.extend(jq_str(e.get("pattern")).split('\n').map(str::to_string));
        }
    }
    for p in lines {
        if p.is_empty() { continue; }
        if glob_match(&p, resource) {
            set_reason(format!("user {list}: {tool} {p}"));
            return true;
        }
    }
    false
}

/// check_permission <tool> <resource> → 0 allow, 1 deny, 2 needs-confirm.
pub fn check(tool: &str, resource: &str) -> i32 {
    set_reason("");
    if tool.is_empty() { set_reason("missing tool name"); return 1; }
    if check_hard_deny(tool, resource) { return 1; }
    if check_user_list("denylist", tool, resource) { return 1; }
    if READ_ONLY_TOOLS.contains(&tool) { set_reason("read-only tool (auto-allow)"); return 0; }
    if check_user_list("allowlist", tool, resource) { return 0; }
    set_reason("not in allowlist");
    2
}

const DEFAULT_CONFIG: &str = "{\n  \"version\": 1,\n  \"allowlist\": [],\n  \"denylist\": []\n}\n";

/// permissions_init: crea el config si falta y valida su estructura.
/// Err = mensaje para stderr.
pub fn init() -> Result<(), String> {
    let cfg = config_path();
    let dir = crate::agent::tools::util::dirname(&cfg);
    if !std::path::Path::new(&dir).is_dir() && std::fs::create_dir_all(&dir).is_err() {
        return Err(format!("permissions_init: cannot create {dir}"));
    }
    if !std::path::Path::new(&cfg).is_file() && std::fs::write(&cfg, DEFAULT_CONFIG).is_err() {
        return Err(format!("permissions_init: invalid config at {cfg}"));
    }
    let ok = load_json(&cfg).map(|v| {
        v.get("version").and_then(|x| x.as_f64()) == Some(1.0)
            && v.get("allowlist").map(|a| a.is_array()).unwrap_or(false)
            && v.get("denylist").map(|a| a.is_array()).unwrap_or(false)
    }).unwrap_or(false);
    if !ok { return Err(format!("permissions_init: invalid config at {cfg}")); }
    Ok(())
}

/// `_permissions_atomic_jq_update`: aplica `f` y reemplaza el archivo vía mktemp+mv
/// (el archivo queda 0600, como con mktemp en bash). Salida = formato de jq.
fn atomic_update(f: impl FnOnce(&mut Value) -> Result<(), ()>) -> bool {
    let cfg = config_path();
    let Some(mut root) = load_json(&cfg) else { return false };
    let Ok(tmp) = mktemp_file(&format!("{cfg}.")) else { return false };
    if f(&mut root).is_err() { let _ = std::fs::remove_file(&tmp); return false; }
    let body = serde_json::to_string_pretty(&root).unwrap_or_default() + "\n";
    if std::fs::write(&tmp, body).is_err() { let _ = std::fs::remove_file(&tmp); return false; }
    std::fs::rename(&tmp, &cfg).is_ok()
}

/// jq `.tool + $sep + .pattern` (null + string = string; otro tipo = error).
fn dedup_key(e: &Value) -> Result<String, ()> {
    let part = |k: &str| match e.get(k) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(()),
    };
    Ok(format!("{}|{}", part("tool")?, part("pattern")?))
}

/// `.L = ((.L + [{tool, pattern}]) | unique_by(.tool + "|" + .pattern))`
/// (unique_by ordena por la clave y se queda con el primero de cada grupo).
fn add_entry(list: &str, tool: &str, pattern: &str) -> bool {
    atomic_update(|root| {
        let mut arr = root.get(list).and_then(|a| a.as_array()).cloned().ok_or(())?;
        arr.push(json!({"tool": tool, "pattern": pattern}));
        let mut keyed = Vec::new();
        for e in arr { keyed.push((dedup_key(&e)?, e)); }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        keyed.dedup_by(|b, a| a.0 == b.0);
        root[list] = Value::Array(keyed.into_iter().map(|x| x.1).collect());
        Ok(())
    })
}

fn add_cmd(fname: &str, list: &str, tool: &str, pattern: &str, err: &mut String) -> i32 {
    if tool.is_empty() { err.push_str(&format!("{fname}: tool required\n")); return 1; }
    if pattern.is_empty() { err.push_str(&format!("{fname}: pattern required\n")); return 1; }
    if let Err(e) = init() { err.push_str(&e); err.push('\n'); return 1; }
    if add_entry(list, tool, pattern) { 0 } else { 1 }
}

/// permissions_allow <tool> <pattern>
pub fn allow(tool: &str, pattern: &str) -> i32 { with_stderr(|e| add_cmd("permissions_allow", "allowlist", tool, pattern, e)) }

/// permissions_deny <tool> <pattern>
pub fn deny(tool: &str, pattern: &str) -> i32 { with_stderr(|e| add_cmd("permissions_deny", "denylist", tool, pattern, e)) }

fn remove_to(list: &str, tool: &str, pattern: &str, err: &mut String) -> i32 {
    let key = match list {
        "allow" => "allowlist",
        "deny" => "denylist",
        _ => { err.push_str("permissions_remove: list must be 'allow' or 'deny'\n"); return 1; }
    };
    if tool.is_empty() { err.push_str("permissions_remove: tool required\n"); return 1; }
    if pattern.is_empty() { err.push_str("permissions_remove: pattern required\n"); return 1; }
    if let Err(e) = init() { err.push_str(&e); err.push('\n'); return 1; }
    let ok = atomic_update(|root| {
        // `.[$key] | map(select(.tool != $tool or .pattern != $pattern))`
        let arr = root.get(key).and_then(|a| a.as_array()).cloned().ok_or(())?;
        let kept: Vec<Value> = arr.into_iter().filter(|e| {
            e.get("tool").and_then(|x| x.as_str()) != Some(tool) || e.get("pattern").and_then(|x| x.as_str()) != Some(pattern)
        }).collect();
        root[key] = Value::Array(kept);
        Ok(())
    });
    if ok { 0 } else { 1 }
}

/// permissions_remove <allow|deny> <tool> <pattern>
pub fn remove(list: &str, tool: &str, pattern: &str) -> i32 { with_stderr(|e| remove_to(list, tool, pattern, e)) }

fn list_to(out: &mut String, err: &mut String) -> i32 {
    if let Err(e) = init() { err.push_str(&e); err.push('\n'); return 1; }
    let cfg = config_path();
    let root = load_json(&cfg).unwrap_or(Value::Null);
    out.push_str(&format!("Config: {cfg}\n\n"));
    out.push_str("Hardcoded denylist (always enforced for bash_exec/shell_exec):\n");
    for p in HARD_DENY_PATTERNS { out.push_str(&format!("  - {p}\n")); }
    out.push_str("\nRead-only tools (auto-allow, no confirm):\n");
    for p in READ_ONLY_TOOLS { out.push_str(&format!("  - {p}\n")); }
    for (title, key) in [("User allowlist:", "allowlist"), ("User denylist:", "denylist")] {
        out.push('\n');
        out.push_str(title);
        out.push('\n');
        let arr = root.get(key).and_then(|a| a.as_array()).cloned().unwrap_or_default();
        if arr.is_empty() {
            out.push_str("  (empty)\n");
        } else {
            for e in arr { out.push_str(&format!("  - {}: {}\n", jq_str(e.get("tool")), jq_str(e.get("pattern")))); }
        }
    }
    0
}

/// permissions_list
pub fn list() -> i32 {
    let mut out = String::new();
    let rc = with_stderr(|e| list_to(&mut out, e));
    print!("{out}");
    rc
}

/// Ejecuta `f` con un buffer de "stderr" y lo vuelca a stderr real.
fn with_stderr(f: impl FnOnce(&mut String) -> i32) -> i32 {
    let mut e = String::new();
    let rc = f(&mut e);
    eprint!("{e}");
    rc
}

/// confirm_permission <tool> <resource> [yes]: los `DENIED: …` se acumulan en
/// `err` (en bash van al stderr del handler, que el loop le pasa al LLM). El
/// prompt interactivo sí va a la terminal.
pub fn confirm_to(tool: &str, resource: &str, yes: bool, err: &mut String) -> bool {
    match check(tool, resource) {
        0 => return true,
        1 => { err.push_str(&format!("DENIED: {}\n", last_reason())); return false; }
        _ => {
            if yes { return true; }
            if !std::io::stdin().is_terminal() {
                err.push_str(&format!("DENIED: non-interactive shell, cannot confirm '{tool}' on '{resource}'\n"));
                return false;
            }
        }
    }
    {
        let mut e = std::io::stderr().lock();
        let _ = write!(e, "\nTool requires permission:\n  Tool:     {tool}\n  Resource: {resource}\n\nChoose: [y]es once / [a]lways (persist allow) / [n]o / [d]eny-always\n> ");
        let _ = e.flush();
    }
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).unwrap_or(0) == 0 { return false; }
    let answer = answer.trim_end_matches(['\n', '\r']);
    match answer {
        "y" | "Y" | "yes" | "YES" => true,
        "a" | "A" | "always" | "ALWAYS" => add_cmd("permissions_allow", "allowlist", tool, resource, err) == 0,
        "d" | "D" | "deny" | "DENY" => { add_cmd("permissions_deny", "denylist", tool, resource, err); false }
        _ => false,
    }
}

/// confirm_permission <tool> <resource> [<yes_flag>] → true = aprobado.
/// yes=true auto-aprueba (nunca salta hard deny / deny del usuario).
/// Sin TTY + needs-confirm → deny.
pub fn confirm(tool: &str, resource: &str, yes: bool) -> bool {
    let mut e = String::new();
    let ok = confirm_to(tool, resource, yes, &mut e);
    eprint!("{e}");
    ok
}

/// `${CODER_YES:-0}` = "1"
pub fn coder_yes() -> bool { std::env::var("CODER_YES").map(|v| v == "1").unwrap_or(false) }

fn usage() -> String {
    format!("{}\n{}", t("Usage: coder permissions <subcommand> [args]", "Uso: coder permissions <subcommand> [args]"), "
Subcommands:
  list                                  List allowlist/denylist + hardcoded defaults.
  allow <tool> <pattern>                Add an allowlist entry.
  deny  <tool> <pattern>                Add a denylist entry.
  remove <allow|deny> <tool> <pattern>  Remove an entry.

Examples:
  coder permissions list
  coder permissions allow write_file '/tmp/*'
  coder permissions deny  bash_exec   '*curl evil.com*'
  coder permissions remove allow write_file '/tmp/*'
")
}

/// permissions_cli con salidas capturadas: (stdout, stderr, rc).
pub fn cli_to(args: &[String], out: &mut String, err: &mut String) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match sub {
        "list" => list_to(out, err),
        "allow" | "deny" => {
            if rest.len() != 2 {
                err.push_str(&format!("permissions {sub}: expected <tool> <pattern>\n"));
                err.push_str(&usage());
                return 2;
            }
            let (f, l) = if sub == "allow" { ("permissions_allow", "allowlist") } else { ("permissions_deny", "denylist") };
            add_cmd(f, l, &rest[0], &rest[1], err)
        }
        "remove" => {
            if rest.len() != 3 {
                err.push_str("permissions remove: expected <allow|deny> <tool> <pattern>\n");
                err.push_str(&usage());
                return 2;
            }
            remove_to(&rest[0], &rest[1], &rest[2], err)
        }
        "-h" | "--help" | "help" => { out.push_str(&usage()); 0 }
        "" => { err.push_str(&usage()); 2 }
        _ => {
            err.push_str(&format!("permissions: unknown subcommand '{sub}'\n"));
            err.push_str(&usage());
            2
        }
    }
}

/// permissions_cli (/permissions …). 0 ok, 1 error interno, 2 uso.
pub fn cli(args: &[String]) -> i32 {
    let (mut o, mut e) = (String::new(), String::new());
    let rc = cli_to(args, &mut o, &mut e);
    print!("{o}");
    eprint!("{e}");
    rc
}

#[cfg(all(test, unix))]
#[path = "tools/tests/permissions.rs"]
mod tests;
