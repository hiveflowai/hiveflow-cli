//! Port de lib/agent/tools/read_file.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "read_file", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "read_file: not implemented") }

pub fn register() { reg("read_file", definition(), Arc::new(handler)); }
