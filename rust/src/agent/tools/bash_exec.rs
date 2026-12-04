//! Port de lib/agent/tools/bash_exec.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "bash_exec", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "bash_exec: not implemented") }

pub fn register() { reg("bash_exec", definition(), Arc::new(handler)); }
