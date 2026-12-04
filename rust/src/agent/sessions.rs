//! Port de lib/agent/sessions.sh — PENDIENTE (grupo engine).
#![allow(unused)]
use std::path::PathBuf;

pub fn dir() -> PathBuf { PathBuf::new() }
pub fn exists(id: &str) -> bool { false }
/// sessions_cli (/sessions …)
pub fn cli(args: &[String]) -> i32 { crate::not_implemented("sessions::cli") }
