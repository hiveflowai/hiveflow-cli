//! Port de lib/core/tabs.sh — `hiveflow feed|ideas|goals|proactive <agente> …`:
//! las pestañas Feed, Ideas y Goals de un agente y su revisión diaria.
//!
//! Dentro de una conversación (`/agents <nombre>`) las pistas usan `/feed`, `/ideas`…
//! en vez de `hiveflow feed "<nombre>"`: igual que en bash, eso lo decide la variable
//! de entorno `HF_TABS_IN_SESSION=1` (la pone agents.rs mientras corre el comando).
use crate::core::i18n::{is_es, t};
use crate::core::memory::{self, alt, arr, first_lines, flat, raw, s, slice, tail, Resp};
use crate::core::{auth, ui};
use serde_json::{Map, Value};

pub const GOAL_CATEGORIES: &str = "work money health learning relationships home other";

/// Agente sobre el que trabaja la pestaña (HF_TAB_ID / HF_TAB_NAME).
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: String,
    pub name: String,
}

pub fn in_session() -> bool {
    std::env::var("HF_TABS_IN_SESSION").map(|v| v == "1").unwrap_or(false)
}

/// `_hf_tabs_hint <cmd>`: `hiveflow ideas "Abeja"` o `/ideas` dentro de una conversación.
pub fn hint(tab: &Tab, cmd: &str) -> String {
    if in_session() { format!("/{cmd}") } else { format!("hiveflow {cmd} \"{}\"", tab.name) }
}

/// `_hf_tabs_agent <ref> <cmd>`
pub fn tab_agent(r: &str, cmd: &str) -> Option<Tab> {
    if r.is_empty() {
        ui::err(&if is_es() { format!("¿Qué agente? Uso: hiveflow {cmd} <agente> … (hiveflow {cmd} help)") } else { format!("Which agent? Usage: hiveflow {cmd} <agent> … (hiveflow {cmd} help)") });
        return None;
    }
    memory::resolve_agent(r).map(|a| Tab { id: a.id, name: a.name })
}

/// `_hf_tabs_fail`
pub fn fail(r: &Resp) {
    let msg = r.msg();
    match r.code {
        402 => ui::err(&if msg.is_empty() { t("Not enough credits (HTTP 402) — top up in Hiveflow", "No te alcanzan los créditos (HTTP 402) — recarga en Hiveflow") } else { msg }),
        409 => {
            ui::err(&t("The agent is off. Turn it on first.", "El agente está apagado. Enciéndelo primero."));
            if !msg.is_empty() { ui::dim(&msg); }
        }
        404 => {
            if msg.is_empty() {
                ui::err(&t("This backend does not support Feed, Ideas and Goals yet (HTTP 404)", "Este backend aún no soporta Feed, Ideas y Goals (HTTP 404)"));
            } else if msg == "Agent not found" {
                ui::err(&t("Agent not found (Feed, Ideas and Goals are only for the agent's owner)", "Agente no encontrado (Feed, Ideas y Goals son solo para el dueño del agente)"));
            } else { ui::err(&msg); }
        }
        _ => memory::fail(r, ""),
    }
}

pub fn req(method: &str, path: &str, body: Option<&str>) -> Resp { memory::req(method, path, body) }

/// `_hf_tabs_pick <lista> <ref> <qué>`: id completo del único elemento cuyo id es,
/// empieza o termina con <ref> (≥3 caracteres). Un id de 24 hex que no está se deja pasar.
pub fn pick(list: &[Value], r: &str, what: &str) -> Option<String> {
    let l = r.to_ascii_lowercase();
    let ids: Vec<String> = if let Some(x) = list.iter().find(|x| x.get("id").and_then(Value::as_str) == Some(r)) {
        vec![raw(x.get("id").unwrap())]
    } else {
        list.iter().filter(|x| {
            let i = s(x, &["id"]).to_ascii_lowercase();
            l.chars().count() >= 3 && (i.starts_with(&l) || i.ends_with(&l))
        }).map(|x| x.get("id").map(raw).unwrap_or_else(|| "null".into())).filter(|x| !x.is_empty()).collect()
    };
    if ids.is_empty() {
        if memory::is_hex24(r) { return Some(r.to_string()); }
        ui::err(&if is_es() { format!("No hay {what} con id '{r}'") } else { format!("No {what} with id '{r}'") });
        return None;
    }
    if ids.len() > 1 {
        let n = ids.len();
        ui::err(&if is_es() { format!("'{r}' coincide con {n} — usa más caracteres") } else { format!("'{r}' matches {n} {what}s — use more characters") });
        return None;
    }
    Some(ids[0].clone())
}

/// `_hf_tabs_confirm <pregunta>`: pregunta en stderr y lee la respuesta.
pub fn confirm(q: &str) -> bool {
    eprint!("  {q} {}", t("[y/N] ", "[s/N] "));
    let ans = memory::read_answer();
    if matches!(ans.as_str(), "y" | "Y" | "yes" | "s" | "S" | "si" | "sí") { return true; }
    ui::dim(&t("Cancelled", "Cancelado"));
    false
}

/// Una fila de lista: `[sid] marcas título meta`, cuerpo y enlaces (lo que en bash
/// era el flujo "\x1e…" que pintaba `_hf_tabs_render`).
pub struct Row {
    pub sid: String,
    pub marks: String,
    pub title: String,
    pub meta: String,
    pub alert: bool,
    pub body: Option<String>,
    pub links: Vec<(String, String)>,
}

/// `_hf_tabs_render`
pub fn render(rows: &[Row]) {
    for r in rows {
        let color = if r.alert { format!("{}{}", ui::YELLOW, ui::BOLD) } else { ui::BOLD.to_string() };
        let marks = if r.marks.is_empty() { String::new() } else { format!("{} ", r.marks) };
        println!();
        println!("  {}[{}]{} {marks}{color}{}{} {}{}{}", ui::BOLD, r.sid, ui::RESET, r.title, ui::RESET, ui::DIM, r.meta, ui::RESET);
        if let Some(b) = &r.body {
            for line in b.split('\n') { println!("     {}", ui::linkify(line)); }
        }
        for (label, url) in &r.links {
            let tailer = if ui::links_supported() { String::new() } else { format!("  {label}") };
            println!("     ↗ {}{tailer}", ui::link(url, Some(label)));
        }
    }
}

fn some_body(b: String) -> Option<String> { if b.is_empty() { None } else { Some(b) } }

// ── Feed ─────────────────────────────────────────────────────────────────────

/// hf_feed_list
pub fn hf_feed_list(tab: &Tab, limit: &str, json_out: bool) -> i32 {
    let r = req("GET", &format!("agents/{}/feed?limit={limit}", tab.id), None);
    if !r.ok() { fail(&r); return 1; }
    let j = r.json();
    if json_out { println!("{}", memory::pretty(j.get("data").unwrap_or(&Value::Null))); return 0; }
    let all = arr(&j, &["data", "posts"]);
    let pinned = |p: &&Value| p.get("pinned") == Some(&Value::Bool(true));
    let posts: Vec<&Value> = all.iter().filter(pinned).chain(all.iter().filter(|p| !pinned(p))).collect();
    println!();
    println!("  {}Feed · 🤖 {}{}", ui::BOLD, tab.name, ui::RESET);
    if posts.is_empty() {
        let n = &tab.name;
        ui::dim(&if is_es() { format!("Aquí {n} publicará resúmenes y avisos. También te deja un resumen diario cuando hay algo pendiente.") } else { format!("{n} will post summaries and alerts here. It also leaves you a daily summary when something is pending.") });
        println!();
        return 0;
    }
    let unread = |p: &Value| p.get("read") == Some(&Value::Bool(false));
    let rows: Vec<Row> = posts.iter().map(|p| {
        let mut marks = vec![];
        if alt(p, &["pinned"]).is_some() { marks.push("📌"); }
        if unread(p) { marks.push("●"); }
        let kind = alt(p, &["kind"]).map(raw).unwrap_or_else(|| "update".into());
        let klabel = match kind.as_str() {
            "digest" => t("daily summary", "resumen del día"),
            "alert" => t("alert", "aviso"),
            "report" => t("report", "reporte"),
            "update" => t("update", "novedad"),
            k => k.to_string(),
        };
        let mut meta = format!("{klabel} · {}", slice(&s(p, &["createdAt"]), 0, 10));
        if unread(p) { meta.push_str(&format!(" · {}", t("new", "nuevo"))); }
        let links = arr(p, &["links"]).iter().map(|l| {
            let label = alt(l, &["label"]).or_else(|| alt(l, &["url"])).map(raw).unwrap_or_default();
            (flat(&label), s(l, &["url"]))
        }).collect();
        Row {
            sid: tail(&s(p, &["id"]), 6), marks: marks.join(" "), title: flat(&s(p, &["title"])), meta,
            alert: p.get("kind").and_then(Value::as_str) == Some("alert"),
            body: some_body(first_lines(&s(p, &["body"]), 12)), links,
        }
    }).collect();
    render(&rows);
    println!();
    if posts.iter().any(|p| unread(p)) {
        let _ = req("POST", &format!("agents/{}/feed/read-all", tab.id), Some("{}"));
    }
    ui::dim(&format!("{} --pin <id> · --unpin <id> · --rm <id> · --limit N", hint(tab, "feed")));
    println!();
    0
}

/// hf_feed_action pin|unpin|rm
pub fn hf_feed_action(tab: &Tab, action: &str, r: &str, yes: bool) -> i32 {
    let resp = req("GET", &format!("agents/{}/feed?limit=100", tab.id), None);
    if !resp.ok() { fail(&resp); return 1; }
    let posts = arr(&resp.json(), &["data", "posts"]);
    let Some(pid) = pick(&posts, r, &t("post", "publicación")) else { return 1 };
    let title = posts.iter().filter(|p| p.get("id").and_then(Value::as_str) == Some(pid.as_str())).map(|p| s(p, &["title"])).collect::<Vec<_>>().join("\n");
    let shown = if title.is_empty() { pid.clone() } else { title };
    match action {
        "pin" | "unpin" => {
            let v = action == "pin";
            let resp = req("PATCH", &format!("agents/{}/feed/{pid}", tab.id), Some(&format!("{{\"pinned\":{v}}}")));
            if !resp.ok() { fail(&resp); return 1; }
            if v { ui::ok(&format!("{}: {shown}", t("Pinned", "Fijada"))); } else { ui::ok(&format!("{}: {shown}", t("Unpinned", "Desfijada"))); }
        }
        _ => {
            if !yes && !confirm(&if is_es() { format!("¿Borrar la publicación \"{shown}\"?") } else { format!("Delete the post \"{shown}\"?") }) { return 1; }
            let resp = req("DELETE", &format!("agents/{}/feed/{pid}", tab.id), None);
            if !resp.ok() { fail(&resp); return 1; }
            ui::ok(&format!("{}: {shown}", t("Post deleted", "Publicación borrada")));
        }
    }
    0
}

/// hf_feed_help
pub fn hf_feed_help() {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Feed: what your agent posts for you", "Feed: lo que tu agente publica para ti"), ui::RESET);
    ui::dim(&t("Summaries, reports and alerts; a daily summary when something is pending. Only for the agent's owner.", "Resúmenes, reportes y avisos; un resumen diario cuando hay algo pendiente. Solo para el dueño del agente."));
    println!();
    println!("  /feed <agent> [--limit N]     {}", t("posts, pinned first (marks them read)", "publicaciones, fijadas primero (las marca como leídas)"));
    println!("  /feed <agent> --pin <id>      {}", t("pin a post (--unpin to undo)", "fija una publicación (--unpin la desfija)"));
    println!("  /feed <agent> --rm <id> [-y]  {}", t("delete a post (asks first unless -y)", "borra una publicación (pregunta antes salvo -y)"));
    println!("  --json                        {}", t("raw JSON (does not mark read)", "JSON tal cual (no marca como leídas)"));
    ui::dim(&t("<id>: the 6 chars the list shows (or any unique start/end of the id). In a conversation, /feed works on that agent.", "<id>: los 6 caracteres que muestra la lista (o cualquier inicio/final único del id). En una conversación, /feed usa ese agente."));
    println!();
}

pub(crate) fn not_auth() -> i32 {
    ui::err(&t("Not authenticated: run 'hiveflow' and log in.", "No autenticado: ejecuta 'hiveflow' y haz login."));
    1
}

pub(crate) fn is_num(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) }

pub(crate) fn bad_limit() -> i32 { ui::err(&t("--limit must be a number", "--limit debe ser un número")); 1 }

/// hf_feed_cmd
pub fn feed_cmd(args: &[String]) -> i32 {
    let (mut agent, mut limit, mut json_out, mut yes) = (String::new(), "20".to_string(), false, false);
    let (mut action, mut r, mut help) = (String::new(), String::new(), false);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut next = || { i += 1; args.get(i).cloned().unwrap_or_default() };
        match a {
            "--limit" | "-n" => limit = next(),
            x if x.starts_with("--limit=") => limit = x["--limit=".len()..].to_string(),
            "--pin" | "--unpin" | "--rm" => { action = a[2..].to_string(); r = next(); }
            "--json" => json_out = true,
            "-y" | "--yes" => yes = true,
            "-h" | "--help" | "help" => help = true,
            _ => {
                if agent.is_empty() { agent = a.to_string(); } else {
                    ui::err(&if is_es() { format!("Argumento inesperado '{a}' — mira: hiveflow feed help") } else { format!("Unexpected argument '{a}' — see: hiveflow feed help") });
                    return 1;
                }
            }
        }
        i += 1;
    }
    if help { hf_feed_help(); return 0; }
    if !auth::is_ok() { return not_auth(); }
    if !is_num(&limit) { return bad_limit(); }
    if !action.is_empty() && r.is_empty() {
        ui::err(&if is_es() { format!("--{action} necesita el id de una publicación") } else { format!("--{action} needs a post id") });
        return 1;
    }
    let Some(tab) = tab_agent(&agent, "feed") else { return 1 };
    if !action.is_empty() { hf_feed_action(&tab, &action, &r, yes) } else { hf_feed_list(&tab, &limit, json_out) }
}

// ── Ideas ────────────────────────────────────────────────────────────────────

/// hf_ideas_list
pub fn hf_ideas_list(tab: &Tab, status: &str, json_out: bool) -> i32 {
    let r = req("GET", &format!("agents/{}/ideas?status={status}", tab.id), None);
    if !r.ok() { fail(&r); return 1; }
    let j = r.json();
    if json_out { println!("{}", memory::pretty(j.get("data").unwrap_or(&Value::Null))); return 0; }
    let ideas = arr(&j, &["data", "ideas"]);
    let label = match status {
        "new" => t("new", "nuevas"), "accepted" => t("accepted", "aceptadas"),
        "dismissed" => t("dismissed", "descartadas"), _ => t("all", "todas"),
    };
    println!();
    println!("  {}Ideas · 🤖 {}{} {}· {label} ({}){}", ui::BOLD, tab.name, ui::RESET, ui::DIM, ideas.len(), ui::RESET);
    if ideas.is_empty() {
        if status == "new" {
            let n = &tab.name;
            ui::dim(&if is_es() { format!("Todavía no hay ideas. {n} propone cosas cada mañana según tu Memory y tus Goals.") } else { format!("No ideas yet. {n} proposes things every morning based on your Memory and your Goals.") });
            ui::dim(&format!("{} {} think", t("Think of ideas now:", "Pensar ideas ahora:"), hint(tab, "ideas")));
        }
        println!();
        return 0;
    }
    let rows: Vec<Row> = ideas.iter().map(|x| {
        let mut meta = vec![];
        if let Some(icon) = alt(x, &["icon"]) { meta.push(raw(icon)); }
        meta.push(slice(&s(x, &["createdAt"]), 0, 10));
        match x.get("status").and_then(Value::as_str) {
            Some("accepted") => meta.push(format!("{} {}", t("accepted", "aceptada"), slice(&s(x, &["decidedAt"]), 0, 10))),
            Some("dismissed") => meta.push(format!("{} {}", t("dismissed", "descartada"), slice(&s(x, &["decidedAt"]), 0, 10))),
            _ => {}
        }
        let meta: Vec<String> = meta.into_iter().filter(|m| !m.is_empty()).collect();
        Row { sid: tail(&s(x, &["id"]), 6), marks: "💡".into(), title: flat(&s(x, &["title"])), meta: meta.join(" · "),
              alert: false, body: some_body(first_lines(&s(x, &["body"]), 10)), links: vec![] }
    }).collect();
    render(&rows);
    println!();
    if status == "new" {
        let h = hint(tab, "ideas");
        ui::dim(&format!("{} {h} accept <id> [{}] · {} {h} dismiss <id>", t("Go ahead:", "Hazlo:"), t("note", "nota"), t("dismiss:", "descartar:")));
    }
    println!();
    0
}

fn ideas_resolve(tab: &Tab, r: &str) -> Option<String> {
    let resp = req("GET", &format!("agents/{}/ideas?status=all", tab.id), None);
    if !resp.ok() { fail(&resp); return None; }
    pick(&arr(&resp.json(), &["data", "ideas"]), r, "idea")
}

fn open_chat_hint(tab: &Tab) {
    if in_session() {
        ui::dim(&t("/refresh in a moment to see its reply", "/refresh en un momento para ver su respuesta"));
    } else {
        let n = &tab.name;
        ui::dim(&if is_es() { format!("Abre el chat: hiveflow agents \"{n}\" (o /agents {n} en el REPL)") } else { format!("Open the chat: hiveflow agents \"{n}\" (or /agents {n} in the REPL)") });
    }
}

/// hf_ideas_accept
pub fn hf_ideas_accept(tab: &Tab, r: &str, note: &str) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow ideas <agent> accept <id> [note…]", "Uso: hiveflow ideas <agente> accept <id> [nota…]")); return 1; }
    let Some(iid) = ideas_resolve(tab, r) else { return 1 };
    let body = if note.is_empty() { "{}".to_string() } else { serde_json::json!({"note": note}).to_string() };
    let resp = req("POST", &format!("agents/{}/ideas/{iid}/accept", tab.id), Some(&body));
    if !resp.ok() { fail(&resp); return 1; }
    let title = s(&resp.json(), &["data", "idea", "title"]);
    ui::ok(&format!("{}: {}", t("Accepted", "Aceptada"), if title.is_empty() { &iid } else { &title }));
    let n = &tab.name;
    ui::dim(&if is_es() { format!("🤖 {n} ya está trabajando en ella en su chat.") } else { format!("🤖 {n} is working on it in its chat.") });
    open_chat_hint(tab);
    0
}

/// hf_ideas_dismiss
pub fn hf_ideas_dismiss(tab: &Tab, r: &str) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow ideas <agent> dismiss <id>", "Uso: hiveflow ideas <agente> dismiss <id>")); return 1; }
    let Some(iid) = ideas_resolve(tab, r) else { return 1 };
    let resp = req("POST", &format!("agents/{}/ideas/{iid}/dismiss", tab.id), Some("{}"));
    if !resp.ok() { fail(&resp); return 1; }
    let j = resp.json();
    let title = alt(&j, &["data", "title"]).or_else(|| alt(&j, &["data", "idea", "title"])).map(raw).unwrap_or_default();
    ui::ok(&format!("{}: {}", t("Dismissed", "Descartada"), if title.is_empty() { &iid } else { &title }));
    0
}

/// hf_ideas_think
pub fn hf_ideas_think(tab: &Tab) -> i32 {
    let resp = req("POST", &format!("agents/{}/ideas/generate", tab.id), Some("{}"));
    if !resp.ok() { fail(&resp); return 1; }
    let n = &tab.name;
    ui::ok(&if is_es() { format!("🤖 {n} está pensando ideas en su chat.") } else { format!("🤖 {n} is thinking of ideas in its chat.") });
    ui::dim(&format!("{} {}", t("They will show up in:", "Aparecerán en:"), hint(tab, "ideas")));
    open_chat_hint(tab);
    0
}

/// hf_ideas_help
pub fn hf_ideas_help() {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Ideas: what your agent proposes to do", "Ideas: lo que tu agente propone hacer"), ui::RESET);
    ui::dim(&t("Every morning (see /proactive) it proposes things based on your Memory and your Goals. Only for the agent's owner.", "Cada mañana (mira /proactive) propone cosas según tu Memory y tus Goals. Solo para el dueño del agente."));
    println!();
    println!("  /ideas <agent> [--all|--accepted|--dismissed]   {}", t("new ideas (or other ones)", "ideas nuevas (u otras)"));
    println!("  /ideas <agent> accept <id> [note…]              {}", t("go ahead: the agent starts on it in its chat", "hazlo: el agente empieza en su chat"));
    println!("  /ideas <agent> dismiss <id>                     {}", t("dismiss it", "descártala"));
    println!("  /ideas <agent> think                            {}", t("think of new ideas now", "pensar ideas nuevas ahora"));
    println!("  --json                                          {}", t("list: raw JSON", "list: JSON tal cual"));
    ui::dim(&t("<id>: the 6 chars the list shows. In a conversation, /ideas works on that agent.", "<id>: los 6 caracteres que muestra la lista. En una conversación, /ideas usa ese agente."));
    println!();
}

/// Reparto agente / subcomando / posicionales común a ideas, goals y mail.
pub(crate) fn positional(a: &str, agent: &mut String, sub: &mut String, pos: &mut Vec<String>) {
    if agent.is_empty() && sub.is_empty() && a == "help" { *sub = "help".into(); }
    else if agent.is_empty() { *agent = a.to_string(); }
    else if sub.is_empty() { *sub = a.to_string(); }
    else { pos.push(a.to_string()); }
}

pub(crate) fn unknown_sub(sub: &str, cmd: &str) -> i32 {
    ui::err(&if is_es() { format!("Subcomando desconocido '{sub}' — mira: hiveflow {cmd} help") } else { format!("Unknown subcommand '{sub}' — see: hiveflow {cmd} help") });
    1
}

/// hf_ideas_cmd
pub fn ideas_cmd(args: &[String]) -> i32 {
    let (mut agent, mut status, mut json_out, mut sub) = (String::new(), "new", false, String::new());
    let mut pos = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--all" => status = "all",
            "--accepted" => status = "accepted",
            "--dismissed" => status = "dismissed",
            "--new" => status = "new",
            "--json" => json_out = true,
            "-h" | "--help" => sub = "help".into(),
            "--" => { pos.extend(args[i + 1..].iter().cloned()); break; }
            _ => positional(a, &mut agent, &mut sub, &mut pos),
        }
        i += 1;
    }
    if sub == "help" { hf_ideas_help(); return 0; }
    if !auth::is_ok() { return not_auth(); }
    if !matches!(sub.as_str(), "" | "list" | "ls" | "accept" | "yes" | "dismiss" | "no" | "think" | "generate") { return unknown_sub(&sub, "ideas"); }
    let Some(tab) = tab_agent(&agent, "ideas") else { return 1 };
    let p0 = pos.first().cloned().unwrap_or_default();
    match sub.as_str() {
        "accept" | "yes" => hf_ideas_accept(&tab, &p0, &pos.iter().skip(1).cloned().collect::<Vec<_>>().join(" ")),
        "dismiss" | "no" => hf_ideas_dismiss(&tab, &p0),
        "think" | "generate" => hf_ideas_think(&tab),
        _ => hf_ideas_list(&tab, status, json_out),
    }
}

// ── Goals ────────────────────────────────────────────────────────────────────

/// hf_goals_list
pub fn hf_goals_list(tab: &Tab, status: &str, json_out: bool) -> i32 {
    let r = req("GET", &format!("agents/{}/goals?status={status}", tab.id), None);
    if !r.ok() { fail(&r); return 1; }
    let j = r.json();
    if json_out { println!("{}", memory::pretty(j.get("data").unwrap_or(&Value::Null))); return 0; }
    let goals = arr(&j, &["data", "goals"]);
    let label = match status {
        "tracking" => t("tracking", "en seguimiento"), "done" => t("done", "completadas"),
        "dropped" => t("dropped", "dejadas"), _ => t("all", "todas"),
    };
    println!();
    println!("  {}Goals · 🤖 {}{} {}· {label} ({}){}", ui::BOLD, tab.name, ui::RESET, ui::DIM, goals.len(), ui::RESET);
    if goals.is_empty() {
        if status == "tracking" { ui::dim(&format!("{} {} add \"…\" [--plan]", t("No goals yet — add one:", "Aún no hay metas — crea una:"), hint(tab, "goals"))); }
        println!();
        return 0;
    }
    let rows: Vec<Row> = goals.iter().map(|g| {
        let st = g.get("status").and_then(Value::as_str).unwrap_or("");
        let mut meta = vec![];
        if let Some(c) = alt(g, &["category"]) { meta.push(raw(c)); }
        let due = s(g, &["dueAt"]);
        if !due.is_empty() { meta.push(format!("{} {}", t("due", "vence"), slice(&due, 0, 10))); }
        let comp = s(g, &["completedAt"]);
        if st == "done" && !comp.is_empty() { meta.push(format!("{} {}", t("done", "completada"), slice(&comp, 0, 10))); }
        if g.get("source").and_then(Value::as_str) == Some("agent") { meta.push(format!("{} {}", t("by", "por"), tab.name)); }
        Row {
            sid: alt(g, &["shortId"]).map(raw).unwrap_or_else(|| tail(&s(g, &["id"]), 6)),
            marks: match st { "done" => "☑", "dropped" => "✗", _ => "☐" }.into(),
            title: flat(&s(g, &["title"])), meta: meta.join(" · "), alert: false,
            body: some_body(first_lines(&s(g, &["detail"]), 4)), links: vec![],
        }
    }).collect();
    render(&rows);
    println!();
    if status == "tracking" { ui::dim(&format!("{} done <id> · drop <id> · edit <id> --note \"…\" · add \"…\" · --done", hint(tab, "goals"))); }
    println!();
    0
}

fn check_category(c: &str) -> bool {
    if c.is_empty() || GOAL_CATEGORIES.split(' ').any(|x| x == c) { return true; }
    ui::err(&if is_es() { format!("La categoría debe ser una de: {GOAL_CATEGORIES} (llegó '{c}')") } else { format!("Category must be one of: {GOAL_CATEGORIES} (got '{c}')") });
    false
}

fn check_due(d: &str) -> bool {
    if d.is_empty() || d == "none" { return true; }
    let b = d.as_bytes();
    let dig = |i: usize| b[i].is_ascii_digit();
    if b.len() == 10 && (0..4).all(dig) && b[4] == b'-' && matches!(b[5], b'0'..=b'1') && dig(6) && b[7] == b'-' && matches!(b[8], b'0'..=b'3') && dig(9) { return true; }
    ui::err(&if is_es() { format!("--due debe ser AAAA-MM-DD (llegó '{d}')") } else { format!("--due must be YYYY-MM-DD (got '{d}')") });
    false
}

/// hf_goals_add
pub fn hf_goals_add(tab: &Tab, title: &str, note: &str, category: &str, due: &str, plan: bool) -> i32 {
    if title.is_empty() {
        ui::err(&t("Usage: hiveflow goals <agent> add \"<title>\" [--note …] [--category …] [--due YYYY-MM-DD] [--plan]", "Uso: hiveflow goals <agente> add \"<título>\" [--note …] [--category …] [--due AAAA-MM-DD] [--plan]"));
        return 1;
    }
    let due = if due == "none" { "" } else { due };
    let mut b = Map::new();
    b.insert("title".into(), title.into());
    if !note.is_empty() { b.insert("detail".into(), note.into()); }
    if !category.is_empty() { b.insert("category".into(), category.into()); }
    if !due.is_empty() { b.insert("dueAt".into(), due.into()); }
    if plan { b.insert("plan".into(), true.into()); }
    let r = req("POST", &format!("agents/{}/goals", tab.id), Some(&Value::Object(b).to_string()));
    if !r.ok() { fail(&r); return 1; }
    let j = r.json();
    let dup = alt(&j, &["data", "duplicate"]).map(raw).unwrap_or_else(|| "false".into());
    let gid = alt(&j, &["data", "goal", "shortId"]).map(raw).unwrap_or_else(|| tail(&s(&j, &["data", "goal", "id"]), 6));
    let sid = s(&j, &["data", "sessionId"]);
    let tag = if gid.is_empty() { String::new() } else { format!(" [{gid}]") };
    if dup == "true" { ui::ok(&format!("{}: {title}{tag}", t("Already tracking", "Ya estaba en seguimiento"))); }
    else { ui::ok(&format!("{}: {title}{tag}", t("Goal added", "Meta creada"))); }
    if !sid.is_empty() {
        let n = &tab.name;
        ui::dim(&if is_es() { format!("🤖 {n} la está planeando en su chat.") } else { format!("🤖 {n} is planning it in its chat.") });
        open_chat_hint(tab);
    }
    0
}

/// hf_goals_patch <id> <JSON> <mensaje>
pub fn hf_goals_patch(tab: &Tab, r: &str, body: &str, msg: &str) -> i32 {
    let resp = req("PATCH", &format!("agents/{}/goals/{r}", tab.id), Some(body));
    if !resp.ok() { fail(&resp); return 1; }
    let j = resp.json();
    let title = alt(&j, &["data", "title"]).or_else(|| alt(&j, &["data", "goal", "title"])).map(raw).unwrap_or_default();
    ui::ok(&format!("{msg}: {}", if title.is_empty() { r } else { &title }));
    0
}

/// hf_goals_edit
pub fn hf_goals_edit(tab: &Tab, r: &str, title: &str, note: &str, category: &str, due: &str, set: &str) -> i32 {
    if r.is_empty() || set.is_empty() {
        ui::err(&t("Usage: hiveflow goals <agent> edit <id> [--title …] [--note …] [--category …] [--due YYYY-MM-DD|none]", "Uso: hiveflow goals <agente> edit <id> [--title …] [--note …] [--category …] [--due AAAA-MM-DD|none]"));
        return 1;
    }
    let keys: Vec<&str> = set.split(',').collect();
    let mut b = Map::new();
    if keys.contains(&"title") { b.insert("title".into(), title.into()); }
    if keys.contains(&"note") { b.insert("detail".into(), note.into()); }
    if keys.contains(&"category") { b.insert("category".into(), category.into()); }
    if keys.contains(&"due") { b.insert("dueAt".into(), if due == "none" || due.is_empty() { Value::Null } else { due.into() }); }
    hf_goals_patch(tab, r, &Value::Object(b).to_string(), &t("Goal updated", "Meta actualizada"))
}

/// hf_goals_rm
pub fn hf_goals_rm(tab: &Tab, r: &str, yes: bool) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow goals <agent> rm <id> [-y]", "Uso: hiveflow goals <agente> rm <id> [-y]")); return 1; }
    let mut title = String::new();
    if !yes {
        let resp = req("GET", &format!("agents/{}/goals?status=all", tab.id), None);
        if resp.ok() {
            title = arr(&resp.json(), &["data", "goals"]).iter()
                .filter(|g| g.get("id").and_then(Value::as_str) == Some(r) || g.get("shortId").and_then(Value::as_str) == Some(r))
                .map(|g| g.get("title").map(raw).unwrap_or_else(|| "null".into())).collect::<Vec<_>>().join("\n");
        }
        let shown = if title.is_empty() { r.to_string() } else { title.clone() };
        if !confirm(&if is_es() { format!("¿Borrar la meta \"{shown}\"?") } else { format!("Delete the goal \"{shown}\"?") }) { return 1; }
    }
    let resp = req("DELETE", &format!("agents/{}/goals/{r}", tab.id), None);
    if !resp.ok() { fail(&resp); return 1; }
    ui::ok(&format!("{}: {}", t("Goal deleted", "Meta borrada"), if title.is_empty() { r } else { &title }));
    0
}

/// hf_goals_help
pub fn hf_goals_help() {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Goals: what your agent keeps track of for you", "Goals: lo que tu agente sigue por ti"), ui::RESET);
    ui::dim(&t("It updates their status and proposes ideas toward them. Only for the agent's owner.", "Actualiza su estado y propone ideas para lograrlas. Solo para el dueño del agente."));
    println!();
    println!("  /goals <agent> [--done|--dropped|--all]     {}", t("goals being tracked (or other ones)", "metas en seguimiento (u otras)"));
    println!("  /goals <agent> add \"<title>\" [--note …] [--category …] [--due YYYY-MM-DD] [--plan]");
    println!("                                              {}", t("new goal; --plan: the agent plans it in its chat", "meta nueva; --plan: el agente la planea en su chat"));
    println!("  /goals <agent> done|drop <id>               {}", t("mark it done · stop tracking it", "marcarla completada · dejar de seguirla"));
    println!("  /goals <agent> edit <id> [--title …] [--note …] [--category …] [--due YYYY-MM-DD|none]");
    println!("  /goals <agent> rm <id> [-y]                 {}", t("delete it (asks first unless -y)", "borrarla (pregunta antes salvo -y)"));
    ui::dim(&format!("{} {GOAL_CATEGORIES}", t("Categories:", "Categorías:")));
    ui::dim(&t("<id>: the short id the list shows. In a conversation, /goals works on that agent.", "<id>: el id corto que muestra la lista. En una conversación, /goals usa ese agente."));
    println!();
}

/// hf_goals_cmd
pub fn goals_cmd(args: &[String]) -> i32 {
    let (mut agent, mut status, mut json_out, mut yes, mut sub) = (String::new(), "tracking", false, false, String::new());
    let (mut title, mut note, mut category, mut due, mut plan, mut set) = (String::new(), String::new(), String::new(), String::new(), false, String::new());
    let mut pos = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut next = || { i += 1; args.get(i).cloned().unwrap_or_default() };
        match a {
            "--done" => status = "done",
            "--dropped" => status = "dropped",
            "--all" => status = "all",
            "--tracking" => status = "tracking",
            "--json" => json_out = true,
            "-y" | "--yes" => yes = true,
            "--plan" => plan = true,
            "--title" => { title = next(); set.push_str(",title"); }
            "--note" | "--detail" => { note = next(); set.push_str(",note"); }
            "--category" | "-c" => { category = next(); set.push_str(",category"); }
            "--due" => { due = next(); set.push_str(",due"); }
            "-h" | "--help" => sub = "help".into(),
            "--" => { pos.extend(args[i + 1..].iter().cloned()); break; }
            _ => positional(a, &mut agent, &mut sub, &mut pos),
        }
        i += 1;
    }
    if sub == "help" { hf_goals_help(); return 0; }
    if !auth::is_ok() { return not_auth(); }
    if !matches!(sub.as_str(), "" | "list" | "ls" | "add" | "new" | "done" | "complete" | "drop" | "rm" | "del" | "delete" | "remove" | "edit") { return unknown_sub(&sub, "goals"); }
    if !check_category(&category) || !check_due(&due) { return 1; }
    let p0 = pos.first().cloned().unwrap_or_default();
    let need_id = matches!(sub.as_str(), "done" | "complete" | "drop" | "rm" | "del" | "delete" | "remove" | "edit");
    if need_id && p0.is_empty() {
        ui::err(&if is_es() { format!("Uso: hiveflow goals <agente> {sub} <id> — mira: hiveflow goals help") } else { format!("Usage: hiveflow goals <agent> {sub} <id> — see: hiveflow goals help") });
        return 1;
    }
    let Some(tab) = tab_agent(&agent, "goals") else { return 1 };
    match sub.as_str() {
        "add" | "new" => hf_goals_add(&tab, &if title.is_empty() { pos.join(" ") } else { title }, &note, &category, &due, plan),
        "done" | "complete" => hf_goals_patch(&tab, &p0, "{\"status\":\"done\"}", &t("Done", "Completada")),
        "drop" => hf_goals_patch(&tab, &p0, "{\"status\":\"dropped\"}", &t("No longer tracking", "Ya no se sigue")),
        "rm" | "del" | "delete" | "remove" => hf_goals_rm(&tab, &p0, yes),
        "edit" => hf_goals_edit(&tab, &p0, &title, &note, &category, &due, set.trim_start_matches(',')),
        _ => hf_goals_list(&tab, status, json_out),
    }
}

// ── Daily review (proactive) ─────────────────────────────────────────────────

/// hf_local_timezone: zona IANA de esta máquina ($TZ, /etc/localtime, /etc/timezone, timedatectl).
pub fn hf_local_timezone() -> String {
    let tz = std::env::var("TZ").unwrap_or_default();
    let tz = tz.strip_prefix(':').unwrap_or(&tz);
    if tz.contains('/') { return tz.to_string(); }
    if let Ok(link) = std::fs::read_link("/etc/localtime") {
        let l = link.to_string_lossy().to_string();
        if let Some(i) = l.rfind("zoneinfo/") { return l[i + "zoneinfo/".len()..].to_string(); }
    }
    if let Ok(s) = std::fs::read_to_string("/etc/timezone") {
        return s.lines().next().unwrap_or("").to_string();
    }
    if which::which("timedatectl").is_ok() {
        if let Ok(o) = std::process::Command::new("timedatectl").args(["show", "-p", "Timezone", "--value"]).output() {
            return String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string();
        }
    }
    String::new()
}

/// `_hf_proactive_print`: {enabled, hour, timezone, lastRunAt, nextRunAt, billing}.
fn proactive_print(p: &Value) {
    let on = alt(p, &["enabled"]).is_some();
    let mut hour = alt(p, &["hour"]).map(raw).unwrap_or_else(|| "8".into());
    if hour.chars().count() < 2 { hour = format!("0{hour}"); }
    let tz = s(p, &["timezone"]);
    let mut l = format!("  {}: {} · {hour}:00", t("Ideas every morning", "Ideas cada mañana"), if on { t("on", "activada") } else { t("off", "apagada") });
    if !tz.is_empty() { l.push_str(&format!(" ({tz})")); }
    match p.get("billing").and_then(Value::as_str) {
        Some("included") => l.push_str(&format!(" · {}", t("included in your plan", "incluido en tu plan"))),
        Some("credits") => l.push_str(&format!(" · {}", t("uses credits", "usa créditos"))),
        _ => {}
    }
    println!("{l}");
    let (last, next) = (s(p, &["lastRunAt"]), s(p, &["nextRunAt"]));
    if !last.is_empty() || !next.is_empty() {
        let fmt = |x: &str| slice(x, 0, 16).replacen('T', " ", 1);
        let mut parts = vec![];
        if !last.is_empty() { parts.push(format!("{} {}", t("last run", "última"), fmt(&last))); }
        if on && !next.is_empty() { parts.push(format!("{} {}", t("next", "siguiente"), fmt(&next))); }
        println!("  {}", parts.join(" · "));
    }
}

/// hf_proactive_cmd
pub fn proactive_cmd(args: &[String]) -> i32 {
    let (mut agent, mut enabled, mut hour, mut help) = (String::new(), String::new(), String::new(), false);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "on" | "enable" | "true" => enabled = "true".into(),
            "off" | "disable" | "false" => enabled = "false".into(),
            "--hour" => { i += 1; hour = args.get(i).cloned().unwrap_or_default(); }
            x if x.starts_with("--hour=") => hour = x["--hour=".len()..].to_string(),
            "-h" | "--help" => help = true,
            _ => {
                if agent.is_empty() && a == "help" { help = true; }
                else if agent.is_empty() { agent = a.to_string(); }
                else {
                    ui::err(&if is_es() { format!("Argumento inesperado '{a}' — mira: hiveflow proactive help") } else { format!("Unexpected argument '{a}' — see: hiveflow proactive help") });
                    return 1;
                }
            }
        }
        i += 1;
    }
    if help {
        println!();
        println!("  {}{}{}", ui::BOLD, t("Daily review: ideas every morning", "Revisión diaria: ideas cada mañana"), ui::RESET);
        println!("  /proactive <agent>                 {}", t("show it, with what is pending in Feed, Ideas and Goals", "verla, con lo pendiente en Feed, Ideas y Goals"));
        println!("  /proactive <agent> on|off [--hour H]  {}", t("turn it on/off, at hour H (0-23, your time zone)", "encenderla/apagarla, a la hora H (0-23, tu zona horaria)"));
        println!();
        return 0;
    }
    if !auth::is_ok() { return not_auth(); }
    if !hour.is_empty() {
        let h = if is_num(&hour) { hour.parse::<u64>().ok() } else { None };
        match h {
            Some(h) if h <= 23 => hour = h.to_string(),
            _ => { ui::err(&t("--hour must be 0-23", "--hour debe ser 0-23")); return 1; }
        }
    }
    let Some(tab) = tab_agent(&agent, "proactive") else { return 1 };
    if enabled.is_empty() && hour.is_empty() {
        let r = req("GET", &format!("agents/{}/spaces", tab.id), None);
        if !r.ok() { fail(&r); return 1; }
        let j = r.json();
        println!();
        println!("  {}🤖 {} · {}{}", ui::BOLD, tab.name, t("daily review", "revisión diaria"), ui::RESET);
        proactive_print(alt(&j, &["data", "proactive"]).unwrap_or(&Value::Object(Map::new())));
        let d = j.get("data").cloned().unwrap_or(Value::Null);
        let n = |k: &str| alt(&d, &[k]).map(raw).unwrap_or_else(|| "0".into());
        let (unread, new, tr) = (t("unread", "sin leer"), t("new", "nuevas"), t("tracking", "en seguimiento"));
        let mut l = format!("Feed: {} {unread} · Ideas: {} {new} · Goals: {} {tr}", n("feedUnread"), n("ideasNew"), n("goalsTracking"));
        if d.get("mail").map(|m| !m.is_null()).unwrap_or(false) {
            l.push_str(&format!(" · Mail: {} {unread}", alt(&d, &["mail", "unread"]).map(raw).unwrap_or_else(|| "0".into())));
        }
        ui::dim(&l);
        ui::dim(&format!("{} on|off --hour H", hint(&tab, "proactive")));
        println!();
        return 0;
    }
    let tz = hf_local_timezone();
    let mut b = Map::new();
    if !enabled.is_empty() { b.insert("enabled".into(), (enabled == "true").into()); }
    if !hour.is_empty() { b.insert("hour".into(), hour.parse::<u64>().unwrap_or(0).into()); }
    if !tz.is_empty() { b.insert("timezone".into(), tz.into()); }
    let r = req("PATCH", &format!("agents/{}/proactive", tab.id), Some(&Value::Object(b).to_string()));
    if !r.ok() { fail(&r); return 1; }
    ui::ok(&format!("{} 🤖 {}", t("Updated", "Actualizado"), tab.name));
    let j = r.json();
    proactive_print(alt(&j, &["data"]).unwrap_or(&Value::Object(Map::new())));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn pick_by_prefix_suffix_and_exact() {
        crate::core::i18n::set("en");
        let l = vec![json!({"id": "p0001aaa111"}), json!({"id": "p0002bbb111"})];
        assert_eq!(pick(&l, "p0001aaa111", "post").as_deref(), Some("p0001aaa111"));
        assert_eq!(pick(&l, "p0002", "post").as_deref(), Some("p0002bbb111"));
        assert_eq!(pick(&l, "p000", "post"), None);
        assert_eq!(pick(&l, "zz", "post"), None);
        assert_eq!(pick(&l, "bbbbbbbbbbbbbbbbbbbbbbbb", "post").as_deref(), Some("bbbbbbbbbbbbbbbbbbbbbbbb"));
    }
    #[test]
    fn due_and_category() {
        crate::core::i18n::set("en");
        assert!(check_due("2027-06-01") && check_due("none") && check_due(""));
        assert!(!check_due("tomorrow") && !check_due("2027-26-01"));
        assert!(check_category("learning") && !check_category("money2"));
    }
}
