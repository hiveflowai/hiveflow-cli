//! Port de lib/agent/tools/read_file.sh: lectura confinada al cwd en formato
//! `cat -n` (`%6d\t<línea>`), con offset/limit.
use super::util::*;
use super::{register as reg, ToolOutput};
use serde_json::Value;
use std::io::BufRead;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/read_file.json")).unwrap() }

/// tool_read_file_handler: 0 ok, 1 no existe/fuera del cwd/symlink/dir/ilegible, 2 input inválido.
pub fn handler(input: &Value) -> ToolOutput {
    let Some(path) = jq_re(input, "path") else { return ToolOutput::err(2, "read_file: missing required field 'path'") };
    if path.is_empty() { return ToolOutput::err(2, "read_file: field 'path' must be a non-empty string"); }
    let offset = jq_default(input, "offset", "1");
    let limit = jq_default(input, "limit", "2000");
    if !is_pos_int(&offset) { return ToolOutput::err(2, format!("read_file: 'offset' must be a positive integer (got: {offset})")); }
    if !is_pos_int(&limit) { return ToolOutput::err(2, format!("read_file: 'limit' must be a positive integer (got: {limit})")); }

    if is_symlink(&path) { return ToolOutput::err(1, format!("read_file: refusing to follow symlink: {path}")); }
    if !exists(&path) { return ToolOutput::err(1, format!("read_file: file not found: {path}")); }
    if is_dir(&path) { return ToolOutput::err(1, format!("read_file: path is a directory, not a file: {path}")); }
    if !is_file(&path) { return ToolOutput::err(1, format!("read_file: not a regular file: {path}")); }
    if !readable(&path) { return ToolOutput::err(1, format!("read_file: file not readable: {path}")); }

    let Some((_, real_path)) = resolve_in_parent(&path) else {
        return ToolOutput::err(1, format!("read_file: cannot resolve parent directory of: {path}"));
    };
    let pwd = real_pwd();
    if !inside(&real_path, &pwd) {
        return ToolOutput::err(1, format!("read_file: path outside cwd is not allowed: {real_path} (cwd={pwd})"));
    }

    // awk: NR >= off && NR < off+lim → printf "%6d\t%s\n"; sale al pasar el rango.
    let (off, lim) = (num(&offset), num(&limit));
    let Ok(f) = std::fs::File::open(&real_path) else { return ToolOutput::err(1, format!("read_file: file not readable: {path}")) };
    let mut r = std::io::BufReader::new(f);
    let mut out = Vec::new();
    let mut line = Vec::new();
    let mut nr: u128 = 0;
    loop {
        line.clear();
        match r.read_until(b'\n', &mut line) { Ok(0) | Err(_) => break, Ok(_) => {} }
        nr += 1;
        if nr >= off.saturating_add(lim) { break; }
        if nr >= off {
            if line.last() == Some(&b'\n') { line.pop(); }
            out.extend_from_slice(format!("{nr:>6}\t").as_bytes());
            out.extend_from_slice(&line);
            out.push(b'\n');
        }
    }
    ToolOutput::ok(String::from_utf8_lossy(&out).into_owned())
}

pub fn register() { reg("read_file", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/read_file.rs"]
mod tests;
