//! Port de lib/agent/tools/web_fetch.sh — PENDIENTE.
use super::{register as reg, ToolOutput};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn definition() -> Value { json!({"name": "web_fetch", "description": "TODO", "input_schema": {"type": "object", "properties": {}}}) }

pub fn handler(_input: &Value) -> ToolOutput { ToolOutput::fail(1, "web_fetch: not implemented") }

pub fn register() { reg("web_fetch", definition(), Arc::new(handler)); }
