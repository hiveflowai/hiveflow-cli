//! Port de lib/agent/tools/hiveflow_mode.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "hiveflow_mode", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "hiveflow_mode: not implemented") }

pub fn register() { reg("hiveflow_mode", definition(), Arc::new(handler)); }
