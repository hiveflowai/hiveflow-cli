//! Pruebas del binario para el grupo devops fuera de workers: cuerpo grande
//! (port de tests/test_api_large_body.sh), cron de /tickets con crontab falso,
//! intake, deploy, loop y eval. Todo local: backend falso (mock_backend.py),
//! HOME/config temporales y binarios falsos en el PATH.
// unix-only: the bash parity harness, `#!/bin/sh` fake tools and POSIX signals.
// Windows is covered by tests/windows_smoke.rs.
#![cfg(unix)]
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    backend: Option<(Child, u16)>,
}

impl Drop for Env {
    fn drop(&mut self) { if let Some((c, _)) = self.backend.as_mut() { let _ = c.kill(); let _ = c.wait(); } }
}

fn write_exec(p: &Path, body: &str) {
    std::fs::write(p, body).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn setup(cfg: Value, rules: Option<Value>) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    for d in ["home", "cfg", "bin"] { std::fs::create_dir_all(root.join(d)).unwrap(); }
    write_exec(&root.join("bin/crontab"), "#!/bin/bash\nif [ \"${1:-}\" = \"-l\" ]; then cat \"$T/crontab\" 2>/dev/null; exit 0; fi\ncat > \"$T/crontab.tmp\" && mv \"$T/crontab.tmp\" \"$T/crontab\"\n");
    let mut backend = None;
    let mut cfg = cfg;
    if let Some(r) = rules {
        std::fs::write(root.join("rules.json"), r.to_string()).unwrap();
        let mock = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity/mock_backend.py");
        let child = Command::new("python3").arg(mock).args(["--log"]).arg(root.join("requests.jsonl"))
            .arg("--rules").arg(root.join("rules.json")).arg("--port-file").arg(root.join("port")).spawn().unwrap();
        let mut port = 0;
        for _ in 0..600 {
            if let Ok(s) = std::fs::read_to_string(root.join("port")) { if let Ok(p) = s.trim().parse() { port = p; break; } }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(port > 0, "mock backend no arrancó");
        cfg["tickets"]["api_url"] = json!(format!("http://127.0.0.1:{port}"));
        backend = Some((child, port));
    } else if cfg.get("tickets").is_some() {
        cfg["tickets"]["api_url"] = json!("http://127.0.0.1:9");
    }
    std::fs::write(root.join("cfg/config.json"), cfg.to_string()).unwrap();
    Env { _tmp: tmp, root, backend }
}

impl Env {
    fn run(&self, args: &[&str], extra: &[(&str, String)]) -> (i32, String) {
        let api = self.backend.as_ref().map(|(_, p)| format!("http://127.0.0.1:{p}")).unwrap_or_else(|| "http://127.0.0.1:9".into());
        let mut c = Command::new(env!("CARGO_BIN_EXE_hiveflow"));
        c.args(args).current_dir(self.root.join("home"))
            .env("HOME", self.root.join("home")).env("HF_CONFIG_DIR", self.root.join("cfg")).env("HIVEFLOW_CONFIG_DIR", self.root.join("cfg"))
            .env("HF_CONFIG_FILE", self.root.join("cfg/config.json")).env("HIVEFLOW_API_URL", api)
            .env("HIVEFLOW_LANG", "en").env("HIVEFLOW_NO_UPDATE", "1").env("NO_COLOR", "1").env("T", &self.root)
            .env("PATH", format!("{}:{}", self.root.join("bin").display(), std::env::var("PATH").unwrap()))
            .env_remove("HF_API_STUB").env_remove("HF_METRICS_FILE").env_remove("HF_TRACE_DIR").env_remove("HF_EVAL_DIR");
        for (k, v) in extra { c.env(k, v); }
        let o = c.output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
    }
    fn requests(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.join("requests.jsonl")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    fn crontab(&self) -> String { std::fs::read_to_string(self.root.join("crontab")).unwrap_or_default() }
}

/// test_api_large_body.sh: un tablero de varios MB viaja entero en el PATCH.
#[test]
fn large_board_body_arrives_complete() {
    let cards: Vec<Value> = (0..100).map(|i| json!({"id": format!("c{i}"), "column": "To Do", "description": "x".repeat(40000)})).collect();
    let board = json!({"success": true, "data": {"data": {"columns": ["To Do"], "cards": cards}}});
    let e = setup(json!({"tickets": {"kanban_id": "k1"}}), Some(json!([{"method": "GET", "path": "^/api/app-instances/k1$", "body": board}])));
    std::fs::write(e.root.join("alert.json"), r#"{"title":"Boom","level":"error"}"#).unwrap();
    let (rc, out) = e.run(&["intake", "alert", e.root.join("alert.json").to_str().unwrap()], &[]);
    assert_eq!(rc, 0, "{out}");
    let patch = e.requests().into_iter().find(|r| r["method"] == "PATCH").expect("PATCH enviado");
    let cards = patch["body"]["payload"]["fields"]["cards"].as_array().unwrap();
    assert_eq!(cards.len(), 101, "las 100 cards + la nueva");
    assert!(patch["body"].to_string().len() > 3_000_000, "body de varios MB completo");
    assert_eq!(cards[0]["description"].as_str().unwrap().len(), 40000);
    let new = cards.last().unwrap();
    assert_eq!(new["priority"], "high");
    assert!(new["ticketId"].as_str().unwrap().starts_with("HF-alert-"));
    // idempotente: mismo contenido → mismo id (md5 de origen|repo|título)
    let id = new["ticketId"].as_str().unwrap();
    let expect = format!("HF-alert-{}", &md5_ref(b"alert||Boom")[..8]);
    assert_eq!(id, expect);
}

/// md5 de referencia (vía `md5`/`md5sum` del sistema) para validar el id.
fn md5_ref(data: &[u8]) -> String {
    let tool = if Path::new("/sbin/md5").exists() { ("md5", vec!["-q"]) } else { ("md5sum", vec![]) };
    let mut c = Command::new(tool.0).args(tool.1).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    c.stdin.take().unwrap().write_all(data).unwrap();
    let o = c.wait_with_output().unwrap();
    String::from_utf8_lossy(&o.stdout).split_whitespace().next().unwrap().to_string()
}

#[test]
fn tickets_cron_keeps_foreign_lines() {
    let e = setup(json!({}), None);
    std::fs::write(e.root.join("crontab"), "0 1 * * * echo keep\n").unwrap();
    let (rc, _) = e.run(&["tickets", "cron", "on"], &[]);
    assert_eq!(rc, 0);
    let c = e.crontab();
    assert!(c.starts_with("0 1 * * * echo keep\n*/5 * * * * PATH="), "{c}");
    assert!(c.contains(" tickets watch >> ") && c.trim_end().ends_with("# hiveflow-tickets-watch"));
    e.run(&["tickets", "cron", "on"], &[]);
    assert_eq!(e.crontab().matches("# hiveflow-tickets-watch").count(), 1, "on dos veces no duplica");
    let (rc, out) = e.run(&["tickets", "cron", "status"], &[]);
    assert_eq!(rc, 1, "sin watch.log el status sale con 1, como bash");
    assert!(out.contains("Cron ACTIVE"));
    e.run(&["tickets", "cron", "off"], &[]);
    assert_eq!(e.crontab(), "0 1 * * * echo keep\n");
}

#[test]
fn deploy_check_counts_degraded() {
    let e = setup(json!({}), Some(json!([{"method": "GET", "path": "^/down$", "status": 503, "body": {}}])));
    let port = e.backend.as_ref().unwrap().1;
    let cfg = json!({"deploy": {"targets": [{"name": "ok", "url": format!("http://127.0.0.1:{port}/health")},
        {"name": "down", "url": format!("http://127.0.0.1:{port}/down")}, {"name": "gone", "url": "http://127.0.0.1:9/x"}]}});
    std::fs::write(e.root.join("cfg/config.json"), cfg.to_string()).unwrap();
    let (rc, out) = e.run(&["deploy", "check"], &[("HF_METRICS_FILE", e.root.join("m.jsonl").to_string_lossy().to_string())]);
    assert_eq!(rc, 2, "{out}");
    assert!(out.contains("200 ") && out.contains("503 ") && out.contains("000 "));
    let m = std::fs::read_to_string(e.root.join("m.jsonl")).unwrap();
    assert_eq!(m.matches("\"health_fail\"").count(), 2);
    assert_eq!(m.matches("\"health_ok\"").count(), 1);
}

#[test]
fn intake_debt_and_loop_trace() {
    let e = setup(json!({}), Some(json!([{"method": "GET", "path": "^/api/app-instances/k1$", "body": {"success": true, "data": {"data": {"columns": ["To Do"], "cards": []}}}}])));
    let repo = e.root.join("demo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("a.js"), "// FIXME: uno\n// HACK: dos\n// XXX: tres\n// FIXME: cuatro\n").unwrap();
    for a in [vec!["init", "-q"], vec!["add", "-A"], vec!["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "x"]] {
        assert!(Command::new("git").args(&a).current_dir(&repo).status().unwrap().success());
    }
    let port = e.backend.as_ref().unwrap().1;
    std::fs::write(e.root.join("cfg/config.json"), json!({"tickets": {"kanban_id": "k1", "api_url": format!("http://127.0.0.1:{port}"), "repos": {"demo": repo}}}).to_string()).unwrap();
    let (rc, out) = e.run(&["intake", "debt", "10"], &[]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(out.matches("[intake] HF-debt-").count(), 3, "3 marcas por repo: {out}");

    // /loop trace sobre una trayectoria escrita a mano
    let td = e.root.join("traces");
    std::fs::create_dir_all(&td).unwrap();
    std::fs::write(td.join("HF-1.jsonl"), "{\"iteration\":1,\"event\":\"tests_fail\",\"failing\":\"abc\"}\n").unwrap();
    let (rc, out) = e.run(&["loop", "trace", "HF-1"], &[("HF_TRACE_DIR", td.to_string_lossy().to_string())]);
    assert_eq!(rc, 0);
    assert!(out.contains("[iter 1] tests_fail") && out.contains("failing tests: abc"), "{out}");
}

#[test]
fn eval_add_list_compare() {
    let e = setup(json!({}), None);
    let repo = e.root.join("demo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |a: &[&str]| assert!(Command::new("git").args(["-c", "user.email=t@t", "-c", "user.name=t"]).args(a).current_dir(&repo).status().unwrap().success());
    git(&["init", "-q"]);
    std::fs::write(repo.join("app.js"), "1\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "init"]);
    std::fs::create_dir_all(repo.join("tests")).unwrap();
    std::fs::write(repo.join("app.js"), "2\n").unwrap();
    std::fs::write(repo.join("tests/app.test.js"), "t\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "fix: dos"]);
    let sha = String::from_utf8(Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&repo).output().unwrap().stdout).unwrap();
    std::fs::write(e.root.join("cfg/config.json"), json!({"tickets": {"repos": {"demo": repo}}}).to_string()).unwrap();
    let (rc, out) = e.run(&["eval", "add", "demo", sha.trim()], &[]);
    assert_eq!(rc, 0, "{out}");
    let cases = std::fs::read_to_string(e.root.join("cfg/eval/cases.jsonl")).unwrap();
    let c: Value = serde_json::from_str(cases.lines().next().unwrap()).unwrap();
    assert_eq!(c["expected_files"], json!(["app.js"]), "los tests no cuentan como archivos esperados");
    assert_eq!(c["title"], "fix: dos");
    let (_, again) = e.run(&["eval", "add", "demo", sha.trim()], &[]);
    assert!(again.contains("already in the bench"));
    let (_, list) = e.run(&["eval", "list"], &[]);
    assert!(list.contains("fix: dos") && list.contains("1 cases"), "{list}");
    let runs = e.root.join("cfg/eval/runs");
    std::fs::create_dir_all(&runs).unwrap();
    std::fs::write(runs.join("run-1.jsonl"), "{\"case\":\"A\",\"tool\":\"x\",\"score\":50}\n").unwrap();
    std::fs::write(runs.join("run-2.jsonl"), "{\"case\":\"A\",\"tool\":\"y\",\"score\":75}\n").unwrap();
    let (_, cmp) = e.run(&["eval", "compare"], &[]);
    assert!(cmp.contains("▲ +25 points") && cmp.contains("A: 50 → 75"), "{cmp}");
}
