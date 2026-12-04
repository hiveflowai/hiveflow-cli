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
    if !tok.is_empty() { req = req.header("Authorization", format!("Bearer {tok}")); }
    if let Some(b) = body { req = req.header("Content-Type", "application/json").body(b.to_string()); }
    match req.send() {
        Ok(r) => { let s = r.status().as_u16(); (s, r.text().unwrap_or_default()) }
        Err(_) => (0, String::new()),
    }
}
