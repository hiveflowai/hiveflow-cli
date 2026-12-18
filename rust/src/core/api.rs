//! Cliente HTTP del backend de Hiveflow (port de hf_api en lib/core/tickets.sh).
//! - Base: `.tickets.api_url` > HIVEFLOW_API_URL > http://localhost:3001, + "/api".
//! - Headers: Bearer token, X-Organization-Id / X-Workspace-Id de `.tickets.*`.
//! - Desenvuelve `{success, data}` → `data`.
//! - `HF_API_STUB=<ejecutable>`: igual que en bash, se invoca `stub METHOD PATH BODY`
//!   y su stdout es la respuesta (para pruebas).
use crate::core::{auth, config};
use serde_json::Value;
use std::time::Duration;

pub fn client(timeout_secs: u64) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(format!("hiveflow-cli/{}", crate::VERSION))
        .build()
        .expect("http client")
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
                Ok(o) => serde_json::from_slice::<Value>(&o.stdout).map(unwrap).unwrap_or(Value::Null),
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
    match req.send().and_then(|r| r.text()) {
        Ok(t) => serde_json::from_str::<Value>(&t).map(unwrap).unwrap_or(Value::Null),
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
        Ok(r) => { let s = r.status().as_u16(); (s, r.text().unwrap_or_default()) }
        Err(_) => (0, String::new()),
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
