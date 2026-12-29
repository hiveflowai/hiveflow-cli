//! Port de lib/agent/tools/hiveflow_mode.sh: corre JavaScript contra las tools
//! de la cuenta (hiveflow.*) en el sandbox del backend.
//!   POST {api}/api/hiveflow-mode/run  {code, intent, timeoutSeconds}
//! Requiere sesión y confirm_permission "hiveflow_mode" <intent>.
use super::util::*;
use super::{register as reg, ToolOutput};
use crate::agent::permissions;
use crate::core::auth;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/hiveflow_mode.json")).unwrap() }

pub fn handler(input: &Value) -> ToolOutput {
    let code = jq_default(input, "code", "");
    if code.is_empty() { return ToolOutput::err(2, "hiveflow_mode: missing required field 'code'"); }
    let timeout = jq_default(input, "timeout_seconds", "120");
    if !is_uint(&timeout) || !(10..=600).contains(&num(&timeout)) {
        return ToolOutput::err(2, "hiveflow_mode: 'timeout_seconds' must be an integer in [10, 600]");
    }
    let intent = jq_default(input, "intent", "script");

    let mut err = String::new();
    if !permissions::confirm_to("hiveflow_mode", &intent, permissions::coder_yes(), &mut err) {
        err.push_str("hiveflow_mode: permission denied\n");
        return ToolOutput { stdout: String::new(), rc: 1, stderr: err };
    }
    let fail = |m: String| { let mut e = err.clone(); e.push_str(&m); e.push('\n'); ToolOutput { stdout: String::new(), rc: 1, stderr: e } };

    let token = auth::token();
    if token.is_empty() { return fail("hiveflow_mode: not logged in to HiveFlow (run /login)".into()); }
    let base = auth::api_url();
    let t = num(&timeout) as u64;
    // jq '{code, intent, timeoutSeconds: $t}' (salida con la indentación de jq)
    let o = input.as_object();
    let body = json!({
        "code": o.and_then(|o| o.get("code")).cloned().unwrap_or(Value::Null),
        "intent": o.and_then(|o| o.get("intent")).cloned().unwrap_or(Value::Null),
        "timeoutSeconds": t,
    });
    let client = match reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(t + 45))
        .default_headers(crate::core::api::lang_headers()).build() {
        Ok(c) => c,
        Err(_) => return fail("hiveflow_mode: request failed".into()),
    };
    let resp = client.post(format!("{}/api/hiveflow-mode/run", base.trim_end_matches('/')))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .body(serde_json::to_string_pretty(&body).unwrap_or_default() + "\n")
        .send();
    let Ok(resp) = resp else { return fail("hiveflow_mode: request failed".into()) };
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    match status {
        200 => {}
        401 | 403 => return fail(format!("hiveflow_mode: not authorized (HTTP {status}); run /login")),
        423 if crate::core::api::check_switch(status, &text) => {
            let scope = crate::core::api::switch_scope(status, &text).unwrap_or_default();
            return fail(format!("hiveflow_mode: {} {}", crate::core::api::switch_message(&scope), crate::core::api::switch_hint()));
        }
        402 => return fail("hiveflow_mode: not enough credits".into()),
        404 => return fail("hiveflow_mode: this backend does not support HiveFlow Mode yet".into()),
        503 => return fail("hiveflow_mode: sandboxes are disabled on this backend".into()),
        _ => return fail(format!("hiveflow_mode: HTTP {status}")),
    }
    // jq sobre un cuerpo vacío no imprime nada y `.data.ok` tampoco es true → rc 1.
    if text.trim().is_empty() { return ToolOutput { stdout: String::new(), rc: 1, stderr: err }; }
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return fail("hiveflow_mode: invalid response".into()) };
    // `.data.output` falla en jq si la raíz o `.data` no son objeto ni null.
    let indexable = |x: &Value| matches!(x, Value::Object(_) | Value::Null);
    if !indexable(&v) || !indexable(v.get("data").unwrap_or(&Value::Null)) {
        return fail("hiveflow_mode: invalid response".into());
    }
    // jq -r '.data.output // "(no output)"'
    let output = match v.get("data").and_then(|d| d.get("output")) {
        Some(x) if !matches!(x, Value::Null | Value::Bool(false)) => jq_raw(x),
        _ => "(no output)".into(),
    };
    let ok = v.get("data").and_then(|d| d.get("ok")) == Some(&Value::Bool(true));
    ToolOutput { stdout: format!("{output}\n"), rc: if ok { 0 } else { 1 }, stderr: err }
}

pub fn register() { reg("hiveflow_mode", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/hiveflow_mode.rs"]
mod tests;
