//! Port de lib/core/agents.sh — `hiveflow agents` / `/agents`: el equipo de agentes
//! desde la terminal.
//!   agents                 lista tus agentes (estado y computadora)
//!   agents <nombre|id>     entra a la conversación: historial con adjuntos numerados,
//!                          escribir y ver la respuesta; dentro: /open N, /refresh,
//!                          /feed /ideas /goals /proactive /mail (sobre ese agente), /back.
use crate::core::i18n::{is_es, t};
use crate::core::memory::{alt, arr, raw, s, tail};
use crate::core::{auth, tabs, ui};
use serde_json::Value;
use std::io::{IsTerminal, Write};
use std::time::Duration;

/// hf_agents_api: `${HIVEFLOW_API_URL%/}/api`
pub fn api() -> String { format!("{}/api", auth::api_url().trim_end_matches('/')) }

/// Cuerpo de la respuesta; un 423 del interruptor maestro se explica ahí mismo (api::check_switch).
fn checked(r: reqwest::blocking::Response) -> String {
    let code = r.status().as_u16();
    let body = r.text().unwrap_or_default();
    crate::core::api::check_switch(code, &body);
    body
}

/// `_hf_agents_get <ruta>` (curl -s -m 20): cuerpo, o "" si no hubo respuesta.
fn get(path: &str) -> String {
    let r = crate::core::api::with_tz(crate::core::api::client(20).get(format!("{}/{path}", api()))
        .header("Authorization", format!("Bearer {}", auth::token()))).send();
    match r { Ok(r) => checked(r), Err(_) => String::new() }
}

/// `_hf_agents_post <ruta> <json>` (curl -s -m 30)
fn post(path: &str, body: &str) -> String {
    let r = crate::core::api::with_tz(crate::core::api::client(30).post(format!("{}/{path}", api()))
        .header("Authorization", format!("Bearer {}", auth::token())))
        .header("Content-Type", "application/json").body(body.to_string()).send();
    match r { Ok(r) => checked(r), Err(_) => String::new() }
}

fn json(s: &str) -> Value { serde_json::from_str(s).unwrap_or(Value::Null) }

/// jq `@tsv` escapa \, tab, salto y retorno.
fn tsv(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

/// `printf "%-Ns"` de awk (el de macOS rellena por bytes, no por caracteres).
fn pad(s: &str, n: usize) -> String {
    let len = s.len();
    if len >= n { s.to_string() } else { format!("{s}{}", " ".repeat(n - len)) }
}

/// hf_agents_list: nombre · estado · computadora · id corto
pub fn hf_agents_list() -> i32 {
    let resp = get("agents");
    if resp.is_empty() {
        let a = api();
        ui::err(&if is_es() { format!("No se pudo contactar {a}") } else { format!("Could not reach {a}") });
        return 1;
    }
    println!();
    let j = json(&resp);
    let (none, on, off) = (t("not connected", "sin conectar"), t("connected", "conectada"), t("disconnected", "desconectada"));
    for a in arr(&j, &["data"]) {
        let name = alt(&a, &["name"]).map(raw).unwrap_or_else(|| "?".into());
        let state = alt(&a, &["presence", "state"]).map(raw).unwrap_or_else(|| "idle".into());
        let status = alt(&a, &["computer", "status"]).map(raw).unwrap_or_else(|| "none".into());
        let host = s(&a, &["computer", "host"]);
        let comp = match status.as_str() {
            "connected" => format!("● {on} · {host}"),
            "disconnected" => format!("○ {off} · {host}"),
            _ => format!("· {none}"),
        };
        let id = tail(&s(&a, &["_id"]), 6);
        println!("  {} {} {} {}", pad(&tsv(&name), 26), pad(&tsv(&state), 11), pad(&tsv(&comp), 42), tsv(&id));
    }
    println!();
    ui::dim(&t("/agents <name> opens its conversation", "/agents <nombre> abre su conversación"));
    0
}

/// `_hf_agents_resolve`: id o nombre (sin mayúsculas) → (id, nombre).
fn resolve(r: &str) -> Option<(String, String)> {
    let j = json(&get("agents"));
    let low = r.to_ascii_lowercase();
    arr(&j, &["data"]).into_iter()
        .find(|a| a.get("_id").and_then(Value::as_str) == Some(r) || s(a, &["name"]).to_ascii_lowercase() == low)
        .map(|a| (a.get("_id").map(raw).unwrap_or_else(|| "null".into()), a.get("name").map(raw).unwrap_or_else(|| "null".into())))
}

/// Estado de la conversación abierta (HF_AG_URLS / HF_AG_N / HF_AG_TOTAL).
#[derive(Default)]
pub struct Conv {
    pub urls: Vec<String>,
    pub total: usize,
}

fn messages(id: &str) -> (Value, Vec<Value>) {
    let j = json(&get(&format!("agents/{id}/conversation")));
    let m = arr(&j, &["data", "messages"]);
    (j, m)
}

/// `_hf_agents_print <id> <desde> <nombre>`: imprime los mensajes desde el índice dado
/// y numera los adjuntos.
fn print_from(c: &mut Conv, id: &str, from: usize, name: &str) {
    let (_, msgs) = messages(id);
    c.total = msgs.len();
    if from >= msgs.len() { return; }
    for m in &msgs[from..] {
        println!();
        if m.get("role").and_then(Value::as_str) == Some("user") {
            println!("  {}👤 {}{}", ui::BOLD, t("you", "tú"), ui::RESET);
        } else {
            println!("  {}🤖 {name}{}", ui::BOLD, ui::RESET);
        }
        // Cuerpo: primeras 8 líneas; las líneas vacías no se pintan (como en bash).
        let content = s(m, &["content"]);
        for line in content.split('\n').take(8) {
            if !line.is_empty() { println!("     {}", ui::linkify(line)); }
        }
        for f in arr(m, &["files"]) {
            let fname = alt(&f, &["name"]).map(raw).unwrap_or_else(|| "archivo".into());
            let ftype = alt(&f, &["mimeType"]).or_else(|| alt(&f, &["type"])).map(raw).unwrap_or_default();
            let fsize = alt(&f, &["size"]).map(raw).unwrap_or_else(|| "0".into());
            let furl = s(&f, &["url"]);
            c.urls.push(furl.clone());
            let n = c.urls.len();
            if ui::links_supported() {
                println!("     📎 [{n}] {}{}{} {}{ftype} · {fsize} B · {}{}", ui::BOLD, ui::link(&furl, Some(&fname)), ui::RESET, ui::DIM, ui::link(&furl, Some(&t("open ↗", "abrir ↗"))), ui::RESET);
            } else {
                println!("     📎 [{n}] {}{fname}{} {}{ftype} · {fsize} B{}", ui::BOLD, ui::RESET, ui::DIM, ui::RESET);
                println!("         {}{furl}{}", ui::DIM, ui::RESET);
            }
        }
    }
}

/// hf_split_shell_words (lib/core/repl.sh): palabras con comillas simples/dobles y
/// `\`; None si queda una comilla sin cerrar. Copia local: el REPL tiene la suya.
pub fn split_shell_words(input: &str) -> Option<Vec<String>> {
    let (mut words, mut tok, mut quote, mut esc, mut active) = (vec![], String::new(), None::<char>, false, false);
    for ch in input.chars() {
        if esc { tok.push(ch); active = true; esc = false; continue; }
        if quote == Some('\'') { if ch == '\'' { quote = None; } else { tok.push(ch); active = true; } continue; }
        if ch == '\\' { esc = true; active = true; continue; }
        if let Some(q) = quote { if ch == q { quote = None; } else { tok.push(ch); active = true; } continue; }
        match ch {
            '\'' | '"' => { quote = Some(ch); active = true; }
            c if c.is_whitespace() => { if active { words.push(std::mem::take(&mut tok)); active = false; } }
            c => { tok.push(c); active = true; }
        }
    }
    if quote.is_some() || esc { return None; }
    if active { words.push(tok); }
    Some(words)
}

/// Corre un comando de pestaña (/feed, /ideas, /goals, /proactive, /mail) sobre el
/// agente de la conversación, con las pistas en modo `/cmd` (HF_TABS_IN_SESSION=1).
pub fn tab_in_session(cmd: &str, id: &str, words: &[String]) -> i32 {
    let mut args = vec![id.to_string()];
    args.extend(words.iter().cloned());
    let prev = std::env::var("HF_TABS_IN_SESSION").ok();
    std::env::set_var("HF_TABS_IN_SESSION", "1");
    let rc = match cmd {
        "feed" => tabs::feed_cmd(&args),
        "ideas" => tabs::ideas_cmd(&args),
        "goals" => tabs::goals_cmd(&args),
        "proactive" => tabs::proactive_cmd(&args),
        _ => crate::core::mail::cmd(&args),
    };
    match prev { Some(v) => std::env::set_var("HF_TABS_IN_SESSION", v), None => std::env::remove_var("HF_TABS_IN_SESSION") }
    rc
}

fn open_url(u: &str) {
    if crate::core::sys::open_url(u) { return; }
    println!("  {u}");
}

/// Lector de líneas: readline con terminal, stdin plano sin ella.
struct Input { ed: Option<rustyline::DefaultEditor> }

impl Input {
    fn new() -> Self {
        let ed = if std::io::stdin().is_terminal() { rustyline::DefaultEditor::new().ok() } else { None };
        Input { ed }
    }
    fn line(&mut self, prompt: &str) -> Option<String> {
        if let Some(ed) = self.ed.as_mut() {
            return match ed.readline(prompt) { Ok(l) => { let _ = ed.add_history_entry(l.as_str()); Some(l) } Err(_) => None };
        }
        let mut l = String::new();
        match std::io::stdin().read_line(&mut l) {
            Ok(n) if n > 0 && l.ends_with('\n') => Some(l.trim_end_matches('\n').to_string()),
            // `read -r line || break`: la última línea sin salto también corta el bucle
            _ => None,
        }
    }
}

/// hf_agents_session: sesión interactiva con un agente.
pub fn hf_agents_session(r: &str) -> i32 {
    let Some((id, name)) = resolve(r) else {
        ui::err(&if is_es() { format!("No hay un agente llamado '{r}'") } else { format!("No agent named '{r}'") });
        return 1;
    };
    let sid = s(&messages(&id).0, &["data", "sessionId"]);
    if sid.is_empty() { ui::err(&t("Could not open the conversation", "No se pudo abrir la conversación")); return 1; }
    let mut c = Conv::default();
    println!();
    ui::ok(&format!("{} {}🤖 {name}{}", t("Conversation with", "Conversación con"), ui::BOLD, ui::RESET));
    ui::dim(&t("type to talk · /open N opens attachment N · /refresh · /feed · /ideas · /goals · /mail · /back to leave", "escribe para hablar · /open N abre el adjunto N · /refresh · /feed · /ideas · /goals · /mail · /back para salir"));
    let total0 = messages(&id).1.len();
    let start = total0.saturating_sub(12);
    if start > 0 {
        ui::dim(&if is_es() { format!("… {start} mensajes anteriores (/refresh muestra los nuevos)") } else { format!("… {start} earlier messages (/refresh shows new ones)") });
    }
    print_from(&mut c, &id, start, &name);
    let mut seen = c.total;
    println!();
    let mut input = Input::new();
    let poll = std::env::var("HF_AGENTS_POLL_SECS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(3);
    while let Some(line) = input.line(&format!("  🤖 {name} ❯ ")) {
        let cmd = line.split(' ').next().unwrap_or("");
        match line.as_str() {
            "" => continue,
            "/back" | "/exit" | "/q" | "q" => break,
            "/refresh" => { print_from(&mut c, &id, seen, &name); seen = c.total; }
            _ if matches!(cmd, "/feed" | "/ideas" | "/goals" | "/proactive" | "/mail") && (line == cmd || line.starts_with(&format!("{cmd} "))) => {
                let targs = if line == cmd { "" } else { &line[cmd.len() + 1..] };
                match split_shell_words(targs) {
                    Some(w) => { tab_in_session(&cmd[1..], &id, &w); }
                    None => ui::err(&if is_es() { format!("Comilla sin cerrar en: {targs}") } else { format!("Unclosed quote in: {targs}") }),
                }
            }
            l if l.starts_with("/open") => {
                let n: String = l["/open".len()..].chars().filter(|c| *c != ' ').collect();
                let idx = if n.is_empty() { Some(1) } else { n.parse::<usize>().ok() };
                match idx.and_then(|i| if i >= 1 { c.urls.get(i - 1) } else { None }).filter(|u| !u.is_empty()) {
                    Some(u) => open_url(u),
                    None => ui::err(&if is_es() { format!("No hay adjunto {n}") } else { format!("No attachment {n}") }),
                }
            }
            _ => {
                let body = serde_json::json!({"message": line, "sessionId": sid, "files": []}).to_string();
                post(&format!("agents/{id}/chat"), &body);
                seen += 1;
                print!("  {}", t("thinking…", "pensando…"));
                let _ = std::io::stdout().flush();
                let mut waited = 0;
                while waited < 240 {
                    std::thread::sleep(Duration::from_secs(poll));
                    waited += 3;
                    let total = messages(&id).1.len();
                    if total > seen {
                        print!("\r{:40}\r", "");
                        print_from(&mut c, &id, seen, &name);
                        seen = c.total;
                        break;
                    }
                    print!(".");
                    let _ = std::io::stdout().flush();
                }
                if waited >= 240 { println!(); ui::dim(&t("no reply yet — /refresh later", "aún sin respuesta — /refresh más tarde")); }
                println!();
            }
        }
    }
    println!();
    0
}

/// hf_agents_cmd
pub fn cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("") {
        "" | "list" | "ls" => hf_agents_list(),
        "help" | "-h" | "--help" => {
            println!("  /agents               {}", t("list your agents", "lista tus agentes"));
            println!("  /agents <name|id>     {}", t("open its conversation (attachments as URLs)", "abre su conversación (adjuntos como URLs)"));
            0
        }
        _ => hf_agents_session(&args.join(" ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_words() {
        assert_eq!(split_shell_words("add \"Learn French\" --plan").unwrap(), vec!["add", "Learn French", "--plan"]);
        assert_eq!(split_shell_words("a 'b c' d\\ e").unwrap(), vec!["a", "b c", "d e"]);
        assert_eq!(split_shell_words("\"\"").unwrap(), vec![""]);
        assert!(split_shell_words("\"unfinished").is_none());
        assert_eq!(split_shell_words("").unwrap(), Vec::<String>::new());
    }
    #[test]
    fn padding_and_tsv() {
        assert_eq!(pad("ab", 4), "ab  ");
        assert_eq!(pad("·é", 6), "·é  ");
        assert_eq!(tsv("a\tb\\"), "a\\tb\\\\");
    }
}
