//! Port de lib/agent/tools/glob_files.sh. En bash era
//! `find "$path" -name .git -prune -o \( -name|-path <pat> \) [-type f|d] -print | LC_ALL=C sort`;
//! aquí el recorrido es nativo con la misma semántica: patrón sin '/' contra el
//! basename (fnmatch, `*` no respeta '/' ni el punto inicial), con '/' contra la
//! ruta completa (`*<pat>`), `**` aplanado a `*`, `.git` podado, sin seguir
//! symlinks, el punto de partida también se evalúa, orden por bytes.
use super::util::*;
use super::{register as reg, ToolOutput};
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/glob_files.json")).unwrap() }

/// `find <root> -name .git -prune -o ( <match> ) <type> -print`
fn find(root: &str, pat: &str, by_path: bool, ci: bool, ty: &str) -> Vec<String> {
    let full_pat = if by_path { format!("*{pat}") } else { pat.to_string() };
    let m = |s: &str| if ci { glob_match_ci(&full_pat, s) } else { glob_match(&full_pat, s) };
    let mut out = Vec::new();
    let mut it = walkdir::WalkDir::new(root).follow_links(false).into_iter();
    while let Some(e) = it.next() {
        let Ok(e) = e else { continue };
        let name = if e.depth() == 0 { basename(root) } else { e.file_name().to_string_lossy().into_owned() };
        if name == ".git" {
            if e.file_type().is_dir() { it.skip_current_dir(); }
            continue;
        }
        let shown = if e.depth() == 0 {
            root.to_string()
        } else {
            let rel = e.path().strip_prefix(root).map(path_str).unwrap_or_default();
            format!("{}/{}", root.trim_end_matches('/'), rel)
        };
        let subject = if by_path { &shown } else { &name };
        if !m(subject) { continue; }
        let ft = e.file_type();
        let ok = match ty { "file" => ft.is_file(), "dir" => ft.is_dir(), _ => true };
        if ok { out.push(shown); }
    }
    out.sort();
    out
}

pub fn handler(input: &Value) -> ToolOutput {
    let Some(pattern) = jq_re(input, "pattern") else { return ToolOutput::err(2, "glob_files: missing required field 'pattern'") };
    if pattern.is_empty() { return ToolOutput::err(2, "glob_files: field 'pattern' must be a non-empty string"); }
    let mut path = jq_default(input, "path", ".");
    if path.is_empty() { path = ".".into(); }
    let ci = jq_default(input, "case_insensitive", "false");
    let ty = jq_default(input, "type", "file");
    let max = jq_default(input, "max_results", "100");
    if ci != "true" && ci != "false" { return ToolOutput::err(2, format!("glob_files: 'case_insensitive' must be boolean (got: {ci})")); }
    if !matches!(ty.as_str(), "file" | "dir" | "any") { return ToolOutput::err(2, format!("glob_files: 'type' must be one of file|dir|any (got: {ty})")); }
    if !is_pos_int(&max) { return ToolOutput::err(2, format!("glob_files: 'max_results' must be a positive integer (got: {max})")); }
    let maxn = num(&max);
    if !(1..=1000).contains(&maxn) { return ToolOutput::err(2, format!("glob_files: 'max_results' out of range [1, 1000] (got: {max})")); }

    if is_symlink(&path) { return ToolOutput::err(1, format!("glob_files: refusing to follow symlink: {path}")); }
    if !exists(&path) { return ToolOutput::err(1, format!("glob_files: path not found: {path}")); }
    if !is_dir(&path) { return ToolOutput::err(1, format!("glob_files: path is not a directory: {path}")); }
    let Some(real) = cd_pwd_p(&path) else { return ToolOutput::err(1, format!("glob_files: cannot resolve directory: {path}")) };
    let pwd = real_pwd();
    if !inside(&real, &pwd) { return ToolOutput::err(1, format!("glob_files: path outside cwd is not allowed: {real} (cwd={pwd})")); }

    let pat = pattern.replace("**", "*");
    let mut all = find(&path, &pat, pat.contains('/'), ci == "true", &ty);
    if path == "." {
        for l in all.iter_mut() { if let Some(s) = l.strip_prefix("./") { *l = s.to_string(); } }
    }
    let total = all.len();
    let truncated = total as u128 > maxn;
    if truncated { all.truncate(maxn as usize); }
    let mut out = format!("glob_files: pattern={pattern} path={path} type={ty} matches={total} truncated={truncated}\n--- files ---\n");
    if total == 0 { out.push_str("(no matches)\n"); } else { for l in all { out.push_str(&l); out.push('\n'); } }
    ToolOutput::ok(out)
}

pub fn register() { reg("glob_files", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/glob_files.rs"]
mod tests;
