//! Port de lib/core/llm.sh — chat directo por API (sin CLIs): `/llm` (elegir
//! proveedor + key + modelo) y `/ask` (consulta directa).
//!
//! `/ask` usa los mismos endpoints que bash. Bash no tenía override de URL para
//! claude/chatgpt/gemini; para poder probar sin red, Rust acepta (solo pruebas)
//! `HF_ASK_ANTHROPIC_URL`, `HF_ASK_OPENAI_URL` y `HF_ASK_GEMINI_BASE`.
use crate::core::{auth, config, i18n::{is_es, t}, ui};
use serde_json::{json, Value};
use std::io::{IsTerminal, Write};
use std::time::Duration;

/// hf_llm_provider
pub fn provider() -> String { config::get_str(".llm.provider") }

/// `read -r [-s] -p prompt`: el prompt va a stderr y solo con stdin TTY.
fn read_prompt(prompt: &str, secret: bool) -> String {
    if std::io::stdin().is_terminal() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        if secret {
            let _ = crossterm::terminal::enable_raw_mode();
            let mut s = String::new();
            loop {
                match crossterm::event::read() {
                    Ok(crossterm::event::Event::Key(k)) if k.kind == crossterm::event::KeyEventKind::Press => match k.code {
                        crossterm::event::KeyCode::Enter => break,
                        crossterm::event::KeyCode::Backspace => { s.pop(); }
                        crossterm::event::KeyCode::Char(c) => s.push(c),
                        _ => {}
                    },
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let _ = crossterm::terminal::disable_raw_mode();
            return s;
        }
    }
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    s.trim_end_matches(['\n', '\r']).to_string()
}

/// hf_llm_setup (/llm): elige proveedor, guarda key y modelo en `.llm.*`.
pub fn setup() -> i32 {
    println!();
    if is_es() {
        println!("  {}Proveedor LLM para /ask y el agente nativo{}", ui::BOLD, ui::RESET);
        println!();
        println!("  1) hiveflow — usa tu cuenta Hiveflow (créditos de tu plan, sin API key)");
        println!("  2) claude   (Anthropic, tu propia API key)");
        println!("  3) chatgpt  (OpenAI, tu propia API key)");
        println!("  4) gemini   (Google, tu propia API key)");
        println!("  5) ollama   (modelos open-source locales vía Ollama, sin API key)");
    } else {
        println!("  {}LLM provider for /ask and the native agent{}", ui::BOLD, ui::RESET);
        println!();
        println!("  1) hiveflow — use your Hiveflow account (plan credits, no API key)");
        println!("  2) claude   (Anthropic, your own API key)");
        println!("  3) chatgpt  (OpenAI, your own API key)");
        println!("  4) gemini   (Google, your own API key)");
        println!("  5) ollama   (local open-source models via Ollama, no API key)");
    }
    println!();
    let choice = read_prompt(&format!("  {}", t("Provider [1-5]: ", "Proveedor [1-5]: ")), false);
    let provider = match choice.as_str() {
        "1" => "hiveflow", "2" => "claude", "3" => "chatgpt", "4" => "gemini", "5" => "ollama",
        _ => { ui::err(&t("Invalid option.", "Opción inválida.")); return 1; }
    };
    let or = |v: String, d: &str| if v.is_empty() { d.to_string() } else { v };
    if provider == "hiveflow" {
        if !auth::is_ok() {
            ui::err(&t("You need to connect your account first: /login", "Necesitas conectar tu cuenta primero: /login"));
            return 1;
        }
        let dm = config::default_model("hiveflow");
        let model = or(read_prompt(&format!("  {}", if is_es() { format!("Modelo [{dm}]: ") } else { format!("Model [{dm}]: ") }), false), &dm);
        config::set(".llm.provider", "hiveflow");
        config::del(".llm.key");
        config::set(".llm.model", &model);
        ui::ok(&if is_es() { format!("LLM vía cuenta Hiveflow · {model} (los tokens corren por tu plan)") }
               else { format!("LLM via Hiveflow account · {model} (tokens are billed to your plan)") });
        return 0;
    }
    if provider == "ollama" {
        let url = or(read_prompt(&format!("  {}", t("Ollama URL [http://127.0.0.1:11434]: ", "URL de Ollama [http://127.0.0.1:11434]: ")), false), "http://127.0.0.1:11434");
        let model = or(read_prompt(&format!("  {}", t("Model [qwen3:8b] (ollama list): ", "Modelo [qwen3:8b] (ollama list): ")), false), "qwen3:8b");
        config::set(".llm.provider", "ollama");
        config::del(".llm.key");
        config::set(".llm.url", &url);
        config::set(".llm.model", &model);
        let listed = reqwest::blocking::Client::builder().timeout(Duration::from_secs(5)).build().ok()
            .and_then(|c| c.get(format!("{}/api/tags", url.trim_end_matches('/'))).send().ok())
            .and_then(|r| r.json::<Value>().ok())
            .map(|v| v["models"].as_array().map(|a| a.iter().any(|m| m["name"] == json!(model) || m["model"] == json!(model))).unwrap_or(false))
            .unwrap_or(false);
        if listed {
            ui::ok(&if is_es() { format!("LLM local vía Ollama · {model} @ {url}") } else { format!("Local LLM via Ollama · {model} @ {url}") });
        } else {
            ui::warn(&if is_es() { format!("Guardado, pero {url} no lista '{model}' (¿corre Ollama? ollama pull {model})") }
                     else { format!("Saved, but {url} does not list '{model}' (is Ollama running? ollama pull {model})") });
        }
        return 0;
    }
    let key = read_prompt(&format!("  {}", if is_es() { format!("API key de {provider}: ") } else { format!("{provider} API key: ") }), true);
    println!();
    if key.is_empty() { ui::err(&t("Empty key.", "Key vacía.")); return 1; }
    let dm = config::default_model(provider);
    let model = or(read_prompt(&format!("  {}", if is_es() { format!("Modelo [{dm}]: ") } else { format!("Model [{dm}]: ") }), false), &dm);
    config::set(".llm.provider", provider);
    config::set(".llm.key", &key);
    config::set(".llm.model", &model);
    ui::ok(&if is_es() { format!("Chat API configurado: {provider} · {model}") } else { format!("Chat API configured: {provider} · {model}") });
    0
}

fn post(url: &str, headers: &[(&str, String)], body: &Value, secs: u64) -> String {
    let Ok(c) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(secs))
        .default_headers(crate::core::api::lang_headers()).build() else { return String::new() };
    let mut r = c.post(url);
    for (k, v) in headers { r = r.header(*k, v); }
    let Ok(resp) = r.body(body.to_string()).send() else { return String::new() };
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    crate::core::api::check_switch(status, &text);
    text
}

fn truthy(v: Option<&Value>) -> Option<&Value> {
    match v { None | Some(Value::Null) | Some(Value::Bool(false)) => None, x => x }
}
fn raw(v: &Value) -> String { match v { Value::String(s) => s.clone(), o => o.to_string() } }

/// `jq -r '<ok> // ("ERROR: " + (<errs…> // $u))'` sobre la respuesta.
/// Cuerpo vacío → nada (rc 0); JSON inválido → rc 2 como jq.
fn print_answer(body: &str, ok: &[&str], errs: &[&str]) -> i32 {
    if body.trim().is_empty() { return 0; }
    let Ok(v) = serde_json::from_str::<Value>(body.trim()) else {
        eprintln!("jq: error (at <stdin>:0): Cannot parse response as JSON");
        return 2;
    };
    for p in ok { if let Some(x) = truthy(v.pointer(p)) { println!("{}", raw(x)); return 0; } }
    let u = t("unexpected response", "respuesta inesperada");
    let e = errs.iter().find_map(|p| truthy(v.pointer(p)).map(raw)).unwrap_or(u);
    println!("ERROR: {e}");
    0
}

fn env_or(k: &str, d: &str) -> String { std::env::var(k).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| d.to_string()) }

/// hf_ask <pregunta> (/ask): consulta directa al proveedor configurado.
pub fn ask(q: &str) -> i32 {
    let provider = config::get_str(".llm.provider");
    let mut key = config::get_str(".llm.key");
    if provider.is_empty() || (key.is_empty() && provider != "hiveflow" && provider != "ollama") {
        ui::warn(&t("Chat API not configured. Run /llm first.", "Chat API sin configurar. Usa /llm primero."));
        return 1;
    }
    let model = config::get_str(".llm.model");
    let or = |v: &str, d: String| if v.is_empty() { d } else { v.to_string() };
    let msgs = json!([{"role": "user", "content": q}]);
    match provider.as_str() {
        "hiveflow" => {
            key = auth::token();
            if key.is_empty() { ui::err(&t("No Hiveflow session. Run /login first.", "Sin sesión Hiveflow. Usa /login primero.")); return 1; }
            let body = json!({"model": config::hiveflow_model(&model), "max_tokens": 4096, "messages": msgs});
            let r = post(&format!("{}/api/cli/llm/v1/messages", auth::api_url()), &[("x-api-key", key), ("content-type", "application/json".into())], &body, 120);
            // el backend responde sus errores (401, 403, 429) con `message` arriba
            print_answer(&r, &["/content/0/text"], &["/error/message", "/message", "/error"])
        }
        "claude" => {
            let body = json!({"model": or(&model, config::default_model("claude")), "max_tokens": 4096, "messages": msgs});
            let r = post(&env_or("HF_ASK_ANTHROPIC_URL", "https://api.anthropic.com/v1/messages"),
                         &[("x-api-key", key), ("anthropic-version", "2023-06-01".into()), ("content-type", "application/json".into())], &body, 120);
            print_answer(&r, &["/content/0/text"], &["/error/message"])
        }
        "chatgpt" => {
            let body = json!({"model": or(&model, "gpt-4o".into()), "messages": msgs});
            let r = post(&env_or("HF_ASK_OPENAI_URL", "https://api.openai.com/v1/chat/completions"),
                         &[("Authorization", format!("Bearer {key}")), ("Content-Type", "application/json".into())], &body, 120);
            print_answer(&r, &["/choices/0/message/content"], &["/error/message"])
        }
        "ollama" => {
            let mut url = env_or("HIVEFLOW_LLM_URL", &config::get_str(".llm.url"));
            if url.is_empty() { url = "http://127.0.0.1:11434".into(); }
            if !url.ends_with("/v1/chat/completions") { url = format!("{}/v1/chat/completions", url.trim_end_matches('/')); }
            let body = json!({"model": or(&model, "qwen3:8b".into()), "messages": msgs});
            let r = post(&url, &[("Authorization", format!("Bearer {}", or(&key, "ollama".into()))), ("Content-Type", "application/json".into())], &body, 300);
            print_answer(&r, &["/choices/0/message/content"], &["/error/message", "/error"])
        }
        "gemini" => {
            let base = env_or("HF_ASK_GEMINI_BASE", "https://generativelanguage.googleapis.com/v1beta");
            let body = json!({"contents": [{"parts": [{"text": q}]}]});
            let r = post(&format!("{base}/models/{}:generateContent?key={key}", or(&model, "gemini-2.5-pro".into())),
                         &[("Content-Type", "application/json".into())], &body, 120);
            print_answer(&r, &["/candidates/0/content/parts/0/text"], &["/error/message"])
        }
        p => {
            ui::err(&if is_es() { format!("Proveedor desconocido: {p} (usa /llm)") } else { format!("Unknown provider: {p} (run /llm)") });
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tool_calling::{mock, test_env_lock};

    // /ask: payload y extracción por proveedor (no había suite bash; cubre hf_ask)
    #[test]
    fn ask_providers() {
        let _g = test_env_lock();
        let _ = config::save(&json!({}));
        assert_eq!(ask("hola"), 1, "sin configurar");
        let srv = mock::start(vec![r#"{"content":[{"type":"text","text":"respuesta"}]}"#.into()]);
        std::env::set_var("HF_ASK_ANTHROPIC_URL", format!("{}/v1/messages", srv.url));
        let _ = config::save(&json!({"llm": {"provider": "claude", "key": "sk-a", "model": "m1"}}));
        assert_eq!(ask("di \"hola\""), 0);
        let r = &srv.requests()[0];
        assert_eq!(r.body, r#"{"model":"m1","max_tokens":4096,"messages":[{"role":"user","content":"di \"hola\""}]}"#);
        assert_eq!(r.header("x-api-key").as_deref(), Some("sk-a"));
        assert_eq!(r.header("anthropic-version").as_deref(), Some("2023-06-01"));
        let srv2 = mock::start(vec![r#"{"error":{"message":"bad"}}"#.into()]);
        std::env::set_var("HF_ASK_OPENAI_URL", &srv2.url);
        let _ = config::save(&json!({"llm": {"provider": "chatgpt", "key": "sk-o"}}));
        assert_eq!(ask("x"), 0);
        assert_eq!(srv2.requests()[0].body, r#"{"model":"gpt-4o","messages":[{"role":"user","content":"x"}]}"#);
        let srv3 = mock::start(vec![r#"{"candidates":[{"content":{"parts":[{"text":"g"}]}}]}"#.into()]);
        std::env::set_var("HF_ASK_GEMINI_BASE", &srv3.url);
        let _ = config::save(&json!({"llm": {"provider": "gemini", "key": "gk"}}));
        assert_eq!(ask("y"), 0);
        assert_eq!(srv3.requests()[0].path, "/models/gemini-2.5-pro:generateContent?key=gk");
        let _ = config::save(&json!({"llm": {"provider": "zzz", "key": "k"}}));
        assert_eq!(ask("y"), 1);
        for k in ["HF_ASK_ANTHROPIC_URL", "HF_ASK_OPENAI_URL", "HF_ASK_GEMINI_BASE"] { std::env::remove_var(k); }
        let _ = config::save(&json!({}));
    }
}
