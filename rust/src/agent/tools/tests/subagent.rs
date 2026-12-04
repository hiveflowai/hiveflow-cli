//! Port de tests/test_subagent.sh y de la parte a nivel tool de
//! tests/test_smoke_subagent_offline.sh (el loop con LLM simulado es del grupo engine).
use super::*;
use crate::agent::tools::util::testing::*;

const FAKE: &str = r#"#!/bin/bash
if [ "${1:-}" != "-agent" ]; then echo "fake_coder: expected -agent as first arg, got: ${1:-}" >&2; exit 99; fi
shift
prompt="$*"
read -r head rest <<<"$prompt"
case "$head" in
    SLEEP) sleep "${rest:-5}" ;;
    BIG) head -c "${rest:-1000}" /dev/zero | tr '\0' 'A' ;;
    STDERR) echo "fake-stderr: $rest" >&2 ;;
    EXIT) exit "${rest:-0}" ;;
    PWD) pwd -P ;;
    DEPTH) echo "depth=${CODER_SUBAGENT_DEPTH:-unset}" ;;
    *) echo "fake: $prompt" ;;
esac
exit 0
"#;

fn fake(sb: &Sandbox) -> String {
    let p = format!("{}/fake_coder.sh", sb.root());
    std::fs::write(&p, FAKE).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("CODER_SUBAGENT_BIN", &p);
    p
}

fn section<'a>(out: &'a str, name: &str) -> &'a str {
    let start = out.find(&format!("--- {name} ---\n")).map(|i| i + name.len() + 9).unwrap_or(out.len());
    let rest = &out[start..];
    if name == "stdout" { &rest[..rest.find("--- stderr ---").unwrap_or(rest.len())] } else { rest }
}

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"subagent".to_string()));
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool subagent; tool_subagent_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&definition()).unwrap(), o.trim_end());
}

#[test]
fn default_bin_is_this_executable() {
    let _sb = Sandbox::new();
    assert_eq!(resolve_bin().unwrap(), std::env::current_exe().unwrap().to_string_lossy());
    std::env::set_var("CODER_SUBAGENT_BIN", "/no/such/coder.sh");
    assert_eq!(resolve_bin(), None);
}

#[test]
fn happy_paths_and_depth() {
    let sb = Sandbox::new();
    fake(&sb);
    let r = call(handler, r#"{"prompt":"hola mundo"}"#);
    assert_eq!(r.rc, 0);
    for s in ["exit=0", "timed_out=false", "depth=1", "fake: hola mundo", "(empty)"] { assert!(r.stdout.contains(s), "{s}"); }
    let r = call(handler, r#"{"prompt":"EXIT 7"}"#);
    assert_eq!((r.rc, r.stdout.contains("exit=7")), (0, true));
    let r = call(handler, r#"{"prompt":"STDERR este_va_a_stderr"}"#);
    assert!(section(&r.stdout, "stderr").contains("este_va_a_stderr") && !section(&r.stdout, "stdout").contains("este_va_a_stderr"));
    let r = handler(&serde_json::json!({"prompt":"PWD","working_directory": format!("{}/home", sb.root())}));
    assert!(section(&r.stdout, "stdout").contains("/home"));
    assert!(call(handler, r#"{"prompt":"DEPTH"}"#).stdout.contains("depth=1"));
    std::env::set_var("CODER_SUBAGENT_DEPTH", "1");
    let r = call(handler, r#"{"prompt":"DEPTH"}"#);
    assert!(r.stdout.contains("depth=2") && r.stdout.lines().next().unwrap().ends_with("depth=2"));
    std::env::set_var("CODER_SUBAGENT_DEPTH", "2");
    assert!(call(handler, r#"{"prompt":"ok"}"#).stdout.contains("depth=3"));
    for d in ["3", "5"] {
        std::env::set_var("CODER_SUBAGENT_DEPTH", d);
        let r = call(handler, r#"{"prompt":"deberia rechazarse"}"#);
        assert_eq!((r.rc, r.stderr.contains("recursion depth")), (1, true));
        // smoke offline: lo que ve el LLM (stdout+stderr) menciona el rechazo
        assert!(r.combined().contains("refusing to spawn child"));
    }
}

#[test]
fn timeout_and_truncation() {
    let sb = Sandbox::new();
    fake(&sb);
    let r = call(handler, r#"{"prompt":"SLEEP 1","timeout_seconds":10}"#);
    assert!(r.stdout.contains("timed_out=false"));
    let t = std::time::Instant::now();
    let r = call(handler, r#"{"prompt":"SLEEP 30","timeout_seconds":10}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("timed_out=true"));
    assert!(t.elapsed().as_secs() <= 14);
    std::env::set_var("CODER_SUBAGENT_MAX_OUTPUT_BYTES", "128");
    let r = call(handler, r#"{"prompt":"BIG 5000"}"#);
    assert!(r.stdout.contains("[...truncated 4872 of 5000 bytes...]"));
}

#[test]
fn validation_and_permissions() {
    let sb = Sandbox::new();
    fake(&sb);
    let r = call(handler, "{}");
    assert_eq!((r.rc, r.stderr.contains("missing required field 'prompt'")), (2, true));
    assert_eq!(call(handler, r#"{"prompt":""}"#).rc, 2);
    let r = handler(&serde_json::json!({"prompt": "x".repeat(33000)}));
    assert_eq!((r.rc, r.stderr.contains("exceeds")), (2, true));
    let r = call(handler, r#"{"prompt":"x","timeout_seconds":"abc"}"#);
    assert_eq!((r.rc, r.stderr.contains("positive integer")), (2, true));
    for t in ["5", "99999"] {
        let r = handler(&serde_json::json!({"prompt":"x","timeout_seconds": t.parse::<u64>().unwrap()}));
        assert_eq!((r.rc, r.stderr.contains("out of range")), (2, true));
    }
    let r = call(handler, r#"{"prompt":"x","working_directory":"/no/such/dir"}"#);
    assert_eq!((r.rc, r.stderr.contains("not an existing directory")), (2, true));
    std::env::set_var("CODER_SUBAGENT_BIN", "/no/such/coder.sh");
    let r = call(handler, r#"{"prompt":"x"}"#);
    assert_eq!((r.rc, r.stderr.contains("cannot resolve coder binary")), (1, true));
    fake(&sb);
    std::env::set_var("CODER_YES", "0");
    let r = call(handler, r#"{"prompt":"should_not_run"}"#);
    assert_eq!((r.rc, r.stderr.contains("permission denied")), (1, true));
    assert_eq!(resource_of("a\tb\nc"), "a b c");
    assert_eq!(resource_of(&"ñ".repeat(60)).len(), 80);
}

#[test]
fn same_output_as_bash() {
    let sb = Sandbox::new();
    fake(&sb);
    let norm = |s: &str| regex::Regex::new(r"duration=\d+s").unwrap().replace(s, "duration=Ns").to_string();
    for input in [r#"{"prompt":"hola\nmundo\n"}"#, r#"{"prompt":"EXIT 3"}"#, r#"{"prompt":"STDERR x"}"#, r#"{"prompt":"x","timeout_seconds":9}"#] {
        let r = call(handler, input);
        let (o, e, rc) = bash_tool("subagent", input);
        assert_eq!((norm(&r.stdout), r.stderr.as_str(), r.rc), (norm(&o), e.as_str(), rc), "input {input}");
    }
    std::env::set_var("CODER_SUBAGENT_DEPTH", "3");
    let input = r#"{"prompt":"x"}"#;
    let r = call(handler, input);
    let (o, e, rc) = bash_tool("subagent", input);
    assert_eq!((r.stdout, r.stderr, r.rc), (o, e, rc));
}
