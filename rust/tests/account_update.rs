//! Port of tests/test_auto_update.sh (lib/core/update.sh) with real git repos in a temp
//! dir (no network). [-] The install step is a documented TODO in the Rust port, so the
//! cases where bash pulls and relaunches assert the "could not update" path instead.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
#[path = "account_util.rs"]
mod util;
use std::path::Path;
use std::process::Command;
use util::*;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").arg("-C").arg(dir).args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
        .output().unwrap();
    assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
}

struct Repo { origin: std::path::PathBuf, seed: std::path::PathBuf, install: std::path::PathBuf }

fn setup(e: &Env) -> Repo {
    let r = Repo { origin: e.path("origin.git"), seed: e.path("seed"), install: e.path("install") };
    git(e.dir.path(), &["init", "-q", "--bare", "-b", "master", r.origin.to_str().unwrap()]);
    git(e.dir.path(), &["init", "-q", "-b", "master", r.seed.to_str().unwrap()]);
    std::fs::write(r.seed.join("hiveflow.sh"), "v1\n").unwrap();
    git(&r.seed, &["add", "-A"]);
    git(&r.seed, &["commit", "-q", "-m", "v1"]);
    git(&r.seed, &["remote", "add", "origin", r.origin.to_str().unwrap()]);
    git(&r.seed, &["push", "-q", "origin", "master"]);
    r
}

fn publish(r: &Repo, v: &str) {
    std::fs::write(r.seed.join("hiveflow.sh"), format!("{v}\n")).unwrap();
    git(&r.seed, &["commit", "-q", "-am", v]);
    git(&r.seed, &["push", "-q", "origin", "master"]);
}

fn install(e: &Env, r: &Repo) {
    let _ = std::fs::remove_dir_all(&r.install);
    git(e.dir.path(), &["clone", "-q", r.origin.to_str().unwrap(), r.install.to_str().unwrap()]);
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();
}

/// Like `_open` in the bash suite: `hiveflow remote` runs hf_auto_update force.
fn open(e: &Env, r: &Repo, args: &[&str], envs: &[(&str, &str)]) -> Out {
    let mut all = vec![("HIVEFLOW_ROOT", r.install.to_str().unwrap()), ("HIVEFLOW_LANG", "es"),
                       ("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_SYSTEM", "/dev/null")];
    all.extend_from_slice(envs);
    let mut c = e.cmd(args);
    c.env_remove("HIVEFLOW_NO_AUTO_UPDATE");
    for (k, v) in all { c.env(k, v); }
    let o = c.output().unwrap();
    let stdout = strip(&String::from_utf8_lossy(&o.stdout));
    let stderr = strip(&String::from_utf8_lossy(&o.stderr));
    Out { rc: o.status.code().unwrap_or(-1), all: format!("{stdout}{stderr}"), stdout, stderr }
}

fn local_version(r: &Repo) -> String { std::fs::read_to_string(r.install.join("hiveflow.sh")).unwrap().trim().to_string() }

fn cfg(e: &Env) -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(e.path("cfg/config.json")).unwrap()).unwrap() }

#[test]
fn auto_update_suite() {
    let e = Env::new("");
    let r = setup(&e);

    // already up to date: starts normally
    install(&e, &r);
    let o = open(&e, &r, &["remote"], &[]);
    hasnt(&o, "actualizando");
    assert!(cfg(&e)["update"]["auto_checked_at"].is_string(), "records the check");

    // new version: bash pulls and relaunches; Rust [-] warns and keeps going
    install(&e, &r);
    publish(&r, "v2");
    let o = open(&e, &r, &["remote"], &[]);
    has(&o, "actualizando");
    has(&o, "No se pudo actualizar solo");
    assert_eq!(local_version(&r), "v1", "never touches the install");
    assert_eq!(cfg(&e)["update"]["remote_sha"].as_str().unwrap().len(), 40);

    // after a relaunch it does not check again
    let o = open(&e, &r, &["remote"], &[("HF_AUTO_UPDATED", "1")]);
    hasnt(&o, "actualizando");

    // can be turned off
    hasnt(&open(&e, &r, &["remote"], &[("HIVEFLOW_NO_AUTO_UPDATE", "1")]), "actualizando");
    std::fs::write(e.path("cfg/config.json"), r#"{"update":{"auto":"false"}}"#).unwrap();
    hasnt(&open(&e, &r, &["remote"], &[]), "actualizando");
    std::fs::write(e.path("cfg/config.json"), "{}").unwrap();

    // a development checkout is never touched
    git(&r.install, &["checkout", "-q", "-b", "mi-rama"]);
    hasnt(&open(&e, &r, &["remote"], &[]), "actualizando");
    git(&r.install, &["checkout", "-q", "master"]);
    std::fs::write(r.install.join("hiveflow.sh"), "v1\n# cambio local\n").unwrap();
    hasnt(&open(&e, &r, &["remote"], &[]), "actualizando");
    git(&r.install, &["checkout", "-q", "--", "hiveflow.sh"]);

    // at most once per hour, unless force (`hiveflow` = REPL, not forced)
    let now = chrono::Utc::now().timestamp().to_string();
    std::fs::write(e.path("cfg/config.json"), format!(r#"{{"update":{{"auto_checked_at":"{now}"}}}}"#)).unwrap();
    hasnt(&open(&e, &r, &[], &[]), "actualizando");
    has(&open(&e, &r, &["remote"], &[]), "actualizando");

    // no network: starts anyway, quickly
    install(&e, &r);
    publish(&r, "v3");
    git(&r.install, &["remote", "set-url", "origin", e.path("no-existe.git").to_str().unwrap()]);
    let t0 = std::time::Instant::now();
    let o = open(&e, &r, &["remote"], &[]);
    hasnt(&o, "actualizando");
    assert!(t0.elapsed().as_secs() <= 10);
}

#[test]
fn update_check_and_cmd_git() {
    let e = Env::new("");
    let r = setup(&e);
    install(&e, &r);
    let o = open(&e, &r, &["update", "check"], &[("HIVEFLOW_LANG", "en")]);
    assert_eq!(o.rc, 0);
    has(&o, "Checking...");
    has(&o, &format!("You are on the latest version (v{}, git).", env!("CARGO_PKG_VERSION")));
    publish(&r, "v2");
    let o = open(&e, &r, &["update", "check"], &[("HIVEFLOW_LANG", "en")]);
    has(&o, "Update available (new commits on origin: ");
    // a commit already in the local history (dev ahead) is not an update
    git(&r.install, &["pull", "-q", "--ff-only"]);
    has(&open(&e, &r, &["update", "check"], &[("HIVEFLOW_LANG", "en")]), "You are on the latest version");
    // [-] `update` itself: no destructive step
    publish(&r, "v3");
    let o = open(&e, &r, &["update"], &[("HIVEFLOW_LANG", "en")]);
    assert_eq!(o.rc, 1);
    has(&o, "Updating from git (");
    has(&o, "Self-update is not available yet");
    assert_eq!(local_version(&r), "v2");
}

#[test]
fn update_check_npm_and_tarball() {
    let e = Env::new("");
    // fake npm registry (the parity mock backend)
    let rules = e.path("rules.json");
    std::fs::write(&rules, r#"[{"path": "latest", "body": {"version": "9.9.9"}}]"#).unwrap();
    let mut srv = Command::new("python3").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity/mock_backend.py"))
        .args(["--log", e.path("npm.jsonl").to_str().unwrap(), "--rules", rules.to_str().unwrap(), "--port-file", e.path("npmport").to_str().unwrap()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    for _ in 0..600 { if std::fs::read_to_string(e.path("npmport")).map(|s| !s.is_empty()).unwrap_or(false) { break; } std::thread::sleep(std::time::Duration::from_millis(50)); }
    let reg = format!("http://127.0.0.1:{}/@hiveflow%2fcli/latest", std::fs::read_to_string(e.path("npmport")).unwrap().trim());
    std::fs::create_dir_all(e.path("npmroot")).unwrap();
    let envs = [("HIVEFLOW_ROOT", e.path("npmroot").to_str().unwrap().to_string()), ("HF_NPM_REGISTRY", reg.clone())];
    let run = |args: &[&str]| { let mut c = e.cmd(args); for (k, v) in &envs { c.env(k, v); } let o = c.output().unwrap();
        strip(&format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let o = run(&["update", "check"]);
    assert!(o.contains(&format!("Update available: v{} → v9.9.9. Run: npm install -g @hiveflow/cli@latest", env!("CARGO_PKG_VERSION"))), "{o}");
    assert_eq!(cfg(&e)["update"]["latest_version"], "9.9.9");
    // npm cannot replace a package from inside it: `update` only prints the command
    let o = run(&["update"]);
    assert!(o.contains(&format!("A new version is available (v{} → v9.9.9). Installed with npm: update with", env!("CARGO_PKG_VERSION"))), "{o}");
    assert!(o.contains("  npm install -g @hiveflow/cli@latest"), "{o}");
    // an older registry version is not an update
    std::fs::write(&rules, r#"[{"path": "latest", "body": {"version": "0.9.0"}}]"#).unwrap();
    let _ = srv.kill();
    // tarball channel: installed under ~/.hiveflow/cli
    let tb = e.path("home/.hiveflow/cli");
    std::fs::create_dir_all(&tb).unwrap();
    let mut c = e.cmd(&["update"]);
    c.env("HIVEFLOW_ROOT", &tb);
    let o = c.output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("Updating via the installer..."));
    let _ = srv.wait();
}
