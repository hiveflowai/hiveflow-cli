//! Port de lib/core/agent.sh — el agente nativo de Hiveflow sobre el motor
//! agentic (`agent::tool_calling`): mapeo de proveedor/llave/modelo a las env
//! vars del motor, contexto del proyecto como system prompt, la conversación
//! del REPL (HF_REPL_SESSION), one-shot, plan mode, /cost y el REPL del agente.
use crate::agent::{sessions, skills, tool_calling as tc, tools};
use crate::core::{auth, config, i18n::{is_es, t}, ui};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Mutex;

static REPL_SESSION: Mutex<String> = Mutex::new(String::new());
static EXPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn set(k: &str, v: &str) { std::env::set_var(k, v); }

/// Defaults que bash exporta al cargar lib/core/agent.sh (política de Hiveflow):
/// TOOL_LOOP_MAX_ITERATIONS=25 (efectivo: tool_calling.sh lo fija a 25 antes del
/// `:-40` de agent.sh), CODER_CLAUDE_MAX_TOKENS=16384 y
/// CODER_SUBAGENT_BIN = este mismo binario (en bash: hiveflow.sh).
pub fn ensure_defaults() {
    if env("CODER_SUBAGENT_BIN").is_empty() {
        if let Ok(p) = std::env::current_exe() { set("CODER_SUBAGENT_BIN", &p.to_string_lossy()); }
    }
    if env("TOOL_LOOP_MAX_ITERATIONS").is_empty() { set("TOOL_LOOP_MAX_ITERATIONS", "25"); }
    if env("CODER_CLAUDE_MAX_TOKENS").is_empty() { set("CODER_CLAUDE_MAX_TOKENS", "16384"); }
}

/// HF_AGENT_ENV_EXPORTED: env vars con credenciales que hf_agent_env exportó
/// (el REPL las limpia antes de lanzar CLIs externos).
pub fn exported_env() -> Vec<String> { EXPORTED.lock().unwrap().clone() }
fn set_exported(v: &[&str]) { *EXPORTED.lock().unwrap() = v.iter().map(|s| s.to_string()).collect(); }

fn api_base() -> String { auth::api_url() }

/// hf_docs_sync [--force]: cachea `<config>/api-reference.md` desde `/llms.txt`
/// (fresco si tiene < 60 min). true = ok/fresco.
pub fn docs_sync(force: bool) -> bool {
    let f = config::dir().join("api-reference.md");
    if !force {
        if let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) {
            if m.elapsed().map(|e| e.as_secs() < 3600).unwrap_or(true) { return true; }
        }
    }
    let url = format!("{}/llms.txt", api_base().trim_end_matches('/'));
    let body = reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(10))
        .default_headers(crate::core::api::lang_headers()).build().ok()
        .and_then(|c| c.get(&url).send().ok()).and_then(|r| r.bytes().ok());
    let Some(b) = body else { return false };
    if !String::from_utf8_lossy(&b).contains("Hiveflow API") { return false; }
    let _ = std::fs::create_dir_all(config::dir());
    sessions::atomic_write(&f, &String::from_utf8_lossy(&b))
}

/// hf_skills_prompt_block: sección "## Skills" con nombre, descripción y ruta
/// de cada skill instalada (vacía si no hay).
pub fn skills_prompt_block() -> String {
    let rows: String = skills::list().iter().map(|(n, d, p)| format!("- {n}: {d} ({})\n", p.display())).collect();
    let rows = rows.trim_end_matches('\n');
    if rows.is_empty() { return String::new(); }
    format!("## Skills\nStep-by-step playbooks installed on this machine. When the task matches one\n(or names it), read its file FIRST and follow it.\n{rows}")
}

/// `find . -maxdepth 2 \( -name .git -o -name node_modules -o -name .venv \) -prune -o -type f -print | head -80`
fn shallow_listing() -> String {
    let mut out = vec![];
    let it = walkdir::WalkDir::new(".").max_depth(2).into_iter()
        .filter_entry(|e| e.depth() == 0 || !matches!(e.file_name().to_str(), Some(".git" | "node_modules" | ".venv")));
    for e in it.flatten() {
        if e.file_type().is_file() { out.push(e.path().display().to_string().replace(std::path::MAIN_SEPARATOR, "/")); if out.len() >= 80 { break; } }
    }
    out.join("\n")
}

/// hf_agent_project_context: CODER_SYSTEM_PROMPT con el contexto del cwd
/// (referencia del API, skills, AGENTS.md/CLAUDE.md/.agents.md y estructura).
/// Respeta un CODER_SYSTEM_PROMPT previo; opt-out HIVEFLOW_NO_PROJECT_CONTEXT=1.
pub fn project_context() {
    if env("HIVEFLOW_NO_PROJECT_CONTEXT") == "1" || !env("CODER_SYSTEM_PROMPT").is_empty() { return; }
    let pwd = crate::logical_cwd();
    let mut ctx = format!("You are the Hiveflow CLI native agent working in: {pwd}");
    // Referencia del API en segundo plano (como `( hf_docs_sync ) &`).
    std::thread::spawn(|| { docs_sync(false); });
    let refp = config::dir().join("api-reference.md");
    if refp.is_file() {
        let r = refp.display();
        ctx.push_str(&format!("\n\n## Hiveflow API\nALWAYS UP-TO-DATE reference of the platform API (endpoints, auth,\nmulti-tenant scoping, workers, remote control, kanban/tools) at:\n{r}\nRead it with read_file whenever the task involves driving Hiveflow via its API.\nTo call it from bash_exec: curl -H \"Authorization: Bearer $HIVEFLOW_API_TOKEN\" $HIVEFLOW_API_BASE/api/<path> (both variables are already in your environment)."));
    }
    let sb = skills_prompt_block();
    if !sb.is_empty() { ctx.push_str(&format!("\n\n{sb}")); }
    if let Some(mf) = ["AGENTS.md", "CLAUDE.md", ".agents.md"].iter().find(|f| std::path::Path::new(f).is_file()) {
        let b = std::fs::read(mf).unwrap_or_default();
        let head = String::from_utf8_lossy(&b[..b.len().min(16384)]).to_string();
        ctx.push_str(&format!("\n\n## Project instructions ({mf})\n{}", head.trim_end_matches('\n')));
    }
    let listing = shallow_listing();
    if !listing.is_empty() { ctx.push_str(&format!("\n\n## Structure (partial, max 80 files, depth 2)\n{listing}")); }
    set("CODER_SYSTEM_PROMPT", &ctx);
}

fn provider_cfg() -> String {
    let p = env("HIVEFLOW_LLM_PROVIDER");
    if p.is_empty() { config::get_str(".llm.provider") } else { p }
}

/// hf_agent_env: config `.llm.*` / env HIVEFLOW_LLM_* → env del motor
/// (`llm_choice`, API key, modelo por proveedor). false = error (ya impreso).
pub fn agent_env() -> bool {
    ensure_defaults();
    let tok = auth::token();
    if !tok.is_empty() {
        set("HIVEFLOW_API_TOKEN", &tok);
        set("HIVEFLOW_API_BASE", &api_base());
    }
    let provider = provider_cfg();
    let mut key = env("HIVEFLOW_LLM_KEY");
    if key.is_empty() { key = config::get_str(".llm.key"); }
    let mut model = env("HIVEFLOW_LLM_MODEL");
    if model.is_empty() { model = config::get_str(".llm.model"); }
    let or = |a: &str, b: String| if a.is_empty() { b } else { a.to_string() };

    if provider == "hiveflow" {
        let k = or(&env("HIVEFLOW_LLM_KEY"), tok.clone());
        if k.is_empty() {
            ui::err(&t("The hiveflow provider needs your account connected. Run /login first.", "El proveedor hiveflow necesita tu cuenta conectada. Usa /login primero."));
            return false;
        }
        tc::set_llm_choice("claude");
        set("ANTHROPIC_API_KEY", &k);
        set("ANTHROPIC_MESSAGES_URL", &format!("{}/api/cli/llm/v1/messages", api_base().trim_end_matches('/')));
        set_exported(&["ANTHROPIC_API_KEY", "ANTHROPIC_MESSAGES_URL", "HIVEFLOW_API_TOKEN"]);
        let m = if !env("HIVEFLOW_LLM_MODEL").is_empty() { env("HIVEFLOW_LLM_MODEL") }
                else { config::hiveflow_model(&or(&model, env("CODER_CLAUDE_MODEL"))) };
        set("CODER_CLAUDE_MODEL", &m);
        project_context();
        return true;
    }
    if provider == "ollama" {
        let mut url = env("HIVEFLOW_LLM_URL");
        if url.is_empty() { url = config::get_str(".llm.url"); }
        if url.is_empty() { url = "http://127.0.0.1:11434".into(); }
        if !url.ends_with("/v1/chat/completions") { url = format!("{}/v1/chat/completions", url.trim_end_matches('/')); }
        tc::set_llm_choice("chatgpt");
        set("OPENAI_API_KEY", &or(&key, "ollama".into()));
        set("OPENAI_CHAT_COMPLETIONS_URL", &url);
        set_exported(&["OPENAI_API_KEY", "OPENAI_CHAT_COMPLETIONS_URL", "HIVEFLOW_API_TOKEN"]);
        set("CODER_OPENAI_MODEL", &or(&model, or(&env("CODER_OPENAI_MODEL"), "qwen3:8b".into())));
        project_context();
        return true;
    }
    if provider.is_empty() || key.is_empty() {
        ui::err(&t("The native agent needs a provider + API key. Run /llm (or export HIVEFLOW_LLM_PROVIDER and HIVEFLOW_LLM_KEY; ollama needs no key).",
                   "El agente nativo necesita proveedor + API key. Usa /llm (o exporta HIVEFLOW_LLM_PROVIDER y HIVEFLOW_LLM_KEY; ollama no necesita key)."));
        return false;
    }
    tc::set_llm_choice(&provider);
    match provider.as_str() {
        "claude" => {
            set("ANTHROPIC_API_KEY", &key);
            set_exported(&["ANTHROPIC_API_KEY", "HIVEFLOW_API_TOKEN"]);
            set("CODER_CLAUDE_MODEL", &or(&model, or(&env("CODER_CLAUDE_MODEL"), config::default_model("claude"))));
        }
        "chatgpt" => {
            set("OPENAI_API_KEY", &key);
            set_exported(&["OPENAI_API_KEY", "HIVEFLOW_API_TOKEN"]);
            set("CODER_OPENAI_MODEL", &or(&model, or(&env("CODER_OPENAI_MODEL"), config::default_model("chatgpt"))));
        }
        "gemini" => {
            set("GEMINI_API_KEY", &key);
            set_exported(&["GEMINI_API_KEY"]);
            set("CODER_GEMINI_MODEL", &or(&model, or(&env("CODER_GEMINI_MODEL"), config::default_model("gemini"))));
        }
        p => {
            ui::err(&if is_es() { format!("Proveedor no soportado por el agente: {p} (hiveflow|claude|chatgpt|gemini|ollama)") }
                     else { format!("Provider not supported by the agent: {p} (hiveflow|claude|chatgpt|gemini|ollama)") });
            return false;
        }
    }
    project_context();
    true
}

/// hf_agent_apply_mode: modo auto → CODER_YES=1; safe → CODER_YES=0.
/// Un --yes explícito (CODER_YES=1) siempre gana.
pub fn apply_mode() {
    // Corrida sin terminal con lista cerrada (workers, /tickets): nunca auto.
    if env("HIVEFLOW_UNATTENDED") == "list" { set("CODER_YES", "0"); return; }
    if env("CODER_YES") == "1" { return; }
    set("CODER_YES", if config::active_mode() == "auto" { "1" } else { "0" });
}

/// HF_REPL_SESSION: la conversación viva del REPL unificado.
pub fn repl_session() -> String { REPL_SESSION.lock().unwrap().clone() }
pub fn set_repl_session(id: &str) { *REPL_SESSION.lock().unwrap() = id.to_string(); }

/// hf_repl_session_ensure [label]: crea la conversación del REPL si no hay.
pub fn repl_session_ensure(label: &str) -> bool {
    if !repl_session().is_empty() { return true; }
    let id = sessions::new(&provider_cfg(), "", label).unwrap_or_default();
    set_repl_session(&id);
    !id.is_empty()
}

/// hf_agent_turn <session_id> <prompt>: UN turno del agente nativo dentro de la
/// conversación (carga historial, añade el prompt, corre el loop y persiste).
/// El texto del modelo va a stdout.
pub fn agent_turn(sid: &str, prompt: &str) -> i32 { agent_turn_to(sid, prompt, &mut std::io::stdout()) }

/// hf_agent_turn con el texto del modelo hacia `out`.
pub fn agent_turn_to(sid: &str, prompt: &str, out: &mut dyn Write) -> i32 {
    if !agent_env() { return 1; }
    apply_mode();
    let provider = { let p = tc::llm_choice(); if p.is_empty() { "claude".to_string() } else { p } };
    if tools::list().is_empty() && !tc::register_agentic_tools("hf_agent_turn") { return 1; }
    let msgs = sessions::load_messages_or_empty(sid);
    let messages = tc::append_user_turn(&provider, &msgs, prompt).to_string();
    tc::set_agentic_messages("");
    tc::set_interactive(true);
    let rc = match tc::continue_for(&provider, &messages, out) {
        Some(rc) => rc,
        None => {
            tc::set_interactive(false);
            ui::err(&if is_es() { format!("Proveedor no soportado: {provider}") } else { format!("Provider not supported: {provider}") });
            return 1;
        }
    };
    tc::set_interactive(false);
    let after = tc::agentic_messages();
    let final_msgs = if after.is_empty() { messages } else { after };
    sessions::save_quiet(sid, &final_msgs, &provider, &env("CODER_CLAUDE_MODEL"));
    rc
}

/// hf_session_append_exchange <sid> <user> <output> <tool>: registra en la
/// conversación un intercambio hecho por un CLI EXTERNO.
pub fn session_append_exchange(sid: &str, user: &str, output: &str, tool: &str) {
    let mut m = sessions::load_messages_or_empty(sid);
    if let Value::Array(a) = &mut m {
        a.push(json!({"role": "user", "content": user}));
        a.push(json!({"role": "assistant", "content": format!("[via {tool}]\n{output}")}));
    }
    sessions::save_quiet(sid, &m.to_string(), "", "");
}

/// hf_agent_run con el texto del modelo hacia `out` (streaming por iteración).
pub fn run_to(prompt: &str, out: &mut dyn Write) -> i32 {
    if prompt.is_empty() { ui::err(&t("hf_agent_run: prompt missing.", "hf_agent_run: falta el prompt.")); return 2; }
    if !agent_env() { return 1; }
    apply_mode();
    tc::consultar_llm_agentic(prompt, out)
}

/// hf_agent_run <prompt>: imprime la respuesta a stdout.
pub fn run(args: &[String]) -> i32 { run_to(&args.join(" "), &mut std::io::stdout()) }

/// hf_agent_plan con el texto hacia `out`: mismo loop con tools de solo lectura.
pub fn plan_to(prompt: &str, out: &mut dyn Write) -> i32 {
    if prompt.is_empty() { ui::err(&t("Usage: /plan <what you want to plan>", "Uso: /plan <qué quieres planear>")); return 2; }
    if !agent_env() { return 1; }
    tools::clear();
    let prev = std::env::var("CODER_AGENT_TOOLS").ok();
    set("CODER_AGENT_TOOLS", "read_file grep_search glob_files web_fetch");
    let rc = tc::consultar_llm_agentic(&format!("Plan mode (read-only): explore what you need and produce a step-by-step implementation plan. You may NOT edit or execute anything. Task: {prompt}"), out);
    match prev { Some(v) => set("CODER_AGENT_TOOLS", &v), None => std::env::remove_var("CODER_AGENT_TOOLS") }
    tools::clear();
    rc
}

/// hf_agent_plan <prompt>
pub fn plan(args: &[String]) -> i32 { plan_to(&args.join(" "), &mut std::io::stdout()) }

/// Corre el agente one-shot y devuelve (rc, respuesta) sin imprimirla — lo que
/// `hf_agent_run "$p" > file` deja en el archivo (con su salto final).
pub fn run_capture(prompt: &str) -> (i32, String) {
    let mut buf: Vec<u8> = vec![];
    let rc = run_to(prompt, &mut buf);
    (rc, String::from_utf8_lossy(&buf).to_string())
}

/// Igual que `run_capture` en plan mode.
pub fn plan_capture(prompt: &str) -> (i32, String) {
    let mut buf: Vec<u8> = vec![];
    let rc = plan_to(prompt, &mut buf);
    (rc, String::from_utf8_lossy(&buf).to_string())
}

/// hf_agent_cost: tokens acumulados en esta sesión del REPL.
pub fn cost() {
    let (tin, tout) = tc::tokens();
    println!();
    if is_es() {
        println!("  {}Uso del agente nativo en esta sesión{}", ui::BOLD, ui::RESET);
        println!("  Tokens de entrada:  {tin}");
        println!("  Tokens de salida:   {tout}");
        println!("  Total:              {}", tin + tout);
        ui::dim("El coste depende del modelo/proveedor; consulta su pricing.");
    } else {
        println!("  {}Native agent usage in this session{}", ui::BOLD, ui::RESET);
        println!("  Input tokens:   {tin}");
        println!("  Output tokens:  {tout}");
        println!("  Total:          {}", tin + tout);
        ui::dim("Cost depends on the model/provider; check its pricing.");
    }
    println!();
}

/// hf_agent_repl [session_id]: agente interactivo multi-turn (reanudable).
pub fn repl(args: &[String]) -> i32 {
    if !agent_env() { return 1; }
    apply_mode();
    let sid = args.first().cloned().unwrap_or_default();
    if !sid.is_empty() { set("CODER_RESUME_SESSION_ID", &sid); }
    let rc = tc::modo_agentico_interactivo();
    std::env::remove_var("CODER_RESUME_SESSION_ID");
    rc
}

/// hf_agent_available: hay proveedor/llave para el agente nativo
/// (hiveflow: basta la sesión; ollama: sin llave).
pub fn available() -> bool {
    let p = provider_cfg();
    if p.is_empty() { return false; }
    if p == "ollama" { return true; }
    let mut k = env("HIVEFLOW_LLM_KEY");
    if k.is_empty() { k = if p == "hiveflow" { auth::token() } else { config::get_str(".llm.key") }; }
    !k.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool_calling::{mock, test_env_lock};

    fn clean() {
        for k in ["HIVEFLOW_LLM_PROVIDER", "HIVEFLOW_LLM_KEY", "HIVEFLOW_LLM_MODEL", "HIVEFLOW_LLM_URL", "ANTHROPIC_API_KEY",
                  "ANTHROPIC_MESSAGES_URL", "CODER_CLAUDE_MODEL", "OPENAI_API_KEY", "OPENAI_CHAT_COMPLETIONS_URL", "CODER_OPENAI_MODEL",
                  "GEMINI_API_KEY", "CODER_GEMINI_MODEL", "CODER_SYSTEM_PROMPT", "CODER_YES", "CODER_AGENT_TOOLS"] {
            std::env::remove_var(k);
        }
        set("HIVEFLOW_NO_PROJECT_CONTEXT", "1");
        let _ = config::save(&json!({}));
        tc::set_llm_choice("");
    }

    // tests/test_hiveflow_agent.sh — provider hiveflow / ollama / claude, defaults de modelo
    #[test]
    fn agent_env_providers() {
        let _g = test_env_lock();
        clean();
        assert!(!agent_env(), "sin proveedor → error");
        assert!(!available());
        config::set(".llm.provider", "hiveflow");
        config::set(".auth.token", "hf_test123.abc");
        assert!(agent_env());
        assert_eq!(tc::llm_choice(), "claude");
        assert_eq!(env("ANTHROPIC_API_KEY"), "hf_test123.abc");
        assert_eq!(env("ANTHROPIC_MESSAGES_URL"), format!("{}/api/cli/llm/v1/messages", auth::api_url().trim_end_matches('/')));
        assert_eq!(env("CODER_CLAUDE_MODEL"), "claude-sonnet-4-6");
        assert!(available());
        std::env::remove_var("CODER_CLAUDE_MODEL");
        config::set(".llm.model", "claude-sonnet-5");
        agent_env();
        assert_eq!(env("CODER_CLAUDE_MODEL"), "claude-sonnet-4-6", "config vieja sonnet-5 se corrige");
        set("HIVEFLOW_LLM_MODEL", "claude-sonnet-5");
        agent_env();
        assert_eq!(env("CODER_CLAUDE_MODEL"), "claude-sonnet-5", "HIVEFLOW_LLM_MODEL gana");
        std::env::remove_var("HIVEFLOW_LLM_MODEL");
        config::del(".auth.token");
        assert!(!available(), "hiveflow sin sesión");
        set("HIVEFLOW_LLM_KEY", "hf_ci_key");
        assert!(agent_env());
        assert_eq!(env("ANTHROPIC_API_KEY"), "hf_ci_key");
        clean();
        let _ = config::save(&json!({"llm": {"provider": "ollama", "url": "http://zion:11434", "model": "qwen3:14b"}}));
        assert!(agent_env());
        assert_eq!(tc::llm_choice(), "chatgpt");
        assert_eq!(env("OPENAI_CHAT_COMPLETIONS_URL"), "http://zion:11434/v1/chat/completions");
        assert_eq!(env("OPENAI_API_KEY"), "ollama");
        assert_eq!(env("CODER_OPENAI_MODEL"), "qwen3:14b");
        assert!(available());
        set("HIVEFLOW_LLM_URL", "http://127.0.0.1:11434/v1/chat/completions");
        agent_env();
        assert_eq!(env("OPENAI_CHAT_COMPLETIONS_URL"), "http://127.0.0.1:11434/v1/chat/completions");
        clean();
        set("HIVEFLOW_LLM_PROVIDER", "claude");
        assert!(!agent_env(), "claude sin key");
        set("HIVEFLOW_LLM_KEY", "sk-x");
        assert!(agent_env());
        assert_eq!(env("CODER_CLAUDE_MODEL"), "claude-sonnet-4-6");
        set("HIVEFLOW_LLM_PROVIDER", "gemini");
        assert!(agent_env());
        assert_eq!(env("CODER_GEMINI_MODEL"), "gemini-2.5-pro");
        set("HIVEFLOW_LLM_PROVIDER", "bogus");
        assert!(!agent_env());
        clean();
        std::env::remove_var("HIVEFLOW_NO_PROJECT_CONTEXT");
    }

    // tests/test_hiveflow_agent.sh — hf_agent_project_context (shim)
    #[test]
    fn project_context_shim() {
        let _g = test_env_lock();
        clean();
        std::env::remove_var("HIVEFLOW_NO_PROJECT_CONTEXT");
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("AGENTS.md"), "# Reglas del proyecto de prueba\nlinea2\n").unwrap();
        std::fs::write(td.path().join("archivo_a.txt"), "").unwrap();
        std::fs::create_dir_all(td.path().join("node_modules/x")).unwrap();
        std::fs::write(td.path().join("node_modules/x/skip.js"), "").unwrap();
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(td.path()).unwrap();
        set("CODER_SKILLS_BUILTIN_DIR", "");
        project_context();
        let sp = env("CODER_SYSTEM_PROMPT");
        assert!(sp.starts_with("You are the Hiveflow CLI native agent working in: "));
        assert!(sp.contains("## Project instructions (AGENTS.md)\n# Reglas del proyecto de prueba\nlinea2"));
        assert!(sp.contains("./archivo_a.txt"));
        assert!(!sp.contains("skip.js"));
        set("CODER_SYSTEM_PROMPT", "preexistente");
        project_context();
        assert_eq!(env("CODER_SYSTEM_PROMPT"), "preexistente");
        std::env::remove_var("CODER_SYSTEM_PROMPT");
        set("HIVEFLOW_NO_PROJECT_CONTEXT", "1");
        project_context();
        assert_eq!(env("CODER_SYSTEM_PROMPT"), "");
        std::env::set_current_dir(old).unwrap();
        std::env::remove_var("CODER_SKILLS_BUILTIN_DIR");
    }

    // hf_agent_turn + hf_session_append_exchange + hf_repl_session_ensure + /plan
    #[test]
    fn turn_exchange_plan() {
        let _g = test_env_lock();
        clean();
        tools::clear();
        let srv = mock::start(vec![
            r#"{"content":[{"type":"text","text":"hola!"}],"stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":2}}"#.into(),
        ]);
        set("HIVEFLOW_LLM_PROVIDER", "claude");
        set("HIVEFLOW_LLM_KEY", "sk-test");
        set("ANTHROPIC_MESSAGES_URL", &format!("{}/v1/messages", srv.url));
        set_repl_session("");
        assert!(repl_session_ensure("lbl"));
        let sid = repl_session();
        assert!(sessions::exists(&sid));
        session_append_exchange(&sid, "pregunta", "salida", "claude-code");
        let mut buf = vec![];
        assert_eq!(agent_turn_to(&sid, "hola", &mut buf), 0);
        assert_eq!(String::from_utf8_lossy(&buf), "hola!\n");
        let m: Value = serde_json::from_str(&sessions::load(&sid).unwrap()).unwrap();
        assert_eq!(m.as_array().unwrap().len(), 4);
        assert_eq!(m[1]["content"], "[via claude-code]\nsalida");
        assert_eq!(m[2], json!({"role": "user", "content": "hola"}));
        assert_eq!(m[3]["role"], "assistant");
        let req = &srv.requests()[0];
        assert_eq!(req.json()["messages"].as_array().unwrap().len(), 3);
        assert_eq!(req.header("x-api-key").as_deref(), Some("sk-test"));
        // plan mode: solo tools de lectura y prompt envuelto
        tools::clear();
        let (rc, out) = plan_capture("migrar a X");
        assert_eq!((rc, out.as_str()), (0, "hola!\n"));
        let req = srv.requests().last().unwrap().json();
        assert!(req["messages"][0]["content"].as_str().unwrap().starts_with("Plan mode (read-only): "));
        let names: Vec<String> = req["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(names, vec!["read_file", "grep_search", "glob_files", "web_fetch"]);
        assert!(tools::list().is_empty(), "plan limpia el registro");
        assert_eq!(plan_capture("").0, 2);
        assert_eq!(run_capture("").0, 2);
        set_repl_session("");
        clean();
        tools::clear();
    }

    // hf_agent_apply_mode
    #[test]
    fn apply_mode_cases() {
        let _g = test_env_lock();
        clean();
        apply_mode();
        assert_eq!(env("CODER_YES"), "0", "modo safe por defecto");
        std::env::remove_var("CODER_YES");
        config::set(".mode", "auto");
        apply_mode();
        assert_eq!(env("CODER_YES"), "1");
        std::env::remove_var("CODER_YES");
        config::set(".mode", "safe");
        set("CODER_YES", "1");
        apply_mode();
        assert_eq!(env("CODER_YES"), "1", "--yes gana");
        set("HIVEFLOW_UNATTENDED", "list");
        apply_mode();
        assert_eq!(env("CODER_YES"), "0", "lista desatendida gana a --yes");
        std::env::remove_var("HIVEFLOW_UNATTENDED");
        clean();
    }
}
