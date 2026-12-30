//! Self-update of the standalone binary (channel "binary", src/core/update.rs) and the
//! embedded resources (src/core/resources.rs), end to end against a local HTTP server
//! that plays both the GitHub releases API and the download host. No real network.
//!
//! The binary under test is copied to a temp `bin/` (no `lib/` next to it, no
//! HIVEFLOW_ROOT), so it behaves like an installed release. The "new release" is a
//! small shell script named `hiveflow` that prints `hiveflow 9.9.9`.
#![cfg(unix)]
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

const CUR: &str = env!("CARGO_PKG_VERSION");

fn asset() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) { "hiveflow-aarch64-apple-darwin.tar.gz" }
    else if cfg!(all(target_os = "macos", target_arch = "x86_64")) { "hiveflow-x86_64-apple-darwin.tar.gz" }
    else if cfg!(all(target_os = "linux", target_arch = "aarch64")) { "hiveflow-aarch64-unknown-linux-musl.tar.gz" }
    else { "hiveflow-x86_64-unknown-linux-musl.tar.gz" }
}

type Routes = Arc<Mutex<HashMap<String, Vec<u8>>>>;

struct Server { url: String, routes: Routes, hits: Arc<Mutex<Vec<String>>> }

impl Server {
    fn start() -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let routes: Routes = Arc::default();
        let hits: Arc<Mutex<Vec<String>>> = Arc::default();
        let (r2, h2) = (routes.clone(), hits.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let mut rd = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                if rd.read_line(&mut line).is_err() { continue; }
                loop { let mut h = String::new(); if rd.read_line(&mut h).map(|n| n == 0).unwrap_or(true) || h == "\r\n" { break; } }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                h2.lock().unwrap().push(path.clone());
                let body = r2.lock().unwrap().get(&path).cloned();
                let mut s = s;
                let (st, b) = match body { Some(b) => ("200 OK", b), None => ("404 Not Found", b"not found".to_vec()) };
                let _ = write!(s, "HTTP/1.1 {st}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                let _ = s.write_all(&b);
            }
        });
        Server { url, routes, hits }
    }
    fn set(&self, path: &str, body: impl Into<Vec<u8>>) { self.routes.lock().unwrap().insert(path.into(), body.into()); }
    fn hits(&self) -> Vec<String> { self.hits.lock().unwrap().clone() }
}

fn tgz(name: &str, data: &[u8]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::default()));
    let mut h = tar::Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(0o755);
    h.set_cksum();
    b.append_data(&mut h, name, data).unwrap();
    b.into_inner().unwrap().finish().unwrap()
}

fn sha(b: &[u8]) -> String { use sha2::Digest; hex::encode(sha2::Sha256::digest(b)) }

/// Copies an executable that this process is about to run. `cp` does the writing on
/// purpose: with `std::fs::copy` the write descriptor lives in the test process, a
/// `Command` spawned by another test thread inherits it between fork and exec, and on
/// Linux running the copy meanwhile fails with ETXTBSY ("Text file busy").
fn copy_exe(src: &Path, dst: &Path) {
    let o = Command::new("cp").arg(src).arg(dst).output().unwrap();
    assert!(o.status.success(), "cp: {}", String::from_utf8_lossy(&o.stderr));
}

struct Fx { dir: tempfile::TempDir, srv: Server }

impl Fx {
    /// Installed copy of the binary + a release `latest` with the given script.
    fn new(latest: &str, script: &str) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        for d in ["home", "cfg", "bin"] { std::fs::create_dir_all(dir.path().join(d)).unwrap(); }
        std::fs::write(dir.path().join("cfg/config.json"), "{}").unwrap();
        copy_exe(Path::new(env!("CARGO_BIN_EXE_hiveflow")), &dir.path().join("bin/hiveflow"));
        std::os::unix::fs::symlink("hiveflow", dir.path().join("bin/hf")).unwrap();
        let srv = Server::start();
        srv.set("/api/latest", format!(r#"{{"tag_name":"v{latest}","name":"v{latest}"}}"#));
        let a = tgz("hiveflow", script.as_bytes());
        srv.set(&format!("/releases/download/v{latest}/SHA256SUMS"), format!("{}  {}\n{}  other.zip\n", sha(&a), asset(), "0".repeat(64)));
        srv.set(&format!("/releases/download/v{latest}/{}", asset()), a);
        Fx { dir, srv }
    }
    fn p(&self, s: &str) -> PathBuf { self.dir.path().join(s) }
    fn run(&self, exe: &str, args: &[&str], envs: &[(&str, &str)]) -> (i32, String) {
        let mut c = Command::new(self.p(&format!("bin/{exe}")));
        c.args(args).env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.p("home"))
            .env("HF_CONFIG_DIR", self.p("cfg"))
            .env("HIVEFLOW_CONFIG_DIR", self.p("cfg"))
            .env("HIVEFLOW_API_URL", "http://127.0.0.1:1")
            .env("HIVEFLOW_LANG", "en")
            .env("NO_COLOR", "1")
            .env("HIVEFLOW_NO_UPDATE_CHECK", "1")
            .env("HF_RELEASES_URL", format!("{}/api/latest", self.srv.url))
            .env("HIVEFLOW_RELEASES_BASE", format!("{}/releases", self.srv.url))
            .current_dir(self.p("home"));
        for (k, v) in envs { c.env(k, v); }
        let o = c.output().unwrap();
        (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }
    fn version(&self) -> String { self.run("hiveflow", &["--version"], &[]).1.trim().to_string() }
}

const NEW: &str = "#!/bin/sh\necho \"hiveflow 9.9.9\"\n";

#[test]
fn standalone_extracts_embedded_resources() {
    let f = Fx::new("9.9.9", NEW);
    assert_eq!(f.version(), format!("hiveflow {CUR}"));
    let rt: Vec<PathBuf> = std::fs::read_dir(f.p("cfg/runtime")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(rt.len(), 1, "{rt:?}");
    assert!(rt[0].file_name().unwrap().to_string_lossy().starts_with(&format!("{CUR}-")));
    for p in ["lib/skills/builtin/review.md", "lib/core/ui.sh", "lib/agent/tool_calling.sh", ".stamp"] {
        assert!(rt[0].join(p).is_file(), "{p}");
    }
}

#[test]
fn update_check_reports_github_release() {
    let f = Fx::new("9.9.9", NEW);
    let (rc, o) = f.run("hiveflow", &["update", "check"], &[]);
    assert_eq!(rc, 0, "{o}");
    assert!(o.contains(&format!("Update available: v{CUR} → v9.9.9. Run /update")), "{o}");
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f.p("cfg/config.json")).unwrap()).unwrap();
    assert_eq!(cfg["update"]["latest_version"], "9.9.9");
}

#[test]
fn update_replaces_the_binary_through_a_symlink() {
    let f = Fx::new("9.9.9", NEW);
    let (rc, o) = f.run("hf", &["update"], &[]);
    assert_eq!(rc, 0, "{o}");
    assert!(o.contains(&format!("Updating v{CUR} → v9.9.9...")), "{o}");
    assert!(o.contains("Updated to v9.9.9."), "{o}");
    assert_eq!(f.version(), "hiveflow 9.9.9");
    assert!(std::fs::symlink_metadata(f.p("bin/hf")).unwrap().file_type().is_symlink(), "the alias stays a symlink");
    assert!(std::fs::symlink_metadata(f.p("bin/hiveflow")).unwrap().file_type().is_file());
    let left: Vec<_> = std::fs::read_dir(f.p("bin")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 2, "no temp files left behind: {left:?}");
    let hits = f.srv.hits();
    assert!(hits.contains(&format!("/releases/download/v9.9.9/{}", asset())), "{hits:?}");
}

#[test]
fn update_refuses_a_checksum_mismatch() {
    let f = Fx::new("9.9.9", NEW);
    f.srv.set("/releases/download/v9.9.9/SHA256SUMS", format!("{}  {}\n", "a".repeat(64), asset()));
    let (rc, o) = f.run("hiveflow", &["update"], &[]);
    assert_eq!(rc, 1, "{o}");
    assert!(o.contains("checksum mismatch"), "{o}");
    assert!(o.contains("nothing was installed"), "{o}");
    assert_eq!(f.version(), format!("hiveflow {CUR}"), "binary untouched");
}

#[test]
fn update_refuses_missing_asset_and_wrong_version() {
    let f = Fx::new("9.9.9", NEW);
    f.srv.set("/releases/download/v9.9.9/SHA256SUMS", "deadbeef  other\n");
    let (rc, o) = f.run("hiveflow", &["update"], &[]);
    assert_eq!(rc, 1, "{o}");
    assert!(o.contains(&format!("SHA256SUMS has no entry for {}", asset())), "{o}");

    let f = Fx::new("9.9.9", "#!/bin/sh\necho \"hiveflow 1.2.3\"\n");
    let (rc, o) = f.run("hiveflow", &["update"], &[]);
    assert_eq!(rc, 1, "{o}");
    assert!(o.contains("is not version 9.9.9 (reports: 1.2.3)"), "{o}");
    assert_eq!(f.version(), format!("hiveflow {CUR}"));
}

#[test]
fn update_when_already_latest_and_when_offline() {
    let f = Fx::new(CUR, NEW);
    let (rc, o) = f.run("hiveflow", &["update"], &[]);
    assert_eq!(rc, 0, "{o}");
    assert!(o.contains(&format!("You are on the latest version (v{CUR}, binary).")), "{o}");
    let (rc, o) = f.run("hiveflow", &["update"], &[("HF_RELEASES_URL", "http://127.0.0.1:1/nope")]);
    assert_eq!(rc, 1, "{o}");
    assert!(o.contains("Could not reach GitHub releases"), "{o}");
}

#[test]
fn auto_update_on_open_installs_and_relaunches() {
    let f = Fx::new("9.9.9", NEW);
    // opted out: never asks GitHub
    let (_, o) = f.run("hiveflow", &["remote", "list"], &[("HIVEFLOW_NO_AUTO_UPDATE", "1")]);
    assert!(!o.contains("updating"), "{o}");
    assert!(f.srv.hits().is_empty(), "{:?}", f.srv.hits());
    // `hiveflow remote` forces the check: installs and execs the new binary
    let (rc, o) = f.run("hiveflow", &["remote", "list"], &[]);
    assert_eq!(rc, 0, "{o}");
    assert!(o.contains("New version available (9.9.9): updating…"), "{o}");
    assert!(o.contains("Updated."), "{o}");
    assert!(o.trim_end().ends_with("hiveflow 9.9.9"), "relaunched into the new binary: {o}");
    assert_eq!(f.version(), "hiveflow 9.9.9");
}

#[test]
fn auto_update_failure_keeps_going() {
    let f = Fx::new("9.9.9", NEW);
    f.srv.set("/releases/download/v9.9.9/SHA256SUMS", format!("{}  {}\n", "b".repeat(64), asset()));
    let (_, o) = f.run("hiveflow", &["remote", "list"], &[]);
    assert!(o.contains("Could not update automatically"), "{o}");
    assert!(o.contains("checksum mismatch"), "{o}");
    assert_eq!(f.version(), format!("hiveflow {CUR}"));
}

/// Regression: a fresh copy must run while other threads keep forking (see `copy_exe`).
#[cfg(target_os = "linux")]
#[test]
fn copied_executable_runs_while_other_threads_spawn() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let stop = AtomicBool::new(false);
    let failed: Vec<String> = std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| while !stop.load(Ordering::Relaxed) { let _ = Command::new("true").current_dir("/").output(); });
        }
        let failed = (0..200).filter_map(|i| {
            let exe = dir.path().join(format!("sh{i}"));
            copy_exe(Path::new("/bin/sh"), &exe);
            Command::new(&exe).args(["-c", ":"]).output().err().map(|e| format!("copy {i}: {e}"))
        }).collect();
        stop.store(true, Ordering::Relaxed);
        failed
    });
    assert!(failed.is_empty(), "{failed:?}");
}
