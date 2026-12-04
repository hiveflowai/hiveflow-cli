//! Port de lib/agent/tools/subagent.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "subagent", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "subagent: not implemented") }

pub fn register() { reg("subagent", definition(), Arc::new(handler)); }
