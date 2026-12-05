//! Port de lib/agent/tools/write_file.sh: escritura atómica (mktemp + mv) con
//! backup automático, confinada al cwd y con confirm_permission.
//!
//! Igual que bash: el contenido pasa por `$(jq -re .content)`, que quita los
//! saltos de línea finales, y el archivo resultante queda 0600 (sale de mktemp).
use super::util::*;
use super::{register as reg, ToolOutput};
use crate::agent::permissions;
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/write_file.json")).unwrap() }

/// tool_write_file_handler: 0 ok, 1 symlink/fuera del cwd/no regular/sin permiso/backup o escritura fallida, 2 input inválido.
pub fn handler(input: &Value) -> ToolOutput {
    let Some(path) = jq_re(input, "path") else { return ToolOutput::err(2, "write_file: missing required field 'path'") };
    if path.is_empty() { return ToolOutput::err(2, "write_file: field 'path' must be a non-empty string"); }
    let Some(content) = jq_re(input, "content") else { return ToolOutput::err(2, "write_file: missing required field 'content'") };

    if is_symlink(&path) { return ToolOutput::err(1, format!("write_file: refusing to follow symlink: {path}")); }
    if exists(&path) && !is_file(&path) { return ToolOutput::err(1, format!("write_file: path exists but is not a regular file: {path}")); }

    let Some((parent, real_path)) = resolve_in_parent(&path) else {
        return ToolOutput::err(1, format!("write_file: parent directory does not exist or is unreadable: {}", dirname(&path)));
    };
    let pwd = real_pwd();
    if !inside(&real_path, &pwd) {
        return ToolOutput::err(1, format!("write_file: path outside cwd is not allowed: {real_path} (cwd={pwd})"));
    }

    let mut err = String::new();
    if !permissions::confirm_to("write_file", &real_path, permissions::coder_yes(), &mut err) {
        err.push_str(&format!("write_file: permission denied for {real_path}\n"));
        return ToolOutput { stdout: String::new(), rc: 1, stderr: err };
    }
    let fail = |m: String| { let mut e = err.clone(); e.push_str(&m); e.push('\n'); ToolOutput { stdout: String::new(), rc: 1, stderr: e } };

    if !writable(&parent) { return fail(format!("write_file: target directory not writable: {parent}")); }

    let mut backup = String::new();
    if is_file(&real_path) {
        match make_backup(&real_path) {
            Ok(b) => backup = b,
            Err(m) => return fail(format!("write_file: {m}")),
        }
    }

    let Ok(tmp) = mktemp_file(&format!("{real_path}.")) else {
        return fail(format!("write_file: cannot create temp file next to {real_path}"));
    };
    if std::fs::write(&tmp, content.as_bytes()).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return fail(format!("write_file: failed to write temp file {tmp}"));
    }
    if std::fs::rename(&tmp, &real_path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return fail(format!("write_file: atomic mv failed: {tmp} -> {real_path}"));
    }
    let bytes = content.len();
    let msg = if backup.is_empty() {
        format!("write_file: wrote {bytes} bytes to {real_path} (new file, no backup)\n")
    } else {
        format!("write_file: wrote {bytes} bytes to {real_path} (backup: {backup})\n")
    };
    ToolOutput { stdout: msg, rc: 0, stderr: err }
}

pub fn register() { reg("write_file", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/write_file.rs"]
mod tests;
