//! Port de lib/core/memory.sh — `hiveflow memory` / `hiveflow soul`: el Soul y la
//! Memoria de tus agentes (listas de notas compartidas o propias de un agente).
//!
//! También aloja la base que reutilizan tabs.rs y mail.rs (igual que en bash, donde
//! tabs.sh y mail.sh llaman a `_hf_mem_req`, `_hf_mem_fail` y `_hf_mem_agent`), más
//! unos ayudantes que imitan los filtros de jq que usaba el CLI de bash.
use crate::core::{auth, i18n::is_es, i18n::t, ui};
use serde_json::{json, Map, Value};
use std::io::{BufRead, IsTerminal};
use std::time::Duration;

// ── ayudantes estilo jq ──────────────────────────────────────────────────────

/// Valor en `path` (claves de objeto), tratando null/false como ausente (`// …` de jq).
pub fn alt<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    match cur {
        Value::Null | Value::Bool(false) => None,
        x => Some(x),
    }
}

/// Número como lo imprime jq: enteros sin decimales.
pub fn num_str(n: &serde_json::Number) -> String {
    if n.is_i64() || n.is_u64() {
        return n.to_string();
    }
    let f = n.as_f64().unwrap_or(0.0);
    if f.fract() == 0.0 && f.abs() < 1e17 { format!("{}", f as i64) } else { format!("{f}") }
}

/// `jq -r` / interpolación `\(…)` de un valor.
pub fn raw(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => num_str(n),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// `jq -r '.a.b // empty'` → "" si falta, null o false.
pub fn s(v: &Value, path: &[&str]) -> String {
    alt(v, path).map(raw).unwrap_or_default()
}

/// `(.a // "") | .[from:to]` por caracteres (como jq con cadenas).
pub fn slice(s: &str, from: usize, to: usize) -> String {
    s.chars().skip(from).take(to.saturating_sub(from)).collect()
}

/// `.[-n:]` por caracteres.
pub fn tail(s: &str, n: usize) -> String {
    let c = s.chars().count();
    s.chars().skip(c.saturating_sub(n)).collect()
}

/// `.x // []` como lista.
pub fn arr(v: &Value, path: &[&str]) -> Vec<Value> {
    match alt(v, path) {
        Some(Value::Array(a)) => a.clone(),
        _ => vec![],
    }
}

/// Número `// 0` como f64.
pub fn num(v: &Value, path: &[&str]) -> f64 {
    match alt(v, path) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// `jq '.'`: JSON con sangría de 2.
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| "null".into())
}

/// jq `@uri`: escapa todo salvo A-Z a-z 0-9 - _ . ~
pub fn uri(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { o.push(b as char); } else { o.push_str(&format!("%{b:02X}")); }
    }
    o
}

/// `^[0-9a-fA-F]{24}$` (un ObjectId completo).
pub fn is_hex24(s: &str) -> bool {
    s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `gsub("[\t\n]"; " ")`
pub fn flat(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// `split("\n")[:n] | join("\n")`
pub fn first_lines(s: &str, n: usize) -> String {
    s.split('\n').take(n).collect::<Vec<_>>().join("\n")
}

/// `read -r ans || ans=""`: una línea de stdin; sin salto final (EOF) cuenta como vacía.
pub fn read_answer() -> String {
    let mut l = String::new();
    match std::io::stdin().lock().read_line(&mut l) {
        Ok(_) if l.ends_with('\n') => l.trim_end_matches('\n').to_string(),
        _ => String::new(),
    }
}

// ── peticiones (_hf_mem_req) ─────────────────────────────────────────────────

/// Respuesta cruda: `code` = HTTP status (0 = sin respuesta, el "000" de curl).
#[derive(Clone, Debug, Default)]
pub struct Resp {
    pub code: u16,
    pub body: String,
}

impl Resp {
    pub fn ok(&self) -> bool { (200..300).contains(&self.code) }
    pub fn json(&self) -> Value { serde_json::from_str(&self.body).unwrap_or(Value::Null) }
    /// `.message // .error // empty`
    pub fn msg(&self) -> String {
        let j = self.json();
        alt(&j, &["message"]).or_else(|| alt(&j, &["error"])).map(raw).unwrap_or_default()
    }
}

/// `_hf_mem_req METHOD PATH [JSON]` contra `${HIVEFLOW_API_URL%/}/api/PATH`, con el
/// token, `Content-Type: application/json` y `X-Organization-Id: $HIVEFLOW_ORG_ID`.
pub fn req(method: &str, path: &str, body: Option<&str>) -> Resp {
    let url = format!("{}/api/{}", auth::api_url().trim_end_matches('/'), path);
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let r = crate::core::api::client(30)
        .request(m, &url)
        .header("Authorization", format!("Bearer {}", auth::token()))
        .header("Content-Type", "application/json");
    let mut r = crate::core::api::with_tz(r);
    if let Ok(org) = std::env::var("HIVEFLOW_ORG_ID") {
        if !org.is_empty() { r = r.header("X-Organization-Id", org); }
    }
    if let Some(b) = body { if !b.is_empty() { r = r.body(b.to_string()); } }
    match r.timeout(Duration::from_secs(30)).send() {
        Ok(resp) => {
            let code = resp.status().as_u16();
            let body = resp.text().unwrap_or_default();
            crate::core::api::check_switch(code, &body);
            Resp { code, body }
        }
        Err(_) => Resp { code: 0, body: String::new() },
    }
}

/// `_hf_mem_fail [hint]`: explica en stderr una petición fallida.
pub fn fail(r: &Resp, hint: &str) {
    // Interruptor maestro: `req` ya lo explicó (api::check_switch); no repetir un error genérico
    if crate::core::api::switch_scope(r.code, &r.body).is_some() { return; }
    let msg = r.msg();
    let api = auth::api_url();
    match r.code {
        0 => ui::err(&if is_es() { format!("No se pudo contactar {api}") } else { format!("Could not reach {api}") }),
        401 | 403 => {
            if msg.is_empty() {
                ui::err(&if is_es() { format!("No autorizado (HTTP {}) — haz /login", r.code) } else { format!("Not authorized (HTTP {}) — run /login", r.code) });
            } else { ui::err(&msg); }
        }
        404 => {
            if msg.is_empty() {
                ui::err(&t("This backend does not support Soul/Memory yet (HTTP 404)", "Este backend aún no soporta Soul/Memory (HTTP 404)"));
            } else if msg == "Agent not found" {
                ui::err(&t("Agent not found (or it is not yours)", "Agente no encontrado (o no es tuyo)"));
            } else { ui::err(&msg); }
        }
        c => {
            ui::err(&if msg.is_empty() { format!("HTTP {c}") } else { msg });
            if c == 400 && !hint.is_empty() { ui::dim(hint); }
        }
    }
}

/// Agente resuelto: id, nombre y la lista de agentes (para poner nombres).
#[derive(Clone, Debug)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub agents: Value,
}

/// `_hf_mem_agent <ref>`: por id completo, nombre (sin mayúsculas) o final del id (≥4).
/// Un id de 24 hex que no está en la lista se deja pasar (decide el backend).
pub fn resolve_agent(r: &str) -> Option<Agent> {
    let resp = req("GET", "agents", None);
    if !resp.ok() { fail(&resp, ""); return None; }
    let j = resp.json();
    let list = arr(&j, &["data"]);
    let low = r.to_ascii_lowercase();
    let id_of = |a: &Value| a.get("_id").map(raw).unwrap_or_else(|| "null".into());
    let hit = list.iter().find(|a| a.get("_id").and_then(Value::as_str) == Some(r))
        .or_else(|| list.iter().find(|a| s(a, &["name"]).to_ascii_lowercase() == low))
        .or_else(|| if low.chars().count() >= 4 { list.iter().find(|a| a.get("_id").and_then(Value::as_str).map(|i| i.ends_with(&low)).unwrap_or(false)) } else { None });
    match hit {
        Some(a) => Some(Agent { id: id_of(a), name: s(a, &["name"]), agents: Value::Array(list.clone()) }),
        None => {
            if is_hex24(r) { return Some(Agent { id: r.into(), name: r.into(), agents: json!([]) }); }
            ui::err(&if is_es() { format!("No hay un agente llamado '{r}'") } else { format!("No agent named '{r}'") });
            None
        }
    }
}

// ── memory ───────────────────────────────────────────────────────────────────

fn label(kind: &str) -> String {
    if kind == "soul" { "Soul".into() } else { t("Memory", "Memoria") }
}

/// `_hf_mem_render`: imprime una vista {entries, chars, maxChars, maxEntries}.
fn render(view: &Value, kind: &str, title: &str, agents: &Value, agent: &str) {
    let mut flags = String::new();
    if kind == "soul" { flags.push_str(" --soul"); }
    if !agent.is_empty() { flags.push_str(&format!(" --agent \"{agent}\"")); }
    println!();
    println!("  {}{title}{}", ui::BOLD, ui::RESET);
    let entries = arr(view, &["entries"]);
    if entries.is_empty() {
        ui::dim(&if is_es() { format!("Aún no hay notas — agrega una: hiveflow memory add \"…\"{flags}") } else { format!("No notes yet — add one: hiveflow memory add \"…\"{flags}") });
        println!();
        return;
    }
    println!();
    let mut names = Map::new();
    if let Value::Array(a) = agents {
        for x in a { names.insert(x.get("_id").map(raw).unwrap_or_else(|| "null".into()), Value::String(s(x, &["name"]))); }
    }
    for e in &entries {
        let sid = alt(e, &["shortId"]).map(raw).unwrap_or_else(|| tail(&s(e, &["id"]), 6));
        let who = if e.get("source").and_then(Value::as_str) == Some("agent") {
            let aid = s(e, &["agentId"]);
            let n = names.get(&aid).filter(|v| !v.is_null()).map(raw).unwrap_or_else(|| tail(&alt(e, &["agentId"]).map(raw).unwrap_or_else(|| "?".into()), 6));
            format!("{} {n}", t("agent", "agente"))
        } else { t("you", "tú") };
        let created = slice(&s(e, &["createdAt"]), 0, 10);
        let updated = s(e, &["updatedAt"]);
        let mut date = created.clone();
        if slice(&updated, 0, 10) != created && !updated.is_empty() {
            date.push_str(&format!(" · {} {}", t("edited", "editada"), slice(&updated, 0, 10)));
        }
        println!("  {}[{sid}]{} {}{who} · {date}{}", ui::BOLD, ui::RESET, ui::DIM, ui::RESET);
        for line in s(e, &["text"]).split('\n') { println!("     {line}"); }
    }
    println!();
    let max_e = alt(view, &["maxEntries"]).map(raw).unwrap_or_else(|| "?".into());
    let chars = num(view, &["chars"]);
    let max_c = alt(view, &["maxChars"]).map(raw).unwrap_or_else(|| "?".into());
    let mut line = format!("{}/{max_e} {} · {}/{max_c} {}", entries.len(), t("notes", "notas"),
        alt(view, &["chars"]).map(raw).unwrap_or_else(|| "0".into()), t("chars", "caracteres"));
    let mc = num(view, &["maxChars"]);
    if mc > 0.0 { line.push_str(&format!(" ({}%)", (chars * 100.0 / mc).floor() as i64)); }
    ui::dim(&line);
    println!();
}

/// hf_memory_list
pub fn hf_memory_list(kind: &str, agent: &str, json_out: bool) -> i32 {
    let (view, title, agents, mode, name);
    if !agent.is_empty() {
        let Some(a) = resolve_agent(agent) else { return 1 };
        let r = req("GET", &format!("agents/{}/identity", a.id), None);
        if !r.ok() { fail(&r, ""); return 1; }
        let j = r.json();
        if json_out { println!("{}", pretty(j.get("data").unwrap_or(&Value::Null))); return 0; }
        mode = alt(&j, &["data", "modes", kind]).map(raw).unwrap_or_else(|| "shared".into());
        view = j.get("data").and_then(|d| d.get(kind)).cloned().unwrap_or(Value::Null);
        title = if mode == "own" {
            format!("{} · 🤖 {} ({})", label(kind), a.name, t("its own", "propia"))
        } else {
            format!("{} · 🤖 {} ({})", label(kind), a.name, t("uses the shared one", "usa la general"))
        };
        agents = a.agents.clone();
        name = a.name;
    } else {
        let r = req("GET", "agents/identity", None);
        if !r.ok() { fail(&r, ""); return 1; }
        let j = r.json();
        if json_out { println!("{}", pretty(j.get("data").unwrap_or(&Value::Null))); return 0; }
        view = j.get("data").and_then(|d| d.get(kind)).cloned().unwrap_or(Value::Null);
        title = format!("{} · {}", label(kind), t("shared by all your agents", "general, la usan todos tus agentes"));
        let mut ag = json!([]);
        if arr(&view, &["entries"]).iter().any(|e| e.get("source").and_then(Value::as_str) == Some("agent")) {
            let r2 = req("GET", "agents", None);
            if r2.ok() { ag = Value::Array(arr(&r2.json(), &["data"])); }
        }
        agents = ag;
        mode = String::new();
        name = String::new();
    }
    let own_agent = if mode == "own" { name.as_str() } else { "" };
    render(&view, kind, &title, &agents, own_agent);
    if !agent.is_empty() && mode != "own" {
        ui::dim(&if is_es() { format!("Para darle una propia: hiveflow memory mode \"{name}\" --{kind} own") } else { format!("To give it its own: hiveflow memory mode \"{name}\" --{kind} own") });
    }
    0
}

fn entry_body(text: &str, agent_id: &str) -> String {
    let mut m = Map::new();
    m.insert("text".into(), Value::String(text.into()));
    if !agent_id.is_empty() { m.insert("agentId".into(), Value::String(agent_id.into())); }
    Value::Object(m).to_string()
}

fn own_hint(kind: &str) -> String {
    if is_es() { format!("Primero actívale la propia: hiveflow memory mode <agente> --{kind} own (o quita --agent para editar la general)") }
    else { format!("Turn on its own first: hiveflow memory mode <agent> --{kind} own (or drop --agent to edit the shared one)") }
}

fn agent_id(agent: &str) -> Option<String> {
    if agent.is_empty() { return Some(String::new()); }
    resolve_agent(agent).map(|a| a.id)
}

/// hf_memory_add
pub fn hf_memory_add(kind: &str, agent: &str, text: &str) -> i32 {
    if text.is_empty() {
        ui::err(&t("Usage: hiveflow memory add \"<text>\" [--soul] [--agent <name|id>]", "Uso: hiveflow memory add \"<texto>\" [--soul] [--agent <nombre|id>]"));
        return 1;
    }
    let Some(id) = agent_id(agent) else { return 1 };
    let r = req("POST", &format!("agents/identity/{kind}/entries"), Some(&entry_body(text, &id)));
    if !r.ok() { fail(&r, &if id.is_empty() { String::new() } else { own_hint(kind) }); return 1; }
    let j = r.json();
    let sid = arr(&j, &["data", "entries"]).iter().filter(|e| e.get("text").and_then(Value::as_str) == Some(text)).last()
        .map(|e| s(e, &["shortId"])).unwrap_or_default();
    let tag = if sid.is_empty() { String::new() } else { format!(" [{sid}]") };
    let l = label(kind);
    if r.code == 200 {
        ui::ok(&format!("{}{tag}", if is_es() { format!("Ya estaba en tu {l}") } else { format!("Already in your {l}") }));
    } else {
        ui::ok(&format!("{}{tag}", if is_es() { format!("Guardada en tu {l}") } else { format!("Saved to your {l}") }));
    }
    0
}

/// hf_memory_edit
pub fn hf_memory_edit(kind: &str, agent: &str, entry: &str, text: &str) -> i32 {
    if entry.is_empty() || text.is_empty() {
        ui::err(&t("Usage: hiveflow memory edit <id> \"<text>\" [--soul] [--agent <name|id>]", "Uso: hiveflow memory edit <id> \"<texto>\" [--soul] [--agent <nombre|id>]"));
        return 1;
    }
    let Some(id) = agent_id(agent) else { return 1 };
    let r = req("PATCH", &format!("agents/identity/{kind}/entries/{entry}"), Some(&entry_body(text, &id)));
    if !r.ok() { fail(&r, &if id.is_empty() { String::new() } else { own_hint(kind) }); return 1; }
    ui::ok(&if is_es() { format!("Nota [{entry}] actualizada") } else { format!("Note [{entry}] updated") });
    0
}

/// hf_memory_rm
pub fn hf_memory_rm(kind: &str, agent: &str, entry: &str, yes: bool) -> i32 {
    if entry.is_empty() {
        ui::err(&t("Usage: hiveflow memory rm <id> [--soul] [--agent <name|id>] [-y]", "Uso: hiveflow memory rm <id> [--soul] [--agent <nombre|id>] [-y]"));
        return 1;
    }
    let Some(id) = agent_id(agent) else { return 1 };
    let q = if id.is_empty() { String::new() } else { format!("?agentId={id}") };
    if !yes {
        let r = if id.is_empty() { req("GET", "agents/identity", None) } else { req("GET", &format!("agents/{id}/identity"), None) };
        if r.ok() {
            let j = r.json();
            let text: Vec<String> = j.get("data").and_then(|d| d.get(kind)).map(|v| arr(v, &["entries"])).unwrap_or_default().iter()
                .filter(|e| e.get("id").and_then(Value::as_str) == Some(entry) || e.get("shortId").and_then(Value::as_str) == Some(entry))
                .map(|e| e.get("text").map(raw).unwrap_or_else(|| "null".into())).collect();
            let text = text.join("\n");
            if !text.is_empty() { println!("     {text}"); }
        }
        // `read -p` solo muestra el aviso con una terminal delante (y va a stderr).
        if std::io::stdin().is_terminal() {
            eprint!("  {}", if is_es() { format!("¿Borrar la nota [{entry}]? [s/N] ") } else { format!("Delete note [{entry}]? [y/N] ") });
        }
        let ans = read_answer();
        if !matches!(ans.as_str(), "y" | "Y" | "yes" | "s" | "S" | "si" | "sí") {
            ui::dim(&t("Cancelled", "Cancelado"));
            return 1;
        }
    }
    let r = req("DELETE", &format!("agents/identity/{kind}/entries/{entry}{q}"), None);
    if !r.ok() { fail(&r, &if id.is_empty() { String::new() } else { own_hint(kind) }); return 1; }
    ui::ok(&if is_es() { format!("Nota [{entry}] borrada") } else { format!("Note [{entry}] deleted") });
    0
}

/// hf_memory_mode
pub fn hf_memory_mode(agent: &str, soul: &str, memory: &str) -> i32 {
    if agent.is_empty() {
        ui::err(&t("Usage: hiveflow memory mode <agent> [--soul own|shared] [--memory own|shared]", "Uso: hiveflow memory mode <agente> [--soul own|shared] [--memory own|shared]"));
        return 1;
    }
    for v in [soul, memory] {
        if !matches!(v, "" | "own" | "shared") {
            ui::err(&if is_es() { format!("El modo debe ser 'own' o 'shared' (llegó '{v}')") } else { format!("Mode must be 'own' or 'shared' (got '{v}')") });
            return 1;
        }
    }
    let Some(a) = resolve_agent(agent) else { return 1 };
    let r = if soul.is_empty() && memory.is_empty() {
        let r = req("GET", &format!("agents/{}/identity", a.id), None);
        if !r.ok() { fail(&r, ""); return 1; }
        r
    } else {
        let mut b = Map::new();
        if !soul.is_empty() { b.insert("soul".into(), Value::String(soul.into())); }
        if !memory.is_empty() { b.insert("memory".into(), Value::String(memory.into())); }
        let r = req("PATCH", &format!("agents/{}/identity", a.id), Some(&Value::Object(b).to_string()));
        if !r.ok() { fail(&r, ""); return 1; }
        ui::ok(&format!("{} 🤖 {}", t("Updated", "Actualizado"), a.name));
        r
    };
    let j = r.json();
    let d = j.get("data").cloned().unwrap_or(Value::Null);
    for k in ["soul", "memory"] {
        let lbl = if k == "soul" { "Soul".to_string() } else { t("Memory", "Memoria") };
        let mode = if d.get("modes").and_then(|m| m.get(k)).and_then(Value::as_str) == Some("own") { t("its own", "propia") } else { t("shared", "general") };
        let n = d.get(k).map(|v| arr(v, &["entries"]).len()).unwrap_or(0);
        println!("  {lbl}\t{mode} · {n} {}", t("notes", "notas"));
    }
    let name = &a.name;
    ui::dim(&if is_es() { format!("Cámbialo: hiveflow memory mode \"{name}\" --soul own|shared --memory own|shared") } else { format!("Change it: hiveflow memory mode \"{name}\" --soul own|shared --memory own|shared") });
    0
}

/// hf_memory_help
pub fn hf_memory_help() {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Soul and Memory of your agents", "Soul y Memoria de tus agentes"), ui::RESET);
    ui::dim(&t("Soul: who they are · Memory: what they know about you. Shared by all your agents unless one has its own.", "Soul: quiénes son · Memoria: lo que saben de ti. La comparten todos tus agentes salvo que uno tenga la suya."));
    println!();
    println!("  /memory [list]                {}", t("notes with short id, who wrote them, dates, usage", "notas con id corto, quién las escribió, fechas, uso"));
    println!("  /memory add \"<text>\"          {}", t("add a note", "agrega una nota"));
    println!("  /memory edit <id> \"<text>\"    {}", t("rewrite a note (full id or 6-char short id)", "reescribe una nota (id completo o corto de 6)"));
    println!("  /memory rm <id> [-y]          {}", t("delete a note (asks first unless -y)", "borra una nota (pregunta antes salvo -y)"));
    println!("  /memory mode <agent> [--soul own|shared] [--memory own|shared]");
    println!("                                {}", t("show or switch whether an agent uses its own or the shared ones", "ver o cambiar si un agente usa los suyos o los generales"));
    println!();
    println!("  --soul            {}", t("work on the Soul instead of the Memory (/soul is a shortcut)", "trabaja sobre el Soul en vez de la Memoria (/soul es un atajo)"));
    println!("  --agent <name|id> {}", t("an agent's own notes (only when its mode is 'own')", "las notas propias de un agente (solo si su modo es 'own')"));
    println!("  --json            {}", t("list: raw JSON", "list: JSON tal cual"));
    ui::dim(&t("Organization: your active one; HIVEFLOW_ORG_ID=<id> picks another.", "Organización: la activa; HIVEFLOW_ORG_ID=<id> elige otra."));
    println!();
}

/// hf_memory_cmd [--soul] <sub> [args…]
pub fn cmd(args: &[String]) -> i32 {
    let (mut kind, mut agent, mut yes, mut json_out) = ("memory".to_string(), String::new(), false, false);
    let (mut m_soul, mut m_memory, mut sub) = (String::new(), String::new(), String::new());
    let mut pos: Vec<String> = vec![];
    // `mode` toma valores para --soul/--memory; en lo demás --soul es un interruptor.
    let mut is_mode = false;
    let mut skip = false;
    for a in args {
        if skip { skip = false; continue; }
        match a.as_str() {
            "--agent" | "-a" => skip = true,
            x if x.starts_with('-') => {}
            "mode" => { is_mode = true; break; }
            _ => break,
        }
    }
    let mut i = 0;
    let next = |i: &mut usize| -> String { *i += 1; args.get(*i).cloned().unwrap_or_default() };
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--soul" => { if is_mode { m_soul = next(&mut i); } else { kind = "soul".into(); } }
            "--memory" => { if is_mode { m_memory = next(&mut i); } else { kind = "memory".into(); } }
            "--agent" | "-a" => agent = next(&mut i),
            x if x.starts_with("--agent=") => agent = x["--agent=".len()..].to_string(),
            "-y" | "--yes" => yes = true,
            "--json" => json_out = true,
            "-h" | "--help" => sub = "help".into(),
            "--" => { pos.extend(args[i + 1..].iter().cloned()); break; }
            _ => { if sub.is_empty() { sub = a.to_string(); } else { pos.push(a.to_string()); } }
        }
        i += 1;
    }
    if !auth::is_ok() && sub != "help" {
        ui::err(&t("Not authenticated: run 'hiveflow' and log in.", "No autenticado: ejecuta 'hiveflow' y haz login."));
        return 1;
    }
    let p0 = pos.first().cloned().unwrap_or_default();
    match sub.as_str() {
        "" | "list" | "ls" | "show" => hf_memory_list(&kind, &agent, json_out),
        "add" => hf_memory_add(&kind, &agent, &pos.join(" ")),
        "edit" => hf_memory_edit(&kind, &agent, &p0, &pos.iter().skip(1).cloned().collect::<Vec<_>>().join(" ")),
        "rm" | "del" | "delete" | "remove" => hf_memory_rm(&kind, &agent, &p0, yes),
        "mode" => hf_memory_mode(if p0.is_empty() { &agent } else { &p0 }, &m_soul, &m_memory),
        "help" => { hf_memory_help(); 0 }
        other => {
            ui::err(&if is_es() { format!("Subcomando desconocido '{other}' — mira: hiveflow memory help") } else { format!("Unknown subcommand '{other}' — see: hiveflow memory help") });
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jq_helpers() {
        assert_eq!(uri("pa+x@example.com"), "pa%2Bx%40example.com");
        assert_eq!(uri("a b"), "a%20b");
        assert_eq!(tail("aaaaaaaaaaaaaaaaaa0b1c2d", 6), "0b1c2d");
        assert_eq!(tail("ab", 6), "ab");
        assert_eq!(slice("2026-12-03T10:01:00.000Z", 0, 16), "2026-12-03T10:01");
        assert!(is_hex24("bbbbbbbbbbbbbbbbbbbbbbbb"));
        assert!(!is_hex24("bbbbbbbbbbbbbbbbbbbbbbbz"));
        let v = json!({"a": {"b": false, "c": 0, "d": 16000.0}});
        assert_eq!(s(&v, &["a", "b"]), "");
        assert_eq!(s(&v, &["a", "c"]), "0");
        assert_eq!(s(&v, &["a", "d"]), "16000");
        assert_eq!(first_lines("a\nb\nc", 2), "a\nb");
        assert_eq!(flat("a\tb\nc"), "a b c");
    }
}
