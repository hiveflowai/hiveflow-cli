//! Port de lib/agent/mcp_client.sh — PENDIENTE (grupo tools).
#![allow(unused)]

/// mcp_autoconnect_enabled_servers: conecta los servers `enabled: true` del config MCP.
pub fn autoconnect_enabled_servers() {}

/// mcp_register_all_tools: registra cada tool MCP conectada como proxy en `agent::tools`.
pub fn register_all_tools() {}

/// mcp_cli (/mcp …)
pub fn cli(args: &[String]) -> i32 { crate::not_implemented("mcp_client::cli") }
