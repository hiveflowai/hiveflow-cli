//! Port de lib/agent/hooks.sh: hooks pre/post del dispatch de tools agentic.
//!
//! Config: `$CODER_HOOKS_CONFIG` (default `$CONFIG_DIR/hooks.json`):
//!   { "tool_pre": { "<tool>": ["cmd", …], "*": [...] }, "tool_post": { … } }
//! Cada hook corre con `bash -c` y recibe CODER_HOOK_EVENT/TOOL/INPUT/EXIT/OUTPUT.
//! Solo observan: sus fallos se reportan a stderr y nunca cambian el rc.
use crate::agent::permissions::coder_config_dir;
use crate::agent::tools::util::{dirname, mktemp_file};
use crate::core::i18n::t;
use serde_json::{json, Value};

/// hooks_config_path
pub fn config_path() -> String {
    match std::env::var("CODER_HOOKS_CONFIG") {
        Ok(p) if !p.is_empty() => p,
        _ => format!("{}/hooks.json", coder_config_dir()),
    }
}

const EMPTY: &str = "{\"tool_pre\":{},\"tool_post\":{}}";

/// hooks_init: crea el config vacío si falta.
pub fn init() -> bool {
    let p = config_path();
    if std::fs::create_dir_all(dirname(&p)).is_err() { return false; }
    if !std::path::Path::new(&p).is_file() { return std::fs::write(&p, format!("{EMPTY}\n")).is_ok(); }
    true
}

fn valid_event(e: &str) -> bool { e == "tool_pre" || e == "tool_post" }

fn env_num(k: &str, d: usize) -> usize {
    std::env::var(k).ok().filter(|v| !v.is_empty()).and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// `jq -r` de un elemento de la lista (los strings con saltos de línea se
/// parten en varias líneas, igual que `while read` en bash).
fn raw_lines(v: &Value) -> Vec<String> {
    let s = match v { Value::String(s) => s.clone(), Value::Null => "null".into(), o => serde_json::to_string_pretty(o).unwrap_or_default() };
    s.split('\n').map(str::to_string).collect()
}

/// hooks_list_for <event> [tool]: comandos en orden (los de la tool y luego "*").
/// Err(2) = evento inválido. Config ausente o JSON malformado → lista vacía.
pub fn list_for(event: &str, tool: &str) -> Result<Vec<String>, i32> {
    if !valid_event(event) {
        crate::agent::tools::util::eprint_raw(&format!("hooks_list_for: invalid event: {event}\n"));
        return Err(2);
    }
    let p = config_path();
    let Ok(s) = std::fs::read_to_string(&p) else { return Ok(vec![]) };
    if s.is_empty() { return Ok(vec![]); }
    let Ok(root) = serde_json::from_str::<Value>(&s) else { return Ok(vec![]) };
    // `(.[$ev][$tool] // []) + (.[$ev]["*"] // [])`: cualquier error de tipos en jq → nada.
    let ev = match &root { Value::Object(o) => o.get(event).cloned().unwrap_or(Value::Null), _ => return Ok(vec![]) };
    let get = |k: &str| -> Result<Vec<Value>, ()> {
        let v = match &ev { Value::Object(o) => o.get(k).cloned().unwrap_or(Value::Null), Value::Null => Value::Null, _ => return Err(()) };
        match v { Value::Null | Value::Bool(false) => Ok(vec![]), Value::Array(a) => Ok(a), _ => Err(()) }
    };
    let mut items = Vec::new();
    if !tool.is_empty() {
        match get(tool) { Ok(a) => items.extend(a), Err(_) => return Ok(vec![]) }
    }
    match get("*") { Ok(a) => items.extend(a), Err(_) => return Ok(vec![]) }
    Ok(items.iter().flat_map(raw_lines).collect())
}

/// `${s:0:N}` (por caracteres).
fn cut(s: &str, n: usize) -> String {
    if s.chars().count() > n { s.chars().take(n).collect() } else { s.to_string() }
}

/// hooks_run <event> <tool> [input_json] [exit_code] [output]
/// 0 ok (los fallos de hooks nunca se propagan), 2 solo con entradas inválidas.
pub fn run(event: &str, tool: &str, input_json: &str, exit_code: Option<i32>, output: Option<&str>) -> i32 {
    if !valid_event(event) {
        crate::agent::tools::util::eprint_raw(&format!("hooks_run: invalid event: {event}\n"));
        return 2;
    }
    if tool.is_empty() {
        crate::agent::tools::util::eprint_raw("hooks_run: tool name empty\n");
        return 2;
    }
    let hooks = list_for(event, tool).unwrap_or_default();
    if hooks.iter().all(|h| h.is_empty()) { return 0; }
    let input = cut(input_json, env_num("CODER_HOOK_INPUT_MAX", 4096));
    let output = cut(output.unwrap_or(""), env_num("CODER_HOOK_OUTPUT_MAX", 4096));
    let exit = exit_code.map(|c| c.to_string()).unwrap_or_default();
    for cmd in hooks.iter().filter(|c| !c.is_empty()) {
        exec_one(event, tool, &input, &exit, &output, cmd);
    }
    0
}

/// `_hooks_exec_one`: stdout+stderr del hook capturados; solo se muestran si falla.
/// El límite CODER_HOOK_TIMEOUT se aplica, como en bash, solo si hay `timeout`
/// o `gtimeout` en PATH (rc 124 al vencer).
fn exec_one(event: &str, tool: &str, input: &str, exit: &str, output: &str, cmd: &str) {
    use crate::agent::tools::util::{exit_code, in_path};
    use std::process::Stdio;
    use wait_timeout::ChildExt;
    let Ok(f) = tempfile::tempfile() else { return };
    let Ok(f2) = f.try_clone() else { return };
    let Ok(f3) = f.try_clone() else { return };
    // Los hooks son bash: en Windows sin Git Bash se avisa una vez y no se corren.
    let mut c = match crate::core::shell::command(cmd, crate::core::shell::Fallback::None, "hooks") {
        Ok(c) => c,
        Err(e) => {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| eprintln!("hooks: {e}"));
            return;
        }
    };
    c.env("CODER_HOOK_EVENT", event).env("CODER_HOOK_TOOL", tool)
        .env("CODER_HOOK_INPUT", input).env("CODER_HOOK_EXIT", exit).env("CODER_HOOK_OUTPUT", output)
        .stdout(Stdio::from(f2)).stderr(Stdio::from(f3));
    let Ok(mut child) = c.spawn() else { return };
    let limit = std::env::var("CODER_HOOK_TIMEOUT").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "10".into());
    let enforce = in_path("timeout") || in_path("gtimeout");
    let rc = match (enforce, limit.parse::<f64>()) {
        (true, Ok(secs)) if secs > 0.0 => match child.wait_timeout(std::time::Duration::from_secs_f64(secs)) {
            Ok(Some(st)) => exit_code(st),
            _ => { crate::core::sys::terminate(child.id()); let _ = child.wait(); 124 }
        },
        _ => child.wait().map(exit_code).unwrap_or(1),
    };
    if rc != 0 {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = f;
        let mut buf = Vec::new();
        let _ = f.seek(SeekFrom::Start(0));
        let _ = f.read_to_end(&mut buf);
        let mut msg = format!("hooks: {event} hook for '{tool}' failed (rc={rc}): {cmd}\n");
        if !buf.is_empty() {
            let s = String::from_utf8_lossy(&buf);
            for l in s.strip_suffix('\n').unwrap_or(&s).split('\n') { msg.push_str(&format!("  {l}\n")); }
        }
        crate::agent::tools::util::eprint_raw(&msg);
    }
}

fn usage() -> String {
    format!("{}\n{}", t("Usage: coder hooks <subcommand> [args]", "Uso: coder hooks <subcommand> [args]"), r#"
Subcommands:
  list                                    List registered hooks (event, tool, index, command).
  add <event> <tool> <cmd>                Append a hook command. Event = tool_pre | tool_post.
                                          Tool = registered name or "*" for wildcard.
  remove <event> <tool> <index|--all>     Remove the hook at <index> (1-based) for that
                                          event/tool, or remove every hook for that tool.

Examples:
  coder hooks list
  coder hooks add tool_pre  read_file  'echo "READ $CODER_HOOK_INPUT" >> /tmp/audit.log'
  coder hooks add tool_post '*'        'logger -t coder "rc=$CODER_HOOK_EXIT tool=$CODER_HOOK_TOOL"'
  coder hooks remove tool_pre read_file 1
  coder hooks remove tool_post '*' --all
"#)
}

/// `_hooks_cli_load`: config actual (o el esquema vacío). Err = JSON malformado.
fn load() -> Result<Value, ()> {
    let p = config_path();
    match std::fs::read_to_string(&p) {
        Ok(s) if !s.is_empty() => serde_json::from_str(&s).map_err(|_| ()),
        _ => Ok(serde_json::from_str(EMPTY).unwrap()),
    }
}

/// `_hooks_cli_write`: escritura atómica, JSON compacto + "\n" (como `jq -c`).
fn write(v: &Value) -> bool {
    let p = config_path();
    let Ok(tmp) = mktemp_file(&format!("{}/tmp.", std::env::temp_dir().to_string_lossy().trim_end_matches('/'))) else { return false };
    if std::fs::write(&tmp, serde_json::to_string(v).unwrap_or_default() + "\n").is_err() { let _ = std::fs::remove_file(&tmp); return false; }
    if std::fs::rename(&tmp, &p).is_err() {
        // mv entre sistemas de archivos: copiar y borrar.
        let ok = std::fs::copy(&tmp, &p).is_ok();
        let _ = std::fs::remove_file(&tmp);
        return ok;
    }
    true
}

/// `@tsv` de jq.
fn tsv(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

/// printf '%-Ns' (relleno por bytes, como printf de bash).
fn pad(s: &str, w: usize) -> String {
    let n = s.len();
    if n >= w { s.to_string() } else { format!("{s}{}", " ".repeat(w - n)) }
}

fn list_rows(v: &Value) -> Option<Vec<[String; 4]>> {
    let mut rows = Vec::new();
    for ev in ["tool_pre", "tool_post"] {
        let m = match v.get(ev) { None | Some(Value::Null) => continue, Some(Value::Object(m)) => m, _ => return None };
        for (tool, cmds) in m {
            let arr = match cmds { Value::Null => continue, Value::Array(a) => a, _ => return None };
            for (i, c) in arr.iter().enumerate() {
                let cs = match c { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), Value::Bool(b) => b.to_string(), Value::Null => String::new(), _ => return None };
                rows.push([ev.to_string(), tsv(tool), (i + 1).to_string(), tsv(&cs)]);
            }
        }
    }
    Some(rows)
}

/// hooks_cli con salidas capturadas.
pub fn cli_to(args: &[String], out: &mut String, err: &mut String) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match sub {
        "list" => {
            if !rest.is_empty() {
                err.push_str("hooks list: unexpected arguments\n");
                err.push_str(&usage());
                return 2;
            }
            let Ok(json) = load() else {
                err.push_str(&format!("hooks list: malformed JSON in {}\n", config_path()));
                return 1;
            };
            let rows = if json.is_object() { list_rows(&json).unwrap_or_default() } else { vec![] };
            if rows.is_empty() { out.push_str("(no hooks registered)\n"); return 0; }
            out.push_str(&format!("{} {} {} {}\n", pad("EVENT", 10), pad("TOOL", 20), pad("#", 4), "COMMAND"));
            for r in rows {
                out.push_str(&format!("{} {} {} {}\n", pad(&r[0], 10), pad(&r[1], 20), pad(&r[2], 4), r[3]));
            }
            0
        }
        "add" => {
            if rest.len() != 3 {
                err.push_str("hooks add: expected <event> <tool> <cmd>\n");
                err.push_str(&usage());
                return 2;
            }
            let (event, tool, cmd) = (&rest[0], &rest[1], &rest[2]);
            if !valid_event(event) {
                err.push_str(&format!("hooks add: invalid event '{event}' (expected tool_pre or tool_post)\n"));
                return 2;
            }
            if tool.is_empty() { err.push_str("hooks add: tool name cannot be empty\n"); return 2; }
            if cmd.is_empty() { err.push_str("hooks add: command cannot be empty\n"); return 2; }
            if !init() {
                err.push_str(&format!("hooks add: cannot initialize config at {}\n", config_path()));
                return 1;
            }
            let Ok(mut json) = load() else {
                err.push_str(&format!("hooks add: malformed JSON in {}\n", config_path()));
                return 1;
            };
            // `.[$ev] = (.[$ev] // {}) | .[$ev][$tool] = ((.[$ev][$tool] // []) + [$cmd])`
            let ok = (|| {
                let root = json.as_object_mut()?;
                let evv = root.entry(event.clone()).or_insert(Value::Null);
                if evv.is_null() || *evv == Value::Bool(false) { *evv = json!({}); }
                let m = evv.as_object_mut()?;
                let tv = m.entry(tool.clone()).or_insert(Value::Null);
                if tv.is_null() || *tv == Value::Bool(false) { *tv = json!([]); }
                tv.as_array_mut()?.push(Value::String(cmd.clone()));
                Some(())
            })();
            if ok.is_none() { err.push_str("hooks add: jq transform failed\n"); return 1; }
            if !write(&json) {
                err.push_str(&format!("hooks add: failed to write {}\n", config_path()));
                return 1;
            }
            out.push_str(&format!("added: {event} {tool} {cmd}\n"));
            0
        }
        "remove" => {
            if rest.len() != 3 {
                err.push_str("hooks remove: expected <event> <tool> <index|--all>\n");
                err.push_str(&usage());
                return 2;
            }
            let (event, tool, selector) = (&rest[0], &rest[1], &rest[2]);
            if !valid_event(event) {
                err.push_str(&format!("hooks remove: invalid event '{event}' (expected tool_pre or tool_post)\n"));
                return 2;
            }
            if tool.is_empty() { err.push_str("hooks remove: tool name cannot be empty\n"); return 2; }
            let Ok(mut json) = load() else {
                err.push_str(&format!("hooks remove: malformed JSON in {}\n", config_path()));
                return 1;
            };
            let count = json.get(event.as_str()).and_then(|e| e.get(tool.as_str())).map(|v| match v {
                Value::Array(a) => a.len(),
                Value::Object(o) => o.len(),
                Value::String(s) => s.chars().count(),
                _ => 0,
            }).unwrap_or(0);
            if count == 0 {
                err.push_str(&format!("hooks remove: no hooks registered for {event} {tool}\n"));
                return 1;
            }
            if selector == "--all" {
                if let Some(m) = json.get_mut(event.as_str()).and_then(|e| e.as_object_mut()) { m.shift_remove(tool.as_str()); }
            } else {
                if selector.is_empty() || !selector.bytes().all(|b| b.is_ascii_digit()) {
                    err.push_str(&format!("hooks remove: index must be a positive integer or --all (got '{selector}')\n"));
                    return 2;
                }
                let n = selector.parse::<u128>().unwrap_or(u128::MAX);
                if n < 1 || n > count as u128 {
                    err.push_str(&format!("hooks remove: index {selector} out of range (have {count} hook(s) for {event} {tool})\n"));
                    return 1;
                }
                let ok = (|| {
                    let m = json.get_mut(event.as_str())?.as_object_mut()?;
                    let a = m.get_mut(tool.as_str())?.as_array_mut()?;
                    a.remove((n - 1) as usize);
                    if a.is_empty() { m.shift_remove(tool.as_str()); }
                    Some(())
                })();
                if ok.is_none() { err.push_str("hooks remove: jq transform failed\n"); return 1; }
            }
            if !write(&json) {
                err.push_str(&format!("hooks remove: failed to write {}\n", config_path()));
                return 1;
            }
            if selector == "--all" {
                out.push_str(&format!("removed: {event} {tool} ({count} hook(s))\n"));
            } else {
                out.push_str(&format!("removed: {event} {tool} #{selector}\n"));
            }
            0
        }
        "-h" | "--help" | "help" => { out.push_str(&usage()); 0 }
        "" => { err.push_str(&usage()); 2 }
        _ => {
            err.push_str(&format!("hooks: unknown subcommand '{sub}'\n"));
            err.push_str(&usage());
            2
        }
    }
}

/// hooks_cli (/hooks …). 0 ok, 1 error interno, 2 uso.
pub fn cli(args: &[String]) -> i32 {
    let (mut o, mut e) = (String::new(), String::new());
    let rc = cli_to(args, &mut o, &mut e);
    print!("{o}");
    eprint!("{e}");
    rc
}

#[cfg(all(test, unix))]
#[path = "tools/tests/hooks.rs"]
mod tests;
