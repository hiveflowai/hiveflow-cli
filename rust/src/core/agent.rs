//! Port de lib/core/agent.sh — PENDIENTE (grupo engine).
#![allow(unused)]

/// hf_agent_repl [session_id]
pub fn repl(args: &[String]) -> i32 { crate::not_implemented("agent::repl") }

/// hf_agent_run <prompt>: imprime la respuesta a stdout.
pub fn run(args: &[String]) -> i32 {
    let (rc, out) = run_capture(&args.join(" "));
    if !out.is_empty() { println!("{out}"); }
    rc
}

/// hf_agent_plan <prompt>
pub fn plan(args: &[String]) -> i32 {
    let (rc, out) = plan_capture(&args.join(" "));
    if !out.is_empty() { println!("{out}"); }
    rc
}

/// Corre el agente one-shot y devuelve (rc, respuesta) sin imprimirla
/// (lo que en bash es `$(hf_agent_run "$p")`). El progreso de tools va a stderr.
pub fn run_capture(prompt: &str) -> (i32, String) { (crate::not_implemented("agent::run_capture"), String::new()) }

pub fn plan_capture(prompt: &str) -> (i32, String) { (crate::not_implemented("agent::plan_capture"), String::new()) }

/// hf_agent_available: hay proveedor/llave para el agente nativo.
pub fn available() -> bool { false }

