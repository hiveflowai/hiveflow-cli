//! Port de lib/agent/skills.sh — skills de prompt en Markdown con frontmatter.
//!
//! Dos carpetas, en orden (la del usuario gana en colisión de nombre):
//!   1. `$CODER_SKILLS_USER_DIR`    (default `$CONFIG_DIR/skills`; vacío → default, como `:=` en bash)
//!   2. `$CODER_SKILLS_BUILTIN_DIR` (default `<resource_root>/lib/skills/builtin`; definida y vacía → desactivada)
use std::path::{Path, PathBuf};

/// CODER_SKILLS_USER_DIR
pub fn user_dir() -> PathBuf {
    match std::env::var("CODER_SKILLS_USER_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => crate::agent::sessions::engine_config_dir().join("skills"),
    }
}

/// CODER_SKILLS_BUILTIN_DIR (None = desactivada).
pub fn builtin_dir() -> Option<PathBuf> {
    match std::env::var("CODER_SKILLS_BUILTIN_DIR") {
        Ok(d) if d.is_empty() => None,
        Ok(d) => Some(PathBuf::from(d)),
        Err(_) => Some(crate::resource_root().join("lib/skills/builtin")),
    }
}

/// skills_init
pub fn init() -> bool { std::fs::create_dir_all(user_dir()).is_ok() }

/// _skills_iter_files: *.md del nivel superior, usuario primero, cada carpeta en orden C.
pub fn iter_files() -> Vec<PathBuf> {
    let mut out = vec![];
    let dirs: Vec<PathBuf> = std::iter::once(Some(user_dir())).chain(std::iter::once(builtin_dir())).flatten().collect();
    for d in dirs {
        if !d.is_dir() { continue; }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut v: Vec<PathBuf> = rd.flatten()
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.ends_with(".md")).unwrap_or(false))
            .collect();
        v.sort_by(|a, b| a.as_os_str().as_encoded_bytes().cmp(b.as_os_str().as_encoded_bytes()));
        out.extend(v);
    }
    out
}

fn is_marker(line: &str) -> bool {
    line.strip_prefix("---").map(|r| r.chars().all(|c| c.is_whitespace())).unwrap_or(false)
}

fn read_lines(file: &Path) -> Option<Vec<String>> {
    let b = std::fs::read(file).ok()?;
    let s = String::from_utf8_lossy(&b);
    if s.is_empty() { return Some(vec![]); }
    let mut v: Vec<String> = s.split('\n').map(String::from).collect();
    if s.ends_with('\n') { v.pop(); }
    Some(v)
}

/// _skills_parse_frontmatter: pares (clave, valor) o None si no hay `---` de
/// apertura en la línea 1 y de cierre.
pub fn parse_frontmatter(file: &Path) -> Option<Vec<(String, String)>> {
    let lines = read_lines(file)?;
    if lines.is_empty() || !is_marker(&lines[0]) { return None; }
    let mut kv = vec![];
    for line in &lines[1..] {
        if is_marker(line) { return Some(kv); }
        if line.trim().is_empty() || line.trim_start().starts_with('#') { continue; }
        let Some(colon) = line.find(':') else { continue };
        if colon == 0 { continue; }
        let key = line[..colon].trim();
        let mut val = line[colon + 1..].trim();
        if val.len() >= 2 && ((val.starts_with('"') && val.ends_with('"')) || (val.starts_with('\'') && val.ends_with('\''))) {
            val = &val[1..val.len() - 1];
        }
        kv.push((key.to_string(), val.to_string()));
    }
    None
}

fn fm_get(fm: &[(String, String)], k: &str) -> String {
    fm.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// _skills_extract_body: líneas tras el `---` de cierre, cada una con `\n`.
pub fn extract_body(file: &Path) -> Option<String> {
    let lines = read_lines(file)?;
    let mut state = 0;
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        match state {
            0 => { if i == 0 && is_marker(l) { state = 1; } }
            1 => { if is_marker(l) { state = 2; } }
            _ => { out.push_str(l); out.push('\n'); }
        }
    }
    Some(out)
}

fn name_for(file: &Path, fm: &[(String, String)]) -> String {
    let n = fm_get(fm, "name");
    if !n.is_empty() { return n; }
    file.file_name().and_then(|s| s.to_str()).map(|s| s.strip_suffix(".md").unwrap_or(s).to_string()).unwrap_or_default()
}

/// _skills_resolve_name / skills_path
pub fn path(name: &str) -> Option<PathBuf> {
    if name.is_empty() { return None; }
    for f in iter_files() {
        let Some(fm) = parse_frontmatter(&f) else { continue };
        if name_for(&f, &fm) == name { return Some(f); }
    }
    None
}

/// skills_exists
pub fn exists(name: &str) -> bool { path(name).is_some() }

/// skills_describe
pub fn describe(name: &str) -> Option<String> {
    let p = path(name)?;
    Some(parse_frontmatter(&p).map(|fm| fm_get(&fm, "description")).unwrap_or_default())
}

/// skills_body
pub fn body(name: &str) -> Option<String> { extract_body(&path(name)?) }

/// skills_list → (nombre, descripción, ruta), deduplicado por nombre.
pub fn list() -> Vec<(String, String, PathBuf)> {
    let mut seen = String::new();
    let mut out = vec![];
    for f in iter_files() {
        let Some(fm) = parse_frontmatter(&f) else { continue };
        let name = name_for(&f, &fm);
        let desc = fm_get(&fm, "description");
        if format!(" {seen} ").contains(&format!(" {name} ")) { continue; }
        seen = format!("{seen} {name}");
        out.push((name, desc, f));
    }
    out
}

/// skills_render <name> [args…] → Err(1) skill inexistente, Err(2) nombre vacío.
pub fn render(name: &str, args: &[String]) -> Result<String, i32> {
    if name.is_empty() { return Err(2); }
    let args = args.join(" ");
    let body = body(name).ok_or(1)?;
    let body = body.trim_end_matches('\n');
    if body.contains("{{args}}") {
        Ok(format!("{}\n", body.replace("{{args}}", &args)))
    } else if !args.is_empty() {
        Ok(format!("{body}\n\n{args}\n"))
    } else {
        Ok(format!("{body}\n"))
    }
}

/// _skills_origin_for_path
pub fn origin_for_path(p: &Path) -> &'static str {
    // Path::starts_with compara por componentes: vale con `/` y con `\` (Windows).
    let u = user_dir();
    if !u.as_os_str().is_empty() && p != u.as_path() && p.starts_with(&u) { return "user"; }
    if let Some(b) = builtin_dir() {
        if p != b.as_path() && p.starts_with(&b) { return "builtin"; }
    }
    "?"
}

fn usage_text() -> String {
    let mut s = crate::core::i18n::t("Usage: coder skills <subcommand> [args]", "Uso: coder skills <subcommand> [args]");
    s.push('\n');
    s.push_str(r#"
Subcommands:
  list                                List installed skills (user + built-in).
  show <name>                         Print the skill metadata + body to stdout.
  install <path> [--force]            Install a .md skill file into the user dir.
  remove <name>                       Remove a user-installed skill.

Examples:
  coder skills list
  coder skills show analyze
  coder skills install ./my-skill.md
  coder skills install ./my-skill.md --force
  coder skills remove my-skill
"#);
    s
}

/// skills_cli (/skills …). 0 ok, 1 error interno, 2 uso.
pub fn cli(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = if args.is_empty() { &args[..] } else { &args[1..] };
    let usage_err = || eprint!("{}", usage_text());
    match sub {
        "list" => {
            if !rest.is_empty() { eprintln!("skills list: unexpected arguments"); usage_err(); return 2; }
            let rows = list();
            if rows.is_empty() { println!("(no skills installed)"); return 0; }
            println!("{:<24} {:<8} {}", "NAME", "ORIGIN", "DESCRIPTION");
            for (n, d, p) in rows {
                println!("{:<24} {:<8} {}", n, origin_for_path(&p), d);
            }
            0
        }
        "show" => {
            if rest.len() != 1 { eprintln!("skills show: expected <name>"); usage_err(); return 2; }
            let target = &rest[0];
            let Some(p) = path(target) else { eprintln!("skills: '{target}' not found"); return 1 };
            println!("name: {target}");
            println!("origin: {}", origin_for_path(&p));
            println!("description: {}", describe(target).unwrap_or_default());
            println!("path: {}", p.display());
            println!("---");
            print!("{}", extract_body(&p).unwrap_or_default());
            0
        }
        "install" => {
            let (mut force, mut src) = (false, String::new());
            for a in rest {
                match a.as_str() {
                    "--force" | "-f" => force = true,
                    x if x.starts_with('-') => { eprintln!("skills install: unknown flag '{x}'"); usage_err(); return 2; }
                    x => {
                        if !src.is_empty() { eprintln!("skills install: only one source file allowed"); usage_err(); return 2; }
                        src = x.to_string();
                    }
                }
            }
            if src.is_empty() { eprintln!("skills install: expected <path>"); usage_err(); return 2; }
            let sp = Path::new(&src);
            if !sp.is_file() { eprintln!("skills install: file not found: {src}"); return 1; }
            let Some(fm) = parse_frontmatter(sp) else {
                eprintln!("skills install: '{src}' has no valid frontmatter (need leading and closing ---)");
                return 1;
            };
            let mut name = fm_get(&fm, "name");
            if name.is_empty() {
                let b = sp.file_name().and_then(|s| s.to_str()).unwrap_or("");
                name = b.strip_suffix(".md").unwrap_or(b).to_string();
            }
            if name.is_empty() { eprintln!("skills install: resolved name is empty"); return 1; }
            if name.contains('/') || name.chars().any(char::is_whitespace) {
                eprintln!("skills install: invalid name '{name}' (no slashes or whitespace)");
                return 1;
            }
            if !init() { eprintln!("skills install: cannot create user dir: {}", user_dir().display()); return 1; }
            let dest = user_dir().join(format!("{name}.md"));
            if dest.exists() && !force {
                eprintln!("skills install: '{}' already exists (use --force to overwrite)", dest.display());
                return 1;
            }
            if std::fs::copy(sp, &dest).is_err() {
                eprintln!("skills install: copy failed: {src} -> {}", dest.display());
                return 1;
            }
            println!("installed: {name} -> {}", dest.display());
            0
        }
        "remove" => {
            if rest.len() != 1 { eprintln!("skills remove: expected <name>"); usage_err(); return 2; }
            let target = &rest[0];
            let Some(p) = path(target) else { eprintln!("skills: '{target}' not found"); return 1 };
            if origin_for_path(&p) != "user" {
                eprintln!("skills remove: '{target}' is a built-in skill and cannot be removed");
                eprintln!("  hint: install a user skill with the same name to override it");
                return 1;
            }
            if std::fs::remove_file(&p).is_err() { eprintln!("skills remove: failed to delete {}", p.display()); return 1; }
            println!("removed: {target} ({})", p.display());
            0
        }
        "-h" | "--help" | "help" => { print!("{}", usage_text()); 0 }
        "" => { usage_err(); 2 }
        other => { eprintln!("skills: unknown subcommand '{other}'"); usage_err(); 2 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool_calling::test_env_lock;

    struct Env { _td: tempfile::TempDir, user: PathBuf, builtin: PathBuf }
    fn env() -> Env {
        let td = tempfile::tempdir().unwrap();
        let user = td.path().join("user");
        let builtin = td.path().join("builtin");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&builtin).unwrap();
        std::env::set_var("CODER_SKILLS_USER_DIR", &user);
        std::env::set_var("CODER_SKILLS_BUILTIN_DIR", &builtin);
        Env { _td: td, user, builtin }
    }
    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    // tests/test_skills.sh — frontmatter, body, render, list, dedup
    #[test]
    fn frontmatter_and_render() {
        let _g = test_env_lock();
        let e = env();
        std::fs::write(e.builtin.join("alpha.md"), "---\nname: alpha\ndescription: \"Alpha skill\"\n# comment\n\nextra: 'q'\n---\nBody {{args}} & more\nline2\n").unwrap();
        std::fs::write(e.builtin.join("beta.md"), "---\ndescription: no name\n---\nBeta body\n").unwrap();
        std::fs::write(e.builtin.join("nofm.md"), "no frontmatter\n").unwrap();
        std::fs::write(e.builtin.join("unclosed.md"), "---\nname: x\n").unwrap();
        std::fs::write(e.user.join("alpha.md"), "---\nname: alpha\ndescription: user alpha\n---\nUser body\n").unwrap();
        let fm = parse_frontmatter(&e.builtin.join("alpha.md")).unwrap();
        assert_eq!(fm_get(&fm, "description"), "Alpha skill");
        assert_eq!(fm_get(&fm, "extra"), "q");
        assert!(parse_frontmatter(&e.builtin.join("nofm.md")).is_none());
        assert!(parse_frontmatter(&e.builtin.join("unclosed.md")).is_none());
        let l = list();
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["alpha", "beta"]);
        assert_eq!(l[0].1, "user alpha", "user gana");
        assert_eq!(origin_for_path(&l[0].2), "user");
        assert_eq!(origin_for_path(&l[1].2), "builtin");
        assert_eq!(describe("beta").unwrap(), "no name");
        assert_eq!(body("beta").unwrap(), "Beta body\n");
        assert_eq!(render("beta", &s(&["a", "b"])).unwrap(), "Beta body\n\na b\n");
        assert_eq!(render("beta", &[]).unwrap(), "Beta body\n");
        std::fs::remove_file(e.user.join("alpha.md")).unwrap();
        assert_eq!(render("alpha", &s(&["x&y"])).unwrap(), "Body x&y & more\nline2\n");
        assert_eq!(render("zzz", &[]), Err(1));
        assert_eq!(render("", &[]), Err(2));
        assert!(!exists("nofm"));
        // builtin desactivada con var vacía
        std::env::set_var("CODER_SKILLS_BUILTIN_DIR", "");
        assert!(list().is_empty());
        std::env::remove_var("CODER_SKILLS_BUILTIN_DIR");
        std::env::remove_var("CODER_SKILLS_USER_DIR");
    }

    // tests/test_skills_builtin.sh — los builtin del repo parsean y tienen descripción
    #[test]
    fn builtins_parse() {
        let _g = test_env_lock();
        let td = tempfile::tempdir().unwrap();
        std::env::set_var("CODER_SKILLS_USER_DIR", td.path());
        std::env::set_var("CODER_SKILLS_BUILTIN_DIR", Path::new(env!("CARGO_MANIFEST_DIR")).join("../lib/skills/builtin"));
        let l = list();
        assert!(l.len() >= 13, "{}", l.len());
        for n in ["analyze", "refactor", "review", "security", "performance", "test", "docs", "think", "files", "focus", "summary", "fix", "carrusel"] {
            let row = l.iter().find(|r| r.0 == n).unwrap_or_else(|| panic!("falta {n}"));
            assert!(!row.1.is_empty());
            assert!(!body(n).unwrap().trim().is_empty());
        }
        std::env::remove_var("CODER_SKILLS_USER_DIR");
        std::env::remove_var("CODER_SKILLS_BUILTIN_DIR");
    }

    // tests/test_skills_cli.sh — códigos de salida
    #[test]
    fn cli_codes() {
        let _g = test_env_lock();
        let e = env();
        std::fs::write(e.builtin.join("bi.md"), "---\nname: bi\ndescription: d\n---\nB\n").unwrap();
        let src = e.user.parent().unwrap().join("my-skill.md");
        std::fs::write(&src, "---\nname: mine\ndescription: m\n---\nM\n").unwrap();
        std::fs::remove_dir_all(&e.user).unwrap();
        assert_eq!(cli(&[]), 2);
        assert_eq!(cli(&s(&["help"])), 0);
        assert_eq!(cli(&s(&["nope"])), 2);
        assert_eq!(cli(&s(&["list", "x"])), 2);
        assert_eq!(cli(&s(&["list"])), 0);
        assert_eq!(cli(&s(&["show"])), 2);
        assert_eq!(cli(&s(&["show", "zz"])), 1);
        assert_eq!(cli(&s(&["show", "bi"])), 0);
        assert_eq!(cli(&s(&["install"])), 2);
        assert_eq!(cli(&s(&["install", "--bad"])), 2);
        assert_eq!(cli(&s(&["install", "a", "b"])), 2);
        assert_eq!(cli(&s(&["install", "/nonexistent.md"])), 1);
        let p = src.to_string_lossy().to_string();
        assert_eq!(cli(&s(&["install", &p])), 0);
        assert!(e.user.join("mine.md").is_file());
        assert_eq!(cli(&s(&["install", &p])), 1);
        assert_eq!(cli(&s(&["install", &p, "--force"])), 0);
        assert_eq!(cli(&s(&["remove", "bi"])), 1);
        assert_eq!(cli(&s(&["remove", "mine"])), 0);
        assert_eq!(cli(&s(&["remove", "mine"])), 1);
        std::env::remove_var("CODER_SKILLS_USER_DIR");
        std::env::remove_var("CODER_SKILLS_BUILTIN_DIR");
    }
}
