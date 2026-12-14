//! Port de lib/core/tools.sh — registro de AI coding CLIs (claude, gemini,
//! codex, aider): plantillas headless, flags de autonomía, instalación y salud.
//! Además, `run_tool`: ejecuta `$(hf_tool_cmd …)` con `bash -c` en una carpeta
//! y con timeout (lo que en bash es `( cd wt && timeout N bash -c "$(hf_tool_cmd …)" )`).
use crate::core::i18n::t;
use crate::core::ui;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// HF_TOOLS
pub const TOOLS: [&str; 4] = ["claude", "gemini", "codex", "aider"];

/// hf_str_replace_into: reemplazo LITERAL de todas las apariciones (sin re-expandir).
pub fn str_replace(s: &str, pat: &str, rep: &str) -> String {
    if pat.is_empty() { s.to_string() } else { s.replace(pat, rep) }
}

/// hf_tool_bin
pub fn tool_bin(tool: &str) -> Option<&'static str> {
    match tool { "claude" => Some("claude"), "gemini" => Some("gemini"), "codex" => Some("codex"), "aider" => Some("aider"), _ => None }
}

/// hf_tool_desc
pub fn tool_desc(tool: &str) -> String {
    match tool {
        "claude" => t("Claude Code (Anthropic) — complex refactors, multi-file, security, tests", "Claude Code (Anthropic) — refactors complejos, multi-archivo, seguridad, tests"),
        "gemini" => t("Gemini CLI (Google) — research, 1M context, documentation, analysis", "Gemini CLI (Google) — research, contexto 1M, documentación, análisis"),
        "codex" => t("Codex CLI (OpenAI) — quick fixes, sandboxed, tests", "Codex CLI (OpenAI) — fixes rápidos, sandboxed, tests"),
        "aider" => t("Aider — quick fixes, multi-model, git-aware", "Aider — fixes rápidos, multi-modelo, git-aware"),
        _ => String::new(),
    }
}

/// hf_tool_install_cmd (en Windows: comandos de PowerShell; ver `tool_install`).
pub fn tool_install_cmd(tool: &str) -> &'static str {
    if cfg!(windows) {
        return match tool {
            "claude" => "irm https://claude.ai/install.ps1 | iex",
            "gemini" => "npm install -g @google/gemini-cli",
            "codex" => "npm install -g @openai/codex",
            "aider" => "python -m pip install --user aider-install; if ($?) { aider-install }",
            _ => "",
        };
    }
    match tool {
        "claude" => "curl -fsSL https://claude.ai/install.sh | sh",
        "gemini" => "npm install -g @google/gemini-cli",
        "codex" => "npm install -g @openai/codex",
        "aider" => "python3 -m pip install --user aider-install && aider-install",
        _ => "",
    }
}

/// hf_tool_template
pub fn tool_template(tool: &str) -> &'static str {
    match tool {
        "claude" => "claude -p '{PROMPT}' {OPTIONS}",
        "gemini" => "gemini {OPTIONS} -p '{PROMPT}'",
        "codex" => "codex exec {OPTIONS} '{PROMPT}'",
        "aider" => "aider --message '{PROMPT}' {OPTIONS}",
        _ => "",
    }
}

/// hf_tool_flags <tool> <safe|list|auto>
/// - safe: solo lectura.
/// - list: lista cerrada para correr sin terminal (leer, buscar, editar en la
///   carpeta de trabajo; ver `unattended::BASE_RULES`). Lo demás se niega.
/// - auto: sin avisos. Solo si el usuario lo eligió (`/mode auto`).
pub fn tool_flags(tool: &str, mode: &str) -> &'static str {
    match mode {
        "auto" => match tool {
            "claude" => "--dangerously-skip-permissions",
            "gemini" => "-y",
            "codex" => "-s workspace-write --skip-git-repo-check",
            "aider" => "--yes-always",
            _ => "",
        },
        "list" => match tool {
            "claude" => "--allowedTools Read Grep Glob Edit Write",
            "codex" => "-s workspace-write --skip-git-repo-check",
            _ => "",
        },
        _ => match tool { "codex" => "-s read-only --skip-git-repo-check", _ => "" },
    }
}

/// hf_tool_installed: `command -v <bin>`.
pub fn tool_installed(tool: &str) -> bool {
    tool_bin(tool).map(|b| which::which(b).is_ok()).unwrap_or(false)
}

/// hf_tools_list
pub fn tools_list() {
    println!();
    println!("  {:<8} {} {}", "TOOL", crate::core::tickets::pad(&t("STATUS", "ESTADO"), 11), t("DESCRIPTION", "DESCRIPCIÓN"));
    println!("  {} {} {}", crate::core::tickets::pad("────", 8), crate::core::tickets::pad("──────", 11), "───────────");
    for tl in TOOLS {
        if tool_installed(tl) {
            println!("  {:<8} {}{}{} {}", tl, ui::GREEN, crate::core::tickets::pad(&t("installed", "instalado"), 11), ui::RESET, tool_desc(tl));
        } else {
            println!("  {:<8} {}{}{} {}", tl, ui::RED, crate::core::tickets::pad(&t("missing", "falta"), 11), ui::RESET, tool_desc(tl));
        }
    }
    println!();
    ui::dim(&t("install with: /install <tool>   ·   /install all", "instala con: /install <tool>   ·   /install all"));
}

/// hf_tool_install <tool|all>
pub fn tool_install(target: &str) -> i32 {
    let list: Vec<&str> = if target == "all" {
        TOOLS.to_vec()
    } else if let Some(b) = tool_bin(target) {
        vec![b]
    } else {
        let opts = TOOLS.join(" ");
        ui::err(&crate::tr!("Unknown tool: '{}'. Options: {} | all", "Tool desconocido: '{}'. Opciones: {} | all"; target, opts));
        return 1;
    };
    for tl in list {
        if tool_installed(tl) {
            ui::ok(&crate::tr!("{} is already installed.", "{} ya está instalado."; tl));
            continue;
        }
        ui::info(&crate::tr!("Installing {} ...", "Instalando {} ..."; tl));
        // Windows: los instaladores son de PowerShell (no hace falta bash).
        let mut c = if cfg!(windows) { crate::core::shell::powershell_command(tool_install_cmd(tl)) } else { let mut c = Command::new("bash"); c.arg("-c").arg(tool_install_cmd(tl)); c };
        let ok = c.status().map(|s| s.success()).unwrap_or(false);
        if ok {
            ui::ok(&crate::tr!("{} installed.", "{} instalado."; tl));
        } else {
            ui::err(&crate::tr!("Failed to install {}. Command: {}", "Falló la instalación de {}. Comando: {}"; tl, tool_install_cmd(tl)));
        }
    }
    0
}

/// hf_tools_health
pub fn tools_health() {
    for tl in TOOLS {
        if !tool_installed(tl) {
            println!("  [{tl}] {}{}{}", ui::RED, t("not installed", "no instalado"), ui::RESET);
            continue;
        }
        let v = crate::core::shell::cmd(tool_bin(tl).unwrap()).arg("--version").stderr(Stdio::null()).stdin(Stdio::null()).output()
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string()).unwrap_or_default();
        if !v.is_empty() {
            println!("  [{tl}] {}OK{} ({v})", ui::GREEN, ui::RESET);
        } else {
            println!("  [{tl}] {}{}{}", ui::YELLOW, t("installed but not responding to --version", "instalado pero no responde a --version"), ui::RESET);
        }
    }
}

/// hf_tool_cmd <tool> <prompt> [auto|safe]: comando final con el prompt escapado
/// para comillas simples (' → '\''). None (y error en stderr) si no hay plantilla.
pub fn tool_cmd(tool: &str, prompt: &str, mode: &str) -> Option<String> {
    let template = tool_template(tool);
    if template.is_empty() {
        ui::err(&crate::tr!("No template for '{}'", "Sin template para '{}'"; tool));
        return None;
    }
    let flags = tool_flags(tool, mode);
    let escaped = prompt.replace('\'', "'\\''");
    let cmd = str_replace(template, "{PROMPT}", &escaped);
    Some(str_replace(&cmd, "{OPTIONS}", flags))
}

/// La misma línea que `tool_cmd`, como argv (sin shell): la plantilla se parte
/// en palabras y `{PROMPT}` pasa a ser UN argumento intacto; `{OPTIONS}` se parte
/// en sus flags. Lo usa Windows, donde no hay bash para interpretar la línea.
pub fn tool_argv(tool: &str, prompt: &str, mode: &str) -> Option<Vec<String>> {
    let template = tool_template(tool);
    if template.is_empty() { return None; }
    let words = shell_words::split(template).ok()?;
    let mut argv = vec![];
    for w in words {
        match w.as_str() {
            "{PROMPT}" => argv.push(prompt.to_string()),
            "{OPTIONS}" => argv.extend(tool_flags(tool, mode).split_whitespace().map(String::from)),
            _ => argv.push(w),
        }
    }
    Some(argv)
}

/// Proceso para correr el CLI sin shell: el binario se resuelve con `which`
/// (en Windows, el `.cmd`/`.exe` que instala npm) y recibe el prompt como argumento.
pub fn tool_command(tool: &str, prompt: &str, mode: &str) -> Option<Command> {
    let argv = tool_argv(tool, prompt, mode)?;
    let (bin, args) = argv.split_first()?;
    Some(crate::core::shell::command_with_args(crate::core::shell::program(bin), args))
}

/// Resultado de un proceso con timeout: (rc, stdout). rc=124 si se mató por timeout
/// (igual que `timeout(1)`), 127 si no se pudo lanzar.
pub fn run_with_timeout(mut cmd: Command, timeout_secs: u64, capture: bool, merge_stderr: bool) -> (i32, String) {
    use wait_timeout::ChildExt;
    cmd.stdin(Stdio::null());
    let tmp = if capture { tempfile::NamedTempFile::new().ok() } else { None };
    match &tmp {
        Some(f) => {
            let out = f.reopen().ok();
            match out {
                Some(o) => {
                    if merge_stderr {
                        let e = o.try_clone().ok();
                        cmd.stdout(Stdio::from(o));
                        match e { Some(e) => { cmd.stderr(Stdio::from(e)); } None => { cmd.stderr(Stdio::null()); } }
                    } else {
                        cmd.stdout(Stdio::from(o));
                        cmd.stderr(Stdio::null());
                    }
                }
                None => { cmd.stdout(Stdio::null()); cmd.stderr(Stdio::null()); }
            }
        }
        None => { cmd.stdout(Stdio::null()); cmd.stderr(Stdio::null()); }
    }
    let mut child = match cmd.spawn() { Ok(c) => c, Err(_) => return (127, String::new()) };
    let rc = match child.wait_timeout(Duration::from_secs(timeout_secs.max(1))) {
        Ok(Some(st)) => st.code().unwrap_or(1),
        _ => { let _ = child.kill(); let _ = child.wait(); 124 }
    };
    let mut s = String::new();
    if let Some(f) = tmp {
        if let Ok(mut r) = std::fs::File::open(f.path()) {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            s = String::from_utf8_lossy(&b).to_string();
        }
    }
    (rc, s)
}

/// Ejecuta una herramienta con un prompt: `( cd cwd && timeout N bash -c "$(hf_tool_cmd tool prompt mode)" )`.
/// `native` (el agente propio) no tiene plantilla en bash; aquí se ejecuta como
/// proceso hijo `hiveflow agent [--yes] <prompt>` (ver doc: diferencia intencional).
/// Devuelve (rc, stdout); stderr se descarta salvo `merge_stderr`.
pub fn run_tool(tool: &str, prompt: &str, mode: &str, cwd: Option<&Path>, timeout_secs: u64, capture: bool) -> (i32, String) {
    let mut cmd = if tool == "native" {
        let exe = std::env::current_exe().unwrap_or_else(|_| "hiveflow".into());
        let mut c = Command::new(exe);
        c.arg("agent");
        crate::core::unattended::apply_native(&mut c, mode, &crate::core::unattended::base_rules(mode), "run-tool");
        c.arg(prompt);
        c
    } else if cfg!(windows) {
        // Sin bash: el CLI se lanza directo (sin plantilla → no hace nada, como `bash -c ""`).
        match tool_command(tool, prompt, mode) { Some(c) => c, None => return (0, String::new()) }
    } else {
        // bash: `$(hf_tool_cmd …)` vacío si no hay plantilla → `bash -c ""` (no hace nada)
        let line = tool_cmd(tool, prompt, mode).unwrap_or_default();
        let mut c = Command::new("bash");
        c.arg("-c").arg(line);
        c
    };
    if let Some(d) = cwd { cmd.current_dir(d); }
    run_with_timeout(cmd, timeout_secs, capture, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn str_replace_literal() {
        assert_eq!(str_replace("a{P}b{P}c", "{P}", "x&y"), "ax&ybx&yc");
        assert_eq!(str_replace("sin marcador", "{P}", "x&y"), "sin marcador");
        assert_eq!(str_replace("{P}", "{P}", ""), "");
        assert_eq!(str_replace("{P}{P}", "{P}", "{P}"), "{P}{P}");
        assert_eq!(str_replace("a*b?c[d]", "*", "&"), "a&b?c[d]");
        assert_eq!(str_replace("linea\n{P}\n", "{P}", "v"), "linea\nv\n");
    }
    #[test]
    fn tool_cmd_templates() {
        assert_eq!(tool_cmd("claude", "x", "auto").unwrap(), "claude -p 'x' --dangerously-skip-permissions");
        assert_eq!(tool_cmd("codex", "x", "safe").unwrap(), "codex exec -s read-only --skip-git-repo-check 'x'");
        assert_eq!(tool_cmd("gemini", "x", "auto").unwrap(), "gemini -y -p 'x'");
        assert_eq!(tool_cmd("aider", "x", "safe").unwrap(), "aider --message 'x' ");
        assert_eq!(tool_cmd("aider", "x", "auto").unwrap(), "aider --message 'x' --yes-always");
        assert_eq!(tool_cmd("claude", "x", "list").unwrap(), "claude -p 'x' --allowedTools Read Grep Glob Edit Write");
        assert!(tool_cmd("native", "x", "auto").is_none());
    }
    #[cfg(unix)]
    #[test]
    fn tool_cmd_prompt_intact() {
        // test_literal_replace.sh: el motor recibe el prompt sin cambios
        let url = "https://b.s3/a%20b.png?X=AWS4&Y=AK%2F1&Z=ab&cd";
        let tricky = format!("mira esto: {url}\ny esto: back\\slash \\& \\\\ 'simple' \"doble\" $HOME `id` & && fin&");
        for tool in TOOLS {
            let cmd = tool_cmd(tool, &tricky, "auto").unwrap();
            let bin = cmd.split(' ').next().unwrap();
            let script = format!("{bin}() {{ local a; for a in \"$@\"; do case \"$a\" in mira*) printf '%s' \"$a\" ;; esac; done; }}; {cmd}");
            let out = Command::new("bash").arg("-c").arg(script).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), tricky, "{tool}");
        }
    }
    #[test]
    fn argv_matches_shell_line() {
        let tricky = "a 'b' \"c\" $HOME\nline2 & `id`";
        assert_eq!(tool_argv("claude", tricky, "auto").unwrap(), vec!["claude", "-p", tricky, "--dangerously-skip-permissions"]);
        assert_eq!(tool_argv("codex", "x", "safe").unwrap(), vec!["codex", "exec", "-s", "read-only", "--skip-git-repo-check", "x"]);
        assert_eq!(tool_argv("gemini", "x", "auto").unwrap(), vec!["gemini", "-y", "-p", "x"]);
        assert_eq!(tool_argv("aider", "x", "safe").unwrap(), vec!["aider", "--message", "x"]);
        assert_eq!(tool_argv("claude", "x", "list").unwrap(), vec!["claude", "-p", "x", "--allowedTools", "Read", "Grep", "Glob", "Edit", "Write"]);
        assert!(tool_argv("native", "x", "auto").is_none());
    }
    #[test]
    fn flags() {
        assert_eq!(tool_flags("claude", "safe"), "");
        assert_eq!(tool_flags("gemini", "auto"), "-y");
        assert_eq!(tool_flags("aider", "auto"), "--yes-always");
        assert_eq!(tool_flags("aider", "list"), "");
        assert_eq!(tool_flags("gemini", "list"), "");
        for m in ["safe", "list"] {
            for tl in TOOLS { assert!(!tool_flags(tl, m).contains("dangerously") && !tool_flags(tl, m).contains("-y") , "{tl} {m}"); }
        }
    }
    #[cfg(unix)]
    #[test]
    fn timeout_kills() {
        let mut c = Command::new("bash");
        c.arg("-c").arg("echo hi; sleep 5");
        let (rc, out) = run_with_timeout(c, 1, true, false);
        assert_eq!(rc, 124);
        assert_eq!(out, "hi\n");
    }
}
