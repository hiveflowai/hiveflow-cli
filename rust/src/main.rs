//! Hiveflow CLI — port a Rust de hiveflow.sh.
//!   hiveflow                REPL interactivo
//!   hiveflow -p "prompt"    Petición única
//!   hiveflow --version      Versión
//! Mismo despacho de comandos, mismo config (~/.config/hiveflow/config.json).
pub mod agent;
pub mod core;

use crate::core::{auth, config, i18n, i18n::t, ui};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Marcador de los módulos aún sin portar: falla con código 2 y lo dice.
pub fn not_implemented(what: &str) -> i32 {
    eprintln!("hiveflow (rust): {what} {}", t("is not ported yet", "aún no está portado"));
    2
}

/// Raíz de recursos (skills builtin, módulos bash del puente swarm): HIVEFLOW_ROOT,
/// la carpeta con `lib/` junto al ejecutable o hasta 5 niveles arriba (layout del repo:
/// rust/target/release/hiveflow) o, en el binario standalone, los recursos embebidos
/// extraídos a `~/.config/hiveflow/runtime/` (ver core::resources).
pub fn resource_root() -> std::path::PathBuf {
    if let Ok(r) = std::env::var("HIVEFLOW_ROOT") { if !r.is_empty() { return r.into(); } }
    if let Some(d) = core::resources::disk_root() { return d; }
    core::resources::embedded_root().unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// Directorio actual como lo da `pwd` en bash (ruta lógica: respeta symlinks
/// como /var → /private/var si $PWD apunta al mismo directorio).
pub fn logical_cwd() -> String {
    let phys = std::env::current_dir().unwrap_or_default();
    if let Ok(p) = std::env::var("PWD") {
        let pp = std::path::Path::new(&p);
        if pp.is_absolute() && pp.canonicalize().ok() == phys.canonicalize().ok() { return p; }
    }
    phys.display().to_string()
}

fn help() {
    ui::banner();
    let lines_es: &[&str] = &[
        "  hiveflow                REPL interactivo",
        "  hiveflow -p \"prompt\"    Petición única (usa el router/tool activo)",
        "  hiveflow agent \"prompt\"  Agente nativo one-shot (embebible: stdout = respuesta)",
        "  hiveflow agent          Agente nativo interactivo (multi-turn, sesiones)",
        "  hiveflow agent --session <id>   Reanudar una sesión del agente",
        "  hiveflow agent --plan \"tarea\"   Plan mode: explora y propone sin ejecutar",
        "  hiveflow agent --json \"prompt\"  Salida JSON: {ok, exit, response, tokens_*}",
        "  hiveflow memory [add|edit|rm|mode] [--soul] [--agent <a>]   Soul y Memoria de tus agentes (hiveflow memory help)",
        "  hiveflow feed|ideas|goals <agente> …   Feed, Ideas y Goals de un agente (hiveflow ideas help)",
        "  hiveflow proactive <agente> [on|off] [--hour H]   Ideas cada mañana",
        "  hiveflow mail <agente> [read|send|reply|setup|trust …]   El correo del agente (hiveflow mail help)",
        "  hiveflow brain [ls|search|read|write|rm|graph]   El cerebro de tu organización (hiveflow brain help)",
        "  hiveflow switch [status|off …]   Interruptor maestro de seguridad: ver capas y apagar (encender, solo una persona en la app · hiveflow switch help)",
        "  hiveflow telemetry [on|off|status]   Estadísticas de uso anónimas (HIVEFLOW_TELEMETRY=0 / DO_NOT_TRACK=1 las apagan)",
        "  hiveflow --version      Versión",
        "",
        "  Embebible: HIVEFLOW_LLM_PROVIDER/KEY/MODEL (+ HIVEFLOW_LLM_URL para ollama) configuran el agente por env,",
        "  --yes auto-aprueba tools mutantes (scripts/CI).",
        "",
        "  Dentro del REPL: /help lista todos los comandos.",
    ];
    let lines_en: &[&str] = &[
        "  hiveflow                Interactive REPL",
        "  hiveflow -p \"prompt\"    One-off request (uses the active router/tool)",
        "  hiveflow agent \"prompt\"  Native agent one-shot (embeddable: stdout = response)",
        "  hiveflow agent          Native agent interactive (multi-turn, sessions)",
        "  hiveflow agent --session <id>   Resume an agent session",
        "  hiveflow agent --plan \"task\"    Plan mode: explores and proposes without executing",
        "  hiveflow agent --json \"prompt\"  JSON output: {ok, exit, response, tokens_*}",
        "  hiveflow memory [add|edit|rm|mode] [--soul] [--agent <a>]   Soul and Memory of your agents (hiveflow memory help)",
        "  hiveflow feed|ideas|goals <agent> …   An agent's Feed, Ideas and Goals (hiveflow ideas help)",
        "  hiveflow proactive <agent> [on|off] [--hour H]   Ideas every morning",
        "  hiveflow mail <agent> [read|send|reply|setup|trust …]   The agent's email (hiveflow mail help)",
        "  hiveflow brain [ls|search|read|write|rm|graph]   Your organization's Brain (hiveflow brain help)",
        "  hiveflow switch [status|off …]   Security master switch: see the layers and turn them off (only a person in the app turns them on · hiveflow switch help)",
        "  hiveflow telemetry [on|off|status]   Anonymous usage stats (HIVEFLOW_TELEMETRY=0 / DO_NOT_TRACK=1 turn them off)",
        "  hiveflow --version      Version",
        "",
        "  Embeddable: HIVEFLOW_LLM_PROVIDER/KEY/MODEL (+ HIVEFLOW_LLM_URL for ollama) configure the agent via env,",
        "  --yes auto-approves mutating tools (scripts/CI).",
        "",
        "  Inside the REPL: /help lists every command.",
    ];
    for l in if i18n::is_es() { lines_es } else { lines_en } { println!("{l}"); }
}

fn agent_cmd(mut args: Vec<String>) -> i32 {
    let mut session = String::new();
    let (mut json, mut plan) = (false, false);
    while let Some(a) = args.first().cloned() {
        match a.as_str() {
            "--yes" | "-y" => { std::env::set_var("CODER_YES", "1"); args.remove(0); }
            "--session" | "-s" => { args.remove(0); if !args.is_empty() { session = args.remove(0); } }
            "--json" => { json = true; args.remove(0); }
            "--plan" => { plan = true; args.remove(0); }
            _ => break,
        }
    }
    if args.is_empty() || args[0].is_empty() {
        return core::agent::repl(&[session]);
    }
    let prompt = vec![args.join(" ")];
    if json {
        // stdout = solo el sobre JSON; el progreso de tools sigue en stderr.
        let (rc, resp) = if plan { core::agent::plan_capture(&prompt[0]) } else { core::agent::run_capture(&prompt[0]) };
        let num = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let env = serde_json::json!({
            "ok": rc == 0, "exit": rc, "response": resp,
            "tokens_in": num("CODER_TOKENS_IN"), "tokens_out": num("CODER_TOKENS_OUT"),
        });
        println!("{}", serde_json::to_string_pretty(&env).unwrap());
        return rc;
    }
    if plan { core::agent::plan(&prompt) } else { core::agent::run(&prompt) }
}

/// Windows: el CLI (como el de bash) lee `$HOME` en muchos lugares; si no está
/// definida se toma el perfil del usuario. También activa los colores ANSI de la consola.
fn platform_init() {
    #[cfg(windows)]
    {
        if std::env::var_os("HOME").map(|h| h.is_empty()).unwrap_or(true) {
            if let Some(h) = dirs::home_dir() { std::env::set_var("HOME", h); }
        }
        let _ = crossterm::ansi_support::supports_ansi();
    }
}

fn main() {
    platform_init();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Proceso hijo de la telemetría: manda el lote y sale (sin tocar config ni updates)
    if argv.first().map(String::as_str) == Some(core::telemetry::SEND_CMD) {
        std::process::exit(core::telemetry::send_from_env());
    }
    let started = std::time::Instant::now();
    std::env::set_var("HIVEFLOW_ROOT", resource_root());
    config::init();
    i18n::init();
    core::update::startup_cleanup();
    core::telemetry::install_panic_hook();

    let first = argv.first().map(String::as_str).unwrap_or("");
    match first {
        "" => { core::update::auto_update(&[]); }
        "remote" => { core::update::auto_update(&["force".into()]); }
        _ => {}
    }
    let rest: Vec<String> = argv.iter().skip(1).cloned().collect();
    let code = match first {
        "--version" | "-v" => { println!("hiveflow {VERSION}"); 0 }
        "--help" | "-h" => { help(); 0 }
        "-p" | "--print" => {
            if rest.is_empty() || rest[0].is_empty() {
                eprintln!("{}", t("hiveflow: -p requires a prompt.", "hiveflow: -p requiere un prompt."));
                1
            } else if !auth::is_ok() {
                eprintln!("{}", t("hiveflow: not authenticated. Run 'hiveflow' and log in.", "hiveflow: no autenticado. Ejecuta 'hiveflow' y haz login."));
                1
            } else {
                core::repl::run_request(&[rest.join(" ")])
            }
        }
        "agent" | "-agent" | "--agent" => agent_cmd(rest),
        "update" => core::update::update_cmd(&rest),
        "swarm" => core::engine::dispatch(&rest),
        "remote" => core::remote::cmd(&rest),
        "agents" => core::agents::cmd(&rest),
        "memory" => core::memory::cmd(&rest),
        "soul" => { let mut a = vec!["--soul".to_string()]; a.extend(rest); core::memory::cmd(&a) }
        "feed" => core::tabs::feed_cmd(&rest),
        "ideas" => core::tabs::ideas_cmd(&rest),
        "goals" => core::tabs::goals_cmd(&rest),
        "proactive" => core::tabs::proactive_cmd(&rest),
        "mail" => core::mail::cmd(&rest),
        "brain" => core::brain::cmd(&rest),
        "switch" => core::switch::cmd(&rest),
        "env" => auth::env_cmd(&rest),
        "loop" => core::loops::cmd(&rest),
        "deploy" => core::deploy::cmd(&rest),
        "review" => core::review::cmd(&rest),
        "eval" => core::eval::cmd(&rest),
        "intake" => core::intake::cmd(&rest),
        "worker" => core::workers::cmd(&rest),
        "blurb" => core::blurb::cmd(&rest),
        "telemetry" => core::telemetry::cmd(&rest),
        "tickets" => {
            let sub = rest.first().map(String::as_str).unwrap_or("list");
            let tail: Vec<String> = rest.iter().skip(1).cloned().collect();
            match sub {
                "watch" => core::tickets::watch(&tail),
                "list" => core::tickets::list(&tail),
                "fix" => core::tickets::fix(&tail),
                "sync" => core::tickets::sync(&tail),
                "stats" => { core::metrics::reconcile(&[]); core::metrics::report(&tail) }
                "cron" => core::tickets::cron(&tail),
                _ => { eprintln!("hiveflow tickets: watch|list|fix <id>|sync|stats|cron <on|off|status>"); 1 }
            }
        }
        "" => {
            ui::welcome();
            core::update::notice(&[]);
            core::update::bg_check(&[]);
            if !auth::ensure() { std::process::exit(1); }
            core::repl::repl(&[])
        }
        other => {
            eprintln!("{}", if i18n::is_es() { format!("hiveflow: opción desconocida '{other}'. Usa --help.") } else { format!("hiveflow: unknown option '{other}'. Use --help.") });
            1
        }
    };
    // Interruptor maestro: un comando frenado por un 423 (core::api::check_switch) sale con su
    // propio código. El REPL sigue vivo y avisa en cada comando.
    let code = if !first.is_empty() && core::api::switch_blocked() { core::api::SWITCH_EXIT } else { code };
    core::telemetry::record_command(first, code, started.elapsed());
    std::process::exit(code);
}
