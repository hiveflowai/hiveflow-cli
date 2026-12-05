//! Port de lib/agent/mcp_client.sh: cliente JSON-RPC 2.0 sobre stdio para
//! servidores MCP (una línea JSON por mensaje), descubrimiento/invocación de
//! tools, registro de cada tool MCP como proxy en `agent::tools`
//! (`mcp__<conn>__<tool>`), config `$CODER_MCP_CONFIG` y el CLI (/mcp …).
//!
//! Las conexiones viven en este proceso (hijo + hilo lector de su stdout); en
//! bash eran fifos + file descriptors del shell padre.
//!
//! Variables (leídas en cada llamada): CODER_MCP_TIMEOUT (30),
//! CODER_MCP_PROTOCOL_VERSION (2024-11-05), CODER_MCP_CLIENT_NAME (asis-coder),
//! CODER_MCP_CLIENT_VERSION (0.0.1), CODER_MCP_SERVER_STDERR_LOG,
//! CODER_MCP_TOOLS_LIST_MAX_PAGES (64), CODER_MCP_AUTOCONNECT (1).
use crate::agent::permissions::coder_config_dir;
use crate::agent::tools::{self, util::{dirname, mktemp_file}, ToolOutput};
use crate::core::i18n::t;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Resultado con salidas capturadas (stdout, stderr, rc), como una función de bash.
pub type Out = ToolOutput;

fn res(rc: i32, out: String, err: String) -> Out { ToolOutput { stdout: out, rc, stderr: err } }

fn env_or(k: &str, d: &str) -> String { std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into()) }

// ───────────────────────── registro de conexiones ─────────────────────────

struct Conn {
    pid: u32,
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Option<Receiver<String>>,
    next_id: u64,
}

/// (nombre, pid, conexión): el nombre y el pid fuera del candado de la conexión
/// para no bloquear búsquedas mientras otra petición espera respuesta.
type Entry = (String, u32, Arc<Mutex<Conn>>);
static CONNS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn find(name: &str) -> Option<Arc<Mutex<Conn>>> {
    CONNS.lock().unwrap().iter().find(|c| c.0 == name).map(|c| c.2.clone())
}

/// mcp_is_connected <name>
pub fn is_connected(name: &str) -> bool { !name.is_empty() && find(name).is_some() }

/// mcp_list_connections → (name, pid) en orden de conexión.
pub fn list_connections() -> Vec<(String, u32)> {
    CONNS.lock().unwrap().iter().map(|c| (c.0.clone(), c.1)).collect()
}

// ───────────────────────── framing JSON-RPC ─────────────────────────

/// `_mcp_build_request <id> <method> [params_json]`. Err = params no es JSON.
pub fn build_request(id: u64, method: &str, params: &str) -> Result<String, ()> {
    if method.is_empty() { return Err(()); }
    if params.is_empty() { return Ok(json!({"jsonrpc": "2.0", "id": id, "method": method}).to_string()); }
    let p: Value = serde_json::from_str(params).map_err(|_| ())?;
    Ok(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": p}).to_string())
}

/// `_mcp_build_notification <method> [params_json]`
pub fn build_notification(method: &str, params: &str) -> Result<String, ()> {
    if method.is_empty() { return Err(()); }
    if params.is_empty() { return Ok(json!({"jsonrpc": "2.0", "method": method}).to_string()); }
    let p: Value = serde_json::from_str(params).map_err(|_| ())?;
    Ok(json!({"jsonrpc": "2.0", "method": method, "params": p}).to_string())
}

#[derive(Debug, PartialEq)]
pub enum Msg { Response(String), Request(String), Notification, Invalid }

/// `jq -r .id`
fn id_str(v: &Value) -> String {
    match v { Value::String(s) => s.clone(), Value::Null => "null".into(), o => o.to_string() }
}

/// `_mcp_parse_message <line>`
pub fn parse_message(line: &str) -> Msg {
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(line) else { return Msg::Invalid };
    if o.get("jsonrpc") != Some(&Value::String("2.0".into())) { return Msg::Invalid; }
    let has = |k: &str| o.contains_key(k);
    if has("id") && (has("result") || has("error")) { Msg::Response(id_str(&o["id"])) }
    else if has("method") && has("id") { Msg::Request(id_str(&o["id"])) }
    else if has("method") { Msg::Notification }
    else { Msg::Invalid }
}

// ───────────────────────── transporte ─────────────────────────

fn write_line(c: &mut Conn, line: &str) -> bool {
    match c.stdin.as_mut() {
        Some(w) => writeln!(w, "{line}").and_then(|_| w.flush()).is_ok(),
        None => false,
    }
}

fn spawn(cmd: &str, args: &[String]) -> std::io::Result<(Child, Receiver<String>)> {
    let stderr = match std::env::var("CODER_MCP_SERVER_STDERR_LOG") {
        Ok(p) if !p.is_empty() => match std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            Ok(f) => Stdio::from(f),
            Err(_) => Stdio::null(),
        },
        _ => Stdio::null(),
    };
    // Windows: `npx`/`uvx`… son .cmd; se resuelven con which.
    let mut child = crate::core::shell::cmd(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(stderr).spawn()?;
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut r = std::io::BufReader::new(out);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    // `read -r` sin salto final en EOF → la línea se pierde (igual que bash).
                    if buf.last() != Some(&b'\n') { break; }
                    buf.pop();
                    if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() { break; }
                }
            }
        }
    });
    Ok((child, rx))
}

/// mcp_connect <name> <cmd> [args…]: lanza el servidor y hace el handshake
/// `initialize` → `notifications/initialized`. 0 ok, 1 fallo, 2 args inválidos / ya existe.
pub fn connect(name: &str, cmd: &str, args: &[String]) -> Out {
    if name.is_empty() || cmd.is_empty() {
        return res(2, String::new(), "mcp_connect: usage: mcp_connect <name> <cmd> [args...]\n".into());
    }
    if find(name).is_some() {
        return res(2, String::new(), format!("mcp_connect: connection '{name}' already exists\n"));
    }
    let mut err = String::new();
    match spawn(cmd, args) {
        Ok((child, rx)) => {
            let mut child = child;
            let stdin = child.stdin.take();
            let pid = child.id();
            let conn = Conn { pid, child, stdin, rx: Some(rx), next_id: 1 };
            CONNS.lock().unwrap().push((name.to_string(), pid, Arc::new(Mutex::new(conn))));
        }
        Err(_) => {
            // En bash el hijo muere al no poder ejecutar el comando y el handshake falla
            // sin más mensajes (la lectura ve EOF).
            err.push_str(&format!("mcp_connect: initialize handshake failed for '{name}'\n"));
            return res(1, String::new(), err);
        }
    }
    let init_params = json!({
        "protocolVersion": env_or("CODER_MCP_PROTOCOL_VERSION", "2024-11-05"),
        "capabilities": {},
        "clientInfo": {"name": env_or("CODER_MCP_CLIENT_NAME", "asis-coder"), "version": env_or("CODER_MCP_CLIENT_VERSION", "0.0.1")},
    }).to_string();
    let r = send_request(name, "initialize", &init_params);
    err.push_str(&r.stderr);
    if r.rc != 0 {
        err.push_str(&format!("mcp_connect: initialize handshake failed for '{name}'\n"));
        close(name);
        return res(1, String::new(), err);
    }
    if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(r.stdout.trim_end_matches('\n')) {
        if let Some(e) = o.get("error") {
            let m = e.get("message").filter(|m| !m.is_null() && **m != Value::Bool(false)).map(id_str).unwrap_or_else(|| "unknown".into());
            err.push_str(&format!("mcp_connect: initialize returned error: {m}\n"));
            close(name);
            return res(1, String::new(), err);
        }
    }
    let n = send_notification(name, "notifications/initialized", "{}");
    err.push_str(&n.stderr);
    res(0, String::new(), err)
}

/// mcp_send_request <name> <method> [params_json]: stdout = la línea de
/// respuesta cruda (+\n). 0 ok (incluye sobres de error JSON-RPC), 1 io/timeout, 2 args.
pub fn send_request(name: &str, method: &str, params: &str) -> Out {
    if name.is_empty() || method.is_empty() {
        return res(2, String::new(), "mcp_send_request: usage: mcp_send_request <name> <method> [params_json]\n".into());
    }
    let Some(conn) = find(name) else { return res(2, String::new(), format!("mcp_send_request: no such connection: {name}\n")) };
    let mut c = conn.lock().unwrap();
    let id = c.next_id;
    c.next_id += 1;
    let Ok(req) = build_request(id, method, params) else {
        return res(1, String::new(), "mcp_send_request: failed to build request\n".into());
    };
    if !write_line(&mut c, &req) {
        return res(1, String::new(), format!("mcp_send_request: write to '{name}' failed\n"));
    }
    let timeout = std::env::var("CODER_MCP_TIMEOUT").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 0.0).unwrap_or(30.0);
    let mut err = String::new();
    let want = id.to_string();
    loop {
        let line = match c.rx.as_ref().map(|rx| rx.recv_timeout(Duration::from_secs_f64(timeout))) {
            Some(Ok(l)) => l,
            Some(Err(RecvTimeoutError::Timeout)) | Some(Err(RecvTimeoutError::Disconnected)) | None => break,
        };
        if line.is_empty() { continue; }
        match parse_message(&line) {
            Msg::Response(mid) => {
                if mid == want { return res(0, format!("{line}\n"), err); }
                err.push_str(&format!("mcp_send_request: discarding response with id={mid} (waiting id={want})\n"));
            }
            Msg::Notification => err.push_str(&format!("mcp_send_request: discarding notification from '{name}'\n")),
            Msg::Request(mid) => err.push_str(&format!("mcp_send_request: discarding server->client request id={mid} from '{name}'\n")),
            Msg::Invalid => err.push_str(&format!("mcp_send_request: invalid message from '{name}': {line}\n")),
        }
    }
    err.push_str(&format!("mcp_send_request: timeout/EOF waiting for id={want} from '{name}'\n"));
    res(1, String::new(), err)
}

/// mcp_send_notification <name> <method> [params_json]
pub fn send_notification(name: &str, method: &str, params: &str) -> Out {
    if name.is_empty() || method.is_empty() {
        return res(2, String::new(), "mcp_send_notification: usage: mcp_send_notification <name> <method> [params_json]\n".into());
    }
    let Some(conn) = find(name) else { return res(2, String::new(), format!("mcp_send_notification: no such connection: {name}\n")) };
    let mut c = conn.lock().unwrap();
    let Ok(note) = build_notification(method, params) else {
        return res(1, String::new(), "mcp_send_notification: failed to build notification\n".into());
    };
    if !write_line(&mut c, &note) {
        return res(1, String::new(), format!("mcp_send_notification: write to '{name}' failed\n"));
    }
    res(0, String::new(), String::new())
}

/// mcp_close <name>: cierra stdin (EOF), SIGTERM con 3s de gracia, SIGKILL.
pub fn close(name: &str) -> Out {
    if name.is_empty() { return res(2, String::new(), "mcp_close: usage: mcp_close <name>\n".into()); }
    let Some(conn) = find(name) else { return res(2, String::new(), format!("mcp_close: no such connection: {name}\n")) };
    {
        let mut c = conn.lock().unwrap();
        c.stdin = None;
        c.rx = None;
        if matches!(c.child.try_wait(), Ok(None)) {
            crate::core::sys::terminate(c.pid);
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_secs(3) && matches!(c.child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            if matches!(c.child.try_wait(), Ok(None)) { let _ = c.child.kill(); }
        }
        let _ = c.child.wait();
    }
    CONNS.lock().unwrap().retain(|c| !Arc::ptr_eq(&c.2, &conn));
    res(0, String::new(), String::new())
}

// ───────────────────────── tools API ─────────────────────────

fn error_message(resp: &Value) -> Option<String> {
    let e = resp.as_object()?.get("error")?;
    Some(e.get("message").filter(|m| !matches!(m, Value::Null | Value::Bool(false))).map(id_str).unwrap_or_else(|| "unknown".into()))
}

/// mcp_list_tools <name>: stdout = array JSON de tools (acumulando páginas).
pub fn list_tools(name: &str) -> Out {
    if name.is_empty() { return res(2, String::new(), "mcp_list_tools: usage: mcp_list_tools <name>\n".into()); }
    if !is_connected(name) { return res(2, String::new(), format!("mcp_list_tools: no such connection: {name}\n")); }
    let max_pages: u64 = env_or("CODER_MCP_TOOLS_LIST_MAX_PAGES", "64").parse().unwrap_or(64);
    let mut acc: Vec<Value> = Vec::new();
    let mut cursor = String::new();
    let mut seen: Vec<String> = Vec::new();
    let mut pages = 0u64;
    let mut err = String::new();
    loop {
        let params = if cursor.is_empty() { "{}".to_string() } else { json!({"cursor": cursor}).to_string() };
        let r = send_request(name, "tools/list", &params);
        err.push_str(&r.stderr);
        if r.rc != 0 {
            err.push_str(&format!("mcp_list_tools: tools/list request failed for '{name}'\n"));
            return res(1, String::new(), err);
        }
        let resp: Value = serde_json::from_str(r.stdout.trim_end_matches('\n')).unwrap_or(Value::Null);
        if let Some(m) = error_message(&resp) {
            err.push_str(&format!("mcp_list_tools: server returned error: {m}\n"));
            return res(1, String::new(), err);
        }
        let Some(page) = resp.get("result").and_then(|r| r.get("tools")).and_then(|t| t.as_array()) else {
            err.push_str("mcp_list_tools: invalid response (result.tools is not an array)\n");
            return res(1, String::new(), err);
        };
        acc.extend(page.iter().cloned());
        cursor = match resp["result"].get("nextCursor") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
            Some(v) => id_str(v),
        };
        if cursor.is_empty() { break; }
        if seen.iter().any(|s| *s == cursor) {
            err.push_str(&format!("mcp_list_tools: server returned repeating cursor '{cursor}', aborting\n"));
            return res(1, String::new(), err);
        }
        seen.push(cursor.clone());
        pages += 1;
        if pages >= max_pages {
            err.push_str(&format!("mcp_list_tools: exceeded max pages ({max_pages}) for '{name}'\n"));
            return res(1, String::new(), err);
        }
    }
    res(0, format!("{}\n", Value::Array(acc)), err)
}

/// mcp_call_tool <name> <tool> [input_json]: stdout = `result.content` (JSON).
/// 0 ok, 1 isError / sobre de error / transporte, 2 args inválidos.
pub fn call_tool(name: &str, tool_name: &str, input_json: &str) -> Out {
    if name.is_empty() || tool_name.is_empty() {
        return res(2, String::new(), "mcp_call_tool: usage: mcp_call_tool <name> <tool_name> [input_json]\n".into());
    }
    if !is_connected(name) { return res(2, String::new(), format!("mcp_call_tool: no such connection: {name}\n")); }
    let input = if input_json.is_empty() { "{}" } else { input_json };
    let args = match serde_json::from_str::<Value>(input) {
        Ok(v @ Value::Object(_)) => v,
        _ => return res(2, String::new(), "mcp_call_tool: input must be a JSON object\n".into()),
    };
    let params = json!({"name": tool_name, "arguments": args}).to_string();
    let r = send_request(name, "tools/call", &params);
    let mut err = r.stderr.clone();
    if r.rc != 0 {
        err.push_str(&format!("mcp_call_tool: tools/call request failed for '{name}'\n"));
        return res(1, String::new(), err);
    }
    let resp: Value = serde_json::from_str(r.stdout.trim_end_matches('\n')).unwrap_or(Value::Null);
    if let Some(m) = error_message(&resp) {
        err.push_str(&format!("mcp_call_tool: server returned error for '{tool_name}': {m}\n"));
        return res(1, String::new(), err);
    }
    let result = resp.get("result");
    let content = match result.and_then(|r| r.get("content")) {
        Some(v) if !matches!(v, Value::Null | Value::Bool(false)) => v.clone(),
        _ => json!([]),
    };
    let is_error = result.and_then(|r| r.get("isError")) == Some(&Value::Bool(true));
    res(if is_error { 1 } else { 0 }, format!("{content}\n"), err)
}

// ───────────────────────── proxies en el registro de tools ─────────────────────────

struct Proxy { fn_name: String, conn: String, orig: String }

static PROXIES: Mutex<Vec<Proxy>> = Mutex::new(Vec::new());

/// `_mcp_sanitize_name`: cada byte fuera de [A-Za-z0-9_] → '_'.
pub fn sanitize_name(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'_' { b as char } else { '_' }).collect()
}

/// `_mcp_proxy_handler <fn_name> <input>`: textos unidos por "\n" si todo el
/// contenido es `type: text`; si no, el array JSON tal cual.
pub fn proxy_handler(fn_name: &str, input: &Value) -> ToolOutput {
    let found = PROXIES.lock().unwrap().iter().find(|p| p.fn_name == fn_name).map(|p| (p.conn.clone(), p.orig.clone()));
    let Some((conn, orig)) = found else { return ToolOutput::err(1, format!("_mcp_proxy_handler: unknown proxy: {fn_name}")) };
    if !is_connected(&conn) { return ToolOutput::err(1, format!("_mcp_proxy_handler: connection '{conn}' no longer active")); }
    let input = if input.is_null() { "{}".to_string() } else { input.to_string() };
    let r = call_tool(&conn, &orig, &input);
    let content = r.stdout.trim_end_matches('\n');
    let mut out = String::new();
    if !content.is_empty() {
        match serde_json::from_str::<Value>(content) {
            Ok(Value::Array(a)) if a.iter().all(|b| b.get("type") == Some(&Value::String("text".into()))) => {
                let texts: Vec<String> = a.iter().map(|b| match b.get("text") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(s)) => s.clone(),
                    Some(o) => o.to_string(),
                }).collect();
                out = format!("{}\n", texts.join("\n"));
            }
            _ => out = format!("{content}\n"),
        }
    }
    ToolOutput { stdout: out, rc: r.rc, stderr: r.stderr }
}

/// Definición guardada de un proxy (`_mcp_proxy_definition`).
pub fn proxy_definition(fn_name: &str) -> Option<Value> {
    if !PROXIES.lock().unwrap().iter().any(|p| p.fn_name == fn_name) { return None; }
    tools::definition(fn_name)
}

/// `_mcp_register_proxy <conn> <tool_def>`: 0 ok/ya registrado, 1 sin .name, 2 args.
pub fn register_proxy(conn: &str, tool_def: &Value) -> Out {
    if conn.is_empty() || tool_def.is_null() {
        return res(2, String::new(), "_mcp_register_proxy: usage: _mcp_register_proxy <conn> <tool_def_json>\n".into());
    }
    let orig = match tool_def.get("name") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(v) => id_str(v),
    };
    if orig.is_empty() {
        return res(1, String::new(), format!("_mcp_register_proxy: tool definition missing .name (conn={conn})\n"));
    }
    let desc = match tool_def.get("description") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(Value::String(s)) => s.trim_end_matches('\n').to_string(),
        Some(o) => crate::agent::tools::util::jq_raw(o).trim_end_matches('\n').to_string(),
    };
    let schema = match tool_def.get("inputSchema") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => json!({"type": "object"}),
        Some(v) => v.clone(),
    };
    let fn_name = format!("mcp__{}__{}", sanitize_name(conn), sanitize_name(&orig));
    if tools::get(&fn_name).is_some() { return res(0, String::new(), String::new()); }
    let def = json!({"name": fn_name, "description": desc, "input_schema": schema});
    PROXIES.lock().unwrap().push(Proxy { fn_name: fn_name.clone(), conn: conn.into(), orig });
    let n2 = fn_name.clone();
    tools::register(&fn_name, def, Arc::new(move |input: &Value| proxy_handler(&n2, input)));
    res(0, String::new(), String::new())
}

/// mcp_register_tools_for_connection <conn>: 0 ok (quizá parcial), 1 tools/list falló, 2 args.
pub fn register_tools_for_connection(conn: &str) -> Out {
    if conn.is_empty() {
        return res(2, String::new(), "mcp_register_tools_for_connection: usage: mcp_register_tools_for_connection <conn>\n".into());
    }
    if !is_connected(conn) { return res(2, String::new(), format!("mcp_register_tools_for_connection: no such connection: {conn}\n")); }
    let r = list_tools(conn);
    if r.rc != 0 { return res(1, String::new(), r.stderr); }
    let mut err = r.stderr;
    let arr: Vec<Value> = serde_json::from_str::<Value>(r.stdout.trim_end_matches('\n')).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    for d in arr { err.push_str(&register_proxy(conn, &d).stderr); }
    res(0, String::new(), err)
}

/// mcp_register_all_tools: registra las tools de cada conexión activa (silencioso, siempre ok).
pub fn register_all_tools() {
    for (name, _) in list_connections() { let _ = register_tools_for_connection(&name); }
}

/// mcp_unregister_tools_for_connection <conn>: quita sus proxies del registro.
pub fn unregister_tools_for_connection(conn: &str) -> Out {
    if conn.is_empty() { return res(2, String::new(), "mcp_unregister_tools_for_connection: usage: <conn>\n".into()); }
    let mut p = PROXIES.lock().unwrap();
    let removed: Vec<String> = p.iter().filter(|x| x.conn == conn).map(|x| x.fn_name.clone()).collect();
    p.retain(|x| x.conn != conn);
    drop(p);
    for n in removed { tools::unregister(&n); }
    res(0, String::new(), String::new())
}

/// Nombres de los proxies registrados (orden de registro).
pub fn proxy_names() -> Vec<String> { PROXIES.lock().unwrap().iter().map(|p| p.fn_name.clone()).collect() }

// ───────────────────────── config ─────────────────────────

/// mcp_config_path
pub fn config_path() -> String {
    match std::env::var("CODER_MCP_CONFIG") {
        Ok(p) if !p.is_empty() => p,
        _ => format!("{}/mcp.json", coder_config_dir()),
    }
}

/// `_mcp_config_load`: Err = JSON malformado.
fn config_load() -> Result<Value, ()> {
    match std::fs::read_to_string(config_path()) {
        Ok(s) if !s.is_empty() => serde_json::from_str(&s).map_err(|_| ()),
        _ => Ok(json!({"servers": {}})),
    }
}

/// `_mcp_config_write`: atómica, JSON compacto + "\n" (queda 0600 por mktemp).
fn config_write(v: &Value) -> bool {
    let p = config_path();
    let d = dirname(&p);
    if !std::path::Path::new(&d).is_dir() && std::fs::create_dir_all(&d).is_err() { return false; }
    let Ok(tmp) = mktemp_file(&format!("{p}.")) else { return false };
    if std::fs::write(&tmp, format!("{v}\n")).is_err() { let _ = std::fs::remove_file(&tmp); return false; }
    if std::fs::rename(&tmp, &p).is_err() { let _ = std::fs::remove_file(&tmp); return false; }
    true
}

/// mcp_config_init: crea `{"servers":{}}` si falta o está vacío.
pub fn config_init() -> bool {
    if std::fs::metadata(config_path()).map(|m| m.is_file() && m.len() > 0).unwrap_or(false) { return true; }
    config_write(&json!({"servers": {}}))
}

/// mcp_config_list_servers (orden alfabético, como `keys[]`). Err = malformado.
pub fn config_list_servers() -> Result<Vec<String>, ()> {
    let v = config_load()?;
    let mut k: Vec<String> = v.get("servers").and_then(|s| s.as_object()).map(|o| o.keys().cloned().collect()).unwrap_or_default();
    k.sort();
    Ok(k)
}

/// mcp_config_get_server <name>
pub fn config_get_server(name: &str) -> Option<Value> {
    if name.is_empty() { return None; }
    config_load().ok()?.get("servers")?.as_object()?.get(name).cloned()
}

/// `jq -r '(.args // []) | .[]'` → una entrada por línea (las que tienen saltos se parten).
fn server_args(server: &Value) -> Vec<String> {
    let Some(a) = server.get("args").and_then(|a| a.as_array()) else { return vec![] };
    let joined: Vec<String> = a.iter().map(|x| match x { Value::String(s) => s.clone(), o => id_str(o) }).collect();
    if joined.is_empty() { return vec![]; }
    joined.join("\n").split('\n').map(str::to_string).collect()
}

fn server_command(server: &Value) -> String {
    match server.get("command") { None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(), Some(v) => id_str(v) }
}

fn server_enabled(server: &Value) -> Value {
    match server.as_object() { Some(o) if o.contains_key("enabled") => o["enabled"].clone(), _ => Value::Bool(true) }
}

/// mcp_autoconnect_enabled_servers: conecta los servers `enabled: true` (o sin
/// la clave) del config MCP. Nunca falla; avisa a stderr.
pub fn autoconnect_enabled_servers() {
    let mut e = String::new();
    autoconnect_to(&mut e);
    eprint!("{e}");
}

pub fn autoconnect_to(err: &mut String) {
    if std::env::var("CODER_MCP_AUTOCONNECT").map(|v| v == "0").unwrap_or(false) { return; }
    let path = config_path();
    if !std::fs::metadata(&path).map(|m| m.is_file() && m.len() > 0).unwrap_or(false) { return; }
    let Ok(json) = config_load() else {
        err.push_str(&format!("mcp_autoconnect: malformed JSON in {path}; skipping autoconnect\n"));
        return;
    };
    let servers = match json.get("servers") {
        None | Some(Value::Null) => return,
        Some(Value::Object(o)) => o.clone(),
        _ => return,
    };
    // jq aborta todo si algún valor no es objeto (`has` falla).
    if servers.values().any(|v| !v.is_object()) { return; }
    let names: Vec<String> = servers.iter().filter(|(_, v)| server_enabled(v) == Value::Bool(true)).map(|(k, _)| k.clone()).collect();
    for name in names {
        if name.is_empty() || is_connected(&name) { continue; }
        let s = &servers[&name];
        let cmd = server_command(s);
        if cmd.is_empty() {
            err.push_str(&format!("mcp_autoconnect: server '{name}' has no command; skipping\n"));
            continue;
        }
        if connect(&name, &cmd, &server_args(s)).rc != 0 {
            err.push_str(&format!("mcp_autoconnect: failed to connect to '{name}' (cmd={cmd}); skipping\n"));
        }
    }
}

// ───────────────────────── CLI ─────────────────────────

fn valid_name(n: &str) -> bool { !n.is_empty() && !n.chars().any(|c| c.is_whitespace() || c == '/') }

fn usage() -> String {
    format!("{}\n{}", t("Usage: coder mcp <subcommand> [args]", "Uso: coder mcp <subcommand> [args]"), "
Subcommands:
  list                              List configured MCP servers.
  add <name> <cmd> [args...]        Register a server (default enabled).
                                    Use --force to overwrite an existing entry.
  remove <name>                     Delete a server from the config.
  test <name>                       Connect, run tools/list, disconnect.

Examples:
  coder mcp list
  coder mcp add fs npx -y @modelcontextprotocol/server-filesystem /tmp
  coder mcp add github node /opt/mcp-github/index.js
  coder mcp remove fs
  coder mcp test fs
")
}

fn pad(s: &str, w: usize) -> String { if s.len() >= w { s.to_string() } else { format!("{s}{}", " ".repeat(w - s.len())) } }

fn tsv(s: &str) -> String { s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r") }

/// mcp_cli con salidas capturadas. 0 ok, 1 interno, 2 uso.
pub fn cli_to(args: &[String], out: &mut String, err: &mut String) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match sub {
        "list" => {
            if !rest.is_empty() { err.push_str("mcp list: unexpected arguments\n"); err.push_str(&usage()); return 2; }
            let Ok(json) = config_load() else { err.push_str(&format!("mcp list: malformed JSON in {}\n", config_path())); return 1; };
            let mut rows = Vec::new();
            if let Some(Value::Object(m)) = json.get("servers") {
                for (k, v) in m {
                    let Some(o) = v.as_object() else { rows.clear(); break };
                    let enabled = if o.contains_key("enabled") { id_str(&o["enabled"]) } else { "true".into() };
                    let args = o.get("args").and_then(|a| a.as_array()).map(|a| a.iter().map(|x| match x { Value::String(s) => s.clone(), Value::Null => String::new(), o => o.to_string() }).collect::<Vec<_>>().join(" ")).unwrap_or_default();
                    rows.push([tsv(k), tsv(&enabled), tsv(&server_command(v)), tsv(&args)]);
                }
            }
            if rows.is_empty() { out.push_str("(no MCP servers configured)\n"); return 0; }
            out.push_str(&format!("{} {} {} {}\n", pad("NAME", 20), pad("ENABLED", 8), pad("COMMAND", 20), "ARGS"));
            for r in rows { out.push_str(&format!("{} {} {} {}\n", pad(&r[0], 20), pad(&r[1], 8), pad(&r[2], 20), r[3])); }
            0
        }
        "add" => {
            let force = rest.iter().any(|a| a == "--force" || a == "-f");
            let pos: Vec<&String> = rest.iter().filter(|a| *a != "--force" && *a != "-f").collect();
            if pos.len() < 2 { err.push_str("mcp add: expected <name> <cmd> [args...]\n"); err.push_str(&usage()); return 2; }
            let (name, cmd) = (pos[0].as_str(), pos[1].as_str());
            if !valid_name(name) { err.push_str(&format!("mcp add: invalid server name '{name}' (no whitespace or slash)\n")); return 2; }
            if cmd.is_empty() { err.push_str("mcp add: command cannot be empty\n"); return 2; }
            if !config_init() { err.push_str(&format!("mcp add: cannot initialize config at {}\n", config_path())); return 1; }
            let Ok(mut json) = config_load() else { err.push_str(&format!("mcp add: malformed JSON in {}\n", config_path())); return 1; };
            let exists = json.get("servers").and_then(|s| s.as_object()).map(|o| o.contains_key(name)).unwrap_or(false);
            if exists && !force { err.push_str(&format!("mcp add: server '{name}' already exists (use --force to overwrite)\n")); return 1; }
            // printf '%s\n' args | jq -R . | jq -s -c .  (una entrada por línea)
            let extra: Vec<Value> = if pos.len() > 2 {
                pos[2..].iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n").split('\n').map(|s| Value::String(s.into())).collect()
            } else { vec![] };
            let ok = (|| {
                let root = json.as_object_mut()?;
                let s = root.entry("servers").or_insert(Value::Null);
                if matches!(s, Value::Null | Value::Bool(false)) { *s = json!({}); }
                s.as_object_mut()?.insert(name.into(), json!({"command": cmd, "args": extra, "enabled": true}));
                Some(())
            })();
            if ok.is_none() { err.push_str("mcp add: jq transform failed\n"); return 1; }
            if !config_write(&json) { err.push_str(&format!("mcp add: failed to write {}\n", config_path())); return 1; }
            out.push_str(&format!("{}: {name}\n", if exists { "updated" } else { "added" }));
            0
        }
        "remove" => {
            if rest.len() != 1 { err.push_str("mcp remove: expected <name>\n"); err.push_str(&usage()); return 2; }
            let name = rest[0].as_str();
            if !valid_name(name) { err.push_str(&format!("mcp remove: invalid server name '{name}'\n")); return 2; }
            let Ok(mut json) = config_load() else { err.push_str(&format!("mcp remove: malformed JSON in {}\n", config_path())); return 1; };
            let exists = json.get("servers").and_then(|s| s.as_object()).map(|o| o.contains_key(name)).unwrap_or(false);
            if !exists { err.push_str(&format!("mcp remove: no such server '{name}'\n")); return 1; }
            if let Some(o) = json.get_mut("servers").and_then(|s| s.as_object_mut()) { o.shift_remove(name); }
            if !config_write(&json) { err.push_str(&format!("mcp remove: failed to write {}\n", config_path())); return 1; }
            out.push_str(&format!("removed: {name}\n"));
            0
        }
        "test" => {
            if rest.len() != 1 { err.push_str("mcp test: expected <name>\n"); err.push_str(&usage()); return 2; }
            let name = rest[0].as_str();
            let Some(server) = config_get_server(name) else { err.push_str(&format!("mcp test: no such server '{name}'\n")); return 1; };
            let cmd = server_command(&server);
            if cmd.is_empty() { err.push_str(&format!("mcp test: server '{name}' has no command\n")); return 1; }
            if server_enabled(&server) != Value::Bool(true) { err.push_str(&format!("WARN: server '{name}' is disabled (testing anyway)\n")); }
            let sargs = server_args(&server);
            out.push_str(&format!("Connecting to '{name}' ({cmd}{})...\n", if sargs.is_empty() { String::new() } else { format!(" {}", sargs.join(" ")) }));
            let c = connect(name, &cmd, &sargs);
            err.push_str(&c.stderr);
            if c.rc != 0 { err.push_str("mcp test: connection failed\n"); return 1; }
            let l = list_tools(name);
            err.push_str(&l.stderr);
            if l.rc != 0 {
                err.push_str(&format!("mcp test: tools/list failed (rc={})\n", l.rc));
                close(name);
                return 1;
            }
            let arr: Vec<Value> = serde_json::from_str::<Value>(l.stdout.trim_end_matches('\n')).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            out.push_str(&format!("OK: {} tool(s) discovered\n", arr.len()));
            for d in &arr {
                let desc = match d.get("description") { None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(), Some(v) => id_str(v) };
                out.push_str(&format!("  - {}\t{desc}\n", id_str(d.get("name").unwrap_or(&Value::Null))));
            }
            close(name);
            0
        }
        "-h" | "--help" | "help" => { out.push_str(&usage()); 0 }
        "" => { err.push_str(&usage()); 2 }
        _ => { err.push_str(&format!("mcp: unknown subcommand '{sub}'\n")); err.push_str(&usage()); 2 }
    }
}

/// mcp_cli (/mcp …). 0 ok, 1 interno, 2 uso.
pub fn cli(args: &[String]) -> i32 {
    let (mut o, mut e) = (String::new(), String::new());
    let rc = cli_to(args, &mut o, &mut e);
    print!("{o}");
    eprint!("{e}");
    rc
}

#[cfg(all(test, unix))]
#[path = "tools/tests/mcp_client.rs"]
mod tests;
