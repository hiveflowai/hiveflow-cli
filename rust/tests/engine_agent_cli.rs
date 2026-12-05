//! Pruebas de caja negra del grupo engine: corren el binario `hiveflow` con un
//! HOME/config aislados y un LLM falso local (sin red, sin llaves reales).
//! Portan los casos de tests/test_modo_agentico_interactivo.sh,
//! tests/test_sessions_integration.sh y el uso de `hiveflow agent` (one-shot,
//! --json, --plan, --session) de tests/test_hiveflow_agent.sh.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
struct Req { path: String, headers: Vec<(String, String)>, body: String }
impl Req {
    fn json(&self) -> Value { serde_json::from_str(&self.body).unwrap_or(Value::Null) }
    fn header(&self, k: &str) -> Option<String> { self.headers.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()) }
}

struct Mock { url: String, reqs: Arc<Mutex<Vec<Req>>> }
impl Mock { fn requests(&self) -> Vec<Req> { self.reqs.lock().unwrap().clone() } }

/// LLM falso: responde en orden (la última se repite) y registra peticiones.
fn mock(responses: Vec<String>) -> Mock {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let reqs = Arc::new(Mutex::new(vec![]));
    let r2 = reqs.clone();
    std::thread::spawn(move || {
        let mut i = 0usize;
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut rd = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            if rd.read_line(&mut first).is_err() { continue; }
            let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
            let (mut headers, mut len) = (vec![], 0usize);
            loop {
                let mut h = String::new();
                if rd.read_line(&mut h).unwrap_or(0) == 0 { break; }
                let h = h.trim_end().to_string();
                if h.is_empty() { break; }
                if let Some((k, v)) = h.split_once(':') {
                    let k = k.trim().to_ascii_lowercase();
                    if k == "content-length" { len = v.trim().parse().unwrap_or(0); }
                    headers.push((k, v.trim().to_string()));
                }
            }
            let mut body = vec![0u8; len];
            let _ = rd.read_exact(&mut body);
            r2.lock().unwrap().push(Req { path, headers, body: String::from_utf8_lossy(&body).to_string() });
            let resp = responses[i.min(responses.len() - 1)].clone();
            i += 1;
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp.len(), resp);
        }
    });
    Mock { url, reqs }
}

struct Sandbox { _td: tempfile::TempDir, root: PathBuf }
impl Sandbox {
    fn new() -> Self {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().to_path_buf();
        for d in ["home", "cfg", "engine", "work"] { std::fs::create_dir_all(root.join(d)).unwrap(); }
        std::fs::write(root.join("cfg/config.json"), "{}").unwrap();
        Sandbox { _td: td, root }
    }
    fn sessions(&self) -> PathBuf { self.root.join("engine/sessions") }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hiveflow"));
        c.args(args).current_dir(self.root.join("work"))
            .env("HOME", self.root.join("home"))
            .env("HF_CONFIG_DIR", self.root.join("cfg")).env("HIVEFLOW_CONFIG_DIR", self.root.join("cfg"))
            .env("HF_CONFIG_FILE", self.root.join("cfg/config.json"))
            .env("HIVEFLOW_ENGINE_DIR", self.root.join("engine"))
            .env("HIVEFLOW_API_URL", "http://127.0.0.1:9")
            .env("HIVEFLOW_NO_UPDATE", "1").env("HIVEFLOW_NO_PROJECT_CONTEXT", "1").env("HIVEFLOW_LANG", "en")
            .env("CODER_AGENT_TOOLS", "read_file");
        for k in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY", "ANTHROPIC_MESSAGES_URL", "OPENAI_CHAT_COMPLETIONS_URL",
                  "GEMINI_BASE_URL", "HIVEFLOW_LLM_PROVIDER", "HIVEFLOW_LLM_KEY", "HIVEFLOW_LLM_MODEL", "HIVEFLOW_LLM_URL",
                  "CODER_SYSTEM_PROMPT", "CODER_TOKENS_IN", "CODER_TOKENS_OUT", "CODER_YES", "CODER_SESSIONS_DIR"] {
            c.env_remove(k);
        }
        c
    }
    fn claude(&self, m: &Mock, args: &[&str]) -> Command {
        let mut c = self.cmd(args);
        c.env("HIVEFLOW_LLM_PROVIDER", "claude").env("HIVEFLOW_LLM_KEY", "sk-test")
            .env("ANTHROPIC_MESSAGES_URL", format!("{}/v1/messages", m.url));
        c
    }
}

struct Out { rc: i32, stdout: String, stderr: String }
fn run(mut c: Command, stdin: &str) -> Out {
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut ch = c.spawn().unwrap();
    ch.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = ch.wait_with_output().unwrap();
    Out { rc: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).into(), stderr: String::from_utf8_lossy(&o.stderr).into() }
}

fn a_text(t: &str) -> String { json!({"content": [{"type": "text", "text": t}], "stop_reason": "end_turn", "usage": {"input_tokens": 7, "output_tokens": 3}}).to_string() }

fn session_ids(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default()
}

// hiveflow agent --json "prompt" → sobre {ok, exit, response, tokens_*}
#[test]
fn agent_json_envelope() {
    let sb = Sandbox::new();
    let m = mock(vec![json!({"content": [{"type": "text", "text": "pienso"}, {"type": "tool_use", "id": "t1", "name": "ghost", "input": {"path": "x"}}], "stop_reason": "tool_use", "usage": {"input_tokens": 5, "output_tokens": 1}}).to_string(),
                      a_text("respuesta final")]);
    let mut c = sb.claude(&m, &["agent", "--json", "hola", "mundo"]);
    c.env("CODER_AGENT_TRACE", "1");
    let o = run(c, "");
    assert_eq!(o.rc, 0, "{}", o.stderr);
    assert!(o.stderr.contains("⏺\x1b[0m ghost \x1b[2mx\x1b[0m"), "trace de tools: {:?}", o.stderr);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v, json!({"ok": true, "exit": 0, "response": "pienso\nrespuesta final\n", "tokens_in": 12, "tokens_out": 4}));
    let r = m.requests();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].path, "/v1/messages");
    assert_eq!(r[0].json()["messages"], json!([{"role": "user", "content": "hola mundo"}]));
    assert_eq!(r[0].json()["max_tokens"], 16384, "política de hiveflow");
    assert_eq!(r[0].json()["model"], "claude-sonnet-4-6");
    assert_eq!(r[1].json()["messages"][2]["content"][0]["content"], "dispatch_tool: tool not registered: ghost");
}

// hiveflow agent "prompt": stdout = respuesta; sin proveedor → exit 1
#[test]
fn agent_oneshot_and_errors() {
    let sb = Sandbox::new();
    let m = mock(vec![a_text("hola!")]);
    let o = run(sb.claude(&m, &["agent", "--yes", "di hola"]), "");
    assert_eq!((o.rc, o.stdout.as_str()), (0, "hola!\n"));
    let o = run(sb.cmd(&["agent", "x"]), "");
    assert_eq!(o.rc, 1);
    assert!(o.stderr.contains("The native agent needs a provider + API key"), "{}", o.stderr);
    let o = run(sb.cmd(&["agent", "--json", "x"]), "");
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v, json!({"ok": false, "exit": 1, "response": "", "tokens_in": 0, "tokens_out": 0}));
    let mut c = sb.claude(&m, &["agent", "x"]);
    c.env("ANTHROPIC_MESSAGES_URL", "http://127.0.0.1:9/v1/messages");
    assert_eq!(run(c, "").rc, 1, "API inaccesible");
}

// --plan: tools de solo lectura y prompt envuelto
#[test]
fn agent_plan_mode() {
    let sb = Sandbox::new();
    let m = mock(vec![a_text("1. paso")]);
    let mut c = sb.claude(&m, &["agent", "--plan", "migrar"]);
    c.env_remove("CODER_AGENT_TOOLS");
    let o = run(c, "");
    assert_eq!((o.rc, o.stdout.as_str()), (0, "1. paso\n"));
    let p = m.requests()[0].json();
    assert_eq!(p["messages"][0]["content"], "Plan mode (read-only): explore what you need and produce a step-by-step implementation plan. You may NOT edit or execute anything. Task: migrar");
    let names: Vec<&str> = p["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap_or("")).collect();
    assert_eq!(names, vec!["read_file", "grep_search", "glob_files", "web_fetch"]);
}

// proveedores ollama (OpenAI-compatible) y hiveflow (proxy /api/cli/llm)
#[test]
fn agent_ollama_and_hiveflow_proxy() {
    let sb = Sandbox::new();
    let m = mock(vec![json!({"choices": [{"message": {"role": "assistant", "content": "local"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 2, "completion_tokens": 1}}).to_string()]);
    let mut c = sb.cmd(&["agent", "--json", "hola"]);
    c.env("HIVEFLOW_LLM_PROVIDER", "ollama").env("HIVEFLOW_LLM_URL", &m.url).env("HIVEFLOW_LLM_MODEL", "qwen3:14b");
    let o = run(c, "");
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["response"], "local\n");
    assert_eq!(v["tokens_in"], 2);
    let r = &m.requests()[0];
    assert_eq!(r.path, "/v1/chat/completions");
    assert_eq!(r.header("authorization").as_deref(), Some("Bearer ollama"));
    assert_eq!(r.json()["model"], "qwen3:14b");

    let hm = mock(vec![a_text("vía proxy")]);
    std::fs::write(sb.root.join("cfg/config.json"), json!({"llm": {"provider": "hiveflow"}, "auth": {"token": "hf_tok.1"}, "api": {"url": hm.url}}).to_string()).unwrap();
    let mut c = sb.cmd(&["agent", "hola"]);
    c.env_remove("HIVEFLOW_API_URL");
    let o = run(c, "");
    assert_eq!((o.rc, o.stdout.as_str()), (0, "vía proxy\n"), "{}", o.stderr);
    let r = &hm.requests()[0];
    assert_eq!(r.path, "/api/cli/llm/v1/messages");
    assert_eq!(r.header("x-api-key").as_deref(), Some("hf_tok.1"));
}

// modo_agentico_interactivo: comandos de control, turnos, slash, sesiones
#[test]
fn interactive_mode() {
    let sb = Sandbox::new();
    let m = mock(vec![a_text("anthropic-reply")]);
    // /help + /reset + /exit no llaman al modelo
    let o = run(sb.claude(&m, &["agent"]), "/help\n/reset\n\n   \n/exit\n");
    assert_eq!(o.rc, 0);
    assert!(o.stdout.contains("modo_agentico_interactivo — commands"));
    assert!(o.stdout.contains("/exit | /quit | /salir"));
    assert!(o.stdout.contains("Available tools: read_file, write_file"));
    assert_eq!(m.requests().len(), 0);
    for cmd in ["/quit", "/salir", "exit", "quit", "salir", ""] {
        assert_eq!(run(sb.claude(&m, &["agent"]), &format!("{cmd}\n")).rc, 0);
    }
    assert_eq!(m.requests().len(), 0);
    // comando desconocido / con uso: sin llamada
    let o = run(sb.claude(&m, &["agent"]), "/bogus\n/think\n");
    assert_eq!(o.rc, 0);
    assert!(o.stderr.contains("/think requires a topic"));
    assert_eq!(m.requests().len(), 0);
    // dos turnos: el historial se encadena; /reset vacía; slash se expande
    let o = run(sb.claude(&m, &["agent"]), "uno\ndos \"con comillas\"\n/reset\n/analyze\n");
    assert_eq!(o.rc, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "anthropic-reply\nanthropic-reply\nanthropic-reply\n");
    let r = m.requests();
    assert_eq!(r.len(), 3);
    assert_eq!(r[0].json()["messages"].as_array().unwrap().len(), 1);
    assert_eq!(r[1].json()["messages"].as_array().unwrap().len(), 3);
    assert_eq!(r[1].json()["messages"][2]["content"], "dos \"con comillas\"");
    let third = r[2].json()["messages"].clone();
    assert_eq!(third.as_array().unwrap().len(), 1, "post-/reset");
    assert!(third[0]["content"].as_str().unwrap().contains("bash_exec"));
    // la sesión quedó persistida (una por invocación con turnos)
    let ids = session_ids(&sb.sessions());
    let with_turns: Vec<&String> = ids.iter().filter(|id| {
        let m: Value = serde_json::from_str(&std::fs::read_to_string(sb.sessions().join(id).join("meta.json")).unwrap()).unwrap();
        m["turn_count"] == 3
    }).collect();
    assert_eq!(with_turns.len(), 1);
    let sid = with_turns[0].clone();
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(sb.sessions().join(&sid).join("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["provider"], "claude");
    let msgs: Value = serde_json::from_str(&std::fs::read_to_string(sb.sessions().join(&sid).join("messages.json")).unwrap()).unwrap();
    assert_eq!(msgs.as_array().unwrap().len(), 2);
    // reanudar con --session: el historial guardado viaja en la siguiente llamada
    let before = m.requests().len();
    let o = run(sb.claude(&m, &["agent", "--session", &sid]), "sigo\n");
    assert_eq!(o.rc, 0);
    let r = m.requests();
    assert_eq!(r[before].json()["messages"].as_array().unwrap().len(), 3);
    // sesión inexistente → aviso y nueva
    let o = run(sb.claude(&m, &["agent", "--session", "nope-123"]), "");
    assert!(o.stderr.contains("session not found: nope-123 — creating a new one"));
}

// interactivo con gemini y chatgpt: formato del turno del usuario
#[test]
fn interactive_providers_format() {
    let sb = Sandbox::new();
    let g = mock(vec![json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "g"}]}, "finishReason": "STOP"}]}).to_string()]);
    let mut c = sb.cmd(&["agent"]);
    c.env("HIVEFLOW_LLM_PROVIDER", "gemini").env("HIVEFLOW_LLM_KEY", "gk").env("GEMINI_BASE_URL", &g.url);
    let o = run(c, "hola\ndos\n");
    assert_eq!((o.rc, o.stdout.as_str()), (0, "g\ng\n"));
    let r = g.requests();
    assert_eq!(r[0].json()["contents"], json!([{"role": "user", "parts": [{"text": "hola"}]}]));
    assert_eq!(r[1].json()["contents"][1]["role"], "model");
    assert_eq!(r[1].json()["contents"][2]["parts"][0]["text"], "dos");
    let oa = mock(vec![json!({"choices": [{"message": {"role": "assistant", "content": "o"}, "finish_reason": "stop"}]}).to_string()]);
    let mut c = sb.cmd(&["agent"]);
    c.env("HIVEFLOW_LLM_PROVIDER", "chatgpt").env("HIVEFLOW_LLM_KEY", "ok").env("OPENAI_CHAT_COMPLETIONS_URL", &oa.url);
    let o = run(c, "hola\n");
    assert_eq!(o.rc, 0);
    assert_eq!(oa.requests()[0].json()["messages"], json!([{"role": "user", "content": "hola"}]));
    // error del adapter: avisa y sigue (rc 0 al salir)
    let bad = mock(vec![r#"{"type":"error","error":{"type":"x","message":"boom"}}"#.into()]);
    let mut c = sb.cmd(&["agent"]);
    c.env("HIVEFLOW_LLM_PROVIDER", "claude").env("HIVEFLOW_LLM_KEY", "k").env("ANTHROPIC_MESSAGES_URL", &bad.url);
    let o = run(c, "hola\n");
    assert_eq!(o.rc, 0);
    assert!(o.stderr.contains("adapter rc=1; use /reset if the history is inconsistent"), "{}", o.stderr);
}
