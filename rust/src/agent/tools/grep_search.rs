//! Port de lib/agent/tools/grep_search.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "grep_search", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "grep_search: not implemented") }

pub fn register() { reg("grep_search", definition(), Arc::new(handler)); }
