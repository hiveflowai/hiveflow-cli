//! Port de lib/core/update.sh — comprobación pasiva de versiones, aviso, `update` y
//! actualización automática al abrir (REPL o `remote control`).
//!
//! Canales, según dónde vive HIVEFLOW_ROOT (igual que en bash) más uno propio de Rust:
//!   git      — un clon (`$HIVEFLOW_ROOT/.git` existe): compara con `origin HEAD`
//!   tarball  — instalado bajo ~/.hiveflow/cli
//!   binary   — el binario standalone (recursos embebidos, ver core::resources; no
//!              corre desde node_modules): compara con la última release de GitHub y
//!              se reemplaza a sí mismo
//!   npm      — el resto: compara con la última versión de @hiveflow/cli en npm
//!
//! Apagado: HIVEFLOW_NO_AUTO_UPDATE=1 o `.update.auto = "false"` (la actualización
//! automática) y HIVEFLOW_NO_UPDATE_CHECK=1 (la comprobación en segundo plano): las
//! mismas variables que honra bash. `hiveflow update` siempre actualiza (es explícito).
//!
//! Canal binary (auto-actualización del ejecutable):
//!   1. GET `$HF_RELEASES_URL` (default api.github.com/…/releases/latest) → `tag_name`.
//!   2. Baja `<base>/download/v<ver>/<asset>` y `<base>/download/v<ver>/SHA256SUMS`
//!      (base = `$HIVEFLOW_RELEASES_BASE`, default github.com/hiveflowai/hiveflow-cli/releases),
//!      verifica el sha256 del asset y saca `hiveflow`/`hiveflow.exe` del archivo.
//!   3. Lo escribe junto al ejecutable actual, comprueba que `--version` imprime
//!      `hiveflow <ver>` y lo pone en su lugar de forma atómica:
//!      unix → rename sobre el ejecutable; Windows → el exe en uso se renombra a
//!      `hiveflow.exe.old` (y los alias hive/hf/flow.exe se recrean), el nuevo entra en
//!      su lugar y los `.old` se borran en el siguiente arranque (`startup_cleanup`).
//!
//! [-] Diferencia intencional: para git/npm/tarball bash hace `git pull` /
//! `npm install -g` / el instalador; eso no actualiza un binario de Rust, así que en
//! esos canales `apply()` no hace nada destructivo y devuelve false: la actualización
//! automática avisa que no pudo y sigue, y `hiveflow update` explica cómo actualizar.
//!
//! Solo para pruebas: `HF_NPM_REGISTRY` reemplaza la URL del registro de npm,
//! `HF_RELEASES_URL` la del API de releases y `HIVEFLOW_RELEASES_BASE` la base de descarga.
use crate::core::i18n::{is_es, t};
use crate::core::{config, ui};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const NPM_REGISTRY: &str = "https://registry.npmjs.org/@hiveflow%2fcli/latest";

fn registry() -> String {
    std::env::var("HF_NPM_REGISTRY").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| NPM_REGISTRY.into())
}

pub const RELEASES_API: &str = "https://api.github.com/repos/hiveflowai/hiveflow-cli/releases/latest";
pub const RELEASES_BASE: &str = "https://github.com/hiveflowai/hiveflow-cli/releases";

fn releases_api() -> String {
    std::env::var("HF_RELEASES_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| RELEASES_API.into())
}

fn releases_base() -> String {
    std::env::var("HIVEFLOW_RELEASES_BASE").ok().filter(|s| !s.is_empty())
        .unwrap_or_else(|| RELEASES_BASE.into()).trim_end_matches('/').to_string()
}

fn root() -> PathBuf { crate::resource_root() }

/// El ejecutable en disco (resuelto, sin symlinks como `hive`/`hf`). Se fija la primera
/// vez: en Linux, después del reemplazo `/proc/self/exe` diría "… (deleted)".
pub fn installed_exe() -> Option<PathBuf> {
    static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok().map(|p| p.canonicalize().unwrap_or(p))).clone()
}

/// El asset de la release para la plataforma de este binario (contrato de nombres).
pub fn asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) { Some("hiveflow-aarch64-apple-darwin.tar.gz") }
    else if cfg!(all(target_os = "macos", target_arch = "x86_64")) { Some("hiveflow-x86_64-apple-darwin.tar.gz") }
    else if cfg!(all(target_os = "linux", target_arch = "aarch64")) { Some("hiveflow-aarch64-unknown-linux-musl.tar.gz") }
    else if cfg!(all(target_os = "linux", target_arch = "x86_64")) { Some("hiveflow-x86_64-unknown-linux-musl.tar.gz") }
    else if cfg!(all(windows, target_arch = "x86_64")) { Some("hiveflow-x86_64-pc-windows-msvc.zip") }
    else if cfg!(all(windows, target_arch = "aarch64")) { Some("hiveflow-aarch64-pc-windows-msvc.zip") }
    else { None }
}

/// ¿Es el binario standalone? Recursos embebidos y no instalado por npm.
fn is_standalone(r: &Path) -> bool {
    if !crate::core::resources::is_embedded_root(r) { return false; }
    !installed_exe().map(|e| e.components().any(|c| c.as_os_str() == "node_modules")).unwrap_or(false)
}

fn now() -> i64 { chrono::Utc::now().timestamp() }

fn env_secs(k: &str, default: i64) -> i64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// hf_update_channel: git | tarball | binary | npm
pub fn hf_update_channel() -> &'static str {
    let r = root();
    if r.join(".git").exists() { return "git"; }
    let home = dirs::home_dir().map(|h| h.join(".hiveflow/cli").to_string_lossy().to_string()).unwrap_or_default();
    if !home.is_empty() && r.to_string_lossy().starts_with(&home) { return "tarball"; }
    if is_standalone(&r) { "binary" } else { "npm" }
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

/// La última release publicada en GitHub (sin la `v`), o "" si no se pudo saber.
fn github_latest(secs: u64) -> String {
    let Ok(r) = crate::core::api::client(secs).get(releases_api()).header("Accept", "application/vnd.github+json").send() else { return String::new() };
    if !r.status().is_success() { return String::new(); }
    r.json::<serde_json::Value>().ok()
        .map(|j| crate::core::memory::s(&j, &["tag_name"]).trim_start_matches('v').to_string())
        .unwrap_or_default()
}

/// La última versión según el canal (npm o releases de GitHub).
fn channel_latest(secs: u64) -> String {
    if hf_update_channel() == "binary" { github_latest(secs) } else { npm_latest() }
}

/// hf_update_refresh: pregunta al origen la última versión y la guarda en la config.
/// true si obtuvo respuesta (tope de 8 s).
pub fn hf_update_refresh() -> bool {
    if hf_update_channel() == "git" {
        let sha = remote_sha(8);
        if sha.is_empty() { return false; }
        config::set(".update.remote_sha", &sha);
    } else {
        let latest = channel_latest(8);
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

/// `_hf_update_apply_quiet`: solo el canal binary sabe instalar (ver la cabecera).
fn apply(latest: &str) -> Result<String, String> {
    if hf_update_channel() != "binary" { return Err(String::new()); }
    apply_binary(latest)
}

fn fetch(url: &str, secs: u64) -> Result<Vec<u8>, String> {
    let r = crate::core::api::client(secs).get(url).send().map_err(|e| format!("{url}: {e}"))?;
    if !r.status().is_success() { return Err(format!("{url}: HTTP {}", r.status().as_u16())); }
    r.bytes().map(|b| b.to_vec()).map_err(|e| format!("{url}: {e}"))
}

/// El sha256 de `asset` en un SHA256SUMS (`<hex>  <nombre>` o `<hex> *<nombre>`).
pub fn sha_for(sums: &str, asset: &str) -> Option<String> {
    for line in sums.lines() {
        let mut it = line.split_whitespace();
        let (Some(h), Some(n)) = (it.next(), it.next()) else { continue };
        let n = n.trim_start_matches('*');
        let n = n.rsplit('/').next().unwrap_or(n);
        if n == asset && h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()) { return Some(h.to_ascii_lowercase()); }
    }
    None
}

/// Saca el ejecutable (`hiveflow` o `hiveflow.exe`) de un asset .tar.gz o .zip.
pub fn extract_binary(archive: &[u8], asset: &str) -> Result<Vec<u8>, String> {
    let bad = |e: String| if is_es() { format!("archivo de la release inválido: {e}") } else { format!("invalid release archive: {e}") };
    if asset.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|e| bad(e.to_string()))?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|e| bad(e.to_string()))?;
            let name = f.name().rsplit(['/', '\\']).next().unwrap_or("").to_string();
            if f.is_file() && name == "hiveflow.exe" {
                let mut v = vec![];
                f.read_to_end(&mut v).map_err(|e| bad(e.to_string()))?;
                return Ok(v);
            }
        }
    } else {
        let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        for e in ar.entries().map_err(|e| bad(e.to_string()))? {
            let mut e = e.map_err(|e| bad(e.to_string()))?;
            let is_bin = e.header().entry_type().is_file()
                && e.path().ok().and_then(|p| p.file_name().map(|n| n == "hiveflow")).unwrap_or(false);
            if is_bin {
                let mut v = vec![];
                e.read_to_end(&mut v).map_err(|e| bad(e.to_string()))?;
                return Ok(v);
            }
        }
    }
    Err(bad(t("the hiveflow executable is missing", "falta el ejecutable hiveflow")))
}

/// Baja la release `version` para esta plataforma, la verifica y reemplaza el
/// ejecutable. Devuelve la versión instalada.
pub fn apply_binary(version: &str) -> Result<String, String> {
    let asset = asset_name().ok_or_else(|| t("There is no release binary for this platform.", "No hay binario publicado para esta plataforma."))?;
    let exe = installed_exe().ok_or_else(|| t("Could not locate the running executable.", "No se encontró el ejecutable en uso."))?;
    let base = releases_base();
    let dl = format!("{base}/download/v{version}");
    let sums = fetch(&format!("{dl}/SHA256SUMS"), 30)?;
    let want = sha_for(&String::from_utf8_lossy(&sums), asset)
        .ok_or_else(|| if is_es() { format!("SHA256SUMS no trae {asset}") } else { format!("SHA256SUMS has no entry for {asset}") })?;
    let archive = fetch(&format!("{dl}/{asset}"), 300)?;
    use sha2::Digest;
    let got = hex::encode(sha2::Sha256::digest(&archive));
    if got != want {
        return Err(if is_es() { format!("el checksum de {asset} no coincide (esperado {want}, obtenido {got}); no se instaló nada") }
                   else { format!("checksum mismatch for {asset} (expected {want}, got {got}); nothing was installed") });
    }
    let bin = extract_binary(&archive, asset)?;
    install_binary(&exe, &bin, version)
}

fn set_exec(p: &Path) {
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)); }
    #[cfg(not(unix))]
    { let _ = p; }
}

/// Escribe `bytes` junto a `target`, comprueba que es un hiveflow `version` que arranca
/// y lo pone en el lugar de `target` de forma atómica.
pub fn install_binary(target: &Path, bytes: &[u8], version: &str) -> Result<String, String> {
    let dir = target.parent().ok_or_else(|| "no parent dir".to_string())?;
    let tmp = dir.join(format!(".hiveflow-update-{}{}", std::process::id(), std::env::consts::EXE_SUFFIX));
    let perm = |e: std::io::Error| if is_es() {
        format!("no se puede escribir en {} ({e}). Reinstala con el instalador o con permisos suficientes.", dir.display())
    } else {
        format!("cannot write to {} ({e}). Reinstall with the installer or with enough permissions.", dir.display())
    };
    std::fs::write(&tmp, bytes).map_err(perm)?;
    set_exec(&tmp);
    // Reintenta: en Linux un exec justo después de escribir puede dar ETXTBSY.
    let mut out = None;
    for i in 0..3 {
        if i > 0 { std::thread::sleep(Duration::from_millis(200)); }
        out = run_timeout(20, Command::new(&tmp).arg("--version")
            .env("HIVEFLOW_ROOT", root()).env("HF_AUTO_UPDATED", "1").env("HIVEFLOW_NO_AUTO_UPDATE", "1").env("HIVEFLOW_NO_UPDATE_CHECK", "1"));
        if out.is_some() { break; }
    }
    let got = out.as_deref().map(str::trim).and_then(|o| o.strip_prefix("hiveflow ")).map(str::to_string);
    if got.as_deref() != Some(version) {
        let _ = std::fs::remove_file(&tmp);
        let seen = got.unwrap_or_else(|| "?".into());
        return Err(if is_es() { format!("el binario descargado no arranca o no es la versión {version} (dice: {seen}); no se instaló nada") }
                   else { format!("the downloaded binary does not run or is not version {version} (reports: {seen}); nothing was installed") });
    }
    if let Err(e) = swap(target, &tmp) { let _ = std::fs::remove_file(&tmp); return Err(perm(e)); }
    Ok(version.to_string())
}

#[cfg(not(windows))]
fn swap(target: &Path, new: &Path) -> std::io::Result<()> { std::fs::rename(new, target) }

/// Windows no deja sobrescribir un .exe en uso, pero sí renombrarlo.
#[cfg(windows)]
fn swap(target: &Path, new: &Path) -> std::io::Result<()> {
    let old = old_path(target);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(target, &old)?;
    if let Err(e) = std::fs::rename(new, target) { let _ = std::fs::rename(&old, target); return Err(e); }
    // Los alias (hive.exe, hf.exe, flow.exe) son copias: se recrean con el nuevo.
    if let Some(dir) = target.parent() {
        for a in ALIASES {
            let p = dir.join(format!("{a}.exe"));
            if !p.exists() { continue; }
            let o = old_path(&p);
            let _ = std::fs::remove_file(&o);
            if std::fs::rename(&p, &o).is_ok() && std::fs::hard_link(target, &p).is_err() { let _ = std::fs::copy(target, &p); }
        }
    }
    Ok(())
}

#[cfg(windows)]
const ALIASES: [&str; 3] = ["hive", "hf", "flow"];

#[cfg(windows)]
fn old_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(".old");
    PathBuf::from(s)
}

/// Al arrancar: en Windows borra los `.old` que dejó la última actualización.
pub fn startup_cleanup() {
    #[cfg(windows)]
    if let Some(exe) = installed_exe() {
        let _ = std::fs::remove_file(old_path(&exe));
        if let Some(dir) = exe.parent() {
            for a in ALIASES { let _ = std::fs::remove_file(old_path(&dir.join(format!("{a}.exe")))); }
        }
    }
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
    } else if hf_update_channel() == "npm" {
        let v = crate::VERSION;
        ui::info(&if is_es() { format!("Hay una actualización: v{v} → v{latest}. Ejecuta: {NPM_UPDATE_CMD}") } else { format!("Update available: v{v} → v{latest}. Run: {NPM_UPDATE_CMD}") });
    } else {
        let v = crate::VERSION;
        ui::info(&if is_es() { format!("Hay una actualización: v{v} → v{latest}. Ejecuta /update") } else { format!("Update available: v{v} → v{latest}. Run /update") });
    }
    0
}

/// npm no deja que el paquete se reemplace a sí mismo (en Windows el .exe está en uso):
/// en el canal npm solo se dice el comando.
pub const NPM_UPDATE_CMD: &str = "npm install -g @hiveflow/cli@latest";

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
            let latest = channel_latest(30);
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
    if let Err(e) = apply(&latest) {
        ui::warn(&t("Could not update automatically; continuing with the current version. Try /update", "No se pudo actualizar solo; sigo con la versión actual. Prueba /update"));
        if !e.is_empty() { ui::dim(&e); }
        return 0;
    }
    ui::ok(&t("Updated.", "Actualizado."));
    std::env::set_var("HF_AUTO_UPDATED", "1");
    relaunch()
}

#[cfg(unix)]
fn relaunch() -> i32 {
    use std::os::unix::process::CommandExt;
    let Some(exe) = installed_exe() else { return 0 };
    let err = Command::new(exe).args(std::env::args().skip(1)).exec();
    eprintln!("hiveflow: {err}");
    0
}

/// Sin exec(): corre el nuevo como hijo con los mismos argumentos y sale con su código.
#[cfg(not(unix))]
fn relaunch() -> i32 {
    let Some(exe) = installed_exe() else { return 0 };
    match Command::new(exe).args(std::env::args().skip(1)).status() {
        Ok(st) => std::process::exit(st.code().unwrap_or(1)),
        Err(e) => { eprintln!("hiveflow: {e}"); 0 }
    }
}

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
    if channel == "binary" { return update_binary_cmd(); }
    if channel == "npm" {
        let cur = crate::VERSION;
        hf_update_refresh();
        match hf_update_available() {
            Some(latest) => ui::info(&if is_es() { format!("Hay una versión nueva (v{cur} → v{latest}). Instalado con npm: actualiza con\n  {NPM_UPDATE_CMD}") } else { format!("A new version is available (v{cur} → v{latest}). Installed with npm: update with\n  {NPM_UPDATE_CMD}") }),
            None => ui::ok(&if is_es() { format!("Estás en la última versión (v{cur}, npm).") } else { format!("You are on the latest version (v{cur}, npm).") }),
        }
        return 0;
    }
    let r = root().to_string_lossy().to_string();
    match channel {
        "git" => ui::info(&if is_es() { format!("Actualizando desde git ({r})...") } else { format!("Updating from git ({r})...") }),
        _ => ui::info(&t("Updating via the installer...", "Actualizando vía el instalador...")),
    }
    // [-] Solo el canal binary se instala solo (ver la cabecera).
    ui::err(&t("Self-update is not available yet for the native (Rust) build: reinstall the latest release.",
               "La actualización automática aún no está disponible para el binario nativo (Rust): reinstala la última versión publicada."));
    1
}

/// `hiveflow update` del binario standalone: consulta la release y se reemplaza.
fn update_binary_cmd() -> i32 {
    let cur = crate::VERSION;
    ui::info(&t("Checking the latest release...", "Buscando la última versión publicada..."));
    if !hf_update_refresh() {
        ui::err(&t("Could not reach GitHub releases. Check your connection and try again.",
                   "No se pudo consultar las releases de GitHub. Revisa la conexión y vuelve a intentar."));
        return 1;
    }
    let Some(latest) = hf_update_available() else {
        ui::ok(&if is_es() { format!("Estás en la última versión (v{cur}, binary).") } else { format!("You are on the latest version (v{cur}, binary).") });
        return 0;
    };
    ui::info(&if is_es() { format!("Actualizando v{cur} → v{latest}...") } else { format!("Updating v{cur} → v{latest}...") });
    match apply_binary(&latest) {
        Ok(v) => {
            ui::ok(&if is_es() { format!("Actualizado a v{v}. Reinicia hiveflow para cargar la nueva versión.") } else { format!("Updated to v{v}. Restart hiveflow to load the new version.") });
            0
        }
        Err(e) => {
            ui::err(&if is_es() { format!("No se pudo actualizar: {e}") } else { format!("Update failed: {e}") });
            1
        }
    }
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

    #[test]
    fn sha256sums_parsing() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{a}  hiveflow-x86_64-pc-windows-msvc.zip\n\n{b} *dist/hiveflow-aarch64-apple-darwin.tar.gz\nzz  broken\n");
        assert_eq!(sha_for(&sums, "hiveflow-x86_64-pc-windows-msvc.zip"), Some(a));
        assert_eq!(sha_for(&sums, "hiveflow-aarch64-apple-darwin.tar.gz"), Some("b".repeat(64)));
        assert_eq!(sha_for(&sums, "broken"), None);
        assert_eq!(sha_for(&sums, "hiveflow-x86_64-apple-darwin.tar.gz"), None);
    }

    #[test]
    fn asset_names_follow_the_contract() {
        let a = asset_name().expect("plataforma con binario");
        assert!(a.starts_with("hiveflow-") && (a.ends_with(".tar.gz") || a.ends_with(".zip")));
    }

    #[test]
    fn extract_from_tgz_and_zip() {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::default()));
        for (n, d) in [("README", &b"x"[..]), ("hiveflow", &b"BIN"[..])] {
            let mut h = tar::Header::new_gnu();
            h.set_size(d.len() as u64); h.set_mode(0o755); h.set_cksum();
            b.append_data(&mut h, n, d).unwrap();
        }
        let tgz = b.into_inner().unwrap().finish().unwrap();
        assert_eq!(extract_binary(&tgz, "hiveflow-x.tar.gz").unwrap(), b"BIN");

        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("LICENSE", o).unwrap();
        std::io::Write::write_all(&mut z, b"l").unwrap();
        z.start_file("hiveflow.exe", o).unwrap();
        std::io::Write::write_all(&mut z, b"EXE").unwrap();
        let zipb = z.finish().unwrap().into_inner();
        assert_eq!(extract_binary(&zipb, "hiveflow-x.zip").unwrap(), b"EXE");

        assert!(extract_binary(b"not an archive", "a.zip").is_err());
        assert!(extract_binary(&tgz[..10], "a.tar.gz").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn install_binary_swaps_atomically_and_validates() {
        let t = tempfile::tempdir().unwrap();
        let target = t.path().join("hiveflow");
        std::fs::write(&target, "old").unwrap();
        // no arranca → no toca nada
        assert!(install_binary(&target, b"#!/bin/sh\nexit 3\n", "9.9.9").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
        // versión equivocada → no toca nada
        assert!(install_binary(&target, b"#!/bin/sh\necho hiveflow 1.0.0\n", "9.9.9").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
        // correcto → reemplazado, ejecutable y sin temporales
        assert_eq!(install_binary(&target, b"#!/bin/sh\necho hiveflow 9.9.9\n", "9.9.9").unwrap(), "9.9.9");
        assert!(std::fs::read_to_string(&target).unwrap().contains("9.9.9"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    }
}
