//! Permisos de las corridas sin terminal (workers, /tickets, loop, eval).
//!
//! Sin terminal nadie puede contestar un aviso de permiso. En vez de apagar los
//! avisos (`--dangerously-skip-permissions`, `--yes`), el agente corre con una
//! LISTA CERRADA de lo que puede hacer solo; lo demás se niega.
//!
//! - Modo `list` (por defecto): leer, buscar y editar dentro de la carpeta de
//!   trabajo, más los comandos exactos que el usuario apruebe.
//! - Modo `auto`: todo, sin preguntar. Solo si el usuario lo eligió en su
//!   terminal (`/mode auto` para /tickets, `/worker auto <n> on` por worker).
//!
//! Cada worker guarda su lista en `.workers.<n>.permissions`:
//!   { "allow": [...], "approved_at": "...", "auto": false }
//! La lista se aprueba UNA vez, en la terminal (`/worker allow <n>`); sin
//! aprobación el worker no toma cards.
use crate::core::i18n::t;
use crate::core::{config, tickets, ui};
use serde_json::{json, Value};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::Command;

/// Lo que un agente sin terminal puede hacer siempre: leer, buscar y editar
/// archivos dentro de su carpeta de trabajo. Sin shell ni red.
pub const BASE_RULES: &[&str] = &["Read", "Grep", "Glob", "Edit", "Write"];

/// Herramientas de Claude Code que pueden ir sin especificador.
const BARE_OK: &[&str] = &["Read", "Grep", "Glob", "Edit", "Write", "NotebookEdit", "TodoWrite"];

/// Programas que pueden correr otros programas (intérpretes, envoltorios,
/// red, shells): nunca con comodín.
const STRICT: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "csh", "tcsh", "pwsh", "powershell", "cmd",
    "python", "python2", "python3", "node", "deno", "bun", "ruby", "perl", "php", "lua", "java", "osascript", "tclsh", "expect",
    "npx", "pnpx", "bunx", "uvx", "pipx",
    "make", "just", "rake", "env", "xargs", "sudo", "doas", "su", "eval", "exec", "command", "builtin", "source", ".",
    "nohup", "timeout", "watch", "time", "nice", "ionice", "setsid", "script",
    "curl", "wget", "ssh", "scp", "sftp", "rsync", "nc", "ncat", "netcat", "telnet", "ftp", "socat",
    "docker", "podman", "kubectl", "find", "awk", "gawk", "sed", "open", "xdg-open", "crontab", "launchctl", "systemctl",
];

/// Programas que aceptan comodín solo después de un subcomando concreto
/// (`Bash(git log:*)`, `Bash(npm test:*)`).
const SUBCMD: &[&str] = &["git", "gh", "npm", "pnpm", "yarn", "pip", "pip3", "uv", "poetry", "cargo", "go", "gradle", "mvn", "dotnet"];

/// Subcomandos que corren código arbitrario, cambian configuración o mandan
/// cosas fuera: con comodín, no.
const RISKY_SUB: &[&str] = &[
    "run", "run-script", "exec", "x", "dlx", "create", "init", "start", "publish", "login",
    "-c", "config", "alias", "submodule", "filter-branch", "bisect", "rebase", "push", "remote", "credential",
    "api", "extension", "workflow", "secret", "auth",
    "install", "add", "i", "get", "tool",
];

/// Caracteres que encadenan o redirigen comandos.
const META: &[&str] = &[";", "&", "|", "`", "$(", ">", "<", "\n", "\r"];

/// Valida una regla de permiso con el formato de Claude Code (`Read`,
/// `Bash(npm test)`, `Bash(git log:*)`, `WebFetch(domain:example.com)`).
pub fn validate_rule(rule: &str) -> Result<(), String> {
    let r = rule.trim();
    if r.is_empty() { return Err(t("empty rule", "regla vacía")); }
    let Some(open) = r.find('(') else {
        if BARE_OK.contains(&r) { return Ok(()); }
        if r == "Bash" { return Err(t("plain 'Bash' allows any command: name exact commands, e.g. Bash(npm test)", "'Bash' a secas permite cualquier comando: nombra comandos exactos, p. ej. Bash(npm test)")); }
        return Err(crate::tr!("'{}' is not allowed without a specifier", "'{}' no se permite sin especificar a qué"; r));
    };
    if !r.ends_with(')') { return Err(crate::tr!("malformed rule: {}", "regla mal formada: {}"; r)); }
    let name = &r[..open];
    let inner = r[open + 1..r.len() - 1].trim();
    if inner.is_empty() { return Err(crate::tr!("malformed rule: {}", "regla mal formada: {}"; r)); }
    match name {
        "Read" | "Grep" | "Glob" | "Edit" | "Write" | "NotebookEdit" => Ok(()),
        "WebFetch" => {
            let d = inner.strip_prefix("domain:").unwrap_or("");
            if d.is_empty() || d.contains('*') || d.contains('/') {
                return Err(t("WebFetch needs one exact domain: WebFetch(domain:example.com)", "WebFetch necesita un dominio exacto: WebFetch(domain:example.com)"));
            }
            Ok(())
        }
        "Bash" => validate_bash(inner),
        _ => Err(crate::tr!("'{}' is not allowed in an unattended list", "'{}' no se permite en una lista desatendida"; name)),
    }
}

fn validate_bash(inner: &str) -> Result<(), String> {
    if let Some(m) = META.iter().find(|m| inner.contains(**m)) {
        return Err(crate::tr!("'{}' chains or redirects commands: add each command on its own", "'{}' encadena o redirige comandos: agrega cada comando por separado"; m));
    }
    let (core, wildcard) = if let Some(c) = inner.strip_suffix(":*") { (c.trim(), true) }
        else if let Some(c) = inner.strip_suffix(" *") { (c.trim(), true) }
        else if let Some(c) = inner.strip_suffix('*') { (c.trim(), true) }
        else { (inner, false) };
    if core.is_empty() { return Err(t("plain 'Bash(*)' allows any command", "'Bash(*)' permite cualquier comando")); }
    if core.contains('*') || core.contains('?') { return Err(t("only a trailing ':*' wildcard is allowed", "solo se permite el comodín ':*' al final")); }
    if !wildcard { return Ok(()); }
    let words: Vec<&str> = core.split_whitespace().collect();
    let prog = words[0].rsplit('/').next().unwrap_or(words[0]);
    if STRICT.contains(&prog) {
        return Err(crate::tr!("'{}' can run other programs: no wildcard, name the exact command", "'{}' puede correr otros programas: sin comodín, nombra el comando exacto"; prog));
    }
    if SUBCMD.contains(&prog) {
        let Some(sub) = words.get(1) else {
            return Err(crate::tr!("'{}' with a wildcard needs a concrete subcommand, e.g. Bash({} test:*)", "'{}' con comodín necesita un subcomando concreto, p. ej. Bash({} test:*)"; prog, prog));
        };
        if RISKY_SUB.contains(sub) {
            return Err(crate::tr!("'{} {}' with a wildcard can run code or send things out: name the exact command", "'{} {}' con comodín puede correr código o mandar cosas fuera: nombra el comando exacto"; prog, sub));
        }
    }
    Ok(())
}

/// Acepta `npm test` como atajo de `Bash(npm test)`.
pub fn normalize_rule(input: &str) -> String {
    let s = input.trim();
    if s.is_empty() || s.contains('(') || BARE_OK.contains(&s) || s == "Bash" { s.to_string() } else { format!("Bash({s})") }
}

/// Modo de las corridas sin terminal de /tickets, loop y eval: `auto` solo si el
/// usuario lo eligió con `/mode auto`; si no, la lista base.
pub fn run_mode() -> &'static str { if config::active_mode() == "auto" { "auto" } else { "list" } }

/// Argumentos de Claude Code para una lista (`--allowedTools r1 r2 …`).
pub fn claude_args(rules: &[String]) -> Vec<String> {
    let mut v = vec!["--allowedTools".to_string()];
    v.extend(rules.iter().cloned());
    v
}

// ── Workers ───────────────────────────────────────────────────

pub struct WorkerPerms {
    pub allow: Vec<String>,
    pub approved: bool,
    pub auto: bool,
}

fn perms_obj(name: &str) -> Value {
    config::load().get("workers").and_then(|w| w.get(name)).and_then(|w| w.get("permissions")).cloned().unwrap_or(Value::Null)
}

/// Permisos guardados de un worker. Una regla que ya no valida se descarta.
pub fn worker_perms(name: &str) -> WorkerPerms {
    let p = perms_obj(name);
    let allow: Vec<String> = match p.get("allow") {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).map(str::to_string).filter(|r| validate_rule(r).is_ok()).collect(),
        _ => vec![],
    };
    let approved = p.get("approved_at").and_then(|x| x.as_str()).map(|s| !s.is_empty()).unwrap_or(false) && !allow.is_empty();
    let auto = p.get("auto") == Some(&Value::Bool(true));
    WorkerPerms { allow, approved, auto }
}

fn save_perms(name: &str, allow: &[String], approved_at: &str, auto: bool) {
    config::set_value(&format!(".workers[\"{name}\"][\"permissions\"]"), json!({"allow": allow, "approved_at": approved_at, "auto": auto}));
}

fn yes(ans: &str) -> bool { ans.starts_with(['S', 's', 'Y', 'y']) }

fn rule_desc(r: &str) -> String {
    match r {
        "Read" => t("read files", "leer archivos"),
        "Grep" | "Glob" => t("search files", "buscar archivos"),
        "Edit" | "Write" => t("edit and create files inside the working folder", "editar y crear archivos dentro de la carpeta de trabajo"),
        _ => String::new(),
    }
}

/// `/worker allow <n>`: muestra la lista, deja agregar comandos exactos y la
/// guarda solo si el usuario la aprueba. Necesita terminal.
pub fn approve_worker(name: &str, engine: &str) -> i32 {
    if !std::io::stdin().is_terminal() {
        ui::err(&crate::tr!("Approving a worker's permissions needs a terminal: run 'hiveflow worker allow {}' on this machine.", "Aprobar los permisos de un worker necesita una terminal: corre 'hiveflow worker allow {}' en esta máquina."; name));
        return 1;
    }
    let cur = worker_perms(name);
    let mut allow: Vec<String> = if cur.allow.is_empty() { BASE_RULES.iter().map(|s| s.to_string()).collect() } else { cur.allow.clone() };
    println!();
    println!("  {}{}{}", ui::BOLD, crate::tr!("Permissions of worker '{}' — the only things it may do without asking you", "Permisos del worker '{}' — lo único que podrá hacer sin preguntarte"; name), ui::RESET);
    ui::dim(&t("Anything else is denied. It never gets a plain shell or network access.", "Todo lo demás se niega. Nunca tiene shell libre ni red."));
    loop {
        for r in &allow {
            let d = rule_desc(r);
            println!("    • {r}{}", if d.is_empty() { String::new() } else { format!("  {}— {d}{}", ui::DIM, ui::RESET) });
        }
        let add = tickets::read_p(&format!("  {}", t("Add an exact command it may run (e.g. npm test, git status) or Enter to finish: ", "Agrega un comando exacto que pueda correr (p. ej. npm test, git status) o Enter para terminar: "))).unwrap_or_default();
        if add.trim().is_empty() { break; }
        let rule = normalize_rule(&add);
        match validate_rule(&rule) {
            Err(e) => ui::err(&e),
            Ok(()) => {
                if engine == "native" && rule.starts_with("Bash(") && rule.ends_with("*)") {
                    ui::warn(&t("The native engine only uses exact commands: this wildcard rule applies only with engine=claude.", "El motor nativo solo usa comandos exactos: esta regla con comodín solo aplica con motor claude."));
                }
                if !allow.contains(&rule) { allow.push(rule); }
            }
        }
    }
    let ans = tickets::read_p(&format!("  {}", crate::tr!("Approve this list for worker '{}'? [y/N]: ", "¿Apruebas esta lista para el worker '{}'? [s/N]: "; name))).unwrap_or_default();
    if !yes(&ans) {
        ui::warn(&crate::tr!("Not approved: the worker won't take cards until you run /worker allow {}.", "Sin aprobar: el worker no tomará cards hasta que corras /worker allow {}."; name));
        return 1;
    }
    save_perms(name, &allow, &chrono::Utc::now().to_rfc3339(), cur.auto);
    ui::ok(&crate::tr!("Permissions approved for '{}'. Change them any time: /worker allow {}", "Permisos aprobados para '{}'. Cámbialos cuando quieras: /worker allow {}"; name, name));
    0
}

/// `/worker auto <n> on|off`: modo sin avisos para un worker. Encenderlo exige
/// terminal y escribir el nombre del worker.
pub fn set_worker_auto(name: &str, on: bool) -> i32 {
    let cur = worker_perms(name);
    let approved_at = perms_obj(name).get("approved_at").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if !on {
        save_perms(name, &cur.allow, &approved_at, false);
        ui::ok(&crate::tr!("Worker '{}' back to its approved list.", "El worker '{}' vuelve a su lista aprobada."; name));
        return 0;
    }
    if !std::io::stdin().is_terminal() {
        ui::err(&t("Turning auto on needs a terminal: only you can decide it, on this machine.", "Encender auto necesita una terminal: solo tú lo decides, en esta máquina."));
        return 1;
    }
    println!();
    ui::warn(&crate::tr!("AUTO for '{}': the agent will run ANY command and edit ANY file this user can, with no prompts, every time a card arrives.", "AUTO para '{}': el agente correrá CUALQUIER comando y editará CUALQUIER archivo que este usuario pueda, sin preguntar, cada vez que llegue una card."; name));
    ui::dim(&t("A card is untrusted content: whoever can write on that board can steer the agent. Prefer /worker allow.", "Una card es contenido no confiable: quien pueda escribir en ese tablero puede dirigir al agente. Mejor /worker allow."));
    let ans = tickets::read_p(&format!("  {}", crate::tr!("Type the worker name ('{}') to confirm: ", "Escribe el nombre del worker ('{}') para confirmar: "; name))).unwrap_or_default();
    if ans.trim() != name {
        ui::warn(&t("Cancelled.", "Cancelado."));
        return 1;
    }
    save_perms(name, &cur.allow, &approved_at, true);
    ui::ok(&crate::tr!("Worker '{}' in auto mode. Undo: /worker auto {} off", "Worker '{}' en modo auto. Para quitarlo: /worker auto {} off"; name, name));
    0
}

/// Línea para `/worker show`.
pub fn describe(name: &str) -> String {
    let p = worker_perms(name);
    if p.auto { return t("AUTO — no prompts (chosen by you)", "AUTO — sin avisos (elegido por ti)"); }
    if !p.approved { return crate::tr!("not approved — run /worker allow {}", "sin aprobar — corre /worker allow {}"; name); }
    p.allow.join(", ")
}

// ── Motor nativo ──────────────────────────────────────────────

/// Entradas del allowlist del agente nativo para una lista. Edit/Write ya se
/// limitan a la carpeta de trabajo dentro de las tools; Bash solo con
/// comandos exactos (un comodín aquí también casaría `cmd; otro`).
pub fn native_entries(rules: &[String]) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for r in rules {
        match r.as_str() {
            "Edit" | "Write" => {
                v.push(("edit_file".to_string(), "*".to_string()));
                v.push(("write_file".to_string(), "*".to_string()));
            }
            _ => {
                if let Some(inner) = r.strip_prefix("Bash(").and_then(|x| x.strip_suffix(')')) {
                    if !inner.ends_with('*') { v.push(("bash_exec".to_string(), inner.trim().to_string())); }
                } else if let Some(d) = r.strip_prefix("WebFetch(domain:").and_then(|x| x.strip_suffix(')')) {
                    v.push(("web_fetch".to_string(), format!("https://{d}/*")));
                    v.push(("web_fetch".to_string(), format!("https://{d}")));
                }
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Escribe el archivo de permisos de una corrida nativa (allowlist de la lista
/// + denylist del usuario) y devuelve su ruta.
pub fn native_perm_file(rules: &[String], tag: &str) -> Option<PathBuf> {
    let user = std::fs::read_to_string(crate::agent::permissions::config_path()).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
    let deny = user.get("denylist").cloned().filter(|d| d.is_array()).unwrap_or(json!([]));
    let allow: Vec<Value> = native_entries(rules).into_iter().map(|(tool, pattern)| json!({"tool": tool, "pattern": pattern})).collect();
    let dir = config::dir().join("unattended");
    std::fs::create_dir_all(&dir).ok()?;
    let safe: String = tag.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let path = dir.join(format!("permissions-{safe}.json"));
    let body = serde_json::to_string_pretty(&json!({"version": 1, "allowlist": allow, "denylist": deny})).ok()? + "\n";
    std::fs::write(&path, body).ok()?;
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)); }
    Some(path)
}

/// Prepara `hiveflow agent` para correr sin terminal: `auto` → `--yes`;
/// si no, solo lo que permite `rules` (sin terminal, lo demás se niega).
/// Va ANTES del prompt en los argumentos.
pub fn apply_native(cmd: &mut Command, mode: &str, rules: &[String], tag: &str) {
    if mode == "auto" {
        cmd.arg("--yes");
        cmd.env("CODER_YES", "1");
        return;
    }
    cmd.env("CODER_YES", "0");
    cmd.env("HIVEFLOW_UNATTENDED", "list");
    if let Some(f) = native_perm_file(rules, tag) { cmd.env("PERMISSIONS_CONFIG", f); }
}

/// La lista base como `Vec<String>`; vacía para `safe` (solo lectura).
pub fn base_rules(mode: &str) -> Vec<String> {
    if mode == "safe" { vec![] } else { BASE_RULES.iter().map(|s| s.to_string()).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_allowed() {
        for r in ["Read", "Edit", "Write", "Grep", "Glob", "Bash(npm test)", "Bash(git status)", "Bash(git log:*)", "Bash(npm test:*)",
                  "Bash(cargo test:*)", "Bash(python3 -m pytest)", "Bash(git push)", "WebFetch(domain:docs.hiveflow.ai)", "Edit(src/**)"] {
            assert!(validate_rule(r).is_ok(), "{r}: {:?}", validate_rule(r));
        }
    }

    #[test]
    fn rules_denied() {
        for r in ["Bash", "Bash(*)", "Bash(:*)", "Bash(git:*)", "Bash(npm:*)", "Bash(npx:*)", "Bash(npx jest:*)", "Bash(python:*)",
                  "Bash(python3 -m:*)", "Bash(node *)", "Bash(curl:*)", "Bash(make:*)", "Bash(npm run:*)", "Bash(git push:*)",
                  "Bash(git -c:*)", "Bash(npm test && rm -rf ~)", "Bash(ls | sh)", "Bash(echo $(id))", "Bash(git l*g)",
                  "WebFetch", "WebFetch(domain:*)", "WebSearch", "mcp__hiveflow__run_flow", "Task", ""] {
            assert!(validate_rule(r).is_err(), "{r} debía rechazarse");
        }
    }

    #[test]
    fn normalize() {
        assert_eq!(normalize_rule(" npm test "), "Bash(npm test)");
        assert_eq!(normalize_rule("Read"), "Read");
        assert_eq!(normalize_rule("Bash(git status)"), "Bash(git status)");
        assert_eq!(normalize_rule("Bash"), "Bash");
    }

    #[test]
    fn native_mapping() {
        let rules: Vec<String> = ["Read", "Edit", "Bash(npm test)", "Bash(git log:*)", "WebFetch(domain:a.io)"].iter().map(|s| s.to_string()).collect();
        let e = native_entries(&rules);
        assert!(e.contains(&("edit_file".into(), "*".into())));
        assert!(e.contains(&("write_file".into(), "*".into())));
        assert!(e.contains(&("bash_exec".into(), "npm test".into())));
        assert!(!e.iter().any(|(t, p)| t == "bash_exec" && p.contains("git log")), "comodín no pasa al nativo");
        assert!(e.contains(&("web_fetch".into(), "https://a.io/*".into())));
    }

    #[test]
    fn claude_argv() {
        assert_eq!(claude_args(&["Read".into(), "Bash(npm test)".into()]), vec!["--allowedTools", "Read", "Bash(npm test)"]);
    }
}
