//! Port de lib/agent/tool_calling.sh — el motor agentic: despacho de tools
//! (hooks pre/post, paralelismo), adaptadores Anthropic / OpenAI / Gemini con su
//! loop ReAct (`agentic_loop_<provider>_continue`), reparación y compactación
//! del historial, tracking de tokens, modo interactivo multi-turn y expansión de
//! slash commands.
//!
//! Convenciones iguales a bash:
//! - El texto del modelo se escribe en `out` (stdout en bash); diagnósticos a stderr.
//! - Códigos: 0 fin natural, 1 error (API, key, cap, stop_reason raro), 2 argumento
//!   inválido, 3 detenido con Esc (solo interactivo).
//! - El historial final queda en [`agentic_messages`] (CODER_AGENTIC_MESSAGES).
//! - Tokens acumulados en las env vars `CODER_TOKENS_IN` / `CODER_TOKENS_OUT`.
//! - Mismas env vars: ANTHROPIC_API_KEY/claude_api_key, ANTHROPIC_MESSAGES_URL,
//!   ANTHROPIC_VERSION_HEADER, CODER_CLAUDE_MODEL, CODER_CLAUDE_MAX_TOKENS,
//!   OPENAI_API_KEY/chatgpt_api_key, OPENAI_CHAT_COMPLETIONS_URL, CODER_OPENAI_MODEL,
//!   CODER_OPENAI_MAX_TOKENS, GEMINI_API_KEY/gemini_api_key, GEMINI_BASE_URL,
//!   CODER_GEMINI_MODEL, CODER_GEMINI_MAX_TOKENS, TOOL_LOOP_MAX_ITERATIONS,
//!   CODER_TOOL_PARALLEL, CODER_SYSTEM_PROMPT, CODER_AGENT_TOOLS, CODER_AGENT_TRACE,
//!   CODER_COMPACT_CHARS, CODER_COMPACT_KEEP, CODER_RESUME_SESSION_ID, CODER_SESSION_LABEL.
use crate::agent::{hooks, sessions, tools};
use crate::core::i18n::{is_es, t};
use serde_json::{json, Value};
use std::io::{BufRead, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// CODER_AGENTIC_TOOLS_BANNER
pub const TOOLS_BANNER: &str = "read_file, write_file, edit_file, bash_exec, web_fetch, grep_search, glob_files, subagent";

static LAST_MESSAGES: Mutex<String> = Mutex::new(String::new());
static INTERACTIVE: AtomicBool = AtomicBool::new(false);
static PENDING: Mutex<String> = Mutex::new(String::new());
static LLM_CHOICE: Mutex<String> = Mutex::new(String::new());

/// CODER_AGENTIC_MESSAGES: el historial (JSON) que dejó el último `*_continue`.
pub fn agentic_messages() -> String {
    let m = LAST_MESSAGES.lock().unwrap().clone();
    if m.is_empty() { "[]".into() } else { m }
}
pub fn set_agentic_messages(s: &str) { *LAST_MESSAGES.lock().unwrap() = s.to_string(); }
fn set_msgs(v: &Value) { set_agentic_messages(&v.to_string()); }

/// CODER_AGENT_INTERACTIVE
pub fn set_interactive(on: bool) { INTERACTIVE.store(on, Ordering::Relaxed); }
pub fn interactive() -> bool { INTERACTIVE.load(Ordering::Relaxed) }

/// `llm_choice` (claude | chatgpt | gemini) que fija hf_agent_env.
pub fn llm_choice() -> String { LLM_CHOICE.lock().unwrap().clone() }
pub fn set_llm_choice(p: &str) { *LLM_CHOICE.lock().unwrap() = p.to_string(); }

fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn env_or(k: &str, d: &str) -> String { let v = env(k); if v.is_empty() { d.to_string() } else { v } }

// ───────────────────────── jq helpers ─────────────────────────

/// Salida de `jq -r` para un valor.
fn jq_raw(v: &Value) -> String {
    match v { Value::String(s) => s.clone(), o => o.to_string() }
}
/// Valor "verdadero" para el operador `//` de jq.
fn truthy(v: Option<&Value>) -> Option<&Value> {
    match v { None | Some(Value::Null) | Some(Value::Bool(false)) => None, x => x }
}
/// `jq -e .`: JSON válido y distinto de null/false.
fn parse_jq_e(s: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(s.trim()).ok()?;
    truthy(Some(&v)).cloned()
}
/// `$(...)` de bash: quita los saltos de línea finales.
fn trim_nl(s: &str) -> String { s.trim_end_matches('\n').to_string() }

// ───────────────────────── tokens ─────────────────────────

fn env_num(k: &str) -> i64 { env(k).parse().unwrap_or(0) }
fn usage_num(v: &Value, paths: &[&[&str]]) -> i64 {
    for p in paths {
        let mut cur = Some(v);
        for k in *p { cur = cur.and_then(|c| c.get(*k)); }
        if let Some(x) = truthy(cur) {
            let s = jq_raw(x);
            return if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) { s.parse().unwrap_or(0) } else { 0 };
        }
    }
    0
}

/// _agentic_track_usage <response_json>: suma tokens (shape anthropic/openai/gemini)
/// a CODER_TOKENS_IN / CODER_TOKENS_OUT. Best-effort.
pub fn track_usage(resp: &str) {
    let Ok(v) = serde_json::from_str::<Value>(resp.trim()) else { return };
    let tin = usage_num(&v, &[&["usage", "input_tokens"], &["usage", "prompt_tokens"], &["usageMetadata", "promptTokenCount"]]);
    let tout = usage_num(&v, &[&["usage", "output_tokens"], &["usage", "completion_tokens"], &["usageMetadata", "candidatesTokenCount"]]);
    std::env::set_var("CODER_TOKENS_IN", (env_num("CODER_TOKENS_IN") + tin).to_string());
    std::env::set_var("CODER_TOKENS_OUT", (env_num("CODER_TOKENS_OUT") + tout).to_string());
}

/// (CODER_TOKENS_IN, CODER_TOKENS_OUT)
pub fn tokens() -> (i64, i64) { (env_num("CODER_TOKENS_IN"), env_num("CODER_TOKENS_OUT")) }

// ───────────────────────── despacho ─────────────────────────

/// Resultado de dispatch_tool: rc, stdout del handler y el diagnóstico que
/// bash escribe a stderr cuando el despacho falla antes del handler.
#[derive(Debug, Clone, PartialEq)]
pub struct Dispatch { pub rc: i32, pub stdout: String, pub diag: String }

impl Dispatch {
    /// `$(dispatch_tool … 2>&1)`: lo que ve el modelo (sin saltos finales).
    pub fn combined(&self) -> String {
        let mut s = self.stdout.clone();
        if !self.diag.is_empty() { if !s.is_empty() && !s.ends_with('\n') { s.push('\n'); } s.push_str(&self.diag); }
        trim_nl(&s)
    }
}

fn dispatch_inner(name: &str, input_json: &str, with_hooks: bool) -> Dispatch {
    let fail = |rc: i32, d: String| Dispatch { rc, stdout: String::new(), diag: d };
    if name.is_empty() { return fail(2, "dispatch_tool: missing tool name".into()); }
    let Some(tool) = tools::get(name) else { return fail(1, format!("dispatch_tool: tool not registered: {name}")) };
    let input_json = if input_json.is_empty() { "{}" } else { input_json };
    let Some(input) = parse_jq_e(input_json) else {
        return fail(2, format!("dispatch_tool: invalid JSON input for tool '{name}'"));
    };
    if with_hooks { hooks::run("tool_pre", name, input_json, None, None); }
    let out = (tool.handler)(&input);
    if with_hooks { hooks::run("tool_post", name, input_json, Some(out.rc), Some(&trim_nl(&out.stdout))); }
    Dispatch { rc: out.rc, stdout: out.stdout, diag: out.stderr }
}

/// dispatch_tool <name> <input_json>: handler con hooks tool_pre/tool_post
/// (los fallos de hooks nunca cambian el rc). Input vacío → `{}`.
pub fn dispatch_tool(name: &str, input_json: &str) -> Dispatch {
    let d = dispatch_inner(name, input_json, true);
    if !d.diag.is_empty() { eprintln!("{}", d.diag); }
    d
}

/// Un job de `_dispatch_tools_parallel`: id opaco, tool y su input JSON.
#[derive(Debug, Clone)]
pub struct Job { pub id: String, pub name: String, pub input: String }
/// Resultado en el mismo orden que la entrada.
#[derive(Debug, Clone, PartialEq)]
pub struct JobResult { pub id: String, pub rc: i32, pub output: String }

/// _dispatch_tools_parallel <max_workers>: max_workers ≤ 1 → secuencial con
/// hooks inline; > 1 → lotes de N hilos, hooks pre serializados antes del lote
/// y post serializados después, en orden de entrada. Err(2) si max_workers no es
/// entero o no hay jobs.
pub fn dispatch_tools_parallel(jobs: &[Job], max_workers: &str) -> Result<Vec<JobResult>, i32> {
    if max_workers.is_empty() || !max_workers.bytes().all(|b| b.is_ascii_digit()) {
        eprintln!("_dispatch_tools_parallel: invalid max_workers: {max_workers}");
        return Err(2);
    }
    let mw: usize = max_workers.parse().unwrap_or(usize::MAX);
    let jobs: Vec<&Job> = jobs.iter().filter(|j| !j.id.is_empty()).collect();
    if jobs.is_empty() { eprintln!("_dispatch_tools_parallel: no jobs received on stdin"); return Err(2); }
    if mw <= 1 {
        return Ok(jobs.iter().map(|j| {
            let d = dispatch_inner(&j.name, &j.input, true);
            JobResult { id: j.id.clone(), rc: d.rc, output: d.combined() }
        }).collect());
    }
    for j in &jobs { hooks::run("tool_pre", &j.name, &j.input, None, None); }
    let mut results: Vec<Option<(i32, String)>> = vec![None; jobs.len()];
    for (bi, batch) in jobs.chunks(mw).enumerate() {
        let outs: Vec<(i32, String)> = std::thread::scope(|s| {
            let hs: Vec<_> = batch.iter().map(|j| s.spawn(move || {
                let d = dispatch_inner(&j.name, &j.input, false);
                (d.rc, d.combined())
            })).collect();
            hs.into_iter().map(|h| h.join().unwrap_or((1, String::new()))).collect()
        });
        for (k, o) in outs.into_iter().enumerate() { results[bi * mw + k] = Some(o); }
    }
    Ok(jobs.iter().zip(results).map(|(j, r)| {
        let (rc, out) = r.unwrap_or((1, String::new()));
        hooks::run("tool_post", &j.name, &j.input, Some(rc), Some(&out));
        JobResult { id: j.id.clone(), rc, output: out }
    }).collect())
}

fn tool_parallel() -> String { env_or("CODER_TOOL_PARALLEL", "1") }

// ───────────────────────── HTTP ─────────────────────────

fn http_client() -> &'static reqwest::blocking::Client {
    static C: std::sync::OnceLock<reqwest::blocking::Client> = std::sync::OnceLock::new();
    // curl -sS sin -m: sin timeout.
    C.get_or_init(|| reqwest::blocking::Client::builder().timeout(None)
        .user_agent(format!("hiveflow-cli/{}", crate::VERSION)).build().expect("http client"))
}

/// POST como `curl -sS -X POST url -H … -d payload`: Ok(cuerpo) con cualquier
/// status HTTP; Err(mensaje) si no hubo respuesta.
pub fn http_post(url: &str, headers: &[(&str, String)], body: &str) -> Result<String, String> {
    // idioma por petición (no en el cliente compartido): sigue a /lang durante la sesión
    let mut req = http_client().post(url).header(reqwest::header::ACCEPT_LANGUAGE, crate::core::i18n::lang());
    for (k, v) in headers { req = req.header(*k, v); }
    match req.body(body.to_string()).send() {
        Ok(r) => Ok(String::from_utf8_lossy(&r.bytes().map_err(|e| e.to_string())?).to_string()),
        Err(e) => Err(format!("curl: {e}")),
    }
}

/// Corre `f` mostrando el spinner "pensando… Ns" en stderr (interactivo + TTY).
fn with_spinner<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    if !(interactive() && std::io::stderr().is_terminal()) { return f(); }
    let frames: Vec<char> = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".chars().collect();
    let lbl = t("thinking", "pensando");
    let start = std::time::Instant::now();
    let r = std::thread::scope(|s| {
        let h = s.spawn(f);
        let mut i = 0usize;
        while !h.is_finished() {
            eprint!("\r  \x1b[38;5;99m{}\x1b[0m \x1b[2m{}… {}s\x1b[0m ", frames[i % 10], lbl, start.elapsed().as_secs());
            i += 1;
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        h.join().expect("api call")
    });
    eprint!("\r\x1b[K");
    r
}

// ───────────────────────── entrada del usuario durante el trabajo ─────────────────────────

/// Resultado de _agentic_check_user_input.
#[derive(Debug, PartialEq)]
pub enum UserInput { Queued(String), Stop }

/// Procesa lo tecleado (pendiente + nuevo chunk) como bash: flechas fuera, Esc
/// suelto → Stop, líneas completas → Queued, resto queda pendiente.
pub fn process_user_chunk(pending: &mut String, chunk: &str) -> UserInput {
    pending.push_str(chunk);
    let re = regex::Regex::new("\x1b\\[[A-D]").unwrap();
    let mut cleaned = re.replace_all(pending, "").to_string();
    if cleaned.contains('\x1b') { pending.clear(); return UserInput::Stop; }
    let mut queued: Vec<String> = vec![];
    while let Some(i) = cleaned.find('\n') {
        let line = cleaned[..i].trim_end_matches('\r').to_string();
        cleaned = cleaned[i + 1..].to_string();
        if !line.is_empty() { queued.push(line); }
    }
    *pending = cleaned;
    UserInput::Queued(queued.join("\n"))
}

/// _agentic_check_user_input: solo interactivo y con stdin TTY; lee sin bloquear.
fn check_user_input() -> UserInput {
    if !interactive() || !std::io::stdin().is_terminal() { return UserInput::Queued(String::new()); }
    let Some(bytes) = crate::core::sys::tty_read_pending() else { return UserInput::Queued(String::new()) };
    let chunk = String::from_utf8_lossy(&bytes).to_string();
    let mut p = PENDING.lock().unwrap();
    if chunk.is_empty() && p.is_empty() { return UserInput::Queued(String::new()); }
    process_user_chunk(&mut p, &chunk)
}

/// TOOL_LOOP_MAX_ITERATIONS: al cargarse, tool_calling.sh fija el default a 25
/// (el `:-40` posterior de lib/core/agent.sh ya no aplica), así que 25 es el
/// default efectivo en hiveflow.
fn max_iter_str() -> String { env_or("TOOL_LOOP_MAX_ITERATIONS", "25") }
fn max_iter() -> i64 { max_iter_str().parse().unwrap_or(0) }

fn validate_input(fname: &str, what: &str, input: &str) -> Result<Value, i32> {
    if input.is_empty() {
        eprintln!("{fname}: missing {what}");
        set_agentic_messages("[]");
        return Err(2);
    }
    match serde_json::from_str::<Value>(input) {
        Ok(Value::Array(a)) if !a.is_empty() => Ok(Value::Array(a)),
        _ => {
            eprintln!("{fname}: {what} must be a non-empty JSON array");
            set_agentic_messages(input);
            Err(2)
        }
    }
}

fn emit_text(out: &mut dyn Write, text: &str) {
    let text = trim_nl(text);
    if !text.is_empty() { let _ = writeln!(out, "{text}"); let _ = out.flush(); }
}

fn push(v: &mut Value, item: Value) { if let Value::Array(a) = v { a.push(item); } }

// ───────────────────────── Anthropic ─────────────────────────

/// _anthropic_get_api_key
pub fn anthropic_api_key() -> Option<String> {
    let k = env("ANTHROPIC_API_KEY"); if !k.is_empty() { return Some(k); }
    let k = env("claude_api_key"); if !k.is_empty() { return Some(k); }
    None
}

/// _anthropic_extract_text
pub fn anthropic_extract_text(resp: &Value) -> String {
    resp.get("content").and_then(|c| c.as_array()).map(|a| a.iter()
        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
        .map(|b| jq_raw(b.get("text").unwrap_or(&Value::Null))).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

/// _anthropic_extract_stop_reason
pub fn anthropic_extract_stop_reason(resp: &Value) -> String {
    truthy(resp.get("stop_reason")).map(jq_raw).unwrap_or_else(|| "unknown".into())
}

fn idstr(v: Option<&Value>) -> String { match v { None | Some(Value::Null) => String::new(), Some(x) => jq_raw(x) } }

/// _anthropic_extract_tool_uses → jobs (id, name, input compacto)
pub fn anthropic_extract_tool_uses(resp: &Value) -> Vec<Job> {
    resp.get("content").and_then(|c| c.as_array()).map(|a| a.iter()
        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_use"))
        .map(|b| Job { id: idstr(b.get("id")), name: idstr(b.get("name")),
                       input: b.get("input").cloned().unwrap_or(Value::Null).to_string() })
        .collect()).unwrap_or_default()
}

/// Error del backend de Hiveflow (401 sin sesión, 403, 429…): `{success:false, message}`
/// sin la forma de error del proveedor. Sin esto el loop seguía y decía
/// "unexpected stop_reason: unknown" en vez del motivo.
pub fn backend_error(resp: &Value) -> Option<String> {
    if ["content", "choices", "candidates", "stop_reason"].iter().any(|k| resp.get(*k).is_some()) { return None; }
    let s = |k: &str| resp.get(k).and_then(|v| v.as_str()).filter(|m| !m.trim().is_empty()).map(String::from);
    s("message").or_else(|| s("error"))
}

/// _anthropic_is_api_error
pub fn anthropic_is_api_error(resp: &Value) -> bool { resp.get("type").and_then(|t| t.as_str()) == Some("error") }

/// _anthropic_build_payload
pub fn anthropic_build_payload(model: &str, max_tokens: &Value, tools: &Value, messages: &Value) -> Value {
    let mut p = json!({"model": model, "max_tokens": max_tokens, "tools": tools, "messages": messages});
    let sys = env("CODER_SYSTEM_PROMPT");
    if !sys.is_empty() { p["system"] = json!(sys); }
    p
}

/// _anthropic_append_assistant
pub fn anthropic_append_assistant(messages: &Value, resp: &Value) -> Value {
    let mut m = messages.clone();
    push(&mut m, json!({"role": "assistant", "content": resp.get("content").cloned().unwrap_or(Value::Null)}));
    m
}

/// _anthropic_append_tool_results
pub fn anthropic_append_tool_results(messages: &Value, tool_results: &Value) -> Value {
    let mut m = messages.clone();
    push(&mut m, json!({"role": "user", "content": tool_results}));
    m
}

/// _anthropic_build_tool_result
pub fn anthropic_build_tool_result(id: &str, content: &str, is_error: bool) -> Value {
    json!({"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error})
}

/// _anthropic_call_api: POST a ANTHROPIC_MESSAGES_URL.
pub fn anthropic_call_api(payload: &str, api_key: &str) -> Result<String, String> {
    let url = env_or("ANTHROPIC_MESSAGES_URL", "https://api.anthropic.com/v1/messages");
    http_post(&url, &[("x-api-key", api_key.into()),
                      ("anthropic-version", env_or("ANTHROPIC_VERSION_HEADER", "2023-06-01")),
                      ("content-type", "application/json".into())], payload)
}

fn block_ids(msg: &Value, typ: &str, key: &str) -> Vec<Value> {
    match msg.get("content") {
        Some(Value::Array(a)) => a.iter().filter(|b| b.get("type").and_then(|t| t.as_str()) == Some(typ))
            .map(|b| b.get(key).cloned().unwrap_or(Value::Null)).collect(),
        _ => vec![],
    }
}

/// _anthropic_repair_history: cierra tool_use huérfanos con tool_results sintéticos.
pub fn anthropic_repair_history(messages: &Value) -> Value {
    let Value::Array(m) = messages else { return messages.clone() };
    let mut out = vec![];
    for (i, msg) in m.iter().enumerate() {
        out.push(msg.clone());
        if msg.get("role").and_then(|r| r.as_str()) == Some("assistant") {
            let tus = block_ids(msg, "tool_use", "id");
            let trs = if i + 1 < m.len() { block_ids(&m[i + 1], "tool_result", "tool_use_id") } else { vec![] };
            let missing: Vec<Value> = tus.into_iter().filter(|x| !trs.contains(x)).collect();
            if !missing.is_empty() {
                out.push(json!({"role": "user", "content": missing.iter().map(|id| json!({
                    "type": "tool_result", "tool_use_id": id,
                    "content": "(interrupted by the user before this tool could run)", "is_error": true})).collect::<Vec<_>>()}));
            }
        }
    }
    Value::Array(out)
}

/// _anthropic_summarize_text: llamada sin tools que resume la conversación.
pub fn anthropic_summarize_text(text: &str, api_key: &str) -> Option<String> {
    let model = env_or("CODER_CLAUDE_MODEL", "claude-sonnet-4-5-20250929");
    let payload = json!({"model": model, "max_tokens": 1500, "messages": [{"role": "user",
        "content": format!("Resume de forma densa y fiel esta conversación entre un usuario y un agente de código. Conserva: objetivos, decisiones tomadas, archivos/rutas tocados, comandos ejecutados y lo que queda pendiente. Devuelve SOLO el resumen.\n\n{text}")}]});
    let resp = anthropic_call_api(&payload.to_string(), api_key).ok()?;
    let v: Value = serde_json::from_str(resp.trim()).ok()?;
    Some(trim_nl(&anthropic_extract_text(&v)))
}

/// _anthropic_compact_history: si el historial supera CODER_COMPACT_CHARS, los
/// mensajes viejos pasan a UN resumen y se conservan los últimos CODER_COMPACT_KEEP.
pub fn anthropic_compact_history(messages: &Value, api_key: &str) -> Value {
    let limit: usize = env_or("CODER_COMPACT_CHARS", "150000").parse().unwrap_or(150000);
    let keep: usize = env_or("CODER_COMPACT_KEEP", "10").parse().unwrap_or(10);
    let s = messages.to_string();
    if s.chars().count() <= limit { return messages.clone(); }
    let Value::Array(m) = messages else { return messages.clone() };
    let total = m.len();
    if total <= keep + 4 { return messages.clone(); }
    if std::io::stderr().is_terminal() {
        let msg = if is_es() { format!("compactando conversación ({total} mensajes → resumen + últimos {keep})…") }
                  else { format!("compacting conversation ({total} messages → summary + last {keep})…") };
        eprintln!("  \x1b[2m{msg}\x1b[0m");
    }
    let older = Value::Array(m[..total - keep].to_vec()).to_string();
    let r = &m[total - keep..];
    let first_ok = r.iter().position(|x| match x.get("content") {
        Some(Value::Array(a)) => !a.iter().any(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result")),
        _ => true,
    });
    let rest: Vec<Value> = match first_ok { Some(i) => r[i..].to_vec(), None => vec![] };
    let ob = older.as_bytes();
    let older_cut = String::from_utf8_lossy(&ob[..ob.len().min(100000)]).to_string();
    let summary = anthropic_summarize_text(&older_cut, api_key).unwrap_or_default();
    if summary.is_empty() { return messages.clone(); }
    let mut outv = vec![json!({"role": "user", "content": format!("[Resumen de la conversación previa — el detalle completo fue compactado]\n{summary}")})];
    outv.extend(rest);
    Value::Array(outv)
}

/// `.path // .file_path // .command // .pattern // .url // .prompt` (primera línea, 80 chars).
fn trace_arg(input: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(input) else { return String::new() };
    for k in ["path", "file_path", "command", "pattern", "url", "prompt"] {
        if let Some(x) = truthy(v.get(k)) {
            let s = jq_raw(x);
            return s.lines().next().unwrap_or("").chars().take(80).collect();
        }
    }
    String::new()
}

/// agentic_loop_anthropic_continue <messages_json>
pub fn anthropic_continue(messages_in: &str, out: &mut dyn Write) -> i32 {
    const F: &str = "agentic_loop_anthropic_continue";
    let mut messages = match validate_input(F, "messages", messages_in) { Ok(v) => v, Err(rc) => return rc };
    messages = anthropic_repair_history(&messages);
    let Some(api_key) = anthropic_api_key() else {
        eprintln!("{F}: ANTHROPIC_API_KEY not set (and no claude_api_key in config)");
        set_msgs(&messages);
        return 1;
    };
    let model = env_or("CODER_CLAUDE_MODEL", "claude-haiku-4-5-20251001");
    let max_tokens_s = env_or("CODER_CLAUDE_MAX_TOKENS", "4096");
    let max_tokens: Value = serde_json::from_str(&max_tokens_s).unwrap_or(json!(4096));
    let max_iter = max_iter();
    messages = anthropic_compact_history(&messages, &api_key);
    messages = anthropic_repair_history(&messages);
    let tools_json = tools::all_definitions();

    let mut iter = 0;
    while iter < max_iter {
        iter += 1;
        match check_user_input() {
            UserInput::Queued(q) => if !q.is_empty() {
                push(&mut messages, json!({"role": "user", "content": q}));
                if std::io::stdout().is_terminal() {
                    let _ = writeln!(out, "  ↪ {}", t("your message was added to the conversation", "tu mensaje se añadió a la conversación"));
                }
            },
            UserInput::Stop => {
                set_msgs(&messages);
                if std::io::stdout().is_terminal() {
                    let _ = writeln!(out, "  ⏹ {}", t("stopped (Esc) — type to continue where it left off", "detenido (Esc) — escribe para continuar donde quedó"));
                }
                return 3;
            }
        }
        let payload = anthropic_build_payload(&model, &max_tokens, &tools_json, &messages).to_string();
        let response = match with_spinner(|| anthropic_call_api(&payload, &api_key)) {
            Ok(r) => r,
            Err(e) => { eprintln!("{F}: curl failed: {e}"); set_msgs(&messages); return 1; }
        };
        let Some(resp) = parse_jq_e(&response) else {
            eprintln!("{F}: response is not valid JSON");
            eprintln!("{response}");
            set_msgs(&messages);
            return 1;
        };
        track_usage(&response);
        if let Some(m) = backend_error(&resp) { eprintln!("{F}: {m}"); set_msgs(&messages); return 1; }
        if anthropic_is_api_error(&resp) {
            if resp.pointer("/error/type").and_then(|x| x.as_str()) == Some("billing_error") {
                eprintln!("{}", t("⚠ Your Hiveflow plan is out of credits. Top up at https://app.hiveflow.ai (billing), or switch the agent to your own API key with /llm.",
                                  "⚠ Tu plan Hiveflow se quedó sin créditos. Recarga en https://app.hiveflow.ai (billing), o cambia el agente a tu propia API key con /llm."));
            } else {
                let m = truthy(resp.pointer("/error/message")).or(truthy(resp.pointer("/error/type"))).map(jq_raw).unwrap_or_else(|| "unknown".into());
                eprintln!("{F}: API error: {m}");
            }
            set_msgs(&messages);
            return 1;
        }
        emit_text(out, &anthropic_extract_text(&resp));
        let stop_reason = anthropic_extract_stop_reason(&resp);
        match stop_reason.as_str() {
            "end_turn" | "stop_sequence" | "max_tokens" => {
                messages = anthropic_append_assistant(&messages, &resp);
                if stop_reason == "max_tokens" {
                    messages = anthropic_repair_history(&messages);
                    eprintln!("(agentic_loop: {})", if is_es() {
                        format!("respuesta cortada por max_tokens={max_tokens_s} — la última acción puede quedar incompleta; pídele continuar")
                    } else {
                        format!("response truncated by max_tokens={max_tokens_s} — the last action may be incomplete; ask it to continue")
                    });
                }
                set_msgs(&messages);
                return 0;
            }
            "tool_use" => {}
            other => { eprintln!("{F}: unexpected stop_reason: {other}"); set_msgs(&messages); return 1; }
        }
        messages = anthropic_append_assistant(&messages, &resp);
        let jobs = anthropic_extract_tool_uses(&resp);
        if !jobs.is_empty() && (std::io::stderr().is_terminal() || env("CODER_AGENT_TRACE") == "1") {
            for j in &jobs {
                if j.name.is_empty() { continue; }
                eprintln!("  \x1b[38;5;99m⏺\x1b[0m {} \x1b[2m{}\x1b[0m", j.name, trace_arg(&j.input));
            }
        }
        let mut trs: Vec<Value> = vec![];
        if !jobs.is_empty() {
            for r in dispatch_tools_parallel(&jobs, &tool_parallel()).unwrap_or_default() {
                trs.push(anthropic_build_tool_result(&r.id, &r.output, r.rc != 0));
            }
        }
        if trs.is_empty() {
            eprintln!("{F}: stop_reason=tool_use but no tool_use blocks parsed");
            set_msgs(&messages);
            return 1;
        }
        messages = anthropic_append_tool_results(&messages, &Value::Array(trs));
    }
    eprintln!("{F}: iteration cap ({}) reached", max_iter_str());
    set_msgs(&messages);
    1
}

/// agentic_loop_anthropic <prompt>
pub fn anthropic_loop(prompt: &str, out: &mut dyn Write) -> i32 {
    if prompt.is_empty() { eprintln!("agentic_loop_anthropic: missing prompt"); return 2; }
    anthropic_continue(&json!([{"role": "user", "content": prompt}]).to_string(), out)
}

// ───────────────────────── OpenAI ─────────────────────────

/// _openai_get_api_key
pub fn openai_api_key() -> Option<String> {
    let k = env("OPENAI_API_KEY"); if !k.is_empty() { return Some(k); }
    let k = env("chatgpt_api_key"); if !k.is_empty() { return Some(k); }
    None
}

/// _openai_transform_tools
pub fn openai_transform_tools(tools: &Value) -> Value {
    Value::Array(tools.as_array().map(|a| a.iter().map(|t| json!({"type": "function", "function": {
        "name": t.get("name").cloned().unwrap_or(Value::Null),
        "description": t.get("description").cloned().unwrap_or(Value::Null),
        "parameters": t.get("input_schema").cloned().unwrap_or(Value::Null)}})).collect()).unwrap_or_default())
}

/// _openai_extract_text
pub fn openai_extract_text(resp: &Value) -> String {
    truthy(resp.pointer("/choices/0/message/content")).map(jq_raw).unwrap_or_default()
}

/// _openai_extract_finish_reason
pub fn openai_extract_finish_reason(resp: &Value) -> String {
    truthy(resp.pointer("/choices/0/finish_reason")).map(jq_raw).unwrap_or_else(|| "unknown".into())
}

/// _openai_extract_tool_calls → jobs (id, name, arguments string)
pub fn openai_extract_tool_calls(resp: &Value) -> Vec<Job> {
    let mut v = vec![];
    if let Some(Value::Array(a)) = resp.pointer("/choices/0/message/tool_calls") {
        for c in a {
            let args = match c.pointer("/function/arguments") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(s)) => s.clone(),
                Some(Value::Object(_)) | Some(Value::Array(_)) => break, // jq join() falla aquí
                Some(o) => o.to_string(),
            };
            v.push(Job { id: idstr(c.get("id")), name: idstr(c.pointer("/function/name")), input: args });
        }
    }
    v
}

/// _openai_is_api_error
pub fn openai_is_api_error(resp: &Value) -> bool { resp.get("error").map(|e| !e.is_null()).unwrap_or(false) }

/// _openai_build_payload
pub fn openai_build_payload(model: &str, tools: &Value, messages: &Value, max_tokens: &str) -> Value {
    let sys = env("CODER_SYSTEM_PROMPT");
    let mut msgs = vec![];
    if !sys.is_empty() { msgs.push(json!({"role": "system", "content": sys})); }
    if let Value::Array(a) = messages { msgs.extend(a.iter().cloned()); }
    let mut p = json!({"model": model, "messages": msgs, "tools": tools, "tool_choice": "auto"});
    if !max_tokens.is_empty() {
        p["max_tokens"] = serde_json::from_str(max_tokens).unwrap_or(Value::String(max_tokens.into()));
    }
    p
}

/// _openai_append_assistant
pub fn openai_append_assistant(messages: &Value, resp: &Value) -> Value {
    let mut m = messages.clone();
    push(&mut m, resp.pointer("/choices/0/message").cloned().unwrap_or(Value::Null));
    m
}

/// _openai_append_tool_result
pub fn openai_append_tool_result(messages: &Value, id: &str, content: &str) -> Value {
    let mut m = messages.clone();
    push(&mut m, json!({"role": "tool", "tool_call_id": id, "content": content}));
    m
}

/// _openai_call_api: POST a OPENAI_CHAT_COMPLETIONS_URL.
pub fn openai_call_api(payload: &str, api_key: &str) -> Result<String, String> {
    let url = env_or("OPENAI_CHAT_COMPLETIONS_URL", "https://api.openai.com/v1/chat/completions");
    http_post(&url, &[("Authorization", format!("Bearer {api_key}")), ("Content-Type", "application/json".into())], payload)
}

/// agentic_loop_openai_continue <messages_json>
pub fn openai_continue(messages_in: &str, out: &mut dyn Write) -> i32 {
    const F: &str = "agentic_loop_openai_continue";
    let mut messages = match validate_input(F, "messages", messages_in) { Ok(v) => v, Err(rc) => return rc };
    let Some(api_key) = openai_api_key() else {
        eprintln!("{F}: OPENAI_API_KEY not set (and no chatgpt_api_key in config)");
        set_msgs(&messages);
        return 1;
    };
    let model = env_or("CODER_OPENAI_MODEL", "gpt-4o-mini");
    let max_tokens = env("CODER_OPENAI_MAX_TOKENS");
    let max_iter = max_iter();
    let tools_openai = openai_transform_tools(&tools::all_definitions());
    let mut iter = 0;
    while iter < max_iter {
        iter += 1;
        let payload = openai_build_payload(&model, &tools_openai, &messages, &max_tokens).to_string();
        let response = match openai_call_api(&payload, &api_key) {
            Ok(r) => r,
            Err(e) => { eprintln!("{F}: curl failed: {e}"); set_msgs(&messages); return 1; }
        };
        let Some(resp) = parse_jq_e(&response) else {
            eprintln!("{F}: response is not valid JSON");
            eprintln!("{response}");
            set_msgs(&messages);
            return 1;
        };
        track_usage(&response);
        if let Some(m) = backend_error(&resp) { eprintln!("{F}: {m}"); set_msgs(&messages); return 1; }
        if openai_is_api_error(&resp) {
            let m = truthy(resp.pointer("/error/message")).or(truthy(resp.pointer("/error/type"))).map(jq_raw).unwrap_or_else(|| "unknown".into());
            eprintln!("{F}: API error: {m}");
            set_msgs(&messages);
            return 1;
        }
        emit_text(out, &openai_extract_text(&resp));
        match openai_extract_finish_reason(&resp).as_str() {
            "stop" | "length" | "content_filter" => {
                messages = openai_append_assistant(&messages, &resp);
                set_msgs(&messages);
                return 0;
            }
            "tool_calls" => {}
            other => { eprintln!("{F}: unexpected finish_reason: {other}"); set_msgs(&messages); return 1; }
        }
        messages = openai_append_assistant(&messages, &resp);
        let jobs = openai_extract_tool_calls(&resp);
        let mut n = 0;
        if !jobs.is_empty() {
            for r in dispatch_tools_parallel(&jobs, &tool_parallel()).unwrap_or_default() {
                n += 1;
                let c = if r.rc != 0 { format!("ERROR: {}", r.output) } else { r.output };
                messages = openai_append_tool_result(&messages, &r.id, &c);
            }
        }
        if n == 0 {
            eprintln!("{F}: finish_reason=tool_calls but no tool_calls parsed");
            set_msgs(&messages);
            return 1;
        }
    }
    eprintln!("{F}: iteration cap ({}) reached", max_iter_str());
    set_msgs(&messages);
    1
}

/// agentic_loop_openai <prompt>
pub fn openai_loop(prompt: &str, out: &mut dyn Write) -> i32 {
    if prompt.is_empty() { eprintln!("agentic_loop_openai: missing prompt"); return 2; }
    openai_continue(&json!([{"role": "user", "content": prompt}]).to_string(), out)
}

// ───────────────────────── Gemini ─────────────────────────

/// _gemini_get_api_key
pub fn gemini_api_key() -> Option<String> {
    let k = env("GEMINI_API_KEY"); if !k.is_empty() { return Some(k); }
    let k = env("gemini_api_key"); if !k.is_empty() { return Some(k); }
    None
}

/// _gemini_build_url
pub fn gemini_build_url(model: &str) -> String {
    format!("{}/models/{model}:generateContent", env_or("GEMINI_BASE_URL", "https://generativelanguage.googleapis.com/v1beta"))
}

fn upper_types(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut n = serde_json::Map::new();
            for (k, x) in o { n.insert(k.clone(), upper_types(x)); }
            if let Some(Value::String(s)) = n.get("type").cloned() { n.insert("type".into(), json!(s.to_ascii_uppercase())); }
            Value::Object(n)
        }
        Value::Array(a) => Value::Array(a.iter().map(upper_types).collect()),
        o => o.clone(),
    }
}

/// _gemini_transform_tools
pub fn gemini_transform_tools(tools: &Value) -> Value {
    let decls: Vec<Value> = tools.as_array().map(|a| a.iter().map(|t| json!({
        "name": t.get("name").cloned().unwrap_or(Value::Null),
        "description": t.get("description").cloned().unwrap_or(Value::Null),
        "parameters": upper_types(t.get("input_schema").unwrap_or(&Value::Null))})).collect()).unwrap_or_default();
    json!([{"function_declarations": decls}])
}

fn gemini_parts(resp: &Value) -> Vec<Value> {
    resp.pointer("/candidates/0/content/parts").and_then(|p| p.as_array()).cloned().unwrap_or_default()
}

/// _gemini_extract_text
pub fn gemini_extract_text(resp: &Value) -> String {
    gemini_parts(resp).iter().filter_map(|p| p.get("text").filter(|x| !x.is_null()).map(jq_raw)).collect::<Vec<_>>().join("\n")
}

/// _gemini_extract_finish_reason
pub fn gemini_extract_finish_reason(resp: &Value) -> String {
    truthy(resp.pointer("/candidates/0/finishReason")).map(jq_raw).unwrap_or_else(|| "unknown".into())
}

/// _gemini_extract_function_calls → jobs (idx, name, args compacto)
pub fn gemini_extract_function_calls(resp: &Value) -> Vec<Job> {
    gemini_parts(resp).iter().filter_map(|p| p.get("functionCall").filter(|x| !x.is_null())).enumerate()
        .map(|(i, fc)| Job { id: i.to_string(), name: idstr(fc.get("name")),
            input: truthy(fc.get("args")).cloned().unwrap_or(json!({})).to_string() }).collect()
}

/// _gemini_has_function_calls
pub fn gemini_has_function_calls(resp: &Value) -> bool { !gemini_extract_function_calls(resp).is_empty() }

/// _gemini_is_api_error
pub fn gemini_is_api_error(resp: &Value) -> bool { openai_is_api_error(resp) }

/// _gemini_build_payload
pub fn gemini_build_payload(tools: &Value, contents: &Value, max_tokens: &str) -> Value {
    let mut p = json!({"contents": contents, "tools": tools});
    if !max_tokens.is_empty() {
        p["generationConfig"] = json!({"maxOutputTokens": serde_json::from_str::<Value>(max_tokens).unwrap_or(Value::String(max_tokens.into()))});
    }
    let sys = env("CODER_SYSTEM_PROMPT");
    if !sys.is_empty() { p["systemInstruction"] = json!({"parts": [{"text": sys}]}); }
    p
}

/// _gemini_append_model
pub fn gemini_append_model(contents: &Value, resp: &Value) -> Value {
    let mut c = contents.clone();
    push(&mut c, resp.pointer("/candidates/0/content").cloned().unwrap_or(Value::Null));
    c
}

/// _gemini_build_function_response_part
pub fn gemini_build_function_response_part(name: &str, content: &str) -> Value {
    json!({"functionResponse": {"name": name, "response": {"content": content}}})
}

/// _gemini_append_function_responses
pub fn gemini_append_function_responses(contents: &Value, parts: &Value) -> Value {
    let mut c = contents.clone();
    push(&mut c, json!({"role": "user", "parts": parts}));
    c
}

/// agentic_loop_gemini_continue <contents_json>
pub fn gemini_continue(contents_in: &str, out: &mut dyn Write) -> i32 {
    const F: &str = "agentic_loop_gemini_continue";
    let mut contents = match validate_input(F, "contents", contents_in) { Ok(v) => v, Err(rc) => return rc };
    let Some(api_key) = gemini_api_key() else {
        eprintln!("{F}: GEMINI_API_KEY not set (and no gemini_api_key in config)");
        set_msgs(&contents);
        return 1;
    };
    let model = env_or("CODER_GEMINI_MODEL", "gemini-2.5-flash");
    let max_tokens = env("CODER_GEMINI_MAX_TOKENS");
    let max_iter = max_iter();
    let tools_gemini = gemini_transform_tools(&tools::all_definitions());
    let url = gemini_build_url(&model);
    let mut iter = 0;
    while iter < max_iter {
        iter += 1;
        let payload = gemini_build_payload(&tools_gemini, &contents, &max_tokens).to_string();
        let response = match http_post(&url, &[("x-goog-api-key", api_key.clone()), ("Content-Type", "application/json".into())], &payload) {
            Ok(r) => r,
            Err(e) => { eprintln!("{F}: curl failed: {e}"); set_msgs(&contents); return 1; }
        };
        let Some(resp) = parse_jq_e(&response) else {
            eprintln!("{F}: response is not valid JSON");
            eprintln!("{response}");
            set_msgs(&contents);
            return 1;
        };
        track_usage(&response);
        if let Some(m) = backend_error(&resp) { eprintln!("{F}: {m}"); set_msgs(&contents); return 1; }
        if gemini_is_api_error(&resp) {
            let m = truthy(resp.pointer("/error/message")).or(truthy(resp.pointer("/error/status"))).map(jq_raw).unwrap_or_else(|| "unknown".into());
            eprintln!("{F}: API error: {m}");
            set_msgs(&contents);
            return 1;
        }
        emit_text(out, &gemini_extract_text(&resp));
        let jobs = gemini_extract_function_calls(&resp);
        if !jobs.is_empty() {
            contents = gemini_append_model(&contents, &resp);
            let names: Vec<String> = jobs.iter().map(|j| j.name.clone()).collect();
            let mut parts = vec![];
            for r in dispatch_tools_parallel(&jobs, &tool_parallel()).unwrap_or_default() {
                let c = if r.rc != 0 { format!("ERROR: {}", r.output) } else { r.output };
                let idx: usize = r.id.parse().unwrap_or(0);
                parts.push(gemini_build_function_response_part(names.get(idx).map(String::as_str).unwrap_or(""), &c));
            }
            if parts.is_empty() {
                eprintln!("{F}: {}", t("has_function_calls=true but none parsed", "has_function_calls=true pero ninguna parseada"));
                set_msgs(&contents);
                return 1;
            }
            contents = gemini_append_function_responses(&contents, &Value::Array(parts));
            continue;
        }
        match gemini_extract_finish_reason(&resp).as_str() {
            "STOP" | "MAX_TOKENS" => {
                contents = gemini_append_model(&contents, &resp);
                set_msgs(&contents);
                return 0;
            }
            r @ ("SAFETY" | "RECITATION" | "OTHER") => {
                eprintln!("{F}: terminated with finishReason={r}");
                set_msgs(&contents);
                return 1;
            }
            other => { eprintln!("{F}: unexpected finishReason: {other}"); set_msgs(&contents); return 1; }
        }
    }
    eprintln!("{F}: iteration cap ({}) reached", max_iter_str());
    set_msgs(&contents);
    1
}

/// agentic_loop_gemini <prompt>
pub fn gemini_loop(prompt: &str, out: &mut dyn Write) -> i32 {
    if prompt.is_empty() { eprintln!("agentic_loop_gemini: missing prompt"); return 2; }
    gemini_continue(&json!([{"role": "user", "parts": [{"text": prompt}]}]).to_string(), out)
}

/// `*_continue` del proveedor (claude | chatgpt | gemini). None = no soportado.
pub fn continue_for(provider: &str, messages: &str, out: &mut dyn Write) -> Option<i32> {
    match provider {
        "claude" => Some(anthropic_continue(messages, out)),
        "chatgpt" => Some(openai_continue(messages, out)),
        "gemini" => Some(gemini_continue(messages, out)),
        _ => None,
    }
}

/// Añade el turno del usuario en el formato del proveedor (gemini: parts).
pub fn append_user_turn(provider: &str, messages: &Value, prompt: &str) -> Value {
    let mut m = if messages.is_array() { messages.clone() } else { json!([]) };
    let turn = if provider == "gemini" { json!({"role": "user", "parts": [{"text": prompt}]}) } else { json!({"role": "user", "content": prompt}) };
    push(&mut m, turn);
    m
}

// ───────────────────────── registro y entradas públicas ─────────────────────────

/// _register_agentic_tools <caller>: set canónico (o CODER_AGENT_TOOLS),
/// hiveflow_mode con sesión de Hiveflow y sin lista explícita, y las tools MCP.
pub fn register_agentic_tools(caller: &str) -> bool {
    let set = env_or("CODER_AGENT_TOOLS", "read_file write_file edit_file bash_exec web_fetch grep_search glob_files subagent");
    for tool in set.split_whitespace() {
        if !tools::register_named(tool) {
            eprintln!("{caller}: {}", if is_es() { format!("falló registrando tool {tool}") } else { format!("failed to register tool {tool}") });
            return false;
        }
    }
    if env("CODER_AGENT_TOOLS").is_empty() && !crate::core::auth::token().is_empty() {
        tools::register_named("hiveflow_mode");
    }
    crate::agent::mcp_client::autoconnect_enabled_servers();
    crate::agent::mcp_client::register_all_tools();
    true
}

/// consultar_llm_agentic <prompt>: one-shot con tools según `llm_choice`.
pub fn consultar_llm_agentic(prompt: &str, out: &mut dyn Write) -> i32 {
    let provider = llm_choice();
    if prompt.is_empty() { eprintln!("consultar_llm_agentic: missing prompt"); return 2; }
    if provider.is_empty() {
        eprintln!("consultar_llm_agentic: {}", t("llm_choice is not configured", "llm_choice no está configurado"));
        eprintln!("Hint: ./coder.sh -setup");
        return 2;
    }
    if !register_agentic_tools("consultar_llm_agentic") { return 1; }
    match provider.as_str() {
        "claude" => anthropic_loop(prompt, out),
        "chatgpt" => openai_loop(prompt, out),
        "gemini" => gemini_loop(prompt, out),
        p => {
            eprintln!("consultar_llm_agentic: {}", if is_es() { format!("provider no soportado: {p}") } else { format!("unsupported provider: {p}") });
            2
        }
    }
}

/// _modo_agentico_expand_slash <input> → Ok(prompt) | Err(1) desconocido | Err(2) uso (stderr).
pub fn expand_slash(input: &str) -> Result<String, i32> {
    let (cmd, args) = match input.split_once(' ') {
        Some((c, a)) => (c, a.trim()),
        None => (input, ""),
    };
    let usage = |en: &str, es: &str| -> Result<String, i32> { eprintln!("{}", t(en, es)); Err(2) };
    let fixed = |en: &str, es: &str| Ok(t(en, es));
    let es = is_es();
    match cmd {
        "/analyze" => fixed("Analyze the project code in the current directory thoroughly. Use bash_exec to explore the structure (ls, limited find, etc.) and read_file to inspect key files (entrypoints, main modules, configuration). Report architecture, patterns, dependencies and risk areas.",
                            "Analiza completamente el código del proyecto en el directorio actual. Usa bash_exec para explorar la estructura (ls, find limitado, etc.) y read_file para inspeccionar archivos clave (entrypoints, módulos principales, configuración). Reporta arquitectura, patrones, dependencias y áreas de riesgo."),
        "/refactor" => if !args.is_empty() {
            Ok(if es { format!("Identifica oportunidades de refactorización en: {args}. Lee el código con read_file antes de proponer cambios y usa edit_file con dry_run=true para previsualizar el diff antes de aplicar.") }
               else { format!("Identify refactoring opportunities in: {args}. Read the code with read_file before proposing changes and use edit_file with dry_run=true to preview the diff before applying.") })
        } else {
            fixed("Identify refactoring opportunities in the current project. Use read_file/bash_exec to explore and edit_file with dry_run=true to preview concrete changes before applying.",
                  "Identifica oportunidades de refactorización en el proyecto actual. Usa read_file/bash_exec para explorar y edit_file con dry_run=true para previsualizar cambios concretos antes de aplicar.")
        },
        "/review" => fixed("Perform a code review of the current project. Use read_file and bash_exec to inspect. Report potential bugs, code smells, style inconsistencies and actionable suggestions.",
                           "Realiza una revisión de código del proyecto actual. Usa read_file y bash_exec para inspeccionar. Reporta bugs potenciales, code smells, inconsistencias de estilo y sugerencias accionables."),
        "/security" => fixed("Analyze the security of the project code. Read files with read_file and explore with bash_exec. Look for injections (SQL/command/path), hardcoded secrets, unsafe input handling and incorrect permissions. Report findings with severity.",
                             "Analiza la seguridad del código del proyecto. Lee archivos con read_file y explora con bash_exec. Busca inyecciones (SQL/command/path), secretos hardcodeados, manejo inseguro de inputs y permisos incorrectos. Reporta hallazgos con severidad."),
        "/performance" => fixed("Analyze the performance of the project. Use read_file/bash_exec to inspect. Look for algorithmic bottlenecks, inefficient I/O, costly loops and leaks. Suggest concrete optimizations.",
                                "Analiza el rendimiento del proyecto. Usa read_file/bash_exec para inspeccionar. Busca cuellos de botella algorítmicos, I/O ineficiente, loops costosos y leaks. Sugiere optimizaciones concretas."),
        "/test" => fixed("Generate automated tests for the current project code. Read the functions to test with read_file, then create test files with write_file. Cover happy path, edge cases and error paths.",
                         "Genera tests automáticos para el código del proyecto actual. Lee las funciones a testear con read_file, luego crea archivos de test con write_file. Cubre happy path, edge cases y error paths."),
        "/docs" => fixed("Generate documentation for the project code. Read the public functions with read_file, then use edit_file/write_file to add docstrings or create README/docs files.",
                         "Genera documentación para el código del proyecto. Lee las funciones públicas con read_file, luego usa edit_file/write_file para añadir docstrings o crear archivos README/docs."),
        "/think" => if args.is_empty() { usage("/think requires a topic. Usage: /think <topic or question>", "/think requiere un tema. Uso: /think <tema o pregunta>") } else {
            Ok(if es { format!("Piensa profundamente sobre: {args}. Usa read_file/bash_exec si necesitas contexto del repo. Razona paso a paso antes de concluir.") }
               else { format!("Think deeply about: {args}. Use read_file/bash_exec if you need repo context. Reason step by step before concluding.") })
        },
        "/files" => fixed("List the files of the current project using bash_exec (for example: find . -type f excluding .git and node_modules, limited to the first ~50). Summarize the structure by directory.",
                          "Lista los archivos del proyecto actual usando bash_exec (por ejemplo: find . -type f no en .git y no en node_modules, limitado a los primeros ~50). Resume la estructura por directorio."),
        "/focus" => if args.is_empty() { usage("/focus requires a file. Usage: /focus <path>", "/focus requiere un archivo. Uso: /focus <ruta>") } else {
            Ok(if es { format!("Enfócate en el archivo: {args}. Usa read_file para leerlo completo y luego responde preguntas o sugiere mejoras sobre su contenido.") }
               else { format!("Focus on the file: {args}. Use read_file to read it in full, then answer questions or suggest improvements about its content.") })
        },
        "/summary" => fixed("Generate a summary of the current project. Read README/CLAUDE.md/package.json/manifest.json if they exist with read_file, and use bash_exec to list the structure. Summarize purpose, stack, main modules and status.",
                            "Genera un resumen del proyecto actual. Lee README/CLAUDE.md/package.json/manifest.json si existen con read_file, y usa bash_exec para listar la estructura. Resume propósito, stack, módulos principales y estado."),
        "/fix" => if args.is_empty() { usage("/fix requires a problem description. Usage: /fix <description>", "/fix requiere una descripción del problema. Uso: /fix <descripción>") } else {
            Ok(if es { format!("Arregla este problema: {args}. Lee el código relevante con read_file, previsualiza la corrección con edit_file dry_run=true, valida el diff y aplica con edit_file (sin dry_run).") }
               else { format!("Fix this problem: {args}. Read the relevant code with read_file, preview the fix with edit_file dry_run=true, validate the diff and apply with edit_file (without dry_run).") })
        },
        "/agent" => if args.is_empty() {
            usage("/agent requires a prompt. (In agentic mode you are already in the loop — just type the prompt directly, without /agent.)",
                  "/agent requiere un prompt. (En modo agentic ya estás en el loop — basta escribir el prompt directo sin /agent.)")
        } else { Ok(args.to_string()) },
        _ => Err(1),
    }
}

const HELP_ES: &str = "modo_agentico_interactivo — comandos:
  /exit | /quit | /salir   salir del modo
  /reset                   limpiar historial (messages[] vacío)
  /help                    mostrar esta ayuda

Slash commands traducibles a prompts agentic (P1.1d):
  /analyze                 análisis completo del proyecto
  /refactor [target]       oportunidades de refactorización
  /review                  revisión de código
  /security                análisis de seguridad
  /performance             análisis de rendimiento
  /test                    generar tests
  /docs                    generar documentación
  /think <tema>            pensamiento profundo sobre un tema
  /files                   listar archivos del proyecto
  /focus <ruta>            enfocar en un archivo específico
  /summary                 resumen del proyecto
  /fix <descripción>       arreglar un problema
  /agent <prompt>          equivalente a escribir <prompt> directo

Cualquier otra entrada se envía al modelo activo con el historial completo.
";

const HELP_EN: &str = "modo_agentico_interactivo — commands:
  /exit | /quit | /salir   leave this mode
  /reset                   clear history (empty messages[])
  /help                    show this help

Slash commands expanded into agentic prompts (P1.1d):
  /analyze                 full project analysis
  /refactor [target]       refactoring opportunities
  /review                  code review
  /security                security analysis
  /performance             performance analysis
  /test                    generate tests
  /docs                    generate documentation
  /think <topic>           deep thinking about a topic
  /files                   list project files
  /focus <path>            focus on a specific file
  /summary                 project summary
  /fix <description>       fix a problem
  /agent <prompt>          same as typing <prompt> directly

Any other input is sent to the active model with the full history.
";

/// Lector de líneas: rustyline con TTY en stdin y stdout; si no, `read -r` sobre stdin.
enum Reader { Rl(rustyline::DefaultEditor), Plain }

impl Reader {
    fn new() -> Self {
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            if let Ok(e) = rustyline::DefaultEditor::new() { return Reader::Rl(e); }
        }
        Reader::Plain
    }
    /// None = EOF.
    fn read(&mut self, prompt: &str) -> Option<String> {
        match self {
            Reader::Rl(e) => loop {
                match e.readline(prompt) {
                    Ok(l) => { if !l.trim().is_empty() { let _ = e.add_history_entry(l.as_str()); } return Some(l); }
                    Err(rustyline::error::ReadlineError::Interrupted) => continue,
                    Err(_) => return None,
                }
            },
            Reader::Plain => {
                let mut s = String::new();
                match std::io::stdin().lock().read_line(&mut s) {
                    // `read -r` sin salto final devuelve fallo: la línea parcial se descarta.
                    Ok(0) => None,
                    Ok(_) if !s.ends_with('\n') => None,
                    Ok(_) => Some(s.trim_end_matches('\n').to_string()),
                    Err(_) => None,
                }
            }
        }
    }
}

/// modo_agentico_interactivo: loop multi-turn con sesión persistente.
/// 0 salida limpia (/exit o EOF), 1 registro de tools falló, 2 proveedor inválido.
pub fn modo_agentico_interactivo() -> i32 {
    const F: &str = "modo_agentico_interactivo";
    let provider = llm_choice();
    if provider.is_empty() {
        eprintln!("{F}: {}", t("llm_choice is not configured", "llm_choice no está configurado"));
        eprintln!("Hint: ./coder.sh -setup");
        return 2;
    }
    if !matches!(provider.as_str(), "claude" | "chatgpt" | "gemini") {
        eprintln!("{F}: {}", if is_es() { format!("provider no soportado: {provider}") } else { format!("unsupported provider: {provider}") });
        return 2;
    }
    if !register_agentic_tools(F) { return 1; }

    let mut messages = String::from("[]");
    let (mut session_id, mut status) = (String::new(), "off");
    let resume = env("CODER_RESUME_SESSION_ID");
    if !resume.is_empty() {
        if sessions::exists_rc(&resume) == 0 {
            session_id = resume.clone();
            let loaded = sessions::load(&session_id).unwrap_or_default();
            if !loaded.is_empty() && serde_json::from_str::<Value>(&loaded).is_ok() {
                messages = loaded;
                set_agentic_messages(&messages);
                status = "resumed";
            } else {
                status = "resumed-empty";
            }
        } else {
            eprintln!("({F}: {})", if is_es() { format!("session no encontrada: {resume} — creando nueva") } else { format!("session not found: {resume} — creating a new one") });
        }
    }
    if session_id.is_empty() {
        if let Some(id) = sessions::new(&provider, "", &env("CODER_SESSION_LABEL")) { session_id = id; status = "new"; }
    }

    let out_tty = std::io::stdout().is_terminal();
    if out_tty {
        let model_label = match provider.as_str() {
            "claude" => env("CODER_CLAUDE_MODEL"), "chatgpt" => env("CODER_OPENAI_MODEL"), _ => env("CODER_GEMINI_MODEL"),
        };
        let prov_label = if env("ANTHROPIC_MESSAGES_URL").is_empty() { provider.clone() } else { "hiveflow".into() };
        println!("\n  \x1b[38;5;99m⏺\x1b[0m \x1b[1magent\x1b[0m");
        println!("  \x1b[2m{} · {}\x1b[0m", prov_label, if model_label.is_empty() { "?".into() } else { model_label });
        if !session_id.is_empty() {
            println!("  \x1b[2m{}\x1b[0m", if is_es() { format!("sesión {session_id} ({status}) · reanudar: hiveflow agent --session {session_id}") }
                                           else { format!("session {session_id} ({status}) · resume: hiveflow agent --session {session_id}") });
        }
        println!("  \x1b[2m{}\x1b[0m\n", t("/exit · /reset · /help · type+Enter queues while working · Esc stops", "/exit · /reset · /help · escribe+Enter encola mientras trabaja · Esc detiene"));
    }

    let mut reader = Reader::new();
    let prompt = "\x1b[38;5;51myou\x1b[0m \x1b[2m❯\x1b[0m ";
    loop {
        let Some(line) = reader.read(prompt) else { if out_tty { println!(); } break };
        let mut user_input = line.trim().to_string();
        if user_input.is_empty() { continue; }
        match user_input.as_str() {
            "exit" | "quit" | "salir" | "/exit" | "/quit" | "/salir" => break,
            "/reset" => {
                messages = "[]".into();
                if out_tty { println!("{}", t("(agentic history cleared)", "(historial agentic limpiado)")); }
                continue;
            }
            "/help" => {
                print!("{}", if is_es() { HELP_ES } else { HELP_EN });
                println!("{}", if is_es() { format!("Tools disponibles: {TOOLS_BANNER}.") } else { format!("Available tools: {TOOLS_BANNER}.") });
                continue;
            }
            _ => {}
        }
        if user_input.starts_with('/') {
            match expand_slash(&user_input) {
                Ok(e) => user_input = e,
                Err(rc) => {
                    if rc == 1 && out_tty {
                        let c = user_input.split(' ').next().unwrap_or("");
                        println!("({F}: {})", if is_es() { format!("comando no reconocido: {c} — usa /help") } else { format!("unknown command: {c} — try /help") });
                    }
                    continue;
                }
            }
        }
        let cur: Value = serde_json::from_str(&messages).unwrap_or(json!([]));
        messages = append_user_turn(&provider, &cur, &user_input).to_string();
        set_agentic_messages("");
        set_interactive(true);
        let rc = continue_for(&provider, &messages, &mut std::io::stdout()).unwrap_or(2);
        set_interactive(false);
        let after = LAST_MESSAGES.lock().unwrap().clone();
        if !after.is_empty() { messages = after; }
        if !session_id.is_empty() && sessions::save_quiet(&session_id, &messages, &provider, "") != 0 {
            eprintln!("({F}: {})", if is_es() { format!("sessions_save falló para {session_id} — turno no persistido") }
                                   else { format!("sessions_save failed for {session_id} — turn not persisted") });
        }
        if rc != 0 && rc != 3 {
            eprintln!("({F}: {})", if is_es() { format!("adapter rc={rc}; usa /reset si el historial quedó inconsistente") }
                                   else { format!("adapter rc={rc}; use /reset if the history is inconsistent") });
        }
    }
    0
}

// ───────────────────────── soporte de pruebas ─────────────────────────

/// Candado + sandbox de entorno para las pruebas unitarias del grupo engine:
/// HOME, config de Hiveflow y CONFIG_DIR del motor en carpetas temporales,
/// sin API keys reales.
#[cfg(test)]
pub fn test_env_lock() -> std::sync::MutexGuard<'static, ()> {
    let l = &crate::agent::tools::util::testing::LOCK;
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let d = tempfile::tempdir().unwrap().keep();
        std::env::set_var("HOME", d.join("home"));
        std::env::set_var("HF_CONFIG_DIR", d.join("hfcfg"));
        std::env::set_var("HIVEFLOW_CONFIG_DIR", d.join("hfcfg"));
        std::env::set_var("HF_CONFIG_FILE", d.join("hfcfg/config.json"));
        std::env::set_var("HIVEFLOW_ENGINE_DIR", d.join("engine"));
        std::env::set_var("HIVEFLOW_API_URL", "http://127.0.0.1:9");
        for k in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY", "claude_api_key", "chatgpt_api_key", "gemini_api_key",
                  "HIVEFLOW_LLM_PROVIDER", "HIVEFLOW_LLM_KEY", "HIVEFLOW_LLM_MODEL", "HIVEFLOW_LLM_URL", "CODER_SYSTEM_PROMPT"] {
            std::env::remove_var(k);
        }
        let _ = std::fs::create_dir_all(d.join("home"));
        let _ = std::fs::create_dir_all(d.join("hfcfg"));
    });
    l.lock().unwrap_or_else(|e| e.into_inner())
}

/// Servidor HTTP falso para las pruebas: responde en orden una lista de cuerpos
/// y registra cada petición (método, ruta, headers en minúscula, cuerpo).
#[cfg(test)]
pub mod mock {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone)]
    pub struct Req { pub method: String, pub path: String, pub headers: Vec<(String, String)>, pub body: String }
    impl Req {
        pub fn header(&self, k: &str) -> Option<String> { self.headers.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()) }
        pub fn json(&self) -> serde_json::Value { serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null) }
    }

    pub struct Server { pub url: String, pub reqs: Arc<Mutex<Vec<Req>>> }
    impl Server {
        pub fn requests(&self) -> Vec<Req> { self.reqs.lock().unwrap().clone() }
    }

    /// Arranca el servidor con respuestas en orden; tras la última, repite la última.
    pub fn start(responses: Vec<String>) -> Server {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let reqs = Arc::new(Mutex::new(vec![]));
        let r2 = reqs.clone();
        std::thread::spawn(move || {
            let mut i = 0usize;
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut rd = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                if rd.read_line(&mut first).is_err() { continue; }
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut headers = vec![];
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    if rd.read_line(&mut h).unwrap_or(0) == 0 { break; }
                    let h = h.trim_end().to_string();
                    if h.is_empty() { break; }
                    if let Some((k, v)) = h.split_once(':') {
                        let k = k.trim().to_ascii_lowercase();
                        if k == "content-length" { len = v.trim().parse().unwrap_or(0); }
                        headers.push((k, v.trim().to_string()));
                    }
                }
                let mut body = vec![0u8; len];
                let _ = rd.read_exact(&mut body);
                r2.lock().unwrap().push(Req { method, path, headers, body: String::from_utf8_lossy(&body).to_string() });
                let resp = responses.get(i.min(responses.len().saturating_sub(1))).cloned().unwrap_or_default();
                i += 1;
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp.len(), resp);
                let _ = s.flush();
            }
        });
        Server { url, reqs }
    }
}


#[cfg(test)]
mod tests {
    //! Port de tests/test_agentic_loop_{anthropic,openai,gemini}.sh,
    //! test_agentic_continue.sh, test_parallel_dispatch.sh, test_consultar_llm_agentic.sh,
    //! test_slash_expand.sh y partes de test_hiveflow_agent.sh. Las llamadas al API
    //! van a `mock::start` (servidor local con respuestas en orden) y las tools son
    //! falsas, registradas en `agent::tools`.
    use super::*;
    use crate::agent::tools::ToolOutput;
    use std::sync::Arc;

    fn reset_env() {
        for k in ["ANTHROPIC_API_KEY", "claude_api_key", "ANTHROPIC_MESSAGES_URL", "OPENAI_API_KEY", "chatgpt_api_key",
                  "OPENAI_CHAT_COMPLETIONS_URL", "GEMINI_API_KEY", "gemini_api_key", "GEMINI_BASE_URL", "CODER_SYSTEM_PROMPT",
                  "TOOL_LOOP_MAX_ITERATIONS", "CODER_TOOL_PARALLEL", "CODER_CLAUDE_MODEL", "CODER_CLAUDE_MAX_TOKENS",
                  "CODER_OPENAI_MODEL", "CODER_OPENAI_MAX_TOKENS", "CODER_GEMINI_MODEL", "CODER_GEMINI_MAX_TOKENS",
                  "CODER_COMPACT_CHARS", "CODER_COMPACT_KEEP", "CODER_AGENT_TOOLS", "CODER_TOKENS_IN", "CODER_TOKENS_OUT", "CODER_AGENT_TRACE"] {
            std::env::remove_var(k);
        }
        tools::clear();
        set_llm_choice("");
        set_interactive(false);
    }

    fn fake(name: &str, f: impl Fn(&Value) -> ToolOutput + Send + Sync + 'static) {
        tools::register(name, json!({"name": name, "description": "fake", "input_schema": {"type": "object", "properties": {"x": {"type": "string"}}}}), Arc::new(f));
    }
    fn echo_tool() { fake("echo", |i| ToolOutput::ok(format!("echo:{}\n", i["x"].as_str().unwrap_or("")))); }
    fn fail_tool() { fake("boom", |_| ToolOutput::fail(1, "boom failed")); }
    fn msgs() -> Value { serde_json::from_str(&agentic_messages()).unwrap() }
    fn run_a(input: &Value) -> (i32, String) { let mut b = vec![]; let rc = anthropic_continue(&input.to_string(), &mut b); (rc, String::from_utf8_lossy(&b).to_string()) }
    fn run_o(input: &Value) -> (i32, String) { let mut b = vec![]; let rc = openai_continue(&input.to_string(), &mut b); (rc, String::from_utf8_lossy(&b).to_string()) }
    fn run_g(input: &Value) -> (i32, String) { let mut b = vec![]; let rc = gemini_continue(&input.to_string(), &mut b); (rc, String::from_utf8_lossy(&b).to_string()) }

    fn a_text(t: &str, stop: &str) -> String { json!({"type": "message", "content": [{"type": "text", "text": t}], "stop_reason": stop, "usage": {"input_tokens": 10, "output_tokens": 2}}).to_string() }
    fn a_tools(calls: &[(&str, &str, Value)]) -> String {
        let c: Vec<Value> = calls.iter().map(|(id, n, i)| json!({"type": "tool_use", "id": id, "name": n, "input": i})).collect();
        json!({"content": c, "stop_reason": "tool_use"}).to_string()
    }
    fn setup_a(responses: Vec<String>) -> mock::Server {
        let s = mock::start(responses);
        std::env::set_var("ANTHROPIC_API_KEY", "sk-test");
        std::env::set_var("ANTHROPIC_MESSAGES_URL", format!("{}/v1/messages", s.url));
        s
    }

    // ── test_agentic_loop_anthropic.sh: helpers ──
    #[test]
    fn anthropic_helpers() {
        let _g = test_env_lock();
        reset_env();
        let tu: Value = serde_json::from_str(r#"{"content":[{"type":"text","text":"Voy a leer"},{"type":"tool_use","id":"toolu_01XYZ","name":"read_file","input":{"path":"a.sh","limit":50}}],"stop_reason":"tool_use"}"#).unwrap();
        assert_eq!(anthropic_extract_text(&tu), "Voy a leer");
        assert_eq!(anthropic_extract_stop_reason(&tu), "tool_use");
        assert_eq!(anthropic_extract_stop_reason(&json!({"id": "x"})), "unknown");
        let j = anthropic_extract_tool_uses(&tu);
        assert_eq!(j.len(), 1);
        assert_eq!((j[0].id.as_str(), j[0].name.as_str()), ("toolu_01XYZ", "read_file"));
        assert_eq!(serde_json::from_str::<Value>(&j[0].input).unwrap(), json!({"path": "a.sh", "limit": 50}));
        assert!(anthropic_extract_tool_uses(&json!({"content": [{"type": "text", "text": "x"}]})).is_empty());
        // regression iter 18: strings multi-línea intactos
        let ml = json!({"content": [{"type": "tool_use", "id": "t", "name": "write_file", "input": {"content": "line1\nline2 with \"quotes\"\nline3"}}]});
        let j = anthropic_extract_tool_uses(&ml);
        assert_eq!(serde_json::from_str::<Value>(&j[0].input).unwrap()["content"], "line1\nline2 with \"quotes\"\nline3");
        // error del backend de Hiveflow: message arriba, sin la forma del proveedor
        assert_eq!(backend_error(&json!({"success": false, "message": "Token inválido"})).as_deref(), Some("Token inválido"));
        assert_eq!(backend_error(&json!({"error": "Unauthorized"})).as_deref(), Some("Unauthorized"));
        assert_eq!(backend_error(&json!({"content": [], "stop_reason": "end_turn", "message": "x"})), None);
        assert_eq!(backend_error(&json!({"error": {"message": "x"}})), None);
        // http_post (agente → /api/cli/llm) manda el idioma del CLI
        let srv = mock::start(vec!["{}".into()]);
        let _ = http_post(&format!("{}/api/cli/llm/v1/messages", srv.url), &[], "{}");
        assert_eq!(srv.requests()[0].header("accept-language").as_deref(), Some(crate::core::i18n::lang()));
        assert!(anthropic_is_api_error(&json!({"type": "error", "error": {"type": "authentication_error"}})));
        assert!(!anthropic_is_api_error(&tu));
        assert_eq!(anthropic_build_tool_result("id1", "out", true), json!({"type": "tool_result", "tool_use_id": "id1", "content": "out", "is_error": true}));
        let p = anthropic_build_payload("m", &json!(100), &json!([]), &json!([{"role": "user", "content": "hola"}]));
        assert_eq!(p.to_string(), r#"{"model":"m","max_tokens":100,"tools":[],"messages":[{"role":"user","content":"hola"}]}"#);
        std::env::set_var("CODER_SYSTEM_PROMPT", "contexto del proyecto");
        let p = anthropic_build_payload("m", &json!(100), &json!([]), &json!([{"role": "user", "content": "hola"}]));
        assert_eq!(p["system"], "contexto del proyecto");
        std::env::remove_var("CODER_SYSTEM_PROMPT");
        let m = anthropic_append_assistant(&json!([{"role": "user", "content": "x"}]), &tu);
        assert_eq!(m[1]["role"], "assistant");
        assert_eq!(m[1]["content"], tu["content"]);
        let m = anthropic_append_tool_results(&m, &json!([anthropic_build_tool_result("i", "c", false)]));
        assert_eq!(m[2]["role"], "user");
        assert_eq!(m[2]["content"][0]["type"], "tool_result");
    }

    // ── test_agentic_loop_anthropic.sh + test_agentic_continue.sh: loop ──
    #[test]
    fn anthropic_loop_flows() {
        let _g = test_env_lock();
        reset_env();
        let mut b = vec![];
        assert_eq!(anthropic_loop("", &mut b), 2);
        assert_eq!(run_a(&json!([{"role": "user", "content": "x"}])).0, 1, "sin key");
        assert_eq!(msgs(), json!([{"role": "user", "content": "x"}]), "estado preservado");
        let mut b = vec![];
        assert_eq!(anthropic_continue("", &mut b), 2);
        assert_eq!(agentic_messages(), "[]");
        assert_eq!(anthropic_continue("{\"a\":1}", &mut b), 2);
        assert_eq!(anthropic_continue("[]", &mut b), 2);

        // 2 turnos: tool_use → tool_result → end_turn
        echo_tool();
        let s = setup_a(vec![a_tools(&[("tu1", "echo", json!({"x": "hi"}))]), a_text("Listo.", "end_turn")]);
        let (rc, out) = run_a(&json!([{"role": "user", "content": "usa echo"}]));
        assert_eq!((rc, out.as_str()), (0, "Listo.\n"));
        let m = msgs();
        assert_eq!(m.as_array().unwrap().len(), 4);
        assert_eq!(m[2]["content"][0], json!({"type": "tool_result", "tool_use_id": "tu1", "content": "echo:hi", "is_error": false}));
        let reqs = s.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].header("x-api-key").as_deref(), Some("sk-test"));
        assert_eq!(reqs[0].header("anthropic-version").as_deref(), Some("2023-06-01"));
        let p = reqs[0].json();
        assert_eq!(p["model"], "claude-haiku-4-5-20251001");
        assert_eq!(p["max_tokens"], 4096);
        assert_eq!(p["tools"][0]["name"], "echo");
        assert_eq!(tokens(), (10, 2));

        // multi-turn threading: lo devuelto alimenta el siguiente _continue
        let _s = setup_a(vec![a_text("segunda", "end_turn")]);
        let mut next = msgs();
        next.as_array_mut().unwrap().push(json!({"role": "user", "content": "otra"}));
        let (rc, _) = run_a(&next);
        assert_eq!(rc, 0);
        assert_eq!(msgs().as_array().unwrap().len(), 6);

        // API error, billing, stop_sequence, max_tokens, desconocido, sin bloques, JSON inválido
        let u = json!([{"role": "user", "content": "x"}]);
        let _s = setup_a(vec![r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#.into()]);
        assert_eq!(run_a(&u).0, 1);
        let _s = setup_a(vec![r#"{"type":"error","error":{"type":"billing_error","message":"no credits"}}"#.into()]);
        assert_eq!(run_a(&u).0, 1);
        let _s = setup_a(vec![a_text("a", "stop_sequence")]);
        assert_eq!(run_a(&u).0, 0);
        let _s = setup_a(vec![json!({"content": [{"type": "text", "text": "cut"}, {"type": "tool_use", "id": "tx", "name": "echo", "input": {}}], "stop_reason": "max_tokens"}).to_string()]);
        assert_eq!(run_a(&u).0, 0);
        let m = msgs();
        assert_eq!(m[2]["content"][0]["tool_use_id"], "tx", "max_tokens repara el tool_use truncado");
        let _s = setup_a(vec![a_text("a", "weird")]);
        assert_eq!(run_a(&u).0, 1);
        let _s = setup_a(vec![json!({"content": [{"type": "text", "text": "a"}], "stop_reason": "tool_use"}).to_string()]);
        assert_eq!(run_a(&u).0, 1);
        let _s = setup_a(vec!["<html>nope</html>".into()]);
        assert_eq!(run_a(&u).0, 1);
        assert_eq!(msgs(), u);

        // iteration cap
        std::env::set_var("TOOL_LOOP_MAX_ITERATIONS", "3");
        let s = setup_a(vec![a_tools(&[("t", "echo", json!({}))])]);
        assert_eq!(run_a(&u).0, 1);
        assert_eq!(s.requests().len(), 3);
        std::env::remove_var("TOOL_LOOP_MAX_ITERATIONS");

        // error de dispatch → is_error=true reinyectado
        let s = setup_a(vec![a_tools(&[("t1", "no_such_tool", json!({}))]), a_text("ok", "end_turn")]);
        assert_eq!(run_a(&u).0, 0);
        let tr = &s.requests()[1].json()["messages"][2]["content"][0];
        assert_eq!(tr["is_error"], true);
        assert_eq!(tr["content"], "dispatch_tool: tool not registered: no_such_tool");

        // curl falla (nadie escucha)
        std::env::set_var("ANTHROPIC_MESSAGES_URL", "http://127.0.0.1:9/v1/messages");
        assert_eq!(run_a(&u).0, 1);
        reset_env();
    }

    // ── test_agentic_continue.sh P2.parallel-2: orden y is_error con N tool_uses ──
    #[test]
    fn anthropic_parallel_order() {
        let _g = test_env_lock();
        reset_env();
        echo_tool();
        fail_tool();
        fake("slow", |i| { std::thread::sleep(std::time::Duration::from_millis(i["ms"].as_u64().unwrap_or(0))); ToolOutput::ok(format!("slow{}", i["ms"])) });
        for par in ["1", "4"] {
            std::env::set_var("CODER_TOOL_PARALLEL", par);
            let s = setup_a(vec![a_tools(&[("a", "slow", json!({"ms": 300})), ("b", "boom", json!({})), ("c", "slow", json!({"ms": 10})), ("d", "echo", json!({"x": "4"}))]),
                                 a_text("fin", "end_turn")]);
            assert_eq!(run_a(&json!([{"role": "user", "content": "x"}])).0, 0);
            let trs = s.requests()[1].json()["messages"][2]["content"].clone();
            let ids: Vec<&str> = trs.as_array().unwrap().iter().map(|t| t["tool_use_id"].as_str().unwrap()).collect();
            assert_eq!(ids, vec!["a", "b", "c", "d"], "par={par}");
            assert_eq!(trs[0]["content"], "slow300");
            assert_eq!(trs[1], json!({"type": "tool_result", "tool_use_id": "b", "content": "boom failed", "is_error": true}));
            assert_eq!(trs[3]["content"], "echo:4");
        }
        reset_env();
    }

    // _anthropic_repair_history / _anthropic_compact_history
    #[test]
    fn anthropic_repair_and_compact() {
        let _g = test_env_lock();
        reset_env();
        let h = json!([{"role": "user", "content": "x"},
                       {"role": "assistant", "content": [{"type": "tool_use", "id": "a", "name": "n", "input": {}}, {"type": "tool_use", "id": "b", "name": "n", "input": {}}]},
                       {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "a", "content": "ok"}]}]);
        let r = anthropic_repair_history(&h);
        assert_eq!(r.as_array().unwrap().len(), 4);
        assert_eq!(r[2]["content"][0], json!({"type": "tool_result", "tool_use_id": "b", "content": "(interrupted by the user before this tool could run)", "is_error": true}));
        let ok = json!([{"role": "user", "content": "x"}, {"role": "assistant", "content": "y"}]);
        assert_eq!(anthropic_repair_history(&ok), ok);
        // compactación: 20 mensajes > umbral → resumen + cola sin tool_results huérfanos
        let s = setup_a(vec![a_text("RESUMEN DENSO", "end_turn")]);
        std::env::set_var("CODER_COMPACT_CHARS", "100");
        std::env::set_var("CODER_COMPACT_KEEP", "4");
        let mut long = vec![];
        for i in 0..16 { long.push(json!({"role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("mensaje {i}")})); }
        long.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "z", "content": "c"}]}));
        long.push(json!({"role": "assistant", "content": "a"}));
        long.push(json!({"role": "user", "content": "u"}));
        long.push(json!({"role": "assistant", "content": "b"}));
        let c = anthropic_compact_history(&Value::Array(long.clone()), "sk");
        assert_eq!(c.as_array().unwrap().len(), 4);
        assert_eq!(c[0]["content"], "[Resumen de la conversación previa — el detalle completo fue compactado]\nRESUMEN DENSO");
        assert_eq!(c[1]["content"], "a");
        let p = s.requests()[0].json();
        assert_eq!(p["max_tokens"], 1500);
        assert!(p.get("tools").is_none());
        std::env::set_var("CODER_COMPACT_CHARS", "1000000");
        assert_eq!(anthropic_compact_history(&Value::Array(long), "sk").as_array().unwrap().len(), 20);
        reset_env();
    }

    // ── test_agentic_loop_openai.sh + continue ──
    #[test]
    fn openai_helpers_and_loop() {
        let _g = test_env_lock();
        reset_env();
        let tools = json!([{"name": "read_file", "description": "d", "input_schema": {"type": "object"}}]);
        assert_eq!(openai_transform_tools(&tools), json!([{"type": "function", "function": {"name": "read_file", "description": "d", "parameters": {"type": "object"}}}]));
        let r: Value = serde_json::from_str(r#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"echo","arguments":"{\"x\":\"a\\nb\"}"}}]},"finish_reason":"tool_calls"}]}"#).unwrap();
        assert_eq!(openai_extract_text(&r), "");
        assert_eq!(openai_extract_finish_reason(&r), "tool_calls");
        assert_eq!(openai_extract_finish_reason(&json!({})), "unknown");
        let j = openai_extract_tool_calls(&r);
        assert_eq!((j[0].id.as_str(), j[0].name.as_str(), j[0].input.as_str()), ("c1", "echo", "{\"x\":\"a\\nb\"}"));
        assert!(openai_is_api_error(&json!({"error": {"message": "x"}})));
        assert!(!openai_is_api_error(&json!({"error": null})));
        let p = openai_build_payload("m", &json!([]), &json!([{"role": "user", "content": "hola"}]), "");
        assert_eq!(p.to_string(), r#"{"model":"m","messages":[{"role":"user","content":"hola"}],"tools":[],"tool_choice":"auto"}"#);
        std::env::set_var("CODER_SYSTEM_PROMPT", "ctx");
        let p = openai_build_payload("m", &json!([]), &json!([{"role": "user", "content": "hola"}]), "50");
        assert_eq!(p["messages"][0], json!({"role": "system", "content": "ctx"}));
        assert_eq!(p["max_tokens"], 50);
        std::env::remove_var("CODER_SYSTEM_PROMPT");
        assert_eq!(openai_append_tool_result(&json!([]), "c1", "out"), json!([{"role": "tool", "tool_call_id": "c1", "content": "out"}]));
        assert_eq!(openai_append_assistant(&json!([]), &r)[0]["tool_calls"][0]["id"], "c1");

        let mut b = vec![];
        assert_eq!(openai_loop("", &mut b), 2);
        let u = json!([{"role": "user", "content": "x"}]);
        assert_eq!(run_o(&u).0, 1, "sin key");
        assert_eq!(msgs(), u);
        echo_tool();
        fail_tool();
        let stop = |t: &str, fr: &str| json!({"choices": [{"message": {"role": "assistant", "content": t}, "finish_reason": fr}], "usage": {"prompt_tokens": 30, "completion_tokens": 5}}).to_string();
        let calls = |c: &[(&str, &str, &str)]| json!({"choices": [{"message": {"role": "assistant", "content": null,
            "tool_calls": c.iter().map(|(id, n, a)| json!({"id": id, "type": "function", "function": {"name": n, "arguments": a}})).collect::<Vec<_>>()}, "finish_reason": "tool_calls"}]}).to_string();
        for par in ["1", "4"] {
            std::env::set_var("CODER_TOOL_PARALLEL", par);
            let s = mock::start(vec![calls(&[("c1", "echo", "{\"x\":\"a\"}"), ("c2", "boom", "{}"), ("c3", "echo", "")]), stop("fin", "stop")]);
            std::env::set_var("OPENAI_API_KEY", "sk-o");
            std::env::set_var("OPENAI_CHAT_COMPLETIONS_URL", &s.url);
            let (rc, out) = run_o(&u);
            assert_eq!((rc, out.as_str()), (0, "fin\n"));
            let m = msgs();
            assert_eq!(m.as_array().unwrap().len(), 6);
            assert_eq!(m[2], json!({"role": "tool", "tool_call_id": "c1", "content": "echo:a"}));
            assert_eq!(m[3]["content"], "ERROR: boom failed");
            assert_eq!(m[4]["content"], "echo:");
            let r0 = &s.requests()[0];
            assert_eq!(r0.header("authorization").as_deref(), Some("Bearer sk-o"));
            assert_eq!(r0.json()["model"], "gpt-4o-mini");
            assert_eq!(r0.json()["tool_choice"], "auto");
        }
        let fin = |fr: &str| { let s = mock::start(vec![stop("t", fr)]); std::env::set_var("OPENAI_CHAT_COMPLETIONS_URL", &s.url); run_o(&u).0 };
        assert_eq!(fin("length"), 0);
        assert_eq!(fin("content_filter"), 0);
        assert_eq!(fin("weird"), 1);
        let s = mock::start(vec![r#"{"error":{"message":"bad key"}}"#.into()]);
        std::env::set_var("OPENAI_CHAT_COMPLETIONS_URL", &s.url);
        assert_eq!(run_o(&u).0, 1);
        let s = mock::start(vec![json!({"choices": [{"message": {"role": "assistant"}, "finish_reason": "tool_calls"}]}).to_string()]);
        std::env::set_var("OPENAI_CHAT_COMPLETIONS_URL", &s.url);
        assert_eq!(run_o(&u).0, 1);
        std::env::set_var("TOOL_LOOP_MAX_ITERATIONS", "2");
        let s = mock::start(vec![calls(&[("c", "echo", "{}")])]);
        std::env::set_var("OPENAI_CHAT_COMPLETIONS_URL", &s.url);
        assert_eq!(run_o(&u).0, 1);
        assert_eq!(s.requests().len(), 2);
        reset_env();
    }

    // ── test_agentic_loop_gemini.sh + continue ──
    #[test]
    fn gemini_helpers_and_loop() {
        let _g = test_env_lock();
        reset_env();
        let tools = json!([{"name": "read_file", "description": "d", "input_schema": {"type": "object", "properties": {"path": {"type": "string"}, "n": {"type": "integer"}}}}]);
        let g = gemini_transform_tools(&tools);
        assert_eq!(g[0]["function_declarations"][0]["parameters"]["type"], "OBJECT");
        assert_eq!(g[0]["function_declarations"][0]["parameters"]["properties"]["path"]["type"], "STRING");
        assert_eq!(gemini_transform_tools(&json!([])), json!([{"function_declarations": []}]));
        let r: Value = serde_json::from_str(r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"hola"},{"functionCall":{"name":"echo","args":{"x":"1"}}},{"functionCall":{"name":"boom"}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":2}}"#).unwrap();
        assert_eq!(gemini_extract_text(&r), "hola");
        assert_eq!(gemini_extract_finish_reason(&r), "STOP");
        assert_eq!(gemini_extract_finish_reason(&json!({})), "unknown");
        let j = gemini_extract_function_calls(&r);
        assert_eq!(j.len(), 2);
        assert_eq!((j[1].id.as_str(), j[1].name.as_str(), j[1].input.as_str()), ("1", "boom", "{}"));
        assert!(gemini_has_function_calls(&r));
        assert!(gemini_is_api_error(&json!({"error": {"status": "X"}})));
        assert_eq!(gemini_build_payload(&json!([]), &json!([]), "").to_string(), r#"{"contents":[],"tools":[]}"#);
        std::env::set_var("CODER_SYSTEM_PROMPT", "ctx gemini");
        let p = gemini_build_payload(&json!([]), &json!([]), "50");
        assert_eq!(p["systemInstruction"]["parts"][0]["text"], "ctx gemini");
        assert_eq!(p["generationConfig"]["maxOutputTokens"], 50);
        std::env::remove_var("CODER_SYSTEM_PROMPT");
        assert_eq!(gemini_build_function_response_part("n", "c"), json!({"functionResponse": {"name": "n", "response": {"content": "c"}}}));
        std::env::set_var("GEMINI_BASE_URL", "http://x/v1beta");
        assert_eq!(gemini_build_url("gm"), "http://x/v1beta/models/gm:generateContent");

        let mut b = vec![];
        assert_eq!(gemini_loop("", &mut b), 2);
        let u = json!([{"role": "user", "parts": [{"text": "x"}]}]);
        assert_eq!(run_g(&u).0, 1, "sin key");
        echo_tool();
        fail_tool();
        let stop = |fr: &str| json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "fin"}]}, "finishReason": fr}]}).to_string();
        for par in ["1", "4"] {
            std::env::set_var("CODER_TOOL_PARALLEL", par);
            let s = mock::start(vec![r.to_string(), stop("STOP")]);
            std::env::set_var("GEMINI_API_KEY", "gk");
            std::env::set_var("GEMINI_BASE_URL", &s.url);
            let (rc, out) = run_g(&u);
            assert_eq!((rc, out.as_str()), (0, "hola\nfin\n"));
            let m = msgs();
            assert_eq!(m.as_array().unwrap().len(), 4);
            assert_eq!(m[2]["parts"], json!([{"functionResponse": {"name": "echo", "response": {"content": "echo:1"}}},
                                              {"functionResponse": {"name": "boom", "response": {"content": "ERROR: boom failed"}}}]));
            let r0 = &s.requests()[0];
            assert_eq!(r0.path, "/models/gemini-2.5-flash:generateContent");
            assert_eq!(r0.header("x-goog-api-key").as_deref(), Some("gk"));
        }
        let fin = |fr: &str| { let s = mock::start(vec![stop(fr)]); std::env::set_var("GEMINI_BASE_URL", &s.url); run_g(&u).0 };
        assert_eq!(fin("MAX_TOKENS"), 0);
        assert_eq!(fin("SAFETY"), 1);
        assert_eq!(fin("RECITATION"), 1);
        assert_eq!(fin("ZZZ"), 1);
        let s = mock::start(vec![r#"{"error":{"status":"PERMISSION_DENIED"}}"#.into()]);
        std::env::set_var("GEMINI_BASE_URL", &s.url);
        assert_eq!(run_g(&u).0, 1);
        reset_env();
    }

    // ── test_parallel_dispatch.sh ──
    #[test]
    fn parallel_dispatch() {
        let _g = test_env_lock();
        reset_env();
        echo_tool();
        fail_tool();
        fake("sleep", |_| { std::thread::sleep(std::time::Duration::from_millis(300)); ToolOutput::ok("z") });
        fake("multi", |_| ToolOutput::ok("l1\nl2\n\n"));
        let job = |id: &str, n: &str, i: &str| Job { id: id.into(), name: n.into(), input: i.into() };
        assert_eq!(dispatch_tools_parallel(&[job("1", "echo", "{}")], "x"), Err(2));
        assert_eq!(dispatch_tools_parallel(&[job("1", "echo", "{}")], ""), Err(2));
        assert_eq!(dispatch_tools_parallel(&[], "1"), Err(2));
        assert_eq!(dispatch_tools_parallel(&[job("", "echo", "{}")], "1"), Err(2));
        for mw in ["1", "4"] {
            let r = dispatch_tools_parallel(&[job("a", "echo", "{\"x\":\"1\"}"), job("b", "boom", "{}"), job("c", "multi", ""),
                                               job("d", "nope", "{}"), job("e", "echo", "not json"), job("f", "echo", "null")], mw).unwrap();
            assert_eq!(r.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c", "d", "e", "f"]);
            assert_eq!((r[0].rc, r[0].output.as_str()), (0, "echo:1"));
            assert_eq!((r[1].rc, r[1].output.as_str()), (1, "boom failed"));
            assert_eq!((r[2].rc, r[2].output.as_str()), (0, "l1\nl2"));
            assert_eq!((r[3].rc, r[3].output.as_str()), (1, "dispatch_tool: tool not registered: nope"));
            assert_eq!((r[4].rc, r[4].output.as_str()), (2, "dispatch_tool: invalid JSON input for tool 'echo'"));
            assert_eq!(r[5].rc, 2);
        }
        let t0 = std::time::Instant::now();
        let r = dispatch_tools_parallel(&(0..4).map(|i| job(&i.to_string(), "sleep", "{}")).collect::<Vec<_>>(), "4").unwrap();
        assert!(t0.elapsed().as_millis() < 900, "paralelo real: {:?}", t0.elapsed());
        assert_eq!(r.len(), 4);
        let t0 = std::time::Instant::now();
        dispatch_tools_parallel(&(0..4).map(|i| job(&i.to_string(), "sleep", "{}")).collect::<Vec<_>>(), "2").unwrap();
        assert!(t0.elapsed().as_millis() >= 600, "lotes de 2");
        // dispatch_tool directo
        assert_eq!(dispatch_tool("", "{}").rc, 2);
        assert_eq!(dispatch_tool("echo", "").stdout, "echo:\n");
        reset_env();
    }

    // ── test_consultar_llm_agentic.sh ──
    #[test]
    fn consultar() {
        let _g = test_env_lock();
        reset_env();
        tools::clear(); // el registro es global: otras pruebas pueden dejar tools
        let mut b = vec![];
        set_llm_choice("claude");
        assert_eq!(consultar_llm_agentic("", &mut b), 2);
        set_llm_choice("");
        assert_eq!(consultar_llm_agentic("hola", &mut b), 2);
        set_llm_choice("bogus");
        assert_eq!(consultar_llm_agentic("hola", &mut b), 2);
        assert_eq!(tools::list(), vec!["read_file", "write_file", "edit_file", "bash_exec", "web_fetch", "grep_search", "glob_files", "subagent"],
                   "registra el set canónico en orden");
        tools::clear();
        std::env::set_var("CODER_AGENT_TOOLS", "read_file bogus_tool");
        set_llm_choice("claude");
        assert_eq!(consultar_llm_agentic("hola", &mut b), 1);
        std::env::set_var("CODER_AGENT_TOOLS", "read_file grep_search glob_files web_fetch");
        tools::clear();
        assert!(register_agentic_tools("test"));
        assert_eq!(tools::list().len(), 4);
        std::env::remove_var("CODER_AGENT_TOOLS");
        // one-shot por proveedor
        for (prov, resp) in [("claude", a_text("A", "end_turn")),
                             ("chatgpt", json!({"choices": [{"message": {"role": "assistant", "content": "O"}, "finish_reason": "stop"}]}).to_string()),
                             ("gemini", json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "G"}]}, "finishReason": "STOP"}]}).to_string())] {
            tools::clear();
            let s = mock::start(vec![resp]);
            std::env::set_var("ANTHROPIC_API_KEY", "k"); std::env::set_var("OPENAI_API_KEY", "k"); std::env::set_var("GEMINI_API_KEY", "k");
            std::env::set_var("ANTHROPIC_MESSAGES_URL", &s.url); std::env::set_var("OPENAI_CHAT_COMPLETIONS_URL", &s.url); std::env::set_var("GEMINI_BASE_URL", &s.url);
            set_llm_choice(prov);
            let mut b = vec![];
            assert_eq!(consultar_llm_agentic("hola", &mut b), 0, "{prov}");
            assert_eq!(b.len(), 2);
            let p = s.requests()[0].json();
            let first = if prov == "gemini" { p["contents"][0].clone() } else { p["messages"][0].clone() };
            assert_eq!(first["role"], "user");
        }
        reset_env();
    }

    // ── test_hiveflow_agent.sh: _agentic_track_usage acumula (3 shapes) ──
    #[test]
    fn usage_tracking() {
        let _g = test_env_lock();
        reset_env();
        track_usage(r#"{"usage":{"input_tokens":100,"output_tokens":20}}"#);
        assert_eq!(tokens(), (100, 20));
        track_usage(r#"{"usage":{"prompt_tokens":30,"completion_tokens":5}}"#);
        assert_eq!(tokens(), (130, 25));
        track_usage(r#"{"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":2}}"#);
        assert_eq!(tokens(), (140, 27));
        track_usage(r#"{"sin":"usage"}"#);
        track_usage("esto no es json");
        assert_eq!(tokens(), (140, 27));
        assert_eq!(std::env::var("CODER_TOKENS_IN").unwrap(), "140");
        reset_env();
    }

    // ── test_slash_expand.sh ──
    #[test]
    fn slash_expand() {
        let _g = test_env_lock();
        crate::core::i18n::set("en");
        for c in ["/analyze", "/review", "/security", "/performance", "/test", "/docs", "/files", "/summary", "/refactor"] {
            let e = expand_slash(c).unwrap();
            assert!(!e.starts_with('/') && e.len() > 40, "{c}");
        }
        assert!(expand_slash("/analyze").unwrap().contains("bash_exec"));
        assert_eq!(expand_slash("/analyze foo"), expand_slash("/analyze"), "/analyze ignora args");
        assert!(expand_slash("/refactor src/x.rs").unwrap().contains("src/x.rs"));
        assert!(expand_slash("/think   por qué  ").unwrap().starts_with("Think deeply about: por qué."));
        assert!(expand_slash("/focus a.rs").unwrap().contains("a.rs"));
        assert!(expand_slash("/fix el bug").unwrap().contains("el bug"));
        assert_eq!(expand_slash("/agent haz algo").unwrap(), "haz algo");
        for c in ["/think", "/focus", "/fix", "/agent", "/think   "] { assert_eq!(expand_slash(c), Err(2), "{c}"); }
        assert_eq!(expand_slash("/bogus"), Err(1));
        assert_eq!(expand_slash("/exit"), Err(1));
        crate::core::i18n::set("es");
        assert!(expand_slash("/analyze").unwrap().starts_with("Analiza completamente"));
        crate::core::i18n::set("en");
    }

    // _agentic_check_user_input: Esc detiene, flechas no, líneas se encolan
    #[test]
    fn user_input_chunks() {
        let mut p = String::new();
        assert_eq!(process_user_chunk(&mut p, "hola\r\nmun"), UserInput::Queued("hola".into()));
        assert_eq!(p, "mun");
        assert_eq!(process_user_chunk(&mut p, "do\n\notra\n"), UserInput::Queued("mundo\notra".into()));
        assert_eq!(process_user_chunk(&mut p, "\x1b[A\x1b[B"), UserInput::Queued(String::new()));
        assert_eq!(process_user_chunk(&mut p, "x\x1b"), UserInput::Stop);
        assert!(p.is_empty());
    }
}
