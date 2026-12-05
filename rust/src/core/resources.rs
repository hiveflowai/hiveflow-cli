//! Recursos embebidos: el binario standalone no necesita archivos junto a él.
//!
//! `build.rs` empaqueta `lib/core`, `lib/agent` y `lib/skills` en un tar.gz que va
//! dentro del ejecutable. `crate::resource_root()` resuelve, en orden:
//!   1. `$HIVEFLOW_ROOT` (override explícito; lo usan las pruebas y el puente bash)
//!   2. una carpeta con `lib/skills` junto al ejecutable o hasta 5 niveles arriba
//!      (checkout del repo: rust/target/*/hiveflow; instalación con lib/ al lado)
//!   3. los recursos embebidos, extraídos una sola vez a
//!      `<config>/runtime/<versión>-<sha12>/` (config = `~/.config/hiveflow` o
//!      `$HF_CONFIG_DIR`/`$HIVEFLOW_CONFIG_DIR`). El sello `.stamp` guarda el sha del
//!      paquete; si no coincide se vuelve a extraer. Las carpetas de otras versiones
//!      se borran al extraer una nueva.
//!
//! El resto del código sigue leyendo rutas (`<root>/lib/skills/builtin`, el shim de
//! `hiveflow swarm` que hace `source "$HIVEFLOW_ROOT/lib/core/*.sh"`), así que no
//! cambia nada para los checkouts y las pruebas de paridad.
use std::io::Read;
use std::path::{Path, PathBuf};

/// El tar.gz que genera build.rs.
pub static BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/resources.tar.gz"));
/// sha256 del tar.gz (hex).
pub const BUNDLE_SHA: &str = env!("HF_RESOURCES_SHA");

/// Carpeta junto al ejecutable (o hasta 5 niveles arriba) que tiene `lib/skills`.
pub fn disk_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok())?;
    let mut d = exe.parent()?.to_path_buf();
    for _ in 0..5 {
        if d.join("lib/skills").is_dir() { return Some(d); }
        if !d.pop() { break; }
    }
    None
}

/// `<config>/runtime`: donde se extraen los recursos embebidos.
pub fn runtime_base() -> PathBuf { crate::core::config::dir().join("runtime") }

/// Carpeta de esta versión dentro de `runtime_base()`.
pub fn runtime_dir() -> PathBuf {
    runtime_base().join(format!("{}-{}", crate::VERSION, &BUNDLE_SHA[..12]))
}

/// ¿`root` es la carpeta de los recursos embebidos extraídos?
pub fn is_embedded_root(root: &Path) -> bool {
    let base = runtime_base();
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(root).starts_with(canon(&base))
}

/// Extrae (si hace falta) y devuelve la raíz de los recursos embebidos.
pub fn embedded_root() -> Option<PathBuf> {
    let dir = runtime_dir();
    if std::fs::read_to_string(dir.join(".stamp")).map(|s| s.trim() == BUNDLE_SHA).unwrap_or(false) {
        return Some(dir);
    }
    extract_to(&dir).ok()?;
    Some(dir)
}

/// Desempaqueta BUNDLE en `dir` de forma atómica: carpeta temporal hermana + rename.
pub fn extract_to(dir: &Path) -> std::io::Result<()> {
    let parent = dir.parent().ok_or_else(|| std::io::Error::other("runtime dir sin padre"))?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".tmp-{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()));
    let res = (|| -> std::io::Result<()> {
        unpack(BUNDLE, &tmp)?;
        std::fs::write(tmp.join(".stamp"), format!("{BUNDLE_SHA}\n"))?;
        Ok(())
    })();
    if let Err(e) = res { let _ = std::fs::remove_dir_all(&tmp); return Err(e); }
    if dir.exists() { let _ = std::fs::remove_dir_all(dir); }
    if std::fs::rename(&tmp, dir).is_err() {
        // Otro proceso ganó la carrera: vale si dejó un sello correcto.
        let _ = std::fs::remove_dir_all(&tmp);
        let ok = std::fs::read_to_string(dir.join(".stamp")).map(|s| s.trim() == BUNDLE_SHA).unwrap_or(false);
        if !ok { return Err(std::io::Error::other("no se pudo extraer los recursos")); }
    }
    // Limpieza: versiones anteriores y temporales huérfanos.
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            let p = e.path();
            if p == dir { continue; }
            let n = e.file_name().to_string_lossy().to_string();
            let stale_tmp = n.starts_with(".tmp-") && e.metadata().and_then(|m| m.modified()).ok()
                .and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() > 3600).unwrap_or(false);
            if stale_tmp || (!n.starts_with('.') && p.is_dir()) { let _ = std::fs::remove_dir_all(&p); }
        }
    }
    Ok(())
}

/// Desempaqueta un tar.gz en `dest` rechazando rutas absolutas o con `..`.
pub fn unpack(tgz: &[u8], dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    for e in ar.entries()? {
        let mut e = e?;
        let rel = e.path()?.to_path_buf();
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) { continue; }
        let p = dest.join(&rel);
        if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
        let mut buf = vec![];
        e.read_to_end(&mut buf)?;
        std::fs::write(&p, buf)?;
    }
    Ok(())
}

/// Nombres de los archivos embebidos (para pruebas y diagnóstico).
pub fn list() -> Vec<String> {
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(BUNDLE));
    ar.entries().map(|es| es.flatten().filter_map(|e| e.path().ok().map(|p| p.to_string_lossy().to_string())).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_has_skills_and_bash_modules() {
        let l = list();
        assert!(l.iter().any(|p| p == "lib/skills/builtin/review.md"), "{l:?}");
        assert!(l.iter().any(|p| p == "lib/core/ui.sh"));
        assert!(l.iter().any(|p| p.starts_with("lib/agent/")));
        assert!(!l.iter().any(|p| p.starts_with("lib/engine")), "el motor propietario nunca se embebe");
        assert_eq!(l.len(), env!("HF_RESOURCES_COUNT").parse::<usize>().unwrap());
    }

    #[test]
    fn extract_is_complete_and_idempotent() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("runtime");
        std::fs::create_dir_all(base.join("1.0.0-old/lib")).unwrap();
        let dir = base.join("x");
        extract_to(&dir).unwrap();
        assert!(dir.join("lib/skills/builtin/review.md").is_file());
        assert_eq!(std::fs::read_to_string(dir.join(".stamp")).unwrap().trim(), BUNDLE_SHA);
        assert!(!base.join("1.0.0-old").exists(), "borra versiones anteriores");
        let want = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../lib/skills/builtin/review.md")).unwrap();
        assert_eq!(std::fs::read(dir.join("lib/skills/builtin/review.md")).unwrap(), want);
        extract_to(&dir).unwrap();
        assert!(dir.join("lib/core/ui.sh").is_file());
    }
}
