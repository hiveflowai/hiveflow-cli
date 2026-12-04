//! Port de tests/test_hooks.sh y tests/test_hooks_cli.sh (+ comparación con
//! hooks_run / hooks_cli del bash). test_hooks_dispatch / test_hooks_parallel
//! prueban el cableado en dispatch_tool (grupo engine).
use super::*;
use crate::agent::tools::util::testing::*;

fn set_cfg(sb: &Sandbox, json: &str) -> String {
    let p = format!("{}/hooks.json", sb.root());
    std::fs::write(&p, json).unwrap();
    std::env::set_var("CODER_HOOKS_CONFIG", &p);
    p
}

#[test]
fn config_path_and_init() {
    let sb = Sandbox::new();
    assert_eq!(config_path(), format!("{}/cfg/hooks.json", sb.root()));
    std::env::set_var("CODER_HOOKS_CONFIG", format!("{}/sub/h.json", sb.root()));
    assert!(init());
    assert_eq!(std::fs::read_to_string(config_path()).unwrap(), "{\"tool_pre\":{},\"tool_post\":{}}\n");
    std::fs::write(config_path(), "{bad").unwrap();
    assert!(init()); // como bash: no valida, no pisa
    assert_eq!(std::fs::read_to_string(config_path()).unwrap(), "{bad");
}

#[test]
fn list_for_semantics() {
    let sb = Sandbox::new();
    assert_eq!(list_for("bogus", "x"), Err(2));
    std::env::set_var("CODER_HOOKS_CONFIG", format!("{}/none.json", sb.root()));
    assert_eq!(list_for("tool_pre", "x"), Ok(vec![]));
    set_cfg(&sb, r#"{"tool_pre":{"bash_exec":["a","b"],"*":["w"]},"tool_post":{"*":["p"]}}"#);
    assert_eq!(list_for("tool_pre", "bash_exec").unwrap(), vec!["a", "b", "w"]);
    assert_eq!(list_for("tool_pre", "").unwrap(), vec!["w"]);
    assert_eq!(list_for("tool_post", "read_file").unwrap(), vec!["p"]);
}

#[test]
fn run_behaviour() {
    let sb = Sandbox::new();
    let (rc, e) = capture_fd2(|| run("foo", "bar", "", None, None));
    assert_eq!((rc, e.contains("invalid event")), (2, true));
    assert_eq!(capture_fd2(|| run("tool_pre", "", "", None, None)).0, 2);
    set_cfg(&sb, r#"{"tool_pre":{},"tool_post":{}}"#);
    assert_eq!(capture_fd2(|| run("tool_pre", "bash_exec", "{}", None, None)), (0, String::new()));

    let log = format!("{}/log", sb.root());
    set_cfg(&sb, &serde_json::json!({
        "tool_pre": {"read_file": [format!("echo \"pre|$CODER_HOOK_EVENT|$CODER_HOOK_TOOL|$CODER_HOOK_INPUT|$CODER_HOOK_EXIT|$CODER_HOOK_OUTPUT\" >> {log}")]},
        "tool_post": {"read_file": [format!("echo \"post|$CODER_HOOK_EVENT|$CODER_HOOK_TOOL|$CODER_HOOK_INPUT|$CODER_HOOK_EXIT|$CODER_HOOK_OUTPUT\" >> {log}")]},
    }).to_string());
    assert_eq!(run("tool_pre", "read_file", r#"{"path":"a.txt"}"#, None, None), 0);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "pre|tool_pre|read_file|{\"path\":\"a.txt\"}||\n");
    std::fs::remove_file(&log).unwrap();
    run("tool_post", "read_file", r#"{"path":"a.txt"}"#, Some(0), Some("file contents"));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "post|tool_post|read_file|{\"path\":\"a.txt\"}|0|file contents\n");

    let log = format!("{}/order", sb.root());
    set_cfg(&sb, &serde_json::json!({"tool_pre": {"bash_exec": [format!("echo SPECIFIC1 >> {log}"), format!("echo SPECIFIC2 >> {log}")], "*": [format!("echo WILDCARD >> {log}")]}, "tool_post": {}}).to_string());
    run("tool_pre", "bash_exec", "{}", None, None);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "SPECIFIC1\nSPECIFIC2\nWILDCARD\n");

    let log = format!("{}/failures", sb.root());
    set_cfg(&sb, &serde_json::json!({"tool_pre": {"bash_exec": [format!("echo before-fail >> {log}; echo visible; exit 7")], "*": [format!("echo wildcard-after-fail >> {log}")]}, "tool_post": {}}).to_string());
    let (rc, e) = capture_fd2(|| run("tool_pre", "bash_exec", "{}", None, None));
    assert_eq!(rc, 0);
    for s in ["rc=7", "tool_pre", "bash_exec", "visible"] { assert!(e.contains(s), "{s}: {e}"); }
    assert!(std::fs::read_to_string(&log).unwrap().contains("wildcard-after-fail"));

    let log = format!("{}/silent", sb.root());
    set_cfg(&sb, &serde_json::json!({"tool_pre": {"bash_exec": [format!("echo to-stdout; echo to-stderr >&2; echo to-disk >> {log}")]}, "tool_post": {}}).to_string());
    assert_eq!(capture_fd2(|| run("tool_pre", "bash_exec", "{}", None, None)), (0, String::new()));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "to-disk\n");

    let log = format!("{}/trunc", sb.root());
    set_cfg(&sb, &serde_json::json!({"tool_pre": {"x": [format!("printf '%s' \"$CODER_HOOK_INPUT\" > {log}.input")]}, "tool_post": {"x": [format!("printf '%s' \"$CODER_HOOK_OUTPUT\" > {log}.output")]}}).to_string());
    std::env::set_var("CODER_HOOK_INPUT_MAX", "50");
    std::env::set_var("CODER_HOOK_OUTPUT_MAX", "50");
    run("tool_pre", "x", &"A".repeat(100), None, None);
    assert_eq!(std::fs::read_to_string(format!("{log}.input")).unwrap().len(), 50);
    run("tool_post", "x", "{}", Some(0), Some(&"B".repeat(100)));
    assert_eq!(std::fs::read_to_string(format!("{log}.output")).unwrap().len(), 50);
    run("tool_pre", "x", "hello", None, None);
    assert_eq!(std::fs::read_to_string(format!("{log}.input")).unwrap(), "hello");

    let log = format!("{}/iso", sb.root());
    set_cfg(&sb, &serde_json::json!({"tool_pre": {"y": [format!("echo PRE_Y >> {log}")]}, "tool_post": {"y": [format!("echo POST_Y >> {log}")]}}).to_string());
    run("tool_pre", "y", "{}", None, None);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "PRE_Y\n");
    run("tool_post", "y", "{}", Some(0), Some(""));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "PRE_Y\nPOST_Y\n");
}

#[test]
fn failure_report_matches_bash() {
    let sb = Sandbox::new();
    set_cfg(&sb, r#"{"tool_pre":{"t":["printf 'a\\n\\nb'; echo err >&2; exit 3","exit 0","echo ok; false"]},"tool_post":{"*":["echo \"$CODER_HOOK_EXIT/$CODER_HOOK_OUTPUT\"; exit 1"]}}"#);
    let (rc, e) = capture_fd2(|| run("tool_pre", "t", "{}", None, None));
    assert_eq!((rc, e), (0, bash_fn(&["hooks"], "hooks_run", &["tool_pre", "t", "{}"]).1));
    let (_, e) = capture_fd2(|| run("tool_post", "t", "{}", Some(4), Some("ñ out")));
    assert_eq!(e, bash_fn(&["hooks"], "hooks_run", &["tool_post", "t", "{}", "4", "ñ out"]).1);
}

#[test]
fn cli_cases() {
    let sb = Sandbox::new();
    std::env::set_var("CODER_HOOKS_CONFIG", format!("{}/hooks.json", sb.root()));
    let r = rust_cli(cli_to, &[]);
    assert!(r.2 == 2 && r.1.contains("Usage"));
    for h in ["--help", "-h", "help"] { assert_eq!(rust_cli(cli_to, &[h]).2, 0); }
    assert_eq!(rust_cli(cli_to, &["frob"]).2, 2);
    assert!(rust_cli(cli_to, &["list"]).0.contains("(no hooks registered)"));
    assert_eq!(rust_cli(cli_to, &["list", "x"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["add", "tool_pre"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["add", "bogus", "t", "c"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["add", "tool_pre", "", "c"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["add", "tool_pre", "bash_exec", "echo a"]).2, 0);
    rust_cli(cli_to, &["add", "tool_pre", "bash_exec", "echo b"]);
    rust_cli(cli_to, &["add", "tool_pre", "*", "echo w"]);
    rust_cli(cli_to, &["add", "tool_post", "read_file", "echo \"q\" \\x"]);
    assert_eq!(list_for("tool_pre", "bash_exec").unwrap(), vec!["echo a", "echo b", "echo w"]);
    let l = rust_cli(cli_to, &["list"]).0;
    assert!(l.contains("tool_post") && l.contains("read_file") && l.contains("echo"), "{l}");
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre", "bash_exec", "x"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre", "nope", "0"]).2, 1);
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre", "bash_exec", "9"]).2, 1);
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre", "bash_exec", "0"]).2, 1);
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre", "bash_exec", "1"]).2, 0);
    assert_eq!(list_for("tool_pre", "bash_exec").unwrap(), vec!["echo b", "echo w"]);
    assert_eq!(rust_cli(cli_to, &["remove", "tool_pre", "bash_exec", "--all"]).2, 0);
    std::fs::write(config_path(), "{bad").unwrap();
    assert_eq!(rust_cli(cli_to, &["list"]).2, 1);
    assert_eq!(rust_cli(cli_to, &["add", "tool_pre", "t", "c"]).2, 1);
    assert_eq!(std::fs::read_to_string(config_path()).unwrap(), "{bad");
}

#[test]
fn cli_matches_bash() {
    let sb = Sandbox::new();
    let p = format!("{}/hooks.json", sb.root());
    std::env::set_var("CODER_HOOKS_CONFIG", &p);
    let seq: &[&[&str]] = &[
        &[], &["help"], &["frob"], &["list"], &["list", "x"], &["add"], &["add", "tool_pre", "t"], &["add", "bogus", "t", "c"],
        &["add", "tool_pre", "", "c"], &["add", "tool_pre", "t", ""], &["add", "tool_pre", "bash_exec", "echo a"],
        &["add", "tool_pre", "bash_exec", "echo \"b\"\t\\x"], &["add", "tool_pre", "*", "echo w"], &["add", "tool_post", "r", "echo p"],
        &["list"], &["remove"], &["remove", "bogus", "t", "0"], &["remove", "tool_pre", "bash_exec", "x"],
        &["remove", "tool_pre", "nope", "0"], &["remove", "tool_pre", "bash_exec", "5"], &["remove", "tool_pre", "bash_exec", "-1"],
        &["remove", "tool_pre", "bash_exec", "0"], &["list"], &["remove", "tool_pre", "bash_exec", "--all"],
        &["remove", "tool_post", "r", "0"], &["list"], &["add", "tool_pre", "a", "1"], &["add", "tool_pre", "a", "2"],
        &["remove", "tool_pre", "a", "--all"], &["list"],
    ];
    let rust_out: Vec<_> = seq.iter().map(|a| rust_cli(cli_to, a)).collect();
    let rust_file = std::fs::read(&p).unwrap();
    std::fs::remove_file(&p).unwrap();
    for (i, a) in seq.iter().enumerate() {
        assert_eq!(rust_out[i], bash_fn(&["hooks"], "hooks_cli", a), "args {a:?}");
    }
    assert_eq!(rust_file, std::fs::read(&p).unwrap());
    // config malformado
    std::fs::write(&p, "{bad").unwrap();
    for a in [&["list"][..], &["add", "tool_pre", "t", "c"], &["remove", "tool_pre", "t", "0"]] {
        assert_eq!(rust_cli(cli_to, a), bash_fn(&["hooks"], "hooks_cli", a), "bad cfg {a:?}");
    }
}
