//! Port de lib/agent/tools/subagent.sh: lanza un hijo `<bin> -agent <prompt>`
//! acotado (timeout, profundidad de recursión, salida truncada a 64KB) y le
//! devuelve al agente padre un resumen estructurado.
//!
//! Binario (`_subagent_resolve_bin`): `$CODER_SUBAGENT_BIN` si está definido;
//! si no, este mismo ejecutable (`std::env::current_exe()`), que es el análogo
//! de `hiveflow.sh` en bash.
use super::util::*;
use super::{register as reg, ToolOutput};
use crate::agent::permissions;
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/subagent.json")).unwrap() }

/// `_subagent_resolve_bin`: debe existir como archivo y ser legible o ejecutable.
pub fn resolve_bin() -> Option<String> {
    let bin = match std::env::var("CODER_SUBAGENT_BIN") {
        Ok(b) if !b.is_empty() => b,
        _ => path_str(&std::env::current_exe().ok()?),
    };
    if !is_file(&bin) { return None; }
    if !executable(&bin) && !readable(&bin) { return None; }
    Some(bin)
}

/// `printf '%s' "$prompt" | tr '\n\r\t' '   ' | head -c 80` (cortado en un
/// límite de carácter para no partir UTF-8).
pub fn resource_of(prompt: &str) -> String {
    let s: String = prompt.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect();
    let mut end = s.len().min(80);
    while !s.is_char_boundary(end) { end -= 1; }
    s[..end].to_string()
}

fn env_or(k: &str, d: &str) -> String { std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into()) }

pub fn handler(input: &Value) -> ToolOutput {
    let Some(prompt) = jq_re(input, "prompt") else { return ToolOutput::err(2, "subagent: missing required field 'prompt'") };
    if prompt.is_empty() { return ToolOutput::err(2, "subagent: field 'prompt' must be a non-empty string"); }
    if prompt.len() > 32768 { return ToolOutput::err(2, format!("subagent: 'prompt' exceeds 32768 bytes (got {})", prompt.len())); }
    let timeout = jq_default(input, "timeout_seconds", "600");
    if !is_pos_int(&timeout) { return ToolOutput::err(2, format!("subagent: 'timeout_seconds' must be a positive integer (got: {timeout})")); }
    if !(10..=3600).contains(&num(&timeout)) { return ToolOutput::err(2, format!("subagent: 'timeout_seconds' out of range [10, 3600] (got: {timeout})")); }
    let wd = jq_default(input, "working_directory", "");
    if !wd.is_empty() {
        if !is_dir(&wd) { return ToolOutput::err(2, format!("subagent: 'working_directory' is not an existing directory: {wd}")); }
        if !readable(&wd) { return ToolOutput::err(2, format!("subagent: 'working_directory' is not readable: {wd}")); }
    }
    let max_bytes = env_or("CODER_SUBAGENT_MAX_OUTPUT_BYTES", "65536");
    if !is_pos_int(&max_bytes) { return ToolOutput::err(1, format!("subagent: CODER_SUBAGENT_MAX_OUTPUT_BYTES must be a positive integer (got: {max_bytes})")); }
    let grace = env_or("CODER_SUBAGENT_KILL_GRACE_SECONDS", "1");
    if !is_uint(&grace) { return ToolOutput::err(1, format!("subagent: CODER_SUBAGENT_KILL_GRACE_SECONDS must be a non-negative integer (got: {grace})")); }
    let depth = env_or("CODER_SUBAGENT_DEPTH", "0");
    if !is_uint(&depth) { return ToolOutput::err(1, format!("subagent: CODER_SUBAGENT_DEPTH must be a non-negative integer (got: {depth})")); }
    let max_depth = env_or("CODER_SUBAGENT_MAX_DEPTH", "3");
    if !is_uint(&max_depth) { return ToolOutput::err(1, format!("subagent: CODER_SUBAGENT_MAX_DEPTH must be a non-negative integer (got: {max_depth})")); }
    if num(&depth) >= num(&max_depth) {
        return ToolOutput::err(1, format!("subagent: recursion depth {depth} >= max {max_depth}; refusing to spawn child"));
    }
    let child_depth = num(&depth) + 1;

    let mut err = String::new();
    if !permissions::confirm_to("subagent", &resource_of(&prompt), permissions::coder_yes(), &mut err) {
        err.push_str("subagent: permission denied\n");
        return ToolOutput { stdout: String::new(), rc: 1, stderr: err };
    }
    let fail = |m: &str| { let mut e = err.clone(); e.push_str(m); e.push('\n'); ToolOutput { stdout: String::new(), rc: 1, stderr: e } };
    let Some(bin) = resolve_bin() else { return fail("subagent: cannot resolve coder binary (set CODER_SUBAGENT_BIN or check repo layout)") };

    let mut c = std::process::Command::new(&bin);
    c.arg("-agent").arg(&prompt).env("CODER_SUBAGENT_DEPTH", child_depth.to_string());
    if !wd.is_empty() { c.current_dir(&wd); }
    let r = match run_with_watchdog(c, num(&timeout) as u64, num(&grace).min(u64::MAX as u128) as u64, false) {
        Ok(r) => r,
        // El subshell de bash no pudo ejecutar el binario: 126 sin permiso, 127 si no existe.
        Err(e) => {
            let code = if e.kind() == std::io::ErrorKind::PermissionDenied { 126 } else { 127 };
            let msg = if code == 126 { "Permission denied" } else { "No such file or directory" };
            RunResult { exit: code, timed_out: false, duration: 0, stdout: vec![], stderr: format!("bash: {bin}: {msg}\n").into_bytes() }
        }
    };
    let max = num(&max_bytes).min(usize::MAX as u128) as usize;
    let mut out = format!("subagent: exit={} timed_out={} duration={}s depth={child_depth}\n", r.exit, r.timed_out, r.duration);
    emit_section(&mut out, "stdout", &truncate_bytes(r.stdout, max));
    emit_section(&mut out, "stderr", &truncate_bytes(r.stderr, max));
    ToolOutput { stdout: out, rc: 0, stderr: err }
}

pub fn register() { reg("subagent", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/subagent.rs"]
mod tests;
