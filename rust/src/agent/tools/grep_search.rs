//! Port de lib/agent/tools/grep_search.sh. En bash envolvía `rg` (si estaba en
//! PATH) o `grep -r -n -H -I -E`; aquí la búsqueda es nativa y emula la
//! semántica de la herramienta que bash habría elegido (y la reporta igual en
//! `tool=`):
//!   - rg: respeta .gitignore/.ignore/.rgignore, incluye ocultos (--hidden),
//!     excluye .git/, `glob` estilo gitignore (soporta **), salta binarios, y con
//!     un solo archivo no antepone el nombre.
//!   - grep: sin ignores, `--include` contra el basename, salta binarios (-I),
//!     siempre antepone el nombre (-H).
//! Regex: crate `regex` (la de rg); para grep -E es la aproximación más cercana.
use super::util::*;
use super::{register as reg, ToolOutput};
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/grep_search.json")).unwrap() }

/// `_grep_search_pick_tool`: Some("rg"|"grep"), None si CODER_GREP_FORCE_TOOL es inválido.
pub fn pick_tool() -> Option<&'static str> {
    let forced = std::env::var("CODER_GREP_FORCE_TOOL").unwrap_or_default();
    match forced.as_str() {
        "rg" | "" => Some(if in_path("rg") { "rg" } else { "grep" }),
        "grep" => Some("grep"),
        _ => None,
    }
}

fn is_binary(data: &[u8]) -> bool { data.contains(&0) }

fn search_file(re: &regex::bytes::Regex, file: &std::path::Path, label: Option<&str>, out: &mut Vec<String>) {
    let Ok(data) = std::fs::read(file) else { return };
    if is_binary(&data) { return; }
    let mut body: &[u8] = &data;
    if body.last() == Some(&b'\n') { body = &body[..body.len() - 1]; }
    if data.is_empty() { return; }
    for (i, line) in body.split(|b| *b == b'\n').enumerate() {
        if re.is_match(line) {
            let l = String::from_utf8_lossy(line);
            match label {
                Some(p) => out.push(format!("{p}:{}:{l}", i + 1)),
                None => out.push(format!("{}:{l}", i + 1)),
            }
        }
    }
}

fn join(root: &str, p: &std::path::Path) -> String {
    let rel = p.strip_prefix(root).map(path_str).unwrap_or_else(|_| path_str(p));
    if rel.is_empty() { root.to_string() } else { format!("{}/{}", root.trim_end_matches('/'), rel) }
}

fn run_rg(re: &regex::bytes::Regex, target: &str, glob: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !is_dir(target) {
        search_file(re, std::path::Path::new(target), None, &mut out);
        return out;
    }
    let mut ob = ignore::overrides::OverrideBuilder::new(std::env::current_dir().unwrap_or_else(|_| target.into()));
    if !glob.is_empty() { let _ = ob.add(glob); }
    let _ = ob.add("!.git/");
    let mut wb = ignore::WalkBuilder::new(target);
    wb.hidden(false).follow_links(false).add_custom_ignore_filename(".rgignore")
        .sort_by_file_name(|a, b| a.cmp(b));
    if let Ok(o) = ob.build() { wb.overrides(o); }
    for e in wb.build().flatten() {
        if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            search_file(re, e.path(), Some(&join(target, e.path())), &mut out);
        }
    }
    out
}

fn run_grep(re: &regex::bytes::Regex, target: &str, glob: &str) -> Vec<String> {
    let mut out = Vec::new();
    let inc = |name: &str| glob.is_empty() || glob_match(glob, name);
    if !is_dir(target) {
        if inc(&basename(target)) { search_file(re, std::path::Path::new(target), Some(target), &mut out); }
        return out;
    }
    let mut it = walkdir::WalkDir::new(target).follow_links(false).sort_by_file_name().into_iter();
    while let Some(e) = it.next() {
        let Ok(e) = e else { continue };
        if e.depth() > 0 && e.file_type().is_dir() && e.file_name() == ".git" { it.skip_current_dir(); continue; }
        if !e.file_type().is_file() { continue; }
        if !inc(&e.file_name().to_string_lossy()) { continue; }
        search_file(re, e.path(), Some(&join(target, e.path())), &mut out);
    }
    out
}

pub fn handler(input: &Value) -> ToolOutput {
    let Some(pattern) = jq_re(input, "pattern") else { return ToolOutput::err(2, "grep_search: missing required field 'pattern'") };
    if pattern.is_empty() { return ToolOutput::err(2, "grep_search: field 'pattern' must be a non-empty string"); }
    let mut path = jq_default(input, "path", ".");
    if path.is_empty() { path = ".".into(); }
    let glob = jq_default(input, "glob", "");
    let ci = jq_default(input, "case_insensitive", "false");
    let fixed = jq_default(input, "fixed_strings", "false");
    let max = jq_default(input, "max_results", "100");
    if ci != "true" && ci != "false" { return ToolOutput::err(2, format!("grep_search: 'case_insensitive' must be boolean (got: {ci})")); }
    if fixed != "true" && fixed != "false" { return ToolOutput::err(2, format!("grep_search: 'fixed_strings' must be boolean (got: {fixed})")); }
    if !is_pos_int(&max) { return ToolOutput::err(2, format!("grep_search: 'max_results' must be a positive integer (got: {max})")); }
    let maxn = num(&max);
    if !(1..=1000).contains(&maxn) { return ToolOutput::err(2, format!("grep_search: 'max_results' out of range [1, 1000] (got: {max})")); }

    if is_symlink(&path) { return ToolOutput::err(1, format!("grep_search: refusing to follow symlink: {path}")); }
    if !exists(&path) { return ToolOutput::err(1, format!("grep_search: path not found: {path}")); }
    let real = if is_dir(&path) {
        match cd_pwd_p(&path) { Some(r) => r, None => return ToolOutput::err(1, format!("grep_search: cannot resolve directory: {path}")) }
    } else {
        match resolve_in_parent(&path) { Some((_, r)) => r, None => return ToolOutput::err(1, format!("grep_search: cannot resolve parent directory of: {path}")) }
    };
    let pwd = real_pwd();
    if !inside(&real, &pwd) { return ToolOutput::err(1, format!("grep_search: path outside cwd is not allowed: {real} (cwd={pwd})")); }

    let Some(tool) = pick_tool() else {
        return ToolOutput::err(2, format!("grep_search: invalid CODER_GREP_FORCE_TOOL (got: {})", std::env::var("CODER_GREP_FORCE_TOOL").unwrap_or_default()));
    };
    let src = if fixed == "true" { regex::escape(&pattern) } else { pattern.clone() };
    let re = regex::bytes::RegexBuilder::new(&src).case_insensitive(ci == "true").build();
    let Ok(re) = re else { return ToolOutput::err(1, format!("grep_search: {tool} failed with exit 2")) };

    let mut all = if tool == "rg" { run_rg(&re, &path, &glob) } else { run_grep(&re, &path, &glob) };
    let total = all.len();
    let truncated = total as u128 > maxn;
    if truncated { all.truncate(maxn as usize); }
    let mut out = format!("grep_search: tool={tool} pattern={pattern} path={path} matches={total} truncated={truncated}\n--- matches ---\n");
    if total == 0 { out.push_str("(no matches)\n"); } else { for l in all { out.push_str(&l); out.push('\n'); } }
    ToolOutput::ok(out)
}

pub fn register() { reg("grep_search", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/grep_search.rs"]
mod tests;
