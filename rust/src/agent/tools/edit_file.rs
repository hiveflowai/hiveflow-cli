//! Port de lib/agent/tools/edit_file.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "edit_file", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "edit_file: not implemented") }

pub fn register() { reg("edit_file", definition(), Arc::new(handler)); }
