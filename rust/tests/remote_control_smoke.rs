//! Cross-platform smoke test of the core CLI (runs on Linux, macOS and Windows):
//! `--version`, writing config, and Remote Control end to end with the `local:`
//! relay: `remote control` → state files in `<config>/rc/<sid>/` → a message
//! dropped in the local inbox gets answered in the outbox → `remote stop` kills the
//! daemon and marks the session disconnected.
//!
//! On Windows the CLI runs with bash hidden (PATH = System32 only, Program Files
//! pointed at an empty dir), proving the core needs no Git Bash. Never touches
//! the real ~/.config/hiveflow or the network.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Env { dir: tempfile::TempDir }

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        for d in ["home", "cfg", "work", "empty"] { std::fs::create_dir_all(dir.path().join(d)).unwrap(); }
        Env { dir }
    }
    fn path(&self, p: &str) -> PathBuf { self.dir.path().join(p) }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hiveflow"));
        c.args(args);
        for (k, _) in std::env::vars() {
            if k.starts_with("HF_") || k.starts_with("HIVEFLOW_") || k.starts_with("CODER_") { c.env_remove(&k); }
        }
        c.env("HOME", self.path("home")).env("USERPROFILE", self.path("home"))
            .env("HF_CONFIG_DIR", self.path("cfg")).env("HIVEFLOW_CONFIG_DIR", self.path("cfg"))
            .env("HIVEFLOW_API_URL", "http://127.0.0.1:9")
            .env("HIVEFLOW_NO_AUTO_UPDATE", "1").env("HIVEFLOW_NO_UPDATE_CHECK", "1")
            .env("HF_LINKS", "0").env("NO_COLOR", "1").env("HF_RC_POLL", "1")
            .env("HF_RC_TCC_HOME", self.path("home")).env("HF_RC_SESSION_SEED", "smoke")
            .env("PWD", self.path("work"))
            .current_dir(self.path("work"));
        if cfg!(windows) {
            // No bash anywhere: only the Windows system directories on PATH and
            // Program Files / LOCALAPPDATA pointed at an empty folder.
            let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            c.env("PATH", format!(r"{sysroot}\System32;{sysroot};{sysroot}\System32\WindowsPowerShell\v1.0"));
            for k in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"] { c.env(k, self.path("empty")); }
        }
        c
    }
    fn run(&self, args: &[&str], envs: &[(&str, &str)]) -> (i32, String) {
        let mut c = self.cmd(args);
        for (k, v) in envs { c.env(k, v); }
        let o = c.stdin(Stdio::null()).output().unwrap();
        let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        (o.status.code().unwrap_or(-1), regex::Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap().replace_all(&all, "").to_string())
    }
    fn rc_dir(&self) -> Option<PathBuf> {
        std::fs::read_dir(self.path("cfg").join("rc")).ok()?.flatten().map(|e| e.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("sess-"))
    }
    fn log(&self) -> String {
        self.rc_dir().and_then(|d| std::fs::read_to_string(d.join("daemon.log")).ok()).unwrap_or_default()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // Never leave a daemon behind if an assertion failed halfway.
        if let Some(d) = self.rc_dir() {
            if let Ok(sid) = std::fs::read_to_string(d.join("session")) {
                let _ = self.cmd(&["remote", "stop"]).env("HF_RC_SID", sid.trim()).stdin(Stdio::null())
                    .stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
        }
    }
}

fn wait_for<F: FnMut() -> bool>(secs: u64, mut f: F) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) { if f() { return true; } std::thread::sleep(Duration::from_millis(100)); }
    false
}

fn read_json(p: &Path) -> Value { serde_json::from_str(&std::fs::read_to_string(p).unwrap_or_default()).unwrap_or(Value::Null) }

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    Command::new("kill").arg("-0").arg(pid.to_string()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    let o = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output();
    o.map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\""))).unwrap_or(false)
}

#[test]
fn version_config_and_remote_control_local_relay() {
    let e = Env::new();

    // --version
    let (rc, out) = e.run(&["--version"], &[]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains(env!("CARGO_PKG_VERSION")), "{out}");

    // config: language + local relay, written by the CLI itself
    std::fs::write(e.path("cfg").join("config.json"), "{\"lang\":\"en\"}\n").unwrap();
    let relay = e.path("relay");
    let relay_arg = format!("local:{}", relay.display());
    let (rc, out) = e.run(&["remote", "relay", &relay_arg], &[]);
    assert_eq!(rc, 0, "{out}");
    let cfg = read_json(&e.path("cfg").join("config.json"));
    assert_eq!(cfg["remote"]["relay"], Value::String(relay_arg.clone()), "{cfg}");

    // remote control: registers in the local relay and leaves the daemon running
    let (rc, out) = e.run(&["remote", "control"], &[]);
    assert_eq!(rc, 0, "{out}");
    let sdir = e.rc_dir().unwrap_or_else(|| panic!("no rc/<sid> dir; output: {out}"));
    let sid = sdir.file_name().unwrap().to_string_lossy().to_string();
    assert_eq!(std::fs::read_to_string(sdir.join("session")).unwrap().trim(), sid);
    assert!(sdir.join("conversation").is_file(), "conversation state file");
    let pid: u32 = std::fs::read_to_string(sdir.join("daemon.pid")).unwrap().trim().parse().unwrap();
    assert!(wait_for(5, || alive(pid)), "daemon {pid} alive");
    let sess = relay.join("sessions").join(format!("{sid}.json"));
    assert_eq!(read_json(&sess)["status"], "connected");

    // a web message in the inbox is picked up and answered
    std::fs::write(relay.join("inbox").join("m1.json"), r#"{"text":"/remote relay"}"#).unwrap();
    let outf = relay.join("outbox").join("m1.json");
    assert!(wait_for(60, || outf.is_file()), "answer in outbox; daemon.log:\n{}", e.log());
    let v = read_json(&outf);
    assert_eq!(v["msg_id"], "m1");
    assert_eq!(v["status"], "done");
    assert!(v["output"].as_str().unwrap_or("").contains(&relay_arg), "{v}");
    assert!(!relay.join("inbox").join("m1.json").exists(), "message consumed");

    // remote sessions lists it
    let (rc, out) = e.run(&["remote", "sessions"], &[]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains(&sid), "{out}");

    // remote stop: kills the daemon (and its tree on Windows), disconnects
    let (rc, out) = e.run(&["remote", "stop"], &[("HF_RC_SID", &sid)]);
    assert_eq!(rc, 0, "{out}");
    assert!(wait_for(10, || !alive(pid)), "daemon {pid} still alive after remote stop");
    assert!(!sdir.join("daemon.pid").exists());
    assert_eq!(read_json(&sess)["status"], "disconnected");
}
