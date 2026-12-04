//! Port de lib/core/engine.sh — `hiveflow swarm …` / `/swarm`, `/ralph`, `/prd`,
//! `/dashboard`: puente al motor swarm.
//!
//! El motor (swarm distribuido + ralph) son módulos de bash propietarios que no vienen
//! en el paquete público: el backend los sirve a cuentas autenticadas
//! (GET /api/cli/engine) y se guardan en `$HF_CONFIG_DIR/engine/`. Orden de búsqueda:
//!   1. `$HIVEFLOW_ROOT/lib/engine/`         (checkout interno/dev)
//!   2. `$HF_CONFIG_DIR/engine/engine/`      (caché bajada del backend)
//!
//! [-] Diferencia intencional: bash los carga con `source` en su propio proceso; el
//! binario de Rust no puede, así que corre un bash 4+ aparte con un shim que fija el
//! mismo entorno (CONFIG_DIR, CONFIG_FILE, DEBUG, HF_RALPH_SRC…), carga los helpers
//! de `lib/core` si están junto al binario, carga los módulos y llama
//! `swarm_router "$@"`. El bash se elige con `HIVEFLOW_BASH` o el `bash` del PATH.
use crate::core::i18n::{is_es, t};
use crate::core::{auth, config, ui};
use base64::Engine as _;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MODULES: [&str; 18] = [
    "swarm_common", "swarm_role", "swarm_enroll", "swarm_daemon", "swarm_bootstrap",
    "swarm_wizard", "device_manager", "worktree_manager", "project_swarm",
    "swarm_manager", "agent_comm", "swarm_ralph", "prd_generator",
    "swarm_project_wizard", "swarm_dashboard", "cli_orchestrator", "swarm_team", "swarm_router",
];

/// Módulos de lib/core que hiveflow.sh carga antes del motor (en el mismo orden).
const CORE_BEFORE: [&str; 24] = [
    "i18n", "ui", "config", "prompts", "update", "auth", "tools", "router", "llm", "metrics", "tickets",
    "workers", "blurb", "intake", "eval", "deploy", "review", "loop", "remote", "agents", "memory", "tabs", "mail", "agent",
];

/// Código de salida del shim cuando un módulo no carga.
const LOAD_FAILED: i32 = 197;

/// HF_ENGINE_CACHE
pub fn cache_dir() -> PathBuf { config::dir().join("engine") }

/// HF_ENGINE_SRC / HF_RALPH_SRC: el checkout gana a la caché.
pub fn engine_src() -> Option<(PathBuf, PathBuf)> {
    let root = crate::resource_root();
    if root.join("lib/engine").is_dir() { return Some((root.join("lib/engine"), root.join("assets/ralph.sh"))); }
    let c = cache_dir();
    if c.join("engine/swarm_router.sh").is_file() { return Some((c.join("engine"), c.join("assets/ralph.sh"))); }
    None
}

/// Un bash y su versión: (ruta, BASH_VERSINFO[0], BASH_VERSION).
fn find_bash() -> Option<(String, u32, String)> {
    let b = std::env::var("HIVEFLOW_BASH").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "bash".into());
    let o = Command::new(&b).args(["-c", "printf '%s|%s' \"${BASH_VERSINFO[0]}\" \"$BASH_VERSION\""]).output().ok()?;
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let (maj, ver) = out.split_once('|')?;
    Some((b, maj.parse().unwrap_or(3), ver.to_string()))
}

/// HF_ENGINE_LOADED (lo consulta el REPL para /help): fuentes presentes y bash 4+.
pub fn loaded() -> bool { engine_src().is_some() && find_bash().map(|b| b.1 >= 4).unwrap_or(false) }

/// hf_engine_sync: baja el paquete del motor a la caché. false si no se pudo.
pub fn hf_engine_sync() -> bool {
    let tok = auth::token();
    if tok.is_empty() { return false; }
    let api = auth::api_url();
    let url = format!("{}/api/cli/engine", api.trim_end_matches('/'));
    let Ok(r) = crate::core::api::client(20).get(url).header("Authorization", format!("Bearer {tok}")).send() else { return false };
    let Ok(j) = r.json::<serde_json::Value>() else { return false };
    let Some(files) = j.get("files").and_then(|f| f.as_object()).filter(|f| !f.is_empty()) else { return false };
    let c = cache_dir();
    let _ = std::fs::create_dir_all(c.join("engine"));
    let _ = std::fs::create_dir_all(c.join("assets"));
    let mut keys: Vec<&String> = files.keys().collect();
    keys.sort();
    for rel in keys {
        let ok_name = (rel.starts_with("engine/") || rel.starts_with("assets/")) && rel.ends_with(".sh");
        if !ok_name || rel.contains("..") { continue; }
        let b64 = files[rel].as_str().unwrap_or("").replace(['\n', '\r'], "");
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else { return false };
        let p = c.join(rel);
        if std::fs::write(&p, bytes).is_err() { return false; }
        chmod(&p, 0o700);
    }
    let v = j.get("version").map(crate::core::memory::raw).unwrap_or_else(|| "null".into());
    let _ = std::fs::write(c.join(".version"), format!("{v}\n"));
    // chmod -R go-rwx
    for e in walkdir::WalkDir::new(&c).into_iter().flatten() {
        let p = e.path();
        if let Ok(m) = std::fs::metadata(p) { chmod(p, perm(&m) & 0o700); }
    }
    true
}

#[cfg(unix)]
fn perm(m: &std::fs::Metadata) -> u32 { use std::os::unix::fs::PermissionsExt; m.permissions().mode() }
#[cfg(not(unix))]
fn perm(_: &std::fs::Metadata) -> u32 { 0o700 }

fn chmod(p: &Path, mode: u32) {
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)); }
    #[cfg(not(unix))]
    { let _ = (p, mode); }
}

const SHIM: &str = r#"
CONFIG_DIR="${HIVEFLOW_ENGINE_DIR:-$HOME/.config/coder-cli}"
CONFIG_FILE="$CONFIG_DIR/config"
DEBUG="${DEBUG:-false}"
mkdir -p "$CONFIG_DIR"
for _hf_m in $HF_CORE_MODULES; do
  [ -f "$HIVEFLOW_ROOT/lib/core/$_hf_m.sh" ] && source "$HIVEFLOW_ROOT/lib/core/$_hf_m.sh"
done
declare -F hf_lang_init >/dev/null && hf_lang_init
declare -F hf_config_init >/dev/null && hf_config_init
HF_ENGINE_CACHE="$HF_CONFIG_DIR/engine"
HF_ENGINE_LOADED=1
for _hf_mod in $HF_ENGINE_MODULES; do
  source "$HF_ENGINE_SRC/$_hf_mod.sh" 2>/dev/null || exit 197
done
unset _hf_mod _hf_m
swarm_router "$@"
"#;

/// hf_engine_dispatch
pub fn dispatch(args: &[String]) -> i32 {
    let src = engine_src();
    let bash = find_bash();
    let bash4 = bash.as_ref().filter(|b| b.1 >= 4);
    let Some((bash_path, _, _)) = bash4 else {
        if bash.is_none() {
            // Binario standalone sin bash (p. ej. Windows): el motor es bash, lo decimos claro.
            ui::err(&t("The swarm engine (swarm/ralph/prd/dashboard) runs on bash 4+ and no bash was found. Install bash (macOS: brew install bash; Windows: Git Bash or WSL) or point HIVEFLOW_BASH to it.",
                       "El motor swarm (swarm/ralph/prd/dashboard) corre sobre bash 4+ y no se encontró bash. Instala bash (macOS: brew install bash; Windows: Git Bash o WSL) o apunta HIVEFLOW_BASH a él."));
            return 1;
        }
        let v = bash.map(|b| b.2).filter(|v| !v.is_empty()).unwrap_or_else(|| "3.x".into());
        ui::err(&if is_es() { format!("El motor swarm necesita bash 4+ (tienes {v}). En macOS: brew install bash") } else { format!("The swarm engine needs bash 4+ (you have {v}). On macOS: brew install bash") });
        return 1;
    };
    let Some((src, ralph)) = src else {
        ui::info(&t("Swarm/Ralph modules are not bundled — downloading from your Hiveflow account...", "Los módulos Swarm/Ralph no vienen en el paquete — descargándolos de tu cuenta Hiveflow..."));
        if hf_engine_sync() {
            ui::ok(&t("Engine downloaded. Restart hiveflow to enable /swarm, /ralph, /prd and /dashboard.", "Motor descargado. Reinicia hiveflow para habilitar /swarm, /ralph, /prd y /dashboard."));
        } else {
            ui::err(&t("Could not download the engine (are you logged in? /login). Swarm/Ralph require a Hiveflow account.", "No se pudo descargar el motor (¿sesión iniciada? /login). Swarm/Ralph requieren cuenta de Hiveflow."));
        }
        return 1;
    };
    let root = crate::resource_root();
    let status = Command::new(bash_path)
        .arg("-c").arg(SHIM).arg("hiveflow").args(args)
        .env("HIVEFLOW_ROOT", &root)
        .env("HF_CONFIG_DIR", config::dir())
        .env("HIVEFLOW_CONFIG_DIR", config::dir())
        .env("HIVEFLOW_API_URL", auth::api_url())
        .env("HF_ENGINE_SRC", &src)
        .env("HF_RALPH_SRC", &ralph)
        .env("HF_CORE_MODULES", CORE_BEFORE.join(" "))
        .env("HF_ENGINE_MODULES", MODULES.join(" "))
        .status();
    match status.ok().and_then(|s| s.code()) {
        Some(LOAD_FAILED) | None => {
            ui::err(&t("The swarm engine did not load correctly at startup.", "El motor swarm no cargó correctamente al arrancar."));
            1
        }
        Some(c) => c,
    }
}
