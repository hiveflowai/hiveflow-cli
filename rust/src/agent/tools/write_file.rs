//! Port de lib/agent/tools/write_file.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "write_file", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "write_file: not implemented") }

pub fn register() { reg("write_file", definition(), Arc::new(handler)); }
