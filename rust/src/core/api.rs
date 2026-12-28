//! Cliente HTTP del backend de Hiveflow (port de hf_api en lib/core/tickets.sh).
//! - Base: `.tickets.api_url` > HIVEFLOW_API_URL > http://localhost:3001, + "/api".
//! - Headers: Bearer token, X-Organization-Id / X-Workspace-Id de `.tickets.*`.
//! - Desenvuelve `{success, data}` → `data`.
//! - `HF_API_STUB=<ejecutable>`: igual que en bash, se invoca `stub METHOD PATH BODY`
//!   y su stdout es la respuesta (para pruebas).
use crate::core::{auth, config, i18n::{is_es, t}};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn client(timeout_secs: u64) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(format!("hiveflow-cli/{}", crate::VERSION))
        .default_headers(lang_headers())
        .build()
        .expect("http client")
}

/// `Accept-Language` con el idioma del CLI (HIVEFLOW_LANG / `.lang`). El backend lo usa
/// para los errores de las rutas públicas (middleware/requestLang.js) y, en las rutas con
/// sesión, cuando el perfil no tiene idioma guardado (middleware/auth.js detectLang).
/// Sin él, quien usa el CLI en español recibía los errores en inglés.
pub fn lang_headers() -> reqwest::header::HeaderMap { headers_for(crate::core::i18n::lang()) }

fn headers_for(lang: &'static str) -> reqwest::header::HeaderMap {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert(reqwest::header::ACCEPT_LANGUAGE, reqwest::header::HeaderValue::from_static(lang));
    h
}

/// Zona horaria IANA del sistema (America/Mexico_City) para el header X-Timezone: el backend
/// la usa para que cada LLM lea la fecha y hora de hoy en la zona del usuario, no en UTC.
/// Orden: `TZ` (si es un nombre IANA o una ruta .../zoneinfo/<Zona>), luego el enlace
/// `/etc/localtime`. Sin zona clara no se manda nada (el backend usa la guardada).
pub fn timezone() -> Option<String> {
    static TZ: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    TZ.get_or_init(|| {
        let from_env = std::env::var("TZ").ok().and_then(|v| iana_from(v.trim_start_matches(':')));
        from_env.or_else(|| {
            std::fs::read_link("/etc/localtime").ok().and_then(|p| iana_from(&p.to_string_lossy()))
        })
    }).clone()
}

/// "America/Mexico_City", "UTC" o una ruta que termina en zoneinfo/<Zona> → la zona; si no, None.
fn iana_from(raw: &str) -> Option<String> {
    let name = match raw.rfind("zoneinfo/") { Some(i) => &raw[i + 9..], None => raw };
    let ok_chars = name.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c));
    let looks_iana = name.contains('/') || name == "UTC" || name == "GMT";
    if !name.is_empty() && name.len() <= 64 && ok_chars && looks_iana && !name.starts_with('/') { Some(name.to_string()) } else { None }
}

/// Agrega X-Timezone a una petición a nuestra API.
pub fn with_tz(req: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
    match timezone() { Some(tz) => req.header("X-Timezone", tz), None => req }
}

pub fn base_url() -> String {
    let b = config::get_str(".tickets.api_url");
    let b = if b.is_empty() {
        std::env::var("HIVEFLOW_API_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "http://localhost:3001".into())
    } else { b };
    b.trim_end_matches('/').to_string()
}

pub fn unwrap(v: Value) -> Value {
    if let Value::Object(ref o) = v {
        if o.get("success").map(|s| !s.is_null()).unwrap_or(false) {
            if let Some(d) = o.get("data") { if !d.is_null() { return d.clone(); } }
        }
    }
    v
}

/// hf_api METHOD PATH [BODY] → JSON desenvuelto (Value::Null si falla/no es JSON).
pub fn call(method: &str, path: &str, body: Option<&str>) -> Value {
    if let Ok(stub) = std::env::var("HF_API_STUB") {
        if !stub.is_empty() {
            let out = std::process::Command::new(&stub)
                .args([method, path, body.unwrap_or("")])
                .output();
            return match out {
                Ok(o) => {
                    // El stub no da status: un cuerpo con code master_switch_engaged cuenta como 423
                    check_switch(423, &String::from_utf8_lossy(&o.stdout));
                    serde_json::from_slice::<Value>(&o.stdout).map(unwrap).unwrap_or(Value::Null)
                }
                Err(_) => Value::Null,
            };
        }
    }
    let url = format!("{}/api{}", base_url(), path);
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req = client(30)
        .request(m, &url)
        .header("Authorization", format!("Bearer {}", auth::token()))
        .header("Content-Type", "application/json");
    req = with_tz(req);
    let org = config::get_str(".tickets.org_id");
    let ws = config::get_str(".tickets.workspace_id");
    if !org.is_empty() { req = req.header("X-Organization-Id", org); }
    if !ws.is_empty() { req = req.header("X-Workspace-Id", ws); }
    if let Some(b) = body { if !b.is_empty() { req = req.body(b.to_string()); } }
    match req.send().and_then(|r| { let s = r.status().as_u16(); r.text().map(|t| (s, t)) }) {
        Ok((s, t)) => {
            if check_switch(s, &t) { return Value::Null; }
            serde_json::from_str::<Value>(&t).map(unwrap).unwrap_or(Value::Null)
        }
        Err(_) => Value::Null,
    }
}

pub fn get(path: &str) -> Value { call("GET", path, None) }
pub fn post(path: &str, body: &Value) -> Value { call("POST", path, Some(&body.to_string())) }
pub fn patch(path: &str, body: &Value) -> Value { call("PATCH", path, Some(&body.to_string())) }
pub fn put(path: &str, body: &Value) -> Value { call("PUT", path, Some(&body.to_string())) }
pub fn delete(path: &str) -> Value { call("DELETE", path, None) }

/// Petición contra HIVEFLOW_API_URL (no `.tickets.api_url`) con el token del entorno,
/// para los módulos que en bash usan `curl "$HIVEFLOW_API_URL/api/..."` directo.
/// Devuelve (status, cuerpo). status=0 si no hubo respuesta.
pub fn raw(method: &str, url_path: &str, body: Option<&Value>, timeout_secs: u64) -> (u16, String) {
    let url = if url_path.starts_with("http") { url_path.to_string() } else { format!("{}{}", auth::api_url(), url_path) };
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req = client(timeout_secs).request(m, &url);
    let tok = auth::token();
    if !tok.is_empty() { req = with_tz(req.header("Authorization", format!("Bearer {tok}"))); }
    if let Some(b) = body { req = req.header("Content-Type", "application/json").body(b.to_string()); }
    match req.send() {
        Ok(r) => { let s = r.status().as_u16(); let t = r.text().unwrap_or_default(); check_switch(s, &t); (s, t) }
        Err(_) => (0, String::new()),
    }
}

// ── Interruptor maestro (HTTP 423 master_switch_engaged) ─────────────────────
// Con una capa apagada el backend responde 423 a todo lo que no sea una persona con
// sesión. El CLI entra con una API key: puede apagar y ver el estado, nunca encender.
// Aquí se reconoce esa respuesta en un solo lugar, se explica una vez y el proceso
// termina con SWITCH_EXIT (ver main.rs).

/// Código de salida de un comando frenado por el interruptor maestro.
pub const SWITCH_EXIT: i32 = 4;
pub const SWITCH_CODE: &str = "master_switch_engaged";

static SWITCH_HIT: AtomicBool = AtomicBool::new(false);
static SWITCH_SHOWN: AtomicBool = AtomicBool::new(false);

/// Capa que frena la petición (`platform | organization | user | device`, "" si el
/// backend no la dice) cuando la respuesta es un 423 `master_switch_engaged`.
pub fn switch_scope(status: u16, body: &str) -> Option<String> {
    if status != 423 { return None; }
    let v: Value = serde_json::from_str(body).ok()?;
    if v.get("code").and_then(Value::as_str) != Some(SWITCH_CODE) { return None; }
    Some(v.get("scope").and_then(Value::as_str).unwrap_or("").to_string())
}

/// Mensaje por capa en el idioma dado (mismos textos que la app; "personal" = "user").
pub fn switch_text(scope: &str, es: bool) -> &'static str {
    let (en, sp) = match scope {
        "platform" => ("Hiveflow is paused for security. Nothing runs until Hiveflow turns it back on.",
            "Hiveflow está en pausa por seguridad. Nada corre hasta que Hiveflow lo encienda."),
        "organization" => ("The master switch of this organization is off. An owner or admin must turn it back on in the Hiveflow app.",
            "El interruptor maestro de esta organización está apagado. Un dueño o admin debe encenderlo en la app de Hiveflow."),
        "user" | "personal" => ("Your personal master switch is off. Turn it back on in the Hiveflow app: Settings → Security.",
            "Tu interruptor maestro personal está apagado. Enciéndelo en la app de Hiveflow: Ajustes → Seguridad."),
        "device" => ("This CLI is switched off from Hiveflow. Turn it back on in the Hiveflow app: Settings → Security.",
            "Este CLI está apagado desde Hiveflow. Enciéndelo en la app de Hiveflow: Ajustes → Seguridad."),
        _ => ("The Hiveflow master switch is off.", "El interruptor maestro de Hiveflow está apagado."),
    };
    if es { sp } else { en }
}

pub fn switch_message(scope: &str) -> String { switch_text(scope, is_es()).to_string() }

/// Segunda línea, igual para todas las capas: quién puede encender y cómo ver el estado.
pub fn switch_hint() -> String {
    t("Only a signed-in person can turn it back on (web, mobile or desktop app); the CLI cannot. See the state: hiveflow switch status",
      "Solo una persona con sesión iniciada puede encenderlo (web, móvil o escritorio); el CLI no puede. Ver el estado: hiveflow switch status")
}

/// Revisa una respuesta de nuestra API. Si es el 423 del interruptor maestro lo anota,
/// lo explica en stderr (una vez por comando) y devuelve true.
pub fn check_switch(status: u16, body: &str) -> bool {
    let Some(scope) = switch_scope(status, body) else { return false };
    SWITCH_HIT.store(true, Ordering::Relaxed);
    if !SWITCH_SHOWN.swap(true, Ordering::Relaxed) {
        eprintln!("  {}✗{} {}", crate::core::ui::RED, crate::core::ui::RESET, switch_message(&scope));
        eprintln!("  {}{}{}", crate::core::ui::DIM, switch_hint(), crate::core::ui::RESET);
    }
    true
}

/// ¿Alguna petición de este proceso fue frenada por el interruptor maestro?
pub fn switch_blocked() -> bool { SWITCH_HIT.load(Ordering::Relaxed) }

/// El REPL lo llama antes de cada comando: el aviso vuelve a salir si sigue apagado.
pub fn switch_reset() { SWITCH_HIT.store(false, Ordering::Relaxed); SWITCH_SHOWN.store(false, Ordering::Relaxed); }

#[cfg(test)]
mod switch_tests {
    use super::*;

    #[test]
    fn manda_el_idioma_del_cli() {
        // sin tocar el idioma global (otras pruebas corren en paralelo)
        let srv = crate::agent::tool_calling::mock::start(vec!["{}".into()]);
        let _ = client(5).get(format!("{}/x", srv.url)).send();
        let es = reqwest::blocking::Client::builder().default_headers(headers_for("es")).build().unwrap();
        let _ = es.get(format!("{}/y", srv.url)).send();
        let r = srv.requests();
        assert_eq!(r[0].header("accept-language").as_deref(), Some(crate::core::i18n::lang()));
        assert_eq!(r[1].header("accept-language").as_deref(), Some("es"));
    }

    #[test]
    fn reconoce_solo_el_423_del_interruptor() {
        let b = r#"{"success":false,"code":"master_switch_engaged","scope":"user","message":"x","masterSwitch":{}}"#;
        assert_eq!(switch_scope(423, b).as_deref(), Some("user"));
        assert_eq!(switch_scope(423, r#"{"code":"master_switch_engaged"}"#).as_deref(), Some(""));
        // otro 423 (flujo protegido), otro status o un cuerpo que no es JSON no cuentan
        assert_eq!(switch_scope(423, r#"{"code":"FLOW_PROTECTED"}"#), None);
        assert_eq!(switch_scope(403, b), None);
        assert_eq!(switch_scope(423, "<html>"), None);
    }

    #[test]
    fn mensaje_por_capa_en_los_dos_idiomas() {
        assert!(switch_text("user", false).starts_with("Your personal master switch is off."));
        assert_eq!(switch_text("personal", false), switch_text("user", false));
        assert!(switch_text("organization", false).contains("owner or admin"));
        assert!(switch_text("device", false).starts_with("This CLI is switched off"));
        assert!(switch_text("platform", false).starts_with("Hiveflow is paused for security."));
        assert_eq!(switch_text("otra", false), "The Hiveflow master switch is off.");
        assert!(switch_text("user", true).starts_with("Tu interruptor maestro personal está apagado."));
        assert!(switch_text("organization", true).contains("dueño o admin"));
        assert!(switch_text("device", true).starts_with("Este CLI está apagado"));
        assert!(switch_text("platform", true).starts_with("Hiveflow está en pausa por seguridad."));
        assert_eq!(switch_text("", true), "El interruptor maestro de Hiveflow está apagado.");
    }
}

#[cfg(test)]
mod tz_tests {
    use super::iana_from;
    #[test]
    fn zona_iana_desde_tz_o_ruta() {
        assert_eq!(iana_from("America/Mexico_City").as_deref(), Some("America/Mexico_City"));
        assert_eq!(iana_from("/var/db/timezone/zoneinfo/America/Bogota").as_deref(), Some("America/Bogota"));
        assert_eq!(iana_from("/usr/share/zoneinfo/Etc/UTC").as_deref(), Some("Etc/UTC"));
        assert_eq!(iana_from("UTC").as_deref(), Some("UTC"));
        assert_eq!(iana_from("CST6CDT"), None);
        assert_eq!(iana_from("EST5EDT,M3.2.0,M11.1.0"), None);
        assert_eq!(iana_from(""), None);
    }
}
