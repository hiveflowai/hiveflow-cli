//! Port de tests/test_bash_exec.sh y tests/test_bash_exec_stream.sh.
use super::*;
use crate::agent::permissions;
use crate::agent::tools::util::testing::*;

fn section<'a>(out: &'a str, name: &str) -> &'a str {
    let start = out.find(&format!("--- {name} ---\n")).map(|i| i + name.len() + 9).unwrap_or(out.len());
    let rest = &out[start..];
    if name == "stdout" { &rest[..rest.find("--- stderr ---").unwrap_or(rest.len())] } else { rest }
}

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"bash_exec".to_string()));
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool bash_exec; tool_bash_exec_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&definition()).unwrap(), o.trim_end());
}

#[test]
fn happy_paths() {
    let _sb = Sandbox::new();
    let r = call(handler, r#"{"command":"echo hello"}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("exit=0") && r.stdout.contains("timed_out=false") && r.stdout.contains("hello") && r.stdout.contains("(empty)"));
    assert!(r.stdout.starts_with("bash_exec: exit=0 timed_out=false duration="));
    let r = call(handler, r#"{"command":"false"}"#);
    assert_eq!((r.rc, r.stdout.contains("exit=1")), (0, true));
    let r = call(handler, r#"{"command":"echo to_out; echo to_err >&2"}"#);
    assert!(section(&r.stdout, "stdout").contains("to_out") && !section(&r.stdout, "stdout").contains("to_err"));
    assert!(section(&r.stdout, "stderr").contains("to_err"));
    let r = handler(&serde_json::json!({"command":"x=1\ny=2\necho $((x+y))"}));
    assert!(section(&r.stdout, "stdout").contains('3'));
    let r = call(handler, r#"{"command":"pwd"}"#);
    assert!(r.stdout.contains("work"));
    let r = call(handler, r#"{"command":"echo err-only >&2"}"#);
    assert!(section(&r.stdout, "stdout").starts_with("(empty)") && section(&r.stdout, "stderr").contains("err-only"));
    // stdout sin salto final: la sección de stderr queda pegada (igual que bash)
    let r = call(handler, r#"{"command":"printf x"}"#);
    assert!(r.stdout.contains("x--- stderr ---\n(empty)\n"));
}

#[test]
fn timeout_and_truncation() {
    let _sb = Sandbox::new();
    let t = std::time::Instant::now();
    let r = call(handler, r#"{"command":"sleep 5","timeout_seconds":1}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("timed_out=true") && r.stdout.contains("exit=143"), "{}", r.stdout);
    assert!(t.elapsed().as_secs() <= 4);
    let r = call(handler, r#"{"command":"echo fast","timeout_seconds":10}"#);
    assert!(r.stdout.contains("timed_out=false"));
    std::env::set_var("CODER_BASH_EXEC_MAX_OUTPUT_BYTES", "128");
    let r = call(handler, r#"{"command":"head -c 5000 /dev/zero | tr \"\\0\" \"A\""}"#);
    assert!(r.stdout.contains("[...truncated 4872 of 5000 bytes...]"));
    // un TERM ignorado → SIGKILL tras la gracia
    std::env::set_var("CODER_BASH_EXEC_KILL_GRACE_SECONDS", "0");
    let r = call(handler, r#"{"command":"trap '' TERM; sleep 3","timeout_seconds":1}"#);
    assert!(r.stdout.contains("timed_out=true"));
}

#[test]
fn validation() {
    let _sb = Sandbox::new();
    assert_eq!(call(handler, "{}").rc, 2);
    assert!(call(handler, "{}").stderr.contains("missing required field 'command'"));
    assert_eq!(call(handler, r#"{"command":""}"#).rc, 2);
    assert_eq!(call(handler, r#"{"command":"echo","timeout_seconds":"abc"}"#).rc, 2);
    assert_eq!(call(handler, r#"{"command":"echo","timeout_seconds":0}"#).rc, 2);
    let r = call(handler, r#"{"command":"echo","timeout_seconds":3601}"#);
    assert!(r.rc == 2 && r.stderr.contains("out of range [1, 3600]"));
    std::env::set_var("CODER_BASH_EXEC_MAX_OUTPUT_BYTES", "x");
    assert_eq!(call(handler, r#"{"command":"echo"}"#).rc, 1);
}

#[test]
fn permissions_and_denylist() {
    let sb = Sandbox::new();
    std::env::set_var("CODER_YES", "0");
    let r = call(handler, r#"{"command":"echo x"}"#);
    assert_eq!((r.rc, r.stderr.contains("permission denied")), (1, true));
    std::env::set_var("CODER_YES", "1");
    let marker = format!("{}/should_not_exist", sb.root());
    for cmd in ["rm -rf / --no-preserve-root", "sudo rm -rf /tmp/x", "mkfs.ext4 /dev/sda1", ":(){:|:&};:"] {
        let r = handler(&serde_json::json!({"command": format!("{cmd}; touch {marker}")}));
        assert_eq!(r.rc, 1, "{cmd}");
        assert!(r.stderr.contains("DENIED: hard denylist match"), "{cmd}");
    }
    assert!(!std::path::Path::new(&marker).exists());
    permissions::deny("bash_exec", "*curl evil.com*");
    assert_eq!(call(handler, r#"{"command":"curl evil.com/x"}"#).rc, 1);
    std::env::set_var("CODER_YES", "0");
    permissions::allow("bash_exec", "echo allowed*");
    let r = call(handler, r#"{"command":"echo allowed-ok"}"#);
    assert_eq!((r.rc, r.stdout.contains("allowed-ok")), (0, true));
}

#[test]
fn live_stream() {
    let _sb = Sandbox::new();
    let (r, live) = capture_fd2(|| call(handler, r#"{"command":"echo TICK_DEFAULT"}"#));
    assert!(r.stdout.contains("TICK_DEFAULT") && live.is_empty());
    std::env::set_var("CODER_TOOL_LIVE_STREAM", "1");
    let (r, live) = capture_fd2(|| call(handler, r#"{"command":"echo TICK_STREAM"}"#));
    assert!(r.stdout.contains("TICK_STREAM") && r.stdout.contains("exit=0") && live.contains("TICK_STREAM"));
    let (r, live) = capture_fd2(|| call(handler, r#"{"command":"echo ONLY_ERR >&2"}"#));
    assert!(section(&r.stdout, "stderr").contains("ONLY_ERR") && section(&r.stdout, "stdout").contains("(empty)") && live.contains("ONLY_ERR"));
    let t = std::time::Instant::now();
    let (r, _) = capture_fd2(|| call(handler, r#"{"command":"sleep 5","timeout_seconds":1}"#));
    assert!(r.stdout.contains("timed_out=true") && t.elapsed().as_secs() <= 5);
    let (r, _) = capture_fd2(|| call(handler, r#"{"command":"exit 7"}"#));
    assert!(r.stdout.contains("exit=7") && r.stdout.contains("timed_out=false"));
    let (r, live) = capture_fd2(|| call(handler, r#"{"command":"echo OUT_TOKEN; echo ERR_TOKEN >&2"}"#));
    assert!(section(&r.stdout, "stdout").contains("OUT_TOKEN") && !section(&r.stdout, "stdout").contains("ERR_TOKEN"));
    assert!(section(&r.stdout, "stderr").contains("ERR_TOKEN") && !section(&r.stdout, "stderr").contains("OUT_TOKEN"));
    assert!(live.contains("OUT_TOKEN") && live.contains("ERR_TOKEN"));
    let (r, _) = capture_fd2(|| call(handler, r#"{"command":"printf 'A\\nB\\nC\\n'"}"#));
    assert!(section(&r.stdout, "stdout").starts_with("A\nB\nC\n"));
    std::env::set_var("CODER_BASH_EXEC_MAX_OUTPUT_BYTES", "64");
    let (r, _) = capture_fd2(|| call(handler, r#"{"command":"printf %s $(printf x%.0s {1..200})"}"#));
    assert!(r.stdout.contains("truncated"));
    std::env::set_var("CODER_TOOL_LIVE_STREAM", "0");
    let (r, live) = capture_fd2(|| call(handler, r#"{"command":"echo OFF_TOKEN"}"#));
    assert!(r.stdout.contains("OFF_TOKEN") && live.is_empty());
}

#[test]
fn same_output_as_bash() {
    let _sb = Sandbox::new();
    std::env::set_var("CODER_BASH_EXEC_MAX_OUTPUT_BYTES", "40");
    let norm = |s: &str| regex::Regex::new(r"duration=\d+s").unwrap().replace(s, "duration=Ns").to_string();
    for input in [
        r#"{"command":"echo a; echo b >&2; exit 3"}"#, r#"{"command":"printf 'no-newline'"}"#,
        r#"{"command":"seq 1 100"}"#, r#"{"command":"true"}"#, r#"{"command":"rm -rf /"}"#, r#"{"command":""}"#,
        r#"{"command":"echo","timeout_seconds":0}"#, r#"{"command":"echo ñandú; kill -9 $$"}"#,
    ] {
        let r = call(handler, input);
        let (o, e, rc) = bash_tool("bash_exec", input);
        assert_eq!((norm(&r.stdout), r.stderr.as_str(), r.rc), (norm(&o), e.as_str(), rc), "input {input}");
    }
}
