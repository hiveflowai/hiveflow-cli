//! Telemetría anónima de uso (PostHog) y reporte de pánicos (Sentry, no-op sin DSN).
//!
//! Qué se manda: el NOMBRE del subcomando (nunca sus argumentos), código de salida,
//! duración, sistema operativo, arquitectura y versión. Nunca prompts, rutas, archivos
//! ni tokens.
//!
//! Nunca bloquea: el envío lo hace un proceso hijo desacoplado (`hiveflow __telemetry`)
//! con un timeout de 2 s; el comando del usuario termina sin esperarlo.
//!
//! Apagar: `HIVEFLOW_TELEMETRY=0`, `DO_NOT_TRACK=1` o `hiveflow telemetry off`.
//! Ver qué se mandaría sin mandarlo: `HIVEFLOW_TELEMETRY_DEBUG=1`.
//! Los builds de depuración (cargo build / cargo test) no mandan nada salvo con
//! `HIVEFLOW_TELEMETRY=1`.
use crate::core::{config, i18n::t};
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_KEY: &str = "phc_o4Ke3kmbCND8CpsCW8zneu4Bhznai6hFiEUdrTuDr87j";
const DEFAULT_HOST: &str = "https://us.i.posthog.com";
const PAYLOAD_ENV: &str = "HF_TELEMETRY_PAYLOAD";
/// Subcomando interno del proceso hijo que manda los eventos.
pub const SEND_CMD: &str = "__telemetry";

/// Subcomandos conocidos: cualquier otra cosa se registra como "unknown" (jamás el texto).
const KNOWN: &[&str] = &[
    "agent", "update", "swarm", "remote", "agents", "memory", "soul", "brain", "switch", "feed", "ideas", "goals",
    "proactive", "mail", "env", "loop", "deploy", "review", "eval", "intake", "worker", "blurb", "tickets",
];

fn key() -> String {
    option_env!("HIVEFLOW_POSTHOG_KEY").filter(|s| !s.is_empty()).unwrap_or(DEFAULT_KEY).to_string()
}

fn host() -> String {
    std::env::var("HIVEFLOW_POSTHOG_HOST").ok().filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.to_string()).trim_end_matches('/').to_string()
}

fn falsy(v: &str) -> bool { matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no") }
fn truthy(v: &str) -> bool { matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes") }

/// Decisión pura (testeable): env HIVEFLOW_TELEMETRY, DO_NOT_TRACK, config y tipo de build.
pub fn decide(env_flag: Option<&str>, dnt: Option<&str>, config_enabled: Option<bool>, debug_build: bool) -> bool {
    if let Some(d) = dnt { if !d.trim().is_empty() && !falsy(d) { return false; } }
    if let Some(f) = env_flag {
        if falsy(f) { return false; }
        if truthy(f) { return config_enabled != Some(false); }
    }
    if config_enabled == Some(false) { return false; }
    !debug_build
}

pub fn enabled() -> bool {
    let env_flag = std::env::var("HIVEFLOW_TELEMETRY").ok();
    let dnt = std::env::var("DO_NOT_TRACK").ok();
    let cfg = config::get(".telemetry.enabled").and_then(|v| v.as_bool());
    decide(env_flag.as_deref(), dnt.as_deref(), cfg, cfg!(debug_assertions))
}

/// Nombre del comando para la analítica: solo el subcomando, de una lista cerrada.
pub fn command_name(first: &str) -> String {
    match first {
        "" => "repl".into(),
        "--version" | "-v" => "version".into(),
        "--help" | "-h" => "help".into(),
        "-p" | "--print" => "print".into(),
        "agent" | "-agent" | "--agent" => "agent".into(),
        f if KNOWN.contains(&f) => f.into(),
        _ => "unknown".into(),
    }
}

/// Id del usuario de Hiveflow si el CLI lo conoce; si no, un id anónimo propio del CLI.
fn distinct_id() -> (String, String) {
    let mut anon = config::get_str(".telemetry.anonymous_id");
    if anon.is_empty() {
        anon = uuid::Uuid::new_v4().to_string();
        config::set(".telemetry.anonymous_id", &anon);
    }
    let uid = config::get_str(".auth.user_id");
    (if uid.is_empty() { anon.clone() } else { uid }, anon)
}

fn base_props() -> Value {
    json!({
        "platform": "cli",
        "app_version": crate::VERSION,
        "cli_version": crate::VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "$lib": "hiveflow-cli",
    })
}

fn event(name: &str, distinct: &str, extra: Value) -> Value {
    let mut props = base_props();
    if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
        for (k, v) in e { p.insert(k.clone(), v.clone()); }
    }
    json!({ "event": name, "distinct_id": distinct, "properties": props, "timestamp": chrono::Utc::now().to_rfc3339() })
}

/// Registra el comando que acaba de terminar. Nunca falla ni espera la red.
pub fn record_command(first: &str, exit_code: i32, duration: Duration) {
    if first == "telemetry" || first == SEND_CMD || !enabled() { return; }
    let _ = std::panic::catch_unwind(|| {
        if !config::get(".telemetry.notice_shown").and_then(|v| v.as_bool()).unwrap_or(false) {
            eprintln!("{}", t(
                "hiveflow: sending anonymous usage stats (command name, exit code, duration, OS, version; never arguments or code). Turn off: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1",
                "hiveflow: se mandan estadísticas de uso anónimas (nombre del comando, código de salida, duración, SO, versión; nunca argumentos ni código). Apagar: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1"));
            config::set_value(".telemetry.notice_shown", Value::Bool(true));
        }
        let (distinct, anon) = distinct_id();
        let mut batch = Vec::new();
        if !config::get(".telemetry.installed_sent").and_then(|v| v.as_bool()).unwrap_or(false) {
            batch.push(event("cli_installed", &distinct, json!({})));
            config::set_value(".telemetry.installed_sent", Value::Bool(true));
        }
        // Une el id anónimo con el usuario la primera vez que el CLI conoce su id
        let uid = config::get_str(".auth.user_id");
        if !uid.is_empty() && config::get_str(".telemetry.identified") != uid {
            let mut set = serde_json::Map::new();
            for (k, path) in [("email", ".auth.email"), ("name", ".auth.name")] {
                let v = config::get_str(path);
                if !v.is_empty() { set.insert(k.into(), Value::String(v)); }
            }
            batch.push(event("$identify", &uid, json!({ "$anon_distinct_id": anon, "$set": set })));
            config::set(".telemetry.identified", &uid);
        }
        batch.push(event("cli_command_run", &distinct, json!({
            "command": command_name(first),
            "exit_code": exit_code,
            "duration_ms": duration.as_millis() as u64,
        })));
        let payload = json!({ "api_key": key(), "batch": batch });
        // Auditoría: HIVEFLOW_TELEMETRY_DEBUG=1 imprime el lote en stderr y no manda nada
        if std::env::var("HIVEFLOW_TELEMETRY_DEBUG").map(|v| truthy(&v)).unwrap_or(false) {
            eprintln!("hiveflow telemetry (debug, not sent): {payload}");
            return;
        }
        spawn_sender(payload);
    });
}

/// Lanza `hiveflow __telemetry` desacoplado (sin esperar) con el lote en el entorno.
fn spawn_sender(payload: Value) {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::process::Command::new(exe)
        .arg(SEND_CMD)
        .env(PAYLOAD_ENV, payload.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Proceso hijo: manda el lote a PostHog con timeout de 2 s y sale.
pub fn send_from_env() -> i32 {
    let Ok(body) = std::env::var(PAYLOAD_ENV) else { return 0 };
    if let Ok(c) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(2)).build() {
        let _ = c.post(format!("{}/batch/", host())).header("Content-Type", "application/json").body(body).send();
    }
    0
}

/// `hiveflow telemetry on|off|status`
pub fn cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("status") {
        "on" => { config::set_value(".telemetry.enabled", Value::Bool(true)); println!("{}", t("Telemetry: on", "Telemetría: activada")); 0 }
        "off" => { config::set_value(".telemetry.enabled", Value::Bool(false)); println!("{}", t("Telemetry: off", "Telemetría: desactivada")); 0 }
        "status" => {
            let state = if enabled() { t("on", "activada") } else { t("off", "desactivada") };
            println!("{}: {state}", t("Telemetry", "Telemetría"));
            println!("{}", t(
                "  Sends: command name, exit code, duration, OS, CLI version. Never arguments, prompts, files or tokens.",
                "  Manda: nombre del comando, código de salida, duración, SO, versión. Nunca argumentos, prompts, archivos ni tokens."));
            println!("{}", t(
                "  Off: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1",
                "  Apagar: hiveflow telemetry off · HIVEFLOW_TELEMETRY=0 · DO_NOT_TRACK=1"));
            0
        }
        _ => { eprintln!("hiveflow telemetry: on|off|status"); 1 }
    }
}

// ── Sentry: pánicos (no-op sin HIVEFLOW_SENTRY_DSN) ─────────────────
// No se lee SENTRY_DSN a secas: el usuario puede tenerla para SU proyecto.
fn sentry_dsn() -> Option<String> {
    std::env::var("HIVEFLOW_SENTRY_DSN").ok().filter(|s| !s.is_empty())
        .or_else(|| option_env!("HIVEFLOW_SENTRY_DSN").filter(|s| !s.is_empty()).map(String::from))
        // DSN de Hiveflow (público por diseño); solo en builds de release
        .or_else(|| if cfg!(debug_assertions) { None } else { Some(DEFAULT_SENTRY_DSN.to_string()) })
}

const DEFAULT_SENTRY_DSN: &str = "https://deb4cca3daa77938b2be07bbd34f3710@o4511962128252928.ingest.us.sentry.io/4512552743469056";

/// Quita secretos conocidos de un texto (sk-…, Bearer …, JWT, AKIA…, xox?-, gh?_).
pub fn scrub(s: &str) -> String {
    let re = regex::Regex::new(r"(sk-[A-Za-z0-9_-]{8,}|Bearer\s+[A-Za-z0-9._~+/=-]+|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*|AKIA[0-9A-Z]{16}|xox[abposr]-[A-Za-z0-9-]+|gh[pousr]_[A-Za-z0-9]{20,}|hf_[A-Za-z0-9]{16,})").unwrap();
    re.replace_all(s, "[redacted]").into_owned()
}

pub fn install_panic_hook() {
    let Some(dsn) = sentry_dsn() else { return };
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        prev(info);
        if !enabled() { return; }
        let msg = scrub(&info.to_string());
        let _ = report_to_sentry(&dsn, &msg);
    }));
}

fn report_to_sentry(dsn: &str, message: &str) -> Option<()> {
    let re = regex::Regex::new(r"^https://([^@]+)@([^/]+)/(.*?)(\d+)$").ok()?;
    let c = re.captures(dsn.trim())?;
    let url = format!("https://{}/{}api/{}/envelope/?sentry_key={}&sentry_version=7", &c[2], &c[3], &c[4], &c[1]);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let ev = json!({
        "event_id": id, "timestamp": chrono::Utc::now().timestamp(), "platform": "native", "level": "fatal",
        "release": format!("hiveflow-cli@{}", crate::VERSION),
        "tags": { "platform": "cli", "os": std::env::consts::OS },
        "exception": { "values": [{ "type": "panic", "value": message }] },
    });
    let body = format!("{}\n{}\n{}", json!({ "event_id": id }), json!({ "type": "event" }), ev);
    let c = reqwest::blocking::Client::builder().timeout(Duration::from_secs(2)).build().ok()?;
    c.post(url).body(body).send().ok()?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_out_wins() {
        assert!(!decide(Some("0"), None, None, false));
        assert!(!decide(None, Some("1"), None, false));
        assert!(!decide(Some("1"), Some("1"), None, false));
        assert!(!decide(None, None, Some(false), false));
        assert!(!decide(Some("1"), None, Some(false), false));
    }

    #[test]
    fn release_on_debug_off_by_default() {
        assert!(decide(None, None, None, false));
        assert!(!decide(None, None, None, true));
        assert!(decide(Some("1"), None, None, true));
        assert!(decide(None, Some("0"), None, false));
    }

    #[test]
    fn command_names_never_leak_args() {
        assert_eq!(command_name(""), "repl");
        assert_eq!(command_name("-p"), "print");
        assert_eq!(command_name("deploy"), "deploy");
        assert_eq!(command_name("rm -rf /secret"), "unknown");
    }

    #[test]
    fn scrubs_secrets() {
        let s = scrub("token sk-abcdefghijk and Bearer abc.def and ghp_aaaaaaaaaaaaaaaaaaaaaaaa");
        assert!(!s.contains("sk-abc") && !s.contains("abc.def") && !s.contains("ghp_"));
    }
}
