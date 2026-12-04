//! Registro de tools del agente (contrato de lib/agent/tool_calling.sh):
//! cada tool tiene una definición JSON (formato canónico de Anthropic:
//! {name, description, input_schema}) y un handler que recibe el input JSON y
//! devuelve (stdout, stderr, rc) igual que `tool_<name>_handler` en bash. Lo que
//! en bash el handler escribe a stderr (mensajes de error, `DENIED: …`) queda en
//! `ToolOutput.stderr`: el loop agentic de bash le pasa al LLM `stdout+stderr`
//! (`dispatch_tool … 2>&1`) y el hook tool_post solo `stdout`. Usa
//! `ToolOutput::combined()` para lo que ve el LLM. Lo que es solo para el usuario
//! (streaming en vivo de bash_exec, prompts de permisos) sí va directo a stderr.
//!
//! La orquestación (hooks pre/post, paralelismo, permisos) vive en
//! `agent::tool_calling`; este módulo solo es el registro y los handlers.
use serde_json::Value;
use std::sync::{Arc, RwLock};

pub mod bash_exec;
pub mod edit_file;
pub mod glob_files;
pub mod grep_search;
pub mod hiveflow_mode;
pub mod read_file;
pub mod util;
pub mod subagent;
pub mod web_fetch;
pub mod write_file;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolOutput {
    pub stdout: String,
    pub rc: i32,
    /// Lo que el handler de bash escribía a stderr (con sus saltos de línea).
    pub stderr: String,
}

impl ToolOutput {
    pub fn ok(s: impl Into<String>) -> Self { Self { stdout: s.into(), rc: 0, stderr: String::new() } }
    pub fn fail(rc: i32, s: impl Into<String>) -> Self { Self { stdout: s.into(), rc, stderr: String::new() } }
    /// Error con mensaje a "stderr" (`echo "msg" >&2; return rc`). Añade el salto de línea.
    pub fn err(rc: i32, msg: impl AsRef<str>) -> Self {
        Self { stdout: String::new(), rc, stderr: format!("{}\n", msg.as_ref()) }
    }
    /// stdout + stderr, lo que el loop agentic de bash captura con `2>&1`.
    pub fn combined(&self) -> String { format!("{}{}", self.stdout, self.stderr) }
}

pub type Handler = Arc<dyn Fn(&Value) -> ToolOutput + Send + Sync>;

#[derive(Clone)]
pub struct Tool {
    pub name: String,
    pub definition: Value,
    pub handler: Handler,
}

static REGISTRY: RwLock<Vec<Tool>> = RwLock::new(Vec::new());

/// register_tool: sin duplicados (el segundo registro del mismo nombre se ignora).
pub fn register(name: &str, definition: Value, handler: Handler) {
    let mut r = REGISTRY.write().unwrap();
    if r.iter().any(|t| t.name == name) { return; }
    r.push(Tool { name: name.to_string(), definition, handler });
}

pub fn unregister(name: &str) {
    REGISTRY.write().unwrap().retain(|t| t.name != name);
}

pub fn get(name: &str) -> Option<Tool> {
    REGISTRY.read().unwrap().iter().find(|t| t.name == name).cloned()
}

pub fn definition(name: &str) -> Option<Value> { get(name).map(|t| t.definition) }

/// get_all_tool_definitions_json
pub fn all_definitions() -> Value {
    Value::Array(REGISTRY.read().unwrap().iter().map(|t| t.definition.clone()).collect())
}

/// list_registered_tools
pub fn list() -> Vec<String> { REGISTRY.read().unwrap().iter().map(|t| t.name.clone()).collect() }

pub fn clear() { REGISTRY.write().unwrap().clear(); }

/// Llama al handler sin hooks. Input vacío → `{}`.
pub fn call_handler(name: &str, input: &Value) -> Option<ToolOutput> {
    let t = get(name)?;
    let input = if input.is_null() { Value::Object(Default::default()) } else { input.clone() };
    Some((t.handler)(&input))
}

/// register_tool <name> para las tools nativas. false si el nombre no existe.
/// El orden y el set por defecto (CODER_AGENT_TOOLS, hiveflow_mode con sesión)
/// los decide `agent::tool_calling`, igual que `_register_agentic_tools`.
pub fn register_named(name: &str) -> bool {
    match name {
        "read_file" => read_file::register(),
        "write_file" => write_file::register(),
        "edit_file" => edit_file::register(),
        "glob_files" => glob_files::register(),
        "grep_search" => grep_search::register(),
        "bash_exec" => bash_exec::register(),
        "web_fetch" => web_fetch::register(),
        "subagent" => subagent::register(),
        "hiveflow_mode" => hiveflow_mode::register(),
        _ => return false,
    }
    true
}
