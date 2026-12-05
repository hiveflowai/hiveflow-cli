//! Port de lib/agent/tools/bash_exec.sh: `bash -c <command>` con permiso
//! obligatorio, timeout (SIGTERM → gracia → SIGKILL), stdout/stderr truncados a
//! 32KB y salida estructurada para el LLM. CODER_TOOL_LIVE_STREAM=1 copia la
//! salida del comando a nuestro stderr en vivo (no cambia la salida final).
use super::util::*;
use super::{register as reg, ToolOutput};
use crate::agent::permissions;
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/bash_exec.json")).unwrap() }

pub fn handler(input: &Value) -> ToolOutput {
    let Some(cmd) = jq_re(input, "command") else { return ToolOutput::err(2, "bash_exec: missing required field 'command'") };
    if cmd.is_empty() { return ToolOutput::err(2, "bash_exec: field 'command' must be a non-empty string"); }
    let timeout = jq_default(input, "timeout_seconds", "120");
    if !is_pos_int(&timeout) { return ToolOutput::err(2, format!("bash_exec: 'timeout_seconds' must be a positive integer (got: {timeout})")); }
    if !(1..=3600).contains(&num(&timeout)) { return ToolOutput::err(2, format!("bash_exec: 'timeout_seconds' out of range [1, 3600] (got: {timeout})")); }

    let max_bytes = std::env::var("CODER_BASH_EXEC_MAX_OUTPUT_BYTES").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "32768".into());
    if !is_pos_int(&max_bytes) { return ToolOutput::err(1, format!("bash_exec: CODER_BASH_EXEC_MAX_OUTPUT_BYTES must be a positive integer (got: {max_bytes})")); }
    let grace = std::env::var("CODER_BASH_EXEC_KILL_GRACE_SECONDS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "1".into());
    if !is_uint(&grace) { return ToolOutput::err(1, format!("bash_exec: CODER_BASH_EXEC_KILL_GRACE_SECONDS must be a non-negative integer (got: {grace})")); }

    let mut err = String::new();
    if !permissions::confirm_to("bash_exec", &cmd, permissions::coder_yes(), &mut err) {
        err.push_str("bash_exec: permission denied\n");
        return ToolOutput { stdout: String::new(), rc: 1, stderr: err };
    }

    let live = std::env::var("CODER_TOOL_LIVE_STREAM").map(|v| v == "1").unwrap_or(false);
    // Windows sin Git Bash: PowerShell (y se le avisa al modelo en la salida).
    use crate::core::shell::{self, Fallback};
    let c = match shell::command(&cmd, Fallback::PowerShell, "bash_exec") {
        Ok(c) => c,
        Err(e) => { err.push_str(&format!("bash_exec: {e}\n")); return ToolOutput { stdout: String::new(), rc: 1, stderr: err }; }
    };
    let ps = shell::uses_powershell(Fallback::PowerShell);
    let r = match run_with_watchdog(c, num(&timeout) as u64, num(&grace).min(u64::MAX as u128) as u64, live) {
        Ok(r) => r,
        Err(_) => { err.push_str("bash_exec: cannot create stdout tmpfile\n"); return ToolOutput { stdout: String::new(), rc: 1, stderr: err }; }
    };
    let max = num(&max_bytes).min(usize::MAX as u128) as usize;
    let so = truncate_bytes(r.stdout, max);
    let se = truncate_bytes(r.stderr, max);
    let mut out = format!("bash_exec: exit={} timed_out={} duration={}s\n", r.exit, r.timed_out, r.duration);
    if ps { out.push_str("bash_exec: note: bash is not installed on this Windows machine; the command ran with PowerShell\n"); }
    emit_section(&mut out, "stdout", &so);
    emit_section(&mut out, "stderr", &se);
    ToolOutput { stdout: out, rc: 0, stderr: err }
}

pub fn register() { reg("bash_exec", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/bash_exec.rs"]
mod tests;
