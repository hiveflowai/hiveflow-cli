//! Port de lib/agent/permissions.sh — PENDIENTE (grupo tools).
#![allow(unused)]

/// check_permission <tool> <resource> → 0 allow, 1 deny, 2 needs-confirm.
/// El motivo queda en `last_reason()` (PERMISSION_REASON en bash).
pub fn check(tool: &str, resource: &str) -> i32 { 2 }

pub fn last_reason() -> String { String::new() }

/// confirm_permission <tool> <resource> [<yes_flag>] → true = aprobado.
/// yes=true auto-aprueba (nunca salta hard deny / deny del usuario).
/// Sin TTY + needs-confirm → deny.
pub fn confirm(tool: &str, resource: &str, yes: bool) -> bool { false }

/// permissions_cli (/permissions …)
pub fn cli(args: &[String]) -> i32 { crate::not_implemented("permissions::cli") }
