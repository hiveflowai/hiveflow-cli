//! Port de lib/core/update.sh — comprobación pasiva de versiones, aviso, `update` y
//! actualización automática al abrir (REPL o `remote control`).
//!
//! Canales, según dónde vive HIVEFLOW_ROOT (igual que en bash):
//!   git      — un clon (`$HIVEFLOW_ROOT/.git` existe): compara con `origin HEAD`
//!   tarball  — instalado bajo ~/.hiveflow/cli
//!   npm      — el resto: compara con la última versión de @hiveflow/cli en npm
//!
//! Apagado: HIVEFLOW_NO_AUTO_UPDATE=1 o `.update.auto = "false"` (la actualización
//! automática) y HIVEFLOW_NO_UPDATE_CHECK=1 (la comprobación en segundo plano): las
//! mismas variables que honra bash.
//!
//! [-] Diferencia intencional: la instalación de la versión nueva. Bash hace
//! `git pull` / `npm install -g` / el instalador; para el binario de Rust eso no lo
//! actualiza (habría que bajar el binario publicado de la release). Mientras no exista
//! ese canal, `apply()` no hace nada destructivo y devuelve false: la actualización
//! automática avisa que no pudo y sigue, y `hiveflow update` explica cómo actualizar.
//!
//! Solo para pruebas: `HF_NPM_REGISTRY` reemplaza la URL del registro de npm.
use crate::core::i18n::{is_es, t};
use crate::core::{config, ui};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const NPM_REGISTRY: &str = "https://registry.npmjs.org/@hiveflow%2fcli/latest";

fn registry() -> String {
    std::env::var("HF_NPM_REGISTRY").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| NPM_REGISTRY.into())
}

fn root() -> PathBuf { crate::resource_root() }

fn now() -> i64 { chrono::Utc::now().timestamp() }

fn env_secs(k: &str, default: i64) -> i64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// hf_update_channel: git | tarball | npm
pub fn hf_update_channel() -> &'static str {
    let r = root();
    if r.join(".git").exists() { return "git"; }
    let home = dirs::home_dir().map(|h| h.join(".hiveflow/cli").to_string_lossy().to_string()).unwrap_or_default();
    if !home.is_empty() && r.to_string_lossy().starts_with(&home) { "tarball" } else { "npm" }
}

/// `_hf_timeout <s> cmd…`: corre un comando con tope de tiempo; stdout si terminó bien.
fn run_timeout(secs: u64, cmd: &mut Command) -> Option<String> {
    use wait_timeout::ChildExt;
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || { let mut s = String::new(); let _ = std::io::Read::read_to_string(&mut out, &mut s); s });
    match child.wait_timeout(Duration::from_secs(secs)).ok()? {
        Some(st) => { let s = reader.join().unwrap_or_default(); if st.success() { Some(s) } else { None } }
        None => { let _ = child.kill(); let _ = child.wait(); None }
    }
}

fn git(args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(root()).args(args).env("GIT_TERMINAL_PROMPT", "0");
    c
}

fn git_out(args: &[&str]) -> String {
    git(args).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim_end().to_string()).unwrap_or_default()
}

fn remote_sha(secs: u64) -> String {
    run_timeout(secs, &mut git(&["ls-remote", "--quiet", "origin", "HEAD"]))
        .and_then(|o| o.split_whitespace().next().map(String::from)).unwrap_or_default()
}

fn npm_latest() -> String {
    crate::core::api::client(8).get(registry()).send().ok()
        .and_then(|r| r.json::<serde_json::Value>().ok())
        .map(|j| crate::core::memory::s(&j, &["version"])).unwrap_or_default()
}

/// hf_update_refresh: pregunta al origen la última versión y la guarda en la config.
/// true si obtuvo respuesta (tope de 8 s).
pub fn hf_update_refresh() -> bool {
    if hf_update_channel() == "git" {
        let sha = remote_sha(8);
        if sha.is_empty() { return false; }
        config::set(".update.remote_sha", &sha);
    } else {
        let latest = npm_latest();
        if latest.is_empty() { return false; }
        config::set(".update.latest_version", &latest);
    }
    true
}

/// `_hf_update_git_safe`: solo se toca un clon "de usuario" (rama por defecto, sin cambios).
fn git_safe() -> bool {
    let def = git_out(&["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]);
    let def = def.strip_prefix("origin/").unwrap_or(&def).to_string();
    let cur = git_out(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
    if def.is_empty() || cur != def { return false; }
    git(&["status", "--porcelain", "--untracked-files=no"]).stderr(Stdio::null()).output()
        .map(|o| o.status.success() && o.stdout.is_empty()).unwrap_or(false)
}

/// `_hf_update_apply_quiet` — [-] ver la cabecera: sin canal de binarios todavía.
fn apply() -> bool {
    // TODO(rust-port): bajar el binario de la release para esta plataforma, verificar
    // su checksum y reemplazar current_exe() de forma atómica.
    false
}

/// hf_auto_update_enabled
pub fn hf_auto_update_enabled() -> bool {
    if std::env::var("HIVEFLOW_NO_AUTO_UPDATE").as_deref() == Ok("1") { return false; }
    if config::get_str(".update.auto") == "false" { return false; }
    if hf_update_channel() == "git" && !git_safe() { return false; }
    true
}

/// Compara versiones como `sort -V` (segmentos numéricos y de texto alternados).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut v: Vec<(bool, String)> = vec![];
        for c in s.chars() {
            let d = c.is_ascii_digit();
            match v.last_mut() { Some((ld, s)) if *ld == d => s.push(c), _ => v.push((d, c.to_string())) }
        }
        v
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for i in 0..ca.len().max(cb.len()) {
        let o = match (ca.get(i), cb.get(i)) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some((true, x)), Some((true, y))) => x.trim_start_matches('0').len().cmp(&y.trim_start_matches('0').len())
                .then_with(|| x.trim_start_matches('0').cmp(y.trim_start_matches('0'))),
            (Some((_, x)), Some((_, y))) => x.cmp(y),
        };
        if o != Ordering::Equal { return o; }
    }
    Ordering::Equal
}

/// hf_update_available: la versión nueva (o el sha corto en git), si la hay.
pub fn hf_update_available() -> Option<String> {
    let cur = crate::VERSION;
    if hf_update_channel() == "git" {
        let remote = config::get_str(".update.remote_sha");
        let local = git_out(&["rev-parse", "HEAD"]);
        if !remote.is_empty() && !local.is_empty() && remote != local {
            // Si el commit remoto ya está en el historial local vamos por delante (dev).
            let ahead = git(&["merge-base", "--is-ancestor", &remote, &local]).stdout(Stdio::null()).stderr(Stdio::null())
                .status().map(|s| s.success()).unwrap_or(false);
            if ahead { return None; }
            return Some(remote.chars().take(7).collect());
        }
        return None;
    }
    let latest = config::get_str(".update.latest_version");
    if latest.is_empty() || latest == cur { return None; }
    if version_cmp(&latest, cur) != std::cmp::Ordering::Less { Some(latest) } else { None }
}

/// hf_update_notice: aviso en la bienvenida si el check cacheado encontró algo.
pub fn notice(_args: &[String]) -> i32 {
    let Some(latest) = hf_update_available() else { return 0 };
    if hf_update_channel() == "git" {
        ui::info(&if is_es() { format!("Hay una actualización (commits nuevos en origin: {latest}). Ejecuta /update") } else { format!("Update available (new commits on origin: {latest}). Run /update") });
    } else {
        let v = crate::VERSION;
        ui::info(&if is_es() { format!("Hay una actualización: v{v} → v{latest}. Ejecuta /update") } else { format!("Update available: v{v} → v{latest}. Run /update") });
    }
    0
}

/// hf_update_bg_check: comprueba en segundo plano si la última fue hace más de
/// HIVEFLOW_UPDATE_INTERVAL (86400 s). Un hilo en vez del subshell de bash.
pub fn bg_check(_args: &[String]) -> i32 {
    if std::env::var("HIVEFLOW_NO_UPDATE_CHECK").as_deref() == Ok("1") { return 0; }
    let n = now();
    let last = config::get_str(".update.checked_at");
    if let Ok(l) = last.parse::<i64>() { if n - l < env_secs("HIVEFLOW_UPDATE_INTERVAL", 86400) { return 0; } }
    config::set(".update.checked_at", &n.to_string());
    std::thread::spawn(|| {
        if hf_update_channel() == "git" {
            let sha = remote_sha(60);
            if !sha.is_empty() { config::set(".update.remote_sha", &sha); }
        } else {
            let latest = npm_latest();
            if !latest.is_empty() { config::set(".update.latest_version", &latest); }
        }
    });
    0
}

/// hf_auto_update: al abrir, si hay versión nueva, instalarla y relanzar el CLI con los
/// mismos argumentos. `["force"]` salta el tope de una comprobación por hora.
pub fn auto_update(args: &[String]) -> i32 {
    let force = args.first().map(String::as_str) == Some("force");
    if std::env::var("HF_AUTO_UPDATED").map(|v| !v.is_empty()).unwrap_or(false) { return 0; }
    if !hf_auto_update_enabled() { return 0; }
    let n = now();
    let last = config::get_str(".update.auto_checked_at");
    if !force {
        if let Ok(l) = last.parse::<i64>() { if n - l < env_secs("HIVEFLOW_AUTO_UPDATE_INTERVAL", 3600) { return 0; } }
    }
    config::set(".update.auto_checked_at", &n.to_string());
    if !hf_update_refresh() { return 0; }
    let Some(latest) = hf_update_available() else { return 0 };
    ui::info(&if is_es() { format!("Hay una versión nueva ({latest}): actualizando…") } else { format!("New version available ({latest}): updating…") });
    if !apply() {
        ui::warn(&t("Could not update automatically; continuing with the current version. Try /update", "No se pudo actualizar solo; sigo con la versión actual. Prueba /update"));
        return 0;
    }
    ui::ok(&t("Updated.", "Actualizado."));
    std::env::set_var("HF_AUTO_UPDATED", "1");
    relaunch()
}

#[cfg(unix)]
fn relaunch() -> i32 {
    use std::os::unix::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return 0 };
    let err = Command::new(exe).args(std::env::args().skip(1)).exec();
    eprintln!("hiveflow: {err}");
    0
}

#[cfg(not(unix))]
fn relaunch() -> i32 { 0 }

/// hf_update_cmd [check]
pub fn update_cmd(args: &[String]) -> i32 {
    let channel = hf_update_channel();
    if args.first().map(String::as_str) == Some("check") {
        ui::info(&t("Checking...", "Comprobando..."));
        hf_update_refresh();
        if hf_update_available().is_some() {
            notice(&[]);
        } else {
            let v = crate::VERSION;
            ui::ok(&if is_es() { format!("Estás en la última versión (v{v}, {channel}).") } else { format!("You are on the latest version (v{v}, {channel}).") });
        }
        return 0;
    }
    let r = root().to_string_lossy().to_string();
    match channel {
        "git" => ui::info(&if is_es() { format!("Actualizando desde git ({r})...") } else { format!("Updating from git ({r})...") }),
        "npm" => ui::info(&t("Updating via npm...", "Actualizando vía npm...")),
        _ => ui::info(&t("Updating via the installer...", "Actualizando vía el instalador...")),
    }
    if apply() {
        ui::ok(&t("Updated. Restart hiveflow to load the new version.", "Actualizado. Reinicia hiveflow para cargar la nueva versión."));
        return 0;
    }
    // [-] El binario de Rust aún no se actualiza solo (ver la cabecera).
    ui::err(&t("Self-update is not available yet for the native (Rust) build: reinstall the latest release.",
               "La actualización automática aún no está disponible para el binario nativo (Rust): reinstala la última versión publicada."));
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;
    #[test]
    fn sort_v() {
        assert_eq!(version_cmp("1.0.10", "1.0.9"), Greater);
        assert_eq!(version_cmp("1.0.0", "1.0.0"), Equal);
        assert_eq!(version_cmp("0.9.0", "1.0.0"), Less);
        assert_eq!(version_cmp("1.0.0-beta", "1.0.0"), Greater);
        assert_eq!(version_cmp("2.0.0", "10.0.0"), Less);
    }
}
