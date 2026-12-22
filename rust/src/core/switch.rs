//! `hiveflow switch` — el interruptor maestro de seguridad, por capas (port de
//! lib/core/switch.sh; mismas peticiones y misma salida que el CLI de bash).
//!
//!   hiveflow switch [status] [--json]
//!   hiveflow switch off [personal | org [<id>] | orgs | device <kind> <id> | this | agent <id>]
//!                       [--reason "..."] [--yes]
//!   hiveflow switch on  [...]      solo explica: encender es de una persona con sesión
//!
//! «Apagado» detiene lo que actúa solo o entra por máquina (flujos, agentes, API keys,
//! CLI, apps conectadas, extensión); no borra nada. Regla del backend: cualquier acceso
//! puede APAGAR una capa; solo una persona con sesión (web, móvil, escritorio) la ENCIENDE.
//! El CLI entra con una API key, así que apaga y consulta, pero nunca enciende
//! (403 `master_switch_release_requires_session` o 423).
//!
//!   GET  {api}/api/master-switch            estado (abierto aunque este acceso esté frenado)
//!   POST {api}/api/master-switch/engage     apagar  {scope, organization_id?, agent_id?, device?, reason?}
//!   POST {api}/api/master-switch/release    encender (el backend lo rechaza desde el CLI)
//!
//! El 423 `master_switch_engaged` de cualquier otra petición se trata en core::api
//! (check_switch): mensaje por capa y código de salida api::SWITCH_EXIT.
use crate::core::memory::{alt, arr, fail, pretty, req, s};
use crate::core::{api, i18n::is_es, i18n::t, tabs, ui};
use serde_json::{json, Map, Value};

const USAGE_EN: &[&str] = &[
    "hiveflow switch — the master switch: turn off, in one move, what acts on its own",
    "",
    "  hiveflow switch [status] [--json]      Every layer and device, and what blocks this CLI",
    "  hiveflow switch off [personal]         Your API keys, CLI, connected apps, extension and personal space",
    "  hiveflow switch off org [<id>]         The active organization (HIVEFLOW_ORG_ID) or the one you name",
    "  hiveflow switch off orgs               Every organization you own or administer",
    "  hiveflow switch off device <kind> <id> One access: kind = key | mcp | ext | app (see status)",
    "  hiveflow switch off this               Only this CLI",
    "  hiveflow switch off agent <id>         One agent",
    "      --reason \"...\"   kept in the activity log        --yes   do not ask",
    "  hiveflow switch on ...                 Not from the CLI: see below",
    "",
    "  Nothing is deleted. Any access can turn a layer off; only a signed-in person can turn it",
    "  back on, in the Hiveflow app (web, mobile or desktop): Settings → Security.",
];
const USAGE_ES: &[&str] = &[
    "hiveflow switch — el interruptor maestro: apaga, de un solo movimiento, lo que actúa solo",
    "",
    "  hiveflow switch [status] [--json]      Cada capa y dispositivo, y qué frena a este CLI",
    "  hiveflow switch off [personal]         Tus API keys, CLI, apps conectadas, extensión y espacio personal",
    "  hiveflow switch off org [<id>]         La organización activa (HIVEFLOW_ORG_ID) o la que indiques",
    "  hiveflow switch off orgs               Todas las organizaciones de las que eres dueño o admin",
    "  hiveflow switch off device <kind> <id> Un solo acceso: kind = key | mcp | ext | app (ver status)",
    "  hiveflow switch off this               Solo este CLI",
    "  hiveflow switch off agent <id>         Un agente",
    "      --reason \"...\"   queda en el registro de actividad   --yes   no preguntar",
    "  hiveflow switch on ...                 Desde el CLI no: ver abajo",
    "",
    "  No se borra nada. Cualquier acceso puede apagar una capa; solo una persona con sesión",
    "  iniciada puede encenderla, en la app de Hiveflow (web, móvil o escritorio): Ajustes → Seguridad.",
];

fn usage() { for l in if is_es() { USAGE_ES } else { USAGE_EN } { println!("{l}"); } }

/// `{success, data}` → data.
fn data(v: Value) -> Value {
    match v.get("data") { Some(d @ Value::Object(_)) => d.clone(), _ => v }
}

fn on(v: &Value) -> bool { v.get("engaged").and_then(Value::as_bool).unwrap_or(false) }

/// "2026-12-21T10:05:00.000Z" → "2026-12-21 10:05 UTC" ("" si no hay fecha).
pub fn when(iso: &str) -> String {
    if iso.len() < 16 || !iso.is_char_boundary(16) { return String::new(); }
    format!("{} UTC", iso[..16].replace('T', " "))
}

fn via(v: &str) -> String {
    match v {
        "web" => t("from the app", "desde la app"),
        "mcp" => t("from a connected app", "desde una app conectada"),
        "cli" => t("from the CLI", "desde el CLI"),
        "api_key" => t("with an API key", "con una API key"),
        _ => String::new(),
    }
}

pub fn device_type(ty: &str) -> String {
    match ty {
        "cli" => "CLI".into(),
        "api_key" => "API key".into(),
        "connector" => t("Connected app", "App conectada"),
        "extension" => t("Extension", "Extensión"),
        "ios" => "iPhone / iPad".into(),
        "watchos" => "Apple Watch".into(),
        "android" => "Android".into(),
        "desktop" => t("Computer", "Computadora"),
        _ => t("Access", "Acceso"),
    }
}

/// Columnas alineadas por caracteres (no bytes); la última no se rellena.
pub fn table(rows: &[Vec<String>]) -> Vec<String> {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |i: usize| rows.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..cols).map(width).collect();
    rows.iter().map(|r| {
        let mut line = String::new();
        for (i, c) in r.iter().enumerate() {
            line.push_str(c);
            if i + 1 < r.len() { line.push_str(&" ".repeat(widths[i] - c.chars().count() + 2)); }
        }
        line.trim_end().to_string()
    }).collect()
}

/// La celda de estado con color: "Off" en rojo, "On" en verde.
fn paint(line: &str) -> String {
    let (off, on_) = (t("Off", "Apagado"), t("On", "Encendido"));
    let re = regex::Regex::new(&format!("  ({off}|{on_})(  |$)")).unwrap();
    re.replace(line, |c: &regex::Captures| {
        let color = if c[1] == off { ui::RED } else { ui::GREEN };
        format!("  {color}{}{}{}", &c[1], ui::RESET, &c[2])
    }).to_string()
}

fn state(v: &Value) -> String { if on(v) { t("Off", "Apagado") } else { t("On", "Encendido") } }

/// "desde <cuándo> · <vía> · Motivo: …" de una capa apagada.
fn detail(v: &Value) -> String {
    if !on(v) { return String::new(); }
    let mut parts = vec![];
    let w = when(&s(v, &["engagedAt"]));
    if !w.is_empty() { parts.push(if is_es() { format!("desde {w}") } else { format!("since {w}") }); }
    let how = via(&s(v, &["engagedVia"]));
    if !how.is_empty() { parts.push(how); }
    let reason = s(v, &["reason"]);
    if !reason.is_empty() { parts.push(if is_es() { format!("Motivo: {reason}") } else { format!("Reason: {reason}") }); }
    parts.join(" · ")
}

fn blocks_mark() -> String { t("← blocks this CLI", "← frena a este CLI") }

/// Líneas del estado (sin color): capas, organizaciones, dispositivos y qué frena a este CLI.
pub fn render(d: &Value) -> Vec<String> {
    let blocking: Vec<String> = arr(d, &["blocking"]).iter().filter_map(|b| b.as_str().map(String::from)).collect();
    let blocks = |scope: &str| blocking.iter().any(|b| b == scope);
    let mark = |scope: &str| if blocks(scope) { blocks_mark() } else { String::new() };
    let mut out = vec![String::new(), format!("  {}", t("Master switch", "Interruptor maestro")), String::new()];

    // ── capas ──
    let mut rows = vec![vec![t("Layer", "Capa"), t("State", "Estado"), t("Detail", "Detalle"), String::new()]];
    let null = Value::Null;
    let platform = d.get("platform").unwrap_or(&null);
    rows.push(vec![t("All of Hiveflow", "Todo Hiveflow"), state(platform), detail(platform), mark("platform")]);
    let personal = d.get("personal").unwrap_or(&null);
    rows.push(vec![t("Personal", "Personal"), state(personal), detail(personal), mark("personal")]);
    let org = alt(d, &["organization"]);
    if let Some(o) = org {
        let name = s(o, &["name"]);
        let label = if is_es() { format!("Organización: {name}") } else { format!("Organization: {name}") };
        rows.push(vec![label, state(o), detail(o), mark("organization")]);
    }
    out.extend(table(&rows).into_iter().map(|l| format!("  {l}")));
    if let Some(o) = org {
        let halted = arr(o, &["haltedAgents"]).len();
        if halted > 0 {
            out.push(format!("  {}", if is_es() { format!("{halted} agente(s) de esta organización apagados aparte") } else { format!("{halted} agent(s) of this organization turned off separately") }));
        }
    }

    // ── organizaciones que administra ──
    let orgs = arr(d, &["organizations"]);
    if !orgs.is_empty() {
        let off = orgs.iter().filter(|o| on(o)).count();
        out.push(String::new());
        out.push(format!("  {} · {}", t("Organizations you administer", "Organizaciones que administras"),
            if is_es() { format!("{off} de {} apagadas", orgs.len()) } else { format!("{off} of {} off", orgs.len()) }));
        let mut rows = vec![vec![t("Name", "Nombre"), "Id".to_string(), t("Role", "Rol"), t("State", "Estado"), t("Detail", "Detalle")]];
        for o in &orgs {
            rows.push(vec![s(o, &["name"]), s(o, &["organizationId"]), s(o, &["role"]), state(o), detail(o)]);
        }
        out.extend(table(&rows).into_iter().map(|l| format!("  {l}")));
    }

    // ── dispositivos y accesos ──
    out.push(String::new());
    out.push(format!("  {}", t("Devices and access", "Dispositivos y accesos")));
    let devices = arr(d, &["devices"]);
    if devices.is_empty() {
        out.push(format!("  {}", t("No devices or access connected.", "No hay dispositivos ni accesos conectados.")));
    } else {
        let mut rows = vec![vec![t("Kind", "Kind"), "Id".to_string(), t("Type", "Tipo"), t("Name", "Nombre"), t("Last seen", "Visto"), t("State", "Estado"), String::new()]];
        for dv in &devices {
            let current = dv.get("current").and_then(Value::as_bool).unwrap_or(false);
            let seen = when(&s(dv, &["lastSeenAt"]));
            let mut notes = vec![];
            if current { notes.push(t("← this CLI", "← este CLI")); }
            if current && on(dv) { notes.push(t("(blocks it)", "(lo frena)")); }
            if dv.get("gone").and_then(Value::as_bool).unwrap_or(false) { notes.push(t("no longer connected", "ya no aparece conectado")); }
            if dv.get("controllable").and_then(Value::as_bool) == Some(false) { notes.push(t("cannot be turned off from here", "no se puede apagar desde aquí")); }
            let id = s(dv, &["id"]);
            rows.push(vec![
                s(dv, &["kind"]), if id.is_empty() { "-".into() } else { id },
                device_type(&s(dv, &["type"])), s(dv, &["label"]),
                if seen.is_empty() { t("never used", "sin uso") } else { seen },
                state(dv), notes.join(" "),
            ]);
        }
        out.extend(table(&rows).into_iter().map(|l| format!("  {l}")));
    }

    // ── resumen ──
    out.push(String::new());
    if blocking.is_empty() {
        out.push(format!("  {}", t("Nothing is blocking this CLI.", "Nada frena a este CLI.")));
    } else {
        let names: Vec<String> = blocking.iter().map(|b| layer_name(b)).collect();
        out.push(format!("  {}", if is_es() { format!("Este CLI está frenado por: {}.", names.join(", ")) } else { format!("This CLI is blocked by: {}.", names.join(", ")) }));
        out.push(format!("  {}", api::switch_hint()));
    }
    out
}

fn layer_name(scope: &str) -> String {
    match scope {
        "platform" => t("all of Hiveflow", "todo Hiveflow"),
        "organization" => t("the organization", "la organización"),
        "personal" | "user" => t("your personal layer", "tu capa personal"),
        "device" => t("this device", "este dispositivo"),
        other => other.to_string(),
    }
}

fn fetch() -> Option<Value> {
    let r = req("GET", "master-switch", None);
    if !r.ok() { status_fail(&r); return None; }
    Some(data(r.json()))
}

fn status_fail(r: &crate::core::memory::Resp) {
    if r.code == 404 && r.msg().is_empty() {
        ui::err(&t("This backend does not have the master switch yet (HTTP 404)", "Este backend aún no tiene el interruptor maestro (HTTP 404)"));
    } else { fail(r, ""); }
}

pub fn status(json_out: bool) -> i32 {
    let Some(d) = fetch() else { return 1 };
    if json_out { println!("{}", pretty(&d)); return 0; }
    for (i, l) in render(&d).iter().enumerate() {
        // títulos en negritas, encabezados de tabla atenuados, estado con color
        if l.is_empty() { println!(); }
        else if i == 1 { println!("  {}{}{}", ui::BOLD, l.trim_start(), ui::RESET); }
        else { println!("{}", paint(l)); }
    }
    println!();
    0
}

/// Qué se apaga o enciende: cuerpo de la petición y textos para confirmar.
struct Target { body: Map<String, Value>, title: String, warn: String, blocks_cli: bool }

fn bad(msg: &str) -> Result<Target, i32> {
    ui::err(msg);
    ui::dim("hiveflow switch help");
    Err(1)
}

/// Lee `[personal | org [<id>] | orgs | device <kind> <id> | this | agent <id>]`.
fn target(pos: &[String]) -> Result<Target, i32> {
    let mut body = Map::new();
    let what = pos.first().map(String::as_str).unwrap_or("personal");
    let arg = |i: usize| pos.get(i).cloned().unwrap_or_default();
    let (title, warn, blocks_cli) = match what {
        "personal" | "me" | "user" => {
            body.insert("scope".into(), json!("personal"));
            (t("your personal layer", "tu capa personal"),
             t("Your API keys, CLI, connected apps and extension stop working, and the flows and agents of your personal space do not run. This CLI stops working too.",
               "Tus API keys, tu CLI, tus apps conectadas y tu extensión dejan de funcionar, y no corren los flujos ni agentes de tu espacio personal. Este CLI también deja de funcionar."), true)
        }
        "org" | "organization" => {
            body.insert("scope".into(), json!("organization"));
            let id = arg(1);
            let id = if id.is_empty() { std::env::var("HIVEFLOW_ORG_ID").unwrap_or_default() } else { id };
            if id.is_empty() {
                return bad(&t("Which organization? Use: hiveflow switch off org <id> (ids in: hiveflow switch status) or set HIVEFLOW_ORG_ID",
                    "¿Qué organización? Usa: hiveflow switch off org <id> (los ids salen en: hiveflow switch status) o define HIVEFLOW_ORG_ID"));
            }
            body.insert("organization_id".into(), json!(id));
            (if is_es() { format!("la organización {id}") } else { format!("organization {id}") },
             t("No flow or agent of the organization runs, and its API keys, CLI and connected apps are refused. Anything already running stops at its next step.",
               "No corre ningún flujo ni agente de la organización y se rechazan sus API keys, el CLI y las apps conectadas. Lo que ya estaba corriendo se detiene en su siguiente paso."), true)
        }
        "orgs" | "organizations" => {
            body.insert("scope".into(), json!("organizations"));
            (t("all the organizations you administer", "todas las organizaciones que administras"),
             t("Every organization you own or administer is turned off. Nothing runs in them until a person turns them back on.",
               "Se apagan todas las organizaciones de las que eres dueño o admin. No corre nada en ellas hasta que una persona las encienda."), true)
        }
        "device" => {
            let (kind, id) = (arg(1), arg(2));
            if !matches!(kind.as_str(), "key" | "mcp" | "ext" | "app") || id.is_empty() {
                return bad(&t("Use: hiveflow switch off device <key|mcp|ext|app> <id> (both in: hiveflow switch status)",
                    "Usa: hiveflow switch off device <key|mcp|ext|app> <id> (los dos salen en: hiveflow switch status)"));
            }
            body.insert("scope".into(), json!("device"));
            body.insert("device".into(), json!({"kind": kind, "id": id}));
            (if is_es() { format!("el acceso {kind} {id}") } else { format!("access {kind} {id}") },
             t("This access stops working until a person turns it back on. The others are not affected.",
               "Este acceso deja de funcionar hasta que una persona lo encienda. Los demás siguen igual."), false)
        }
        "this" | "cli" => {
            // Este CLI = el dispositivo marcado `current` en el estado
            let d = fetch().ok_or(1)?;
            let cur = arr(&d, &["devices"]).into_iter().find(|x| x.get("current").and_then(Value::as_bool).unwrap_or(false) && !s(x, &["id"]).is_empty());
            let Some(cur) = cur else {
                return bad(&t("Hiveflow does not list this CLI as a device. Pick one from: hiveflow switch status",
                    "Hiveflow no lista este CLI como dispositivo. Elige uno de: hiveflow switch status"));
            };
            body.insert("scope".into(), json!("device"));
            body.insert("device".into(), json!({"kind": s(&cur, &["kind"]), "id": s(&cur, &["id"])}));
            let label = s(&cur, &["label"]);
            (if is_es() { format!("este CLI ({label})") } else { format!("this CLI ({label})") },
             t("This CLI stops working until a person turns it back on. Your other access is not affected.",
               "Este CLI deja de funcionar hasta que una persona lo encienda. Tus otros accesos siguen igual."), true)
        }
        "agent" => {
            let id = arg(1);
            if id.is_empty() {
                return bad(&t("Use: hiveflow switch off agent <id> (ids in: hiveflow agents)", "Usa: hiveflow switch off agent <id> (los ids salen en: hiveflow agents)"));
            }
            body.insert("scope".into(), json!("agent"));
            body.insert("agent_id".into(), json!(id));
            (if is_es() { format!("el agente {id}") } else { format!("agent {id}") },
             t("The agent stops acting until a person turns it back on.", "El agente deja de actuar hasta que una persona lo encienda."), false)
        }
        "platform" => return bad(&t("The switch of all of Hiveflow is only for a Hiveflow admin with a signed-in session, in the app.",
            "El interruptor de todo Hiveflow es solo para un admin de Hiveflow con sesión iniciada, en la app.")),
        other => return bad(&if is_es() { format!("No conozco la capa '{other}': personal | org [<id>] | orgs | device <kind> <id> | this | agent <id>") }
            else { format!("Unknown layer '{other}': personal | org [<id>] | orgs | device <kind> <id> | this | agent <id>") }),
    };
    Ok(Target { body, title, warn, blocks_cli })
}

/// Separa las banderas (`--reason`, `--yes`, `--json`) de lo posicional.
fn parse(args: &[String]) -> Result<(Vec<String>, String, bool, bool), i32> {
    let (mut pos, mut reason, mut yes, mut json_out) = (vec![], String::new(), false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--yes" | "-y" => yes = true,
            "--json" => json_out = true,
            "--reason" | "-r" => match it.next() {
                Some(r) => reason = r.clone(),
                None => { ui::err(&t("--reason needs a text", "--reason necesita un texto")); return Err(1); }
            },
            x if x.starts_with("--reason=") => reason = x["--reason=".len()..].to_string(),
            x if x.starts_with('-') && x.len() > 1 => {
                ui::err(&if is_es() { format!("Opción desconocida: {x}") } else { format!("Unknown option: {x}") });
                return Err(1);
            }
            _ => pos.push(a.clone()),
        }
    }
    Ok((pos, reason, yes, json_out))
}

pub fn off(args: &[String]) -> i32 {
    let (pos, reason, yes, json_out) = match parse(args) { Ok(x) => x, Err(rc) => return rc };
    let mut tg = match target(&pos) { Ok(x) => x, Err(rc) => return rc };
    if !reason.is_empty() { tg.body.insert("reason".into(), json!(reason)); }
    if !yes {
        eprintln!("  {}", tg.warn);
        eprintln!("  {}", t("Nothing is deleted. The CLI cannot turn it back on: only a signed-in person can, in the Hiveflow app.",
            "No se borra nada. El CLI no puede volver a encenderlo: solo una persona con sesión iniciada, en la app de Hiveflow."));
        let q = if is_es() { format!("¿Apagar {}?", tg.title) } else { format!("Turn off {}?", tg.title) };
        if !tabs::confirm(&q) { return 1; }
    }
    let r = req("POST", "master-switch/engage", Some(&Value::Object(tg.body).to_string()));
    if !r.ok() { status_fail(&r); return 1; }
    let d = data(r.json());
    if json_out { println!("{}", pretty(&d)); return 0; }
    let name = s(&d, &["name"]);
    let what = match d.get("count").and_then(Value::as_u64) {
        Some(n) => if is_es() { format!("{n} organización(es)") } else { format!("{n} organization(s)") },
        None if !name.is_empty() => name,
        None => tg.title.clone(),
    };
    ui::ok(&if is_es() { format!("Apagado: {what}. Nada de esta capa corre hasta que una persona la encienda en la app de Hiveflow.") }
        else { format!("Turned off: {what}. Nothing in this layer runs until a person turns it back on in the Hiveflow app.") });
    if tg.blocks_cli {
        ui::dim(&t("This CLI is stopped by it too. See the state: hiveflow switch status", "Este CLI también queda frenado. Ver el estado: hiveflow switch status"));
    }
    0
}

/// `hiveflow switch on …`: el CLI no puede. Con una capa indicada se intenta y se muestra
/// lo que responde el backend (403 master_switch_release_requires_session o 423).
pub fn on_cmd(args: &[String]) -> i32 {
    let (pos, _, _, _) = match parse(args) { Ok(x) => x, Err(rc) => return rc };
    let explain = || {
        ui::err(&t("The CLI cannot turn a master switch back on.", "El CLI no puede encender un interruptor maestro."));
        ui::dim(&t("Turning it back on needs a signed-in person: open the Hiveflow app (web, mobile or desktop) → Settings → Security.",
            "Para encender hace falta una persona con sesión iniciada: abre la app de Hiveflow (web, móvil o escritorio) → Ajustes → Seguridad."));
        ui::dim(&t("API keys, the CLI and connected apps can only turn it off. See the state: hiveflow switch status",
            "Las API keys, el CLI y las apps conectadas solo pueden apagar. Ver el estado: hiveflow switch status"));
    };
    if pos.is_empty() { explain(); return 1; }
    let tg = match target(&pos) { Ok(x) => x, Err(rc) => return rc };
    let r = req("POST", "master-switch/release", Some(&Value::Object(tg.body).to_string()));
    if r.ok() {
        // Solo pasa con un token de sesión de persona: se respeta lo que hizo el backend
        ui::ok(&if is_es() { format!("Encendido de nuevo: {}.", tg.title) } else { format!("Turned back on: {}.", tg.title) });
        return 0;
    }
    if r.code == 0 { fail(&r, ""); return 1; }
    explain();
    let msg = r.msg();
    if !msg.is_empty() {
        ui::dim(&if is_es() { format!("Hiveflow respondió (HTTP {}): {msg}", r.code) } else { format!("Hiveflow answered (HTTP {}): {msg}", r.code) });
    }
    1
}

pub fn cmd(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    match sub {
        "status" | "ls" | "list" => status(rest.iter().any(|a| a == "--json")),
        "--json" => status(true),
        "off" | "engage" => off(&rest),
        "on" | "release" => on_cmd(&rest),
        "help" | "--help" | "-h" => { usage(); 0 }
        other => {
            ui::err(&if is_es() { format!("Subcomando desconocido: {other}") } else { format!("Unknown subcommand: {other}") });
            ui::dim("hiveflow switch status | off … | on … | help");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fecha_y_tabla() {
        assert_eq!(when("2026-12-21T10:05:00.000Z"), "2026-12-21 10:05 UTC");
        assert_eq!(when(""), "");
        assert_eq!(when("ayer"), "");
        let t = table(&[vec!["a".into(), "bb".into(), "c".into()], vec!["ñandú".into(), "b".into(), String::new()]]);
        assert_eq!(t, vec!["a      bb  c", "ñandú  b"]);
    }

    #[test]
    fn estado_marca_lo_que_frena_al_cli() {
        // Los textos fijos no dependen del idioma global (otro test puede cambiarlo)
        let d = json!({
            "platform": {"engaged": false},
            "personal": {"engaged": true, "engagedAt": "2026-12-21T10:05:00.000Z", "engagedVia": "web", "reason": "lost laptop"},
            "organization": {"organizationId": "o1", "name": "Acme", "engaged": false, "haltedAgents": ["a1"]},
            "organizations": [{"organizationId": "o1", "name": "Acme", "role": "owner", "engaged": false}],
            "devices": [
                {"kind": "key", "id": "k1", "type": "cli", "label": "CLI: laptop", "current": true, "engaged": true, "controllable": true, "lastSeenAt": "2026-12-20T08:00:00.000Z"},
                {"kind": "app", "id": null, "type": "ios", "label": "iPhone", "current": false, "engaged": false, "controllable": false},
            ],
            "blocking": ["personal", "device"],
            "canRelease": false,
        });
        let out = render(&d).join("\n");
        assert!(out.contains("lost laptop"));
        assert!(out.contains("2026-12-21 10:05 UTC"));
        assert!(out.contains("Acme"));
        assert!(out.contains("key   k1  CLI"));
        assert!(out.contains("2026-12-20 08:00 UTC"));
        // personal y este CLI frenan; plataforma y organización no
        assert_eq!(out.matches(&blocks_mark()).count(), 1);
        let personal = out.lines().find(|l| l.trim_start().starts_with("Personal")).unwrap();
        assert!(personal.ends_with(&blocks_mark()));
        // un dispositivo sin id no se puede apagar: se muestra "-"
        assert!(out.lines().any(|l| l.trim_start().starts_with("app   -")));
        let free = render(&json!({"platform": {}, "personal": {}, "organization": null, "organizations": [], "devices": [], "blocking": []})).join("\n");
        assert!(!free.contains(&blocks_mark()));
    }
}
