//! Port de lib/core/mail.sh — `hiveflow mail <agente> …`: el correo propio de un
//! agente (<handle>@in.hiveflow.ai). Reutiliza memory.rs y tabs.rs como en bash.
//!
//! `HF_MAIL_TTY=1|0` fuerza si hay "terminal" para confirmar `setup` (en bash las
//! pruebas redefinían `_hf_mail_tty`); sin la variable se mira si stdin es una TTY.
use crate::core::i18n::{is_es, t};
use crate::core::memory::{alt, arr, raw, s, slice, tail, Resp};
use crate::core::tabs::{self, Row, Tab};
use crate::core::{auth, ui};
use serde_json::{Map, Value};
use std::io::{IsTerminal, Read};

struct Mail {
    tab: Tab,
    /// HF_MAIL: los ajustes (.data de GET agents/<id>/mail)
    settings: Value,
}

fn req(method: &str, path: &str, body: Option<&str>) -> Resp { tabs::req(method, path, body) }

impl Mail {
    fn path(&self, rest: &str) -> String { format!("agents/{}/mail{rest}", self.tab.id) }
    fn hint(&self) -> String { tabs::hint(&self.tab, "mail") }

    /// `_hf_mail_fail`
    fn fail(&self, r: &Resp) {
        let msg = r.msg();
        if r.code == 409 && s(&r.json(), &["code"]) == "handle_locked" { self.locked(); return; }
        match r.code {
            409 => { ui::err(&t("That address is already taken", "Esa dirección ya está ocupada")); if !msg.is_empty() { ui::dim(&msg); } }
            429 => { ui::err(&t("Daily sending limit reached — try again tomorrow", "Límite diario de envíos alcanzado — intenta mañana")); if !msg.is_empty() { ui::dim(&msg); } }
            503 => ui::err(&t("Sending is not available yet", "El envío todavía no está disponible")),
            502 => { ui::err(&t("Could not send the email", "No se pudo enviar el correo")); if !msg.is_empty() { ui::dim(&msg); } }
            404 if msg.is_empty() => ui::err(&t("This backend does not support agent mail yet (HTTP 404)", "Este backend aún no soporta el correo de agentes (HTTP 404)")),
            _ => tabs::fail(r),
        }
    }

    /// `_hf_mail_locked`: "The address of <agent> is permanent: <address>."
    fn locked(&self) {
        let mut addr = s(&self.settings, &["address"]);
        if addr.is_empty() {
            let r = req("GET", &self.path(""), None);
            if r.ok() { addr = s(&r.json(), &["data", "address"]); }
        }
        let a = if addr.is_empty() { "?".to_string() } else { addr };
        let n = &self.tab.name;
        ui::err(&if is_es() { format!("La dirección de {n} es permanente: {a}.") } else { format!("The address of {n} is permanent: {a}.") });
    }

    /// `_hf_mail_settings`
    fn load(&mut self) -> bool {
        let r = req("GET", &self.path(""), None);
        if !r.ok() { self.fail(&r); return false; }
        self.settings = alt(&r.json(), &["data"]).cloned().unwrap_or(Value::Object(Map::new()));
        true
    }

    /// `_hf_mail_header`: dirección · uso · enviados hoy. false si aún no tiene dirección.
    fn header(&self) -> bool {
        let m = &self.settings;
        let n = &self.tab.name;
        let addr = s(m, &["address"]);
        println!();
        if addr.is_empty() {
            println!("  {}Mail · 🤖 {n}{}", ui::BOLD, ui::RESET);
            let dom = alt(m, &["domain"]).map(raw).unwrap_or_else(|| "in.hiveflow.ai".into());
            let sug = format!("{}@{dom}", s(m, &["suggestedHandle"]));
            ui::dim(&if is_es() { format!("{n} aún no tiene correo. Sugerida: {sug}") } else { format!("{n} has no email address yet. Suggested: {sug}") });
            ui::dim(&format!("{} {} setup [handle] {}", t("Create it:", "Créala:"), self.hint(), t("(permanent: it can't be changed later)", "(permanente: no se podrá cambiar después)")));
            println!();
            return false;
        }
        let mb = mb(crate::core::memory::num(m, &["usage", "usedBytes"]));
        let g = crate::core::memory::num(m, &["usage", "quotaBytes"]) / 1073741824.0;
        let gb = if g == g.trunc() { format!("{}", g as i64) } else { format!("{g:.1}") };
        let off = if m.get("enabled") == Some(&Value::Bool(false)) { format!(" · {}", t("off", "apagado")) } else { String::new() };
        println!("  {}✉ {addr}{} {}· 🤖 {n}{off}{}", ui::BOLD, ui::RESET, ui::DIM, ui::RESET);
        let sent_today = alt(m, &["sending", "sentToday"]).map(raw).unwrap_or_else(|| "0".into());
        let per_day = alt(m, &["sending", "perDay"]).map(raw).unwrap_or_else(|| "?".into());
        let unread = alt(m, &["unread"]).map(raw).unwrap_or_else(|| "0".into());
        ui::dim(&format!("{mb} MB {} {gb} GB · {} {sent_today}/{per_day} · {unread} {}", t("of", "de"), t("sent today", "enviados hoy"), t("unread", "sin leer")));
        true
    }

    /// `_hf_mail_resolve`: id corto / prefijo / sufijo → id completo (bandeja y enviados).
    fn resolve(&self, r: &str) -> Option<String> {
        if crate::core::memory::is_hex24(r) { return Some(r.to_string()); }
        let mut all = vec![];
        for f in ["inbox", "sent"] {
            let resp = req("GET", &self.path(&format!("/messages?folder={f}&limit=100")), None);
            if !resp.ok() { self.fail(&resp); return None; }
            all.extend(arr(&resp.json(), &["data", "messages"]));
        }
        let l = r.to_ascii_lowercase();
        let exact: Vec<&Value> = all.iter().filter(|m| m.get("id").and_then(Value::as_str) == Some(r) || m.get("shortId").and_then(Value::as_str) == Some(r)).collect();
        let mut ids: Vec<String> = if let Some(m) = exact.first() {
            vec![m.get("id").map(raw).unwrap_or_else(|| "null".into())]
        } else {
            all.iter().filter(|m| {
                let i = s(m, &["id"]).to_ascii_lowercase();
                l.chars().count() >= 3 && (i.starts_with(&l) || i.ends_with(&l))
            }).map(|m| m.get("id").map(raw).unwrap_or_else(|| "null".into())).collect()
        };
        ids.sort();
        ids.dedup();
        ids.retain(|x| !x.is_empty());
        match ids.len() {
            0 => { ui::err(&if is_es() { format!("No hay un correo con id '{r}'") } else { format!("No email with id '{r}'") }); None }
            1 => Some(ids.remove(0)),
            n => { ui::err(&if is_es() { format!("'{r}' coincide con {n} correos — usa más caracteres") } else { format!("'{r}' matches {n} emails — use more characters") }); None }
        }
    }

    /// `_hf_mail_patch <JSON> <mensaje>`
    fn patch(&mut self, body: &str, msg: &str) -> bool {
        let r = req("PATCH", &self.path(""), Some(body));
        if !r.ok() { self.fail(&r); return false; }
        self.settings = alt(&r.json(), &["data"]).cloned().unwrap_or(Value::Object(Map::new()));
        ui::ok(msg);
        true
    }
}

fn mb(b: f64) -> String {
    let m = b / 1048576.0;
    if m < 10.0 { format!("{m:.1}") } else { format!("{}", m as i64) }
}

/// `_hf_mail_size`: 20 KB · 1.5 MB · 900 B
pub fn size(b: f64) -> String {
    if b >= 1048576.0 { format!("{:.1} MB", b / 1048576.0) } else if b >= 1024.0 { format!("{} KB", (b / 1024.0) as i64) } else { format!("{} B", b as i64) }
}

fn is_tty() -> bool {
    match std::env::var("HF_MAIL_TTY").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => std::io::stdin().is_terminal(),
    }
}

/// `who`: nombre o dirección.
fn who(p: &Value) -> String {
    let n = s(p, &["name"]);
    if !n.is_empty() { n } else { alt(p, &["address"]).map(raw).unwrap_or_else(|| "?".into()) }
}

/// `who` de la vista de un correo: "Nombre <dir>" o la dirección.
fn who_full(p: &Value) -> String {
    let n = s(p, &["name"]);
    if !n.is_empty() { format!("{n} <{}>", p.get("address").map(raw).unwrap_or_else(|| "null".into())) } else { alt(p, &["address"]).map(raw).unwrap_or_else(|| "?".into()) }
}

fn subject_of(m: &Value) -> String {
    let s = s(m, &["subject"]);
    if s.is_empty() { "(no subject)".into() } else { s }
}

fn ts(x: &str) -> String { slice(x, 0, 16).replacen('T', " ", 1) }

/// `_hf_mail_rows`: lista de correos → filas.
fn rows(msgs: &[Value]) -> Vec<Row> {
    msgs.iter().map(|m| {
        let out = m.get("direction").and_then(Value::as_str) == Some("out");
        let party = if out {
            format!("↗ {}", arr(m, &["to"]).iter().map(who).collect::<Vec<_>>().join(", "))
        } else { who(alt(m, &["from"]).unwrap_or(&Value::Object(Map::new()))) };
        let title = crate::core::memory::flat(&format!("{party} — {}", subject_of(m)));
        let mut meta = vec![ts(&s(m, &["receivedAt"]))];
        let att = crate::core::memory::num(m, &["attachmentCount"]);
        if att > 0.0 { meta.push(format!("📎{}", alt(m, &["attachmentCount"]).map(raw).unwrap_or_default())); }
        if !out && m.get("trusted") == Some(&Value::Bool(false)) { meta.push(t("unverified", "no verificado")); }
        let meta: Vec<String> = meta.into_iter().filter(|x| !x.is_empty()).collect();
        let snip = s(m, &["snippet"]);
        Row {
            sid: alt(m, &["shortId"]).map(raw).unwrap_or_else(|| tail(&s(m, &["id"]), 6)),
            marks: if m.get("read") == Some(&Value::Bool(false)) { "●".into() } else { String::new() },
            title, meta: meta.join(" · "), alert: false,
            body: if snip.is_empty() { None } else { Some(slice(&snip.replace('\n', " "), 0, 140)) },
            links: vec![],
        }
    }).collect()
}

/// hf_mail_list
fn list(m: &mut Mail, folder: &str, unread: bool, limit: &str, before: &str, json_out: bool) -> i32 {
    if !m.load() { return 1; }
    if !json_out && !m.header() { return 0; }
    let mut q = format!("folder={folder}&limit={limit}");
    if unread { q.push_str("&unreadOnly=true"); }
    if !before.is_empty() { q.push_str(&format!("&before={}", crate::core::memory::uri(before))); }
    let r = req("GET", &m.path(&format!("/messages?{q}")), None);
    if !r.ok() { m.fail(&r); return 1; }
    let j = r.json();
    if json_out { println!("{}", crate::core::memory::pretty(j.get("data").unwrap_or(&Value::Null))); return 0; }
    let msgs = arr(&j, &["data", "messages"]);
    println!();
    let title = if folder == "sent" { t("Sent", "Enviados") } else { t("Inbox", "Bandeja") };
    println!("  {}{title}{} {}({}){}", ui::BOLD, ui::RESET, ui::DIM, msgs.len(), ui::RESET);
    if msgs.is_empty() { ui::dim(&t("Nothing here.", "No hay nada aquí.")); } else { tabs::render(&rows(&msgs)); }
    println!();
    let next = s(&j, &["data", "nextBefore"]);
    if !next.is_empty() {
        ui::dim(&format!("{} {}{} --before {next}", t("More:", "Más:"), m.hint(), if folder == "sent" { " --sent" } else { "" }));
    }
    let h = m.hint();
    ui::dim(&format!("{h} read <id> · reply <id> \"…\" · send --to … --subject \"…\" · --sent · settings: {h} trust | wake | on | off"));
    println!();
    0
}

/// HTML de un correo → su texto (nunca se pinta el HTML).
pub fn html_text(html: &str) -> String {
    use regex::Regex;
    let mut x = Regex::new(r"(?i)<(script|style)[^>]*>[\s\S]*?</(script|style)>").unwrap().replace_all(html, "").to_string();
    x = Regex::new(r"(?i)<(br|/p|/div|/li|/tr|/h[1-6])[^>]*>").unwrap().replace_all(&x, "\n").to_string();
    x = Regex::new(r"<[^>]*>").unwrap().replace_all(&x, "").to_string();
    x = x.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    x = Regex::new("\n[ \t]*(\n[ \t]*)+").unwrap().replace_all(&x, "\n\n").to_string();
    x.strip_prefix('\n').map(String::from).unwrap_or(x)
}

/// hf_mail_read
fn read(m: &Mail, r: &str, json_out: bool) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow mail <agent> read <id>", "Uso: hiveflow mail <agente> read <id>")); return 1; }
    let Some(mid) = m.resolve(r) else { return 1 };
    let resp = req("GET", &m.path(&format!("/messages/{mid}")), None);
    if !resp.ok() { m.fail(&resp); return 1; }
    let j = resp.json();
    let mut d = j.get("data").cloned().unwrap_or(Value::Null);
    if json_out {
        if let Value::Object(o) = &mut d { o.shift_remove("html"); }
        println!("{}", crate::core::memory::pretty(&d));
        return 0;
    }
    println!();
    println!("  {}{}{}", ui::BOLD, subject_of(&d), ui::RESET);
    let out = d.get("direction").and_then(Value::as_str) == Some("out");
    let mut lines = vec![];
    let mut from = format!("  {}: {}", t("From", "De"), who_full(d.get("from").unwrap_or(&Value::Null)));
    if !out && d.get("trusted") == Some(&Value::Bool(false)) { from.push_str(&format!("  ({})", t("unverified sender", "remitente no verificado"))); }
    lines.push(from);
    lines.push(format!("  {}: {}", t("To", "Para"), arr(&d, &["to"]).iter().map(who_full).collect::<Vec<_>>().join(", ")));
    let cc = arr(&d, &["cc"]);
    if !cc.is_empty() { lines.push(format!("  Cc: {}", cc.iter().map(who_full).collect::<Vec<_>>().join(", "))); }
    let mut date = format!("  {}: {}", t("Date", "Fecha"), ts(&s(&d, &["receivedAt"])));
    if d.get("sentBy").map(|v| !v.is_null()).unwrap_or(false) { date.push_str(&format!(" · {} {}", t("sent by", "enviado por"), raw(&d["sentBy"]))); }
    lines.push(date);
    for l in lines { println!("{}{l}{}", ui::DIM, ui::RESET); }
    println!();
    let mut text = s(&d, &["text"]);
    let html = s(&d, &["html"]);
    if text.is_empty() && !html.is_empty() {
        ui::dim(&t("(HTML-only email: showing its text)", "(correo solo en HTML: se muestra su texto)"));
        text = html_text(&html);
    }
    // `printf '%s\n' "$text" | while read -r line`
    for line in text.split('\n') { println!("     {}", ui::linkify(line)); }
    let atts = arr(&d, &["attachments"]);
    if !atts.is_empty() {
        println!();
        println!("  {}{}{} {}({}){}", ui::BOLD, t("Attachments", "Adjuntos"), ui::RESET, ui::DIM, t("links valid for 15 min", "enlaces válidos 15 min"), ui::RESET);
        for a in &atts {
            let idx = alt(a, &["index"]).map(raw).unwrap_or_else(|| "0".into());
            let fname = alt(a, &["filename"]).map(raw).unwrap_or_else(|| "file".into());
            let url = s(a, &["url"]);
            println!("     📎 [{idx}] {}{fname}{} {}{} · {}{}", ui::BOLD, ui::RESET, ui::DIM, s(a, &["contentType"]), size(crate::core::memory::num(a, &["size"])), ui::RESET);
            println!("         {}", ui::link(&url, Some(&url)));
        }
    }
    println!();
    let sid = alt(&d, &["shortId"]).map(raw).unwrap_or_else(|| tail(&s(&d, &["id"]), 6));
    ui::dim(&format!("{} reply {sid} [--all] \"…\" · unread · rm", m.hint()));
    println!();
    0
}

/// `_hf_mail_text`: el texto del argumento o, si stdin no es una terminal, de stdin
/// (sin los saltos finales, como `$(…)`).
fn text_arg(a: &str) -> String {
    if !a.is_empty() { return a.trim_end_matches('\n').to_string(); }
    if std::io::stdin().is_terminal() { return String::new(); }
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s.trim_end_matches('\n').to_string()
}

fn lines_list(s: &str) -> Value {
    Value::Array(s.split('\n').filter(|x| !x.is_empty()).map(|x| Value::String(x.into())).collect())
}

fn addresses(v: &[Value]) -> String {
    v.iter().map(|p| p.get("address").map(raw).unwrap_or_else(|| "null".into())).collect::<Vec<_>>().join(", ")
}

/// hf_mail_send
fn send(m: &Mail, to: &str, cc: &str, subject: &str, body: &str) -> i32 {
    if to.is_empty() || subject.is_empty() {
        ui::err(&t("Usage: hiveflow mail <agent> send --to a@b [--to …] [--cc …] --subject \"…\" [--body \"…\" | stdin]", "Uso: hiveflow mail <agente> send --to a@b [--to …] [--cc …] --subject \"…\" [--body \"…\" | stdin]"));
        return 1;
    }
    let text = text_arg(body);
    if text.is_empty() { ui::err(&t("The email has no text: --body \"…\" or pipe it in", "El correo no tiene texto: --body \"…\" o pásalo por stdin")); return 1; }
    let mut b = Map::new();
    b.insert("to".into(), lines_list(to));
    if !cc.is_empty() { b.insert("cc".into(), lines_list(cc)); }
    b.insert("subject".into(), subject.into());
    b.insert("text".into(), text.into());
    let r = req("POST", &m.path("/send"), Some(&Value::Object(b).to_string()));
    if !r.ok() { m.fail(&r); return 1; }
    let j = r.json();
    let sid = alt(&j, &["data", "shortId"]).map(raw).unwrap_or_else(|| tail(&s(&j, &["data", "id"]), 6));
    ui::ok(&format!("{} {} [{sid}]", t("Sent to", "Enviado a"), addresses(&arr(&j, &["data", "to"]))));
    0
}

/// hf_mail_reply
fn reply(m: &Mail, r: &str, all: bool, body: &str) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow mail <agent> reply <id> [--all] \"text…\"", "Uso: hiveflow mail <agente> reply <id> [--all] \"texto…\"")); return 1; }
    let text = text_arg(body);
    if text.is_empty() { ui::err(&t("The reply has no text", "La respuesta no tiene texto")); return 1; }
    let Some(mid) = m.resolve(r) else { return 1 };
    let mut b = Map::new();
    b.insert("replyToMessageId".into(), mid.into());
    b.insert("text".into(), text.into());
    if all { b.insert("replyAll".into(), true.into()); }
    let resp = req("POST", &m.path("/send"), Some(&Value::Object(b).to_string()));
    if !resp.ok() { m.fail(&resp); return 1; }
    let j = resp.json();
    let mut to = arr(&j, &["data", "to"]);
    to.extend(arr(&j, &["data", "cc"]));
    ui::ok(&format!("{} {}", t("Reply sent to", "Respuesta enviada a"), addresses(&to)));
    0
}

/// hf_mail_unread
fn unread(m: &Mail, r: &str) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow mail <agent> unread <id>", "Uso: hiveflow mail <agente> unread <id>")); return 1; }
    let Some(mid) = m.resolve(r) else { return 1 };
    let resp = req("PATCH", &m.path(&format!("/messages/{mid}")), Some("{\"read\":false}"));
    if !resp.ok() { m.fail(&resp); return 1; }
    ui::ok(&format!("{}: {}", t("Marked unread", "Marcado como no leído"), s(&resp.json(), &["data", "subject"])));
    0
}

/// hf_mail_rm
fn rm(m: &Mail, r: &str, yes: bool) -> i32 {
    if r.is_empty() { ui::err(&t("Usage: hiveflow mail <agent> rm <id> [-y]", "Uso: hiveflow mail <agente> rm <id> [-y]")); return 1; }
    let Some(mid) = m.resolve(r) else { return 1 };
    if !yes {
        let mut subject = String::new();
        let resp = req("GET", &m.path("/messages?folder=inbox&limit=100"), None);
        if resp.ok() {
            subject = arr(&resp.json(), &["data", "messages"]).iter().filter(|x| x.get("id").and_then(Value::as_str) == Some(mid.as_str()))
                .map(|x| x.get("subject").map(raw).unwrap_or_else(|| "null".into())).collect::<Vec<_>>().join("\n");
        }
        let shown = if subject.is_empty() { r.to_string() } else { subject };
        if !tabs::confirm(&if is_es() { format!("¿Borrar el correo \"{shown}\"?") } else { format!("Delete the email \"{shown}\"?") }) { return 1; }
    }
    let resp = req("DELETE", &m.path(&format!("/messages/{mid}")), None);
    if !resp.ok() { m.fail(&resp); return 1; }
    ui::ok(&format!("{} ({} {})", t("Email deleted", "Correo borrado"), size(crate::core::memory::num(&resp.json(), &["data", "freedBytes"])), t("freed", "liberados")));
    0
}

/// hf_mail_setup: reclama la dirección (permanente: pregunta antes).
fn setup(m: &mut Mail, handle: &str, yes: bool) -> i32 {
    if !m.load() { return 1; }
    let addr = s(&m.settings, &["address"]);
    let mut cur = s(&m.settings, &["handle"]);
    let sug = s(&m.settings, &["suggestedHandle"]);
    let mut handle = handle.split('@').next().unwrap_or("").to_string();
    let permanent = t("This address is permanent: it can't be changed later.", "La dirección es permanente: no se podrá cambiar después.");
    if !addr.is_empty() {
        if cur.is_empty() { cur = addr.split('@').next().unwrap_or("").to_string(); }
        if !handle.is_empty() && handle != cur { m.locked(); return 1; }
        m.header();
        ui::dim(&permanent);
        println!();
        return 0;
    }
    if handle.is_empty() {
        handle = sug;
        if handle.is_empty() { ui::err(&t("Usage: hiveflow mail <agent> setup <handle>", "Uso: hiveflow mail <agente> setup <nombre>")); return 1; }
    }
    if !yes {
        if !is_tty() {
            ui::err(&permanent);
            let h = m.hint();
            ui::dim(&if is_es() { format!("Para confirmar sin terminal: {h} setup {handle} --yes") } else { format!("To confirm without a terminal: {h} setup {handle} --yes") });
            return 1;
        }
        ui::warn(&permanent);
        let dom = alt(&m.settings, &["domain"]).map(raw).unwrap_or_else(|| "in.hiveflow.ai".into());
        let n = &m.tab.name;
        if !tabs::confirm(&if is_es() { format!("¿Crear {handle}@{dom} para {n}?") } else { format!("Create {handle}@{dom} for {n}?") }) { return 1; }
    }
    let r = req("PATCH", &m.path(""), Some(&serde_json::json!({"handle": handle}).to_string()));
    if !r.ok() { m.fail(&r); return 1; }
    ui::ok(&format!("{}: {}", t("Address ready", "Dirección lista"), s(&r.json(), &["data", "address"])));
    let h = m.hint();
    ui::dim(&if is_es() { format!("Solo tus correos verificados pueden darle órdenes por correo (mira: {h} trust).") } else { format!("Only your verified emails can give it orders by email (see: {h} trust).") });
    0
}

fn trust_list(m: &mut Mail) -> i32 {
    if !m.load() { return 1; }
    let st = &m.settings;
    let wake = if st.get("wakeOn").and_then(Value::as_str) == Some("all") { t("orders by email: anyone", "órdenes por correo: cualquiera") } else { t("orders by email: only trusted senders", "órdenes por correo: solo remitentes de confianza") };
    println!();
    println!("  {}{}{} {}· 🤖 {} · {wake}{}", ui::BOLD, t("Trusted senders", "Remitentes de confianza"), ui::RESET, ui::DIM, m.tab.name, ui::RESET);
    for x in arr(st, &["trustedSenders"]) {
        let how = if x.get("source").and_then(Value::as_str) == Some("account") { t("your account · can't be removed", "tu cuenta · no se puede quitar") }
            else { format!("{} {}", t("verified", "verificado"), slice(&s(&x, &["verifiedAt"]), 0, 10)) };
        println!("  ✓ {}  ({how})", x.get("email").map(raw).unwrap_or_else(|| "null".into()));
    }
    for x in arr(st, &["pendingSenders"]) {
        println!("  … {}  ({} {})", x.get("email").map(raw).unwrap_or_else(|| "null".into()), t("waiting for the code until", "esperando el código hasta"), ts(&s(&x, &["expiresAt"])));
    }
    println!();
    ui::dim(&format!("{} trust add <email> · trust rm <email> · wake trusted|all", m.hint()));
    println!();
    0
}

fn trust_verify(m: &Mail, email: &str, code: &str) -> i32 {
    if !(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())) { ui::err(&t("The code has 6 digits", "El código tiene 6 dígitos")); return 1; }
    let r = req("POST", &m.path("/trusted-senders/verify"), Some(&serde_json::json!({"email": email, "code": code}).to_string()));
    if !r.ok() { m.fail(&r); return 1; }
    ui::ok(&if is_es() { format!("{email} ya es remitente de confianza") } else { format!("{email} is now a trusted sender") });
    0
}

/// glob `*@*.*`
fn looks_like_email(e: &str) -> bool {
    e.find('@').map(|i| e[i + 1..].contains('.')).unwrap_or(false)
}

fn trust_add(m: &Mail, email: &str, code: &str) -> i32 {
    if !looks_like_email(email) { ui::err(&t("Usage: hiveflow mail <agent> trust add <email> [--code 123456]", "Uso: hiveflow mail <agente> trust add <email> [--code 123456]")); return 1; }
    let r = req("POST", &m.path("/trusted-senders"), Some(&serde_json::json!({"email": email}).to_string()));
    if !r.ok() { m.fail(&r); return 1; }
    ui::ok(&if is_es() { format!("Enviamos un código de 6 dígitos a {email}") } else { format!("We sent a 6-digit code to {email}") });
    let mut code = code.to_string();
    if code.is_empty() {
        eprint!("  {}", t("Code: ", "Código: "));
        code = crate::core::memory::read_answer().replace(' ', "");
    }
    if code.is_empty() {
        ui::dim(&format!("{} {} trust verify {email} <code>", t("When you have it:", "Cuando lo tengas:"), m.hint()));
        return 0;
    }
    trust_verify(m, email, &code)
}

fn trust_rm(m: &Mail, email: &str) -> i32 {
    if email.is_empty() { ui::err(&t("Usage: hiveflow mail <agent> trust rm <email>", "Uso: hiveflow mail <agente> trust rm <email>")); return 1; }
    let r = req("DELETE", &m.path(&format!("/trusted-senders/{}", crate::core::memory::uri(email))), None);
    if !r.ok() { m.fail(&r); return 1; }
    ui::ok(&if is_es() { format!("{email} quitado de los remitentes de confianza") } else { format!("{email} removed from trusted senders") });
    0
}

/// hf_mail_help
pub fn hf_mail_help() {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Mail: your agent's own email address", "Mail: el correo propio de tu agente"), ui::RESET);
    ui::dim(&t("It receives and sends email, and takes orders by email from your trusted senders. Only for the agent's owner.", "Recibe y envía correos, y acepta órdenes por correo de tus remitentes de confianza. Solo para el dueño del agente."));
    println!();
    println!("  /mail <agent> [--sent] [--unread] [--limit N]   {}", t("inbox (or sent), with address, storage used and sends today", "bandeja (o enviados), con dirección, espacio usado y envíos de hoy"));
    println!("  /mail <agent> read <id>                         {}", t("read it (text only) and its attachments' links", "leerlo (solo texto) y los enlaces de sus adjuntos"));
    println!("  /mail <agent> send --to a@b [--to …] [--cc …] --subject \"…\" [--body \"…\" | stdin]");
    println!("  /mail <agent> reply <id> [--all] \"…\"           {}", t("reply (--all: to everyone)", "responder (--all: a todos)"));
    println!("  /mail <agent> unread <id> · rm <id> [-y]        {}", t("mark unread · delete", "marcar no leído · borrar"));
    println!("  /mail <agent> setup [handle] [--yes]            {}", t("create its address (permanent: it can't be changed later)", "crear su dirección (permanente: no se podrá cambiar después)"));
    println!("  /mail <agent> on|off                            {}", t("turn its mail on or off", "encender o apagar su correo"));
    println!("  /mail <agent> wake trusted|all                  {}", t("who can give it orders by email (trusted is recommended)", "quién puede darle órdenes por correo (trusted es lo recomendado)"));
    println!("  /mail <agent> trust [add|rm|verify] <email>     {}", t("trusted senders; add sends a 6-digit code to that email", "remitentes de confianza; add manda un código de 6 dígitos a ese correo"));
    ui::dim(&t("<id>: the short id the list shows. In a conversation, /mail works on that agent.", "<id>: el id corto que muestra la lista. En una conversación, /mail usa ese agente."));
    println!();
}

/// hf_mail_cmd
pub fn cmd(args: &[String]) -> i32 {
    let (mut agent, mut sub, mut folder, mut unread_only) = (String::new(), String::new(), "inbox", false);
    let (mut limit, mut before, mut json_out, mut yes, mut all) = ("20".to_string(), String::new(), false, false, false);
    let (mut to, mut cc, mut subject, mut body, mut code) = (String::new(), String::new(), String::new(), String::new(), String::new());
    let mut pos: Vec<String> = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut next = || { i += 1; args.get(i).cloned().unwrap_or_default() };
        match a {
            "--sent" => folder = "sent",
            "--inbox" => folder = "inbox",
            "--unread" => unread_only = true,
            "--limit" | "-n" => limit = next(),
            "--before" => before = next(),
            "--json" => json_out = true,
            "-y" | "--yes" => yes = true,
            "--all" => all = true,
            "--to" => { to.push_str(&next()); to.push('\n'); }
            "--cc" => { cc.push_str(&next()); cc.push('\n'); }
            "--subject" | "-s" => subject = next(),
            "--body" | "-b" => body = next(),
            "--code" => code = next(),
            "-h" | "--help" => sub = "help".into(),
            "--" => { pos.extend(args[i + 1..].iter().cloned()); break; }
            _ => tabs::positional(a, &mut agent, &mut sub, &mut pos),
        }
        i += 1;
    }
    if sub == "help" { hf_mail_help(); return 0; }
    if !auth::is_ok() { return tabs::not_auth(); }
    if !tabs::is_num(&limit) { return tabs::bad_limit(); }
    if !matches!(sub.as_str(), "" | "list" | "ls" | "inbox" | "read" | "show" | "open" | "send" | "new" | "reply" | "unread" | "rm" | "del" | "delete" | "remove" | "setup" | "address" | "on" | "off" | "wake" | "trust") {
        return tabs::unknown_sub(&sub, "mail");
    }
    let Some(tab) = tabs::tab_agent(&agent, "mail") else { return 1 };
    let mut m = Mail { tab, settings: Value::Null };
    let p = |n: usize| pos.get(n).cloned().unwrap_or_default();
    let rest = |n: usize| pos.iter().skip(n).cloned().collect::<Vec<_>>().join(" ");
    match sub.as_str() {
        "read" | "show" | "open" => read(&m, &p(0), json_out),
        "send" | "new" => send(&m, &to, &cc, &subject, &if body.is_empty() { rest(0) } else { body }),
        "reply" => reply(&m, &p(0), all, &if body.is_empty() { rest(1) } else { body }),
        "unread" => unread(&m, &p(0)),
        "rm" | "del" | "delete" | "remove" => rm(&m, &p(0), yes),
        "setup" | "address" => setup(&mut m, &p(0), yes),
        "on" | "off" => {
            let v = sub == "on";
            let n = m.tab.name.clone();
            let msg = if v { if is_es() { format!("Correo encendido para 🤖 {n}") } else { format!("Mail on for 🤖 {n}") } }
                else if is_es() { format!("Correo apagado para 🤖 {n} (deja de recibir)") } else { format!("Mail off for 🤖 {n} (it stops receiving)") };
            if m.patch(&format!("{{\"enabled\":{v}}}"), &msg) { 0 } else { 1 }
        }
        "wake" => match p(0).as_str() {
            "trusted" => if m.patch("{\"wakeOn\":\"trusted\"}", &t("Only your trusted senders can give it orders by email", "Solo tus remitentes de confianza pueden darle órdenes por correo")) { 0 } else { 1 },
            "all" => {
                if !m.patch("{\"wakeOn\":\"all\"}", &t("Anyone can give it orders by email", "Cualquiera puede darle órdenes por correo")) { return 1; }
                ui::warn(&t("Careful: any email that reaches it can make it act. 'trusted' is safer.", "Cuidado: cualquier correo que le llegue puede hacerlo actuar. 'trusted' es más seguro."));
                0
            }
            _ => { ui::err(&t("Usage: hiveflow mail <agent> wake trusted|all", "Uso: hiveflow mail <agente> wake trusted|all")); 1 }
        },
        "trust" => match p(0).as_str() {
            "" | "list" | "ls" => trust_list(&mut m),
            "add" => trust_add(&m, &p(1), &code),
            "verify" => {
                if p(1).is_empty() { ui::err(&t("Usage: hiveflow mail <agent> trust verify <email> <code>", "Uso: hiveflow mail <agente> trust verify <email> <código>")); return 1; }
                trust_verify(&m, &p(1), &if p(2).is_empty() { code } else { p(2) })
            }
            "rm" | "del" | "remove" => trust_rm(&m, &p(1)),
            _ => { ui::err(&t("Usage: hiveflow mail <agent> trust [add|rm|verify] <email>", "Uso: hiveflow mail <agente> trust [add|rm|verify] <email>")); 1 }
        },
        _ => list(&mut m, folder, unread_only, &limit, &before, json_out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes() {
        assert_eq!(size(20480.0), "20 KB");
        assert_eq!(size(2048.0), "2 KB");
        assert_eq!(size(900.0), "900 B");
        assert_eq!(size(1572864.0), "1.5 MB");
        assert_eq!(mb(5767168.0), "5.5");
        assert_eq!(mb(20.0 * 1048576.0), "20");
    }
    #[test]
    fn html_to_text() {
        assert_eq!(html_text("<p>Hi</p><script>alert(1)</script>"), "Hi\n");
        assert_eq!(html_text("<div>a &amp; b</div>\n\n\n<br>c"), "a & b\n\nc");
    }
    #[test]
    fn email_glob() {
        assert!(looks_like_email("a@b.co"));
        assert!(!looks_like_email("notanemail"));
        assert!(!looks_like_email("a.b@c"));
    }
}
