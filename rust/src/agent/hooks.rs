//! Port de lib/agent/hooks.sh — PENDIENTE (grupo tools).
#![allow(unused)]

/// hooks_run <event> <tool> [input_json] [exit_code] [output]
/// 0 ok (los fallos de hooks nunca se propagan), 2 solo con entradas inválidas.
pub fn run(event: &str, tool: &str, input_json: &str, exit_code: Option<i32>, output: Option<&str>) -> i32 { 0 }

/// hooks_cli (/hooks …)
pub fn cli(args: &[String]) -> i32 { crate::not_implemented("hooks::cli") }
