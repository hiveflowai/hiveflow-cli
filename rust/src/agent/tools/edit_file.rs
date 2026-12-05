//! Port de lib/agent/tools/edit_file.sh: reemplazo byte-exacto de un substring
//! (sin regex ni glob), dry_run con `diff -u`, backup y escritura atómica.
//!
//! Igual que bash: old_string/new_string pasan por `$(jq -re …)` (se pierden los
//! saltos de línea finales) y el archivo editado queda 0600 (sale de mktemp).
use super::util::*;
use super::{register as reg, ToolOutput};
use crate::agent::permissions;
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/edit_file.json")).unwrap() }

/// Ocurrencias no solapadas de `pat` en `hay` (`split($o) | length - 1` de jq).
pub fn count_occurrences(hay: &[u8], pat: &[u8]) -> usize {
    if pat.is_empty() { return 0; }
    let (mut i, mut n) = (0, 0);
    while i + pat.len() <= hay.len() {
        if &hay[i..i + pat.len()] == pat { n += 1; i += pat.len(); } else { i += 1; }
    }
    n
}

/// `split($o) | join($n)` byte a byte.
pub fn replace_all(hay: &[u8], pat: &[u8], rep: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if i + pat.len() <= hay.len() && &hay[i..i + pat.len()] == pat {
            out.extend_from_slice(rep);
            i += pat.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

/// tool_edit_file_handler: 0 ok, 1 error de archivo/match/permiso/backup, 2 input inválido.
pub fn handler(input: &Value) -> ToolOutput {
    let Some(path) = jq_re(input, "path") else { return ToolOutput::err(2, "edit_file: missing required field 'path'") };
    if path.is_empty() { return ToolOutput::err(2, "edit_file: field 'path' must be a non-empty string"); }
    let Some(old) = jq_re(input, "old_string") else { return ToolOutput::err(2, "edit_file: missing required field 'old_string'") };
    if old.is_empty() { return ToolOutput::err(2, "edit_file: field 'old_string' must be a non-empty string"); }
    let Some(new) = jq_re(input, "new_string") else { return ToolOutput::err(2, "edit_file: missing required field 'new_string'") };
    let replace_all_flag = jq_default(input, "replace_all", "false");
    let dry_run = jq_default(input, "dry_run", "false");

    if is_symlink(&path) { return ToolOutput::err(1, format!("edit_file: refusing to follow symlink: {path}")); }
    if !exists(&path) { return ToolOutput::err(1, format!("edit_file: file not found: {path}")); }
    if !is_file(&path) { return ToolOutput::err(1, format!("edit_file: not a regular file: {path}")); }
    if !readable(&path) { return ToolOutput::err(1, format!("edit_file: file not readable: {path}")); }

    let Some((parent, real_path)) = resolve_in_parent(&path) else {
        return ToolOutput::err(1, format!("edit_file: cannot resolve parent directory of: {path}"));
    };
    let pwd = real_pwd();
    if !inside(&real_path, &pwd) {
        return ToolOutput::err(1, format!("edit_file: path outside cwd is not allowed: {real_path} (cwd={pwd})"));
    }

    let Ok(content) = std::fs::read(&real_path) else { return ToolOutput::err(1, format!("edit_file: failed to analyze file: {real_path}")) };
    let n = count_occurrences(&content, old.as_bytes());
    if n == 0 { return ToolOutput::err(1, format!("edit_file: old_string not found in {real_path}")); }
    if replace_all_flag != "true" && n > 1 {
        return ToolOutput::err(1, format!("edit_file: old_string is not unique in {real_path} ({n} matches); pass replace_all=true to replace every occurrence"));
    }

    let Ok(tmp) = mktemp_file(&format!("{real_path}.")) else {
        return ToolOutput::err(1, format!("edit_file: cannot create temp file next to {real_path}"));
    };
    let updated = replace_all(&content, old.as_bytes(), new.as_bytes());
    if std::fs::write(&tmp, &updated).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return ToolOutput::err(1, format!("edit_file: jq replacement failed for {real_path}"));
    }

    if dry_run == "true" {
        // diff_out=$(diff -u real tmp); echo "$diff_out"
        let diff = std::process::Command::new("diff").arg("-u").arg(&real_path).arg(&tmp).output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let _ = std::fs::remove_file(&tmp);
        let mut out = format!("edit_file: dry_run, {n} occurrence(s) would be replaced in {real_path}\n");
        let d = strip_trailing_newlines(&diff);
        if !d.is_empty() { out.push_str(&d); out.push('\n'); }
        return ToolOutput::ok(out);
    }

    let mut err = String::new();
    if !permissions::confirm_to("edit_file", &real_path, permissions::coder_yes(), &mut err) {
        let _ = std::fs::remove_file(&tmp);
        err.push_str(&format!("edit_file: permission denied for {real_path}\n"));
        return ToolOutput { stdout: String::new(), rc: 1, stderr: err };
    }
    let fail = |m: String| { let _ = std::fs::remove_file(&tmp); let mut e = err.clone(); e.push_str(&m); e.push('\n'); ToolOutput { stdout: String::new(), rc: 1, stderr: e } };
    if !writable(&parent) { return fail(format!("edit_file: target directory not writable: {parent}")); }
    let backup = match make_backup(&real_path) { Ok(b) => b, Err(m) => return fail(format!("edit_file: {m}")) };
    if std::fs::rename(&tmp, &real_path).is_err() {
        return fail(format!("edit_file: atomic mv failed: {tmp} -> {real_path}"));
    }
    let bytes = std::fs::metadata(&real_path).map(|m| m.len()).unwrap_or(0);
    ToolOutput { stdout: format!("edit_file: replaced {n} occurrence(s) in {real_path} ({bytes} bytes, backup: {backup})\n"), rc: 0, stderr: err }
}

pub fn register() { reg("edit_file", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/edit_file.rs"]
mod tests;
