//! Empaqueta los recursos de `../lib` que el binario usa en tiempo de ejecución
//! (skills builtin + los módulos de bash que carga el puente del motor swarm) en un
//! tar.gz determinista dentro de OUT_DIR. `src/core/resources.rs` lo incluye con
//! `include_bytes!` y lo extrae a `~/.config/hiveflow/runtime/<versión>-<sha>/` cuando
//! no hay un `lib/` en disco junto al ejecutable (binario standalone).
//!
//! Solo entran `lib/core`, `lib/agent` y `lib/skills`. `lib/engine/` y `assets/` son
//! propietarios (no están en el repo público) y nunca se embeben aunque existan en un
//! checkout interno.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const DIRS: [&str; 3] = ["lib/core", "lib/agent", "lib/skills"];

fn collect(root: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root.join(rel)) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n.starts_with('.') || n == "secrets.env" { continue; }
        let r = rel.join(&name);
        let ft = match e.file_type() { Ok(t) => t, Err(_) => continue };
        if ft.is_dir() { collect(root, &r, out); } else if ft.is_file() { out.push(r); }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest.parent().expect("rust/ vive dentro del repo").to_path_buf();
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut files = vec![];
    for d in DIRS {
        println!("cargo:rerun-if-changed={}", repo.join(d).display());
        collect(&repo, Path::new(d), &mut files);
    }
    let tgz = out_dir.join("resources.tar.gz");
    {
        let f = std::fs::File::create(&tgz).expect("resources.tar.gz");
        let gz = flate2::write::GzEncoder::new(f, flate2::Compression::best());
        let mut tar = tar::Builder::new(gz);
        tar.mode(tar::HeaderMode::Deterministic);
        for rel in &files {
            let data = std::fs::read(repo.join(rel)).expect("leer recurso");
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_mtime(0);
            h.set_entry_type(tar::EntryType::Regular);
            // Rutas con `/` también al compilar en Windows.
            let p = rel.to_string_lossy().replace('\\', "/");
            tar.append_data(&mut h, p, data.as_slice()).expect("tar append");
        }
        tar.into_inner().expect("tar").finish().expect("gzip");
    }
    let sha = hex::encode(Sha256::digest(std::fs::read(&tgz).unwrap()));
    println!("cargo:rustc-env=HF_RESOURCES_SHA={sha}");
    println!("cargo:rustc-env=HF_RESOURCES_COUNT={}", files.len());
    println!("cargo:rerun-if-changed=build.rs");
}
