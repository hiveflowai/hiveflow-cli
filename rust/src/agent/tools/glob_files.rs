//! Port de lib/agent/tools/glob_files.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "glob_files", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "glob_files: not implemented") }

pub fn register() { reg("glob_files", definition(), Arc::new(handler)); }
