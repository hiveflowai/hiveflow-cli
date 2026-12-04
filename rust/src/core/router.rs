//! Port de lib/core/router.sh — tipo de tarea → mejor tool disponible.
use crate::core::{agent, tools};

/// hf_routing_chain <tipo>
pub fn routing_chain(task_type: &str) -> &'static str {
    match task_type {
        "complex-refactor" => "claude:native:aider:codex",
        "large-analysis" => "claude:native:gemini",
        "quick-fix" => "aider:codex:claude:native",
        "documentation" => "claude:native:gemini",
        "security-audit" => "claude:native",
        "test-generation" => "claude:aider:native",
        "research" => "claude:native:gemini",
        "new-feature" => "claude:aider:native",
        _ => "claude:native:codex:aider:gemini",
    }
}

/// hf_infer_task_type <texto>: keywords es/en, mismo orden que el `case` de bash.
pub fn infer_task_type(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let any = |ks: &[&str]| ks.iter().any(|k| t.contains(k));
    if any(&["securit", "segurid", "audit", "vulnerab"]) { "security-audit" }
    else if any(&["test", "prueba", "spec"]) { "test-generation" }
    else if any(&["document", "readme", "docs"]) { "documentation" }
    else if any(&["refactor", "reestructur", "migra"]) { "complex-refactor" }
    else if any(&["investig", "research", "explora"]) { "research" }
    else if any(&["analiz", "analy", "revisa", "review"]) { "large-analysis" }
    else if any(&["arregla", "fix", "bug", "corrige", "hotfix"]) { "quick-fix" }
    else if any(&["implementa", "feature", "crea", "nueva", "new"]) { "new-feature" }
    else { "default" }
}

/// Núcleo de hf_route con los predicados inyectables (para pruebas).
pub fn route_with(task_type: &str, installed: &dyn Fn(&str) -> bool, native: &dyn Fn() -> bool) -> Option<String> {
    for c in routing_chain(task_type).split(':') {
        if c == "native" {
            if native() { return Some("native".into()); }
        } else if installed(c) {
            return Some(c.into());
        }
    }
    for tl in tools::TOOLS {
        if installed(tl) { return Some(tl.into()); }
    }
    if native() { return Some("native".into()); }
    None
}

/// hf_route [tipo]: primer candidato disponible (vacío = None).
pub fn route(task_type: &str) -> Option<String> {
    let tt = if task_type.is_empty() { "default" } else { task_type };
    route_with(tt, &tools::tool_installed, &agent::available)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn infer() {
        assert_eq!(infer_task_type("Audita la SEGURIDAD"), "security-audit");
        assert_eq!(infer_task_type("write tests"), "test-generation");
        assert_eq!(infer_task_type("update README"), "documentation");
        assert_eq!(infer_task_type("refactoriza esto"), "complex-refactor");
        assert_eq!(infer_task_type("investiga"), "research");
        assert_eq!(infer_task_type("revisa el pr"), "large-analysis");
        assert_eq!(infer_task_type("fix the bug"), "quick-fix");
        assert_eq!(infer_task_type("crea una feature"), "new-feature");
        assert_eq!(infer_task_type("hola"), "default");
    }
    #[test]
    fn route_chain() {
        let only = |set: &'static [&'static str]| move |t: &str| set.contains(&t);
        assert_eq!(route_with("security-audit", &only(&["claude"]), &|| false).as_deref(), Some("claude"));
        assert_eq!(route_with("security-audit", &only(&["aider"]), &|| true).as_deref(), Some("native"));
        assert_eq!(route_with("security-audit", &only(&["aider"]), &|| false).as_deref(), Some("aider"));
        assert_eq!(route_with("quick-fix", &only(&["codex", "claude"]), &|| true).as_deref(), Some("codex"));
        assert_eq!(route_with("x", &only(&[]), &|| false), None);
        assert_eq!(route_with("x", &only(&[]), &|| true).as_deref(), Some("native"));
    }
}
