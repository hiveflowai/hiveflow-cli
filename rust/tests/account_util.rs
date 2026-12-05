//! Shared helpers for the account-group integration tests (included with `#[path]`).
//! Every run uses a temp HOME and config dir, never the real ~/.config/hiveflow,
//! and talks only to a local fake backend (the same Python servers the bash suites use).
#![allow(dead_code)]
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub const AGENT: &str = "aaaaaaaaaaaaaaaaaa0b1c2d";

pub fn servers_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity/cases/account/servers")
}

pub struct Env {
    pub dir: tempfile::TempDir,
    pub server: Option<Child>,
    pub url: String,
}

impl Drop for Env {
    fn drop(&mut self) {
        if let Some(c) = self.server.as_mut() { let _ = c.kill(); let _ = c.wait(); }
    }
}

pub struct Out {
    pub rc: i32,
    pub stdout: String,
    pub stderr: String,
    pub all: String,
}

impl Env {
    /// Starts `servers/<name>.py` (or no server with "").
    pub fn new(server: &str) -> Env {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("home")).unwrap();
        std::fs::create_dir_all(dir.path().join("cfg")).unwrap();
        std::fs::write(dir.path().join("cfg/config.json"), r#"{"auth":{"token":"hf_test"}}"#).unwrap();
        std::fs::write(dir.path().join("requests.jsonl"), "").unwrap();
        let mut env = Env { dir, server: None, url: "http://127.0.0.1:1".into() };
        if !server.is_empty() {
            let port = env.dir.path().join("port");
            let child = Command::new("python3")
                .arg(servers_dir().join(format!("{server}.py")))
                .arg(&port).arg(env.dir.path().join("requests.jsonl"))
                .stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("python3");
            env.server = Some(child);
            for _ in 0..600 {
                if std::fs::read_to_string(&port).map(|s| !s.is_empty()).unwrap_or(false) { break; }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            env.url = format!("http://127.0.0.1:{}", std::fs::read_to_string(&port).unwrap().trim());
        }
        env
    }

    pub fn path(&self, p: &str) -> PathBuf { self.dir.path().join(p) }

    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hiveflow"));
        c.args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.path("home"))
            .env("HF_CONFIG_DIR", self.path("cfg"))
            .env("HIVEFLOW_CONFIG_DIR", self.path("cfg"))
            .env("HIVEFLOW_API_URL", &self.url)
            .env("HIVEFLOW_LANG", "en")
            .env("HF_LINKS", "0")
            .env("HIVEFLOW_NO_AUTO_UPDATE", "1")
            .env("HIVEFLOW_NO_UPDATE_CHECK", "1")
            .env("HF_BLURB_DEVS", "")
            .current_dir(self.path("home"));
        c
    }

    pub fn run_with(&self, args: &[&str], envs: &[(&str, &str)], stdin: Option<&str>) -> Out {
        let mut c = self.cmd(args);
        for (k, v) in envs { c.env(k, v); }
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        {
            let mut si = child.stdin.take().unwrap();
            if let Some(s) = stdin { let _ = si.write_all(s.as_bytes()); }
        }
        let o = child.wait_with_output().unwrap();
        let stdout = strip(&String::from_utf8_lossy(&o.stdout));
        let stderr = strip(&String::from_utf8_lossy(&o.stderr));
        Out { rc: o.status.code().unwrap_or(-1), all: format!("{stdout}{stderr}"), stdout, stderr }
    }

    pub fn run(&self, args: &[&str]) -> Out { self.run_with(args, &[], None) }

    pub fn requests(&self) -> Vec<Value> {
        std::fs::read_to_string(self.path("requests.jsonl")).unwrap_or_default()
            .lines().filter(|l| !l.is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    pub fn last(&self) -> Value { self.requests().pop().unwrap_or(Value::Null) }

    /// "METHOD /path?query" of the last request
    pub fn last_mp(&self) -> String {
        let l = self.last();
        format!("{} {}", l["method"].as_str().unwrap_or(""), l["path"].as_str().unwrap_or(""))
    }

    pub fn last_path(&self) -> String { self.last()["path"].as_str().unwrap_or("").to_string() }
    pub fn last_method(&self) -> String { self.last()["method"].as_str().unwrap_or("").to_string() }
    pub fn last_body(&self) -> String { self.last()["body"].to_string() }

    /// Changes the mode of the mail fake backend (PUT /mode).
    pub fn mode(&self, m: &str) {
        let _ = reqwest::blocking::Client::new().put(format!("{}/mode", self.url)).body(format!("{{\"mode\":\"{m}\"}}")).send();
    }
}

#[track_caller]
pub fn has(out: &Out, needle: &str) {
    assert!(out.all.contains(needle), "missing {needle:?} in:\n{}", out.all);
}

#[track_caller]
pub fn hasnt(out: &Out, needle: &str) {
    assert!(!out.all.contains(needle), "unexpected {needle:?} in:\n{}", out.all);
}

/// Drops ANSI colors (the bash suites ran with HF_C_* = "").
pub fn strip(s: &str) -> String {
    regex::Regex::new("\x1b\\[[0-9;?]*[a-zA-Z]").unwrap().replace_all(s, "").to_string()
}
