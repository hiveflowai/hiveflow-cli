//! Port de tests/test_read_file.sh (+ comparación directa con el handler de bash).
use super::*;
use crate::agent::tools::util::testing::*;

fn fixture(sb: &Sandbox) {
    let src = std::fs::read_to_string(format!("{}/tests/fixtures/sample_config.sh", repo_root())).unwrap();
    sb.write("tests/fixtures/sample_config.sh", &src);
    std::fs::create_dir_all(format!("{}/lib", sb.work())).unwrap();
}

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"read_file".to_string()));
    let d = crate::agent::tools::definition("read_file").unwrap();
    assert_eq!(d["name"], "read_file");
    assert!(d["input_schema"]["required"].as_array().unwrap().contains(&"path".into()));
}

#[test]
fn definition_matches_bash_byte_for_byte() {
    let _sb = Sandbox::new();
    let (o, _, rc) = bash(&format!("{BASH_PRELUDE} register_tool read_file; tool_read_file_definition | jq -c ."));
    assert_eq!(rc, 0);
    assert_eq!(serde_json::to_string(&definition()).unwrap(), o.trim_end());
}

#[test]
fn happy_path_limit_and_offset() {
    let sb = Sandbox::new();
    fixture(&sb);
    let r = call(handler, r#"{"path":"tests/fixtures/sample_config.sh","limit":3}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("     1"));
    assert_eq!(r.stdout.lines().count(), 3);
    let r = call(handler, r#"{"path":"tests/fixtures/sample_config.sh","offset":10,"limit":2}"#);
    assert_eq!(r.stdout.lines().next().unwrap().split_whitespace().next().unwrap(), "10");
}

#[test]
fn errors() {
    let sb = Sandbox::new();
    fixture(&sb);
    let r = call(handler, r#"{"path":"lib/does_not_exist.sh"}"#);
    assert_eq!((r.rc, r.stderr.contains("file not found")), (1, true));
    let r = call(handler, r#"{"path":"lib"}"#);
    assert_eq!((r.rc, r.stderr.contains("directory")), (1, true));
    let ext = format!("{}/escape.txt", sb.root());
    std::fs::write(&ext, "secret").unwrap();
    let r = handler(&serde_json::json!({"path": ext}));
    assert_eq!((r.rc, r.stderr.contains("outside cwd")), (1, true));
    std::os::unix::fs::symlink(&ext, format!("{}/.ralph_symlink_test", sb.work())).unwrap();
    let r = call(handler, r#"{"path":".ralph_symlink_test"}"#);
    assert_eq!((r.rc, r.stderr.contains("symlink")), (1, true));
    assert_eq!(call(handler, "{}").rc, 2);
    assert_eq!(call(handler, r#"{"path":"tests/fixtures/sample_config.sh","offset":-1}"#).rc, 2);
    // (JSON inválido → rc 2 lo valida dispatch_tool, grupo engine)
}

#[test]
fn same_output_as_bash() {
    let sb = Sandbox::new();
    fixture(&sb);
    sb.write("crlf.txt", "a\r\nb\n\nlast-no-newline");
    sb.write("empty.txt", "");
    for input in [
        r#"{"path":"tests/fixtures/sample_config.sh","offset":5,"limit":7}"#,
        r#"{"path":"crlf.txt"}"#, r#"{"path":"empty.txt"}"#, r#"{"path":"./crlf.txt","offset":4}"#,
        r#"{"path":"nope"}"#, r#"{"path":"lib"}"#, r#"{"path":""}"#, r#"{"path":"crlf.txt","limit":0}"#,
        r#"{"path":"crlf.txt","offset":"abc"}"#, r#"{"path":false}"#, r#"{"path":"/etc/hosts"}"#,
    ] {
        let r = call(handler, input);
        let (o, e, rc) = bash_tool("read_file", input);
        assert_eq!((r.stdout.as_str(), r.stderr.as_str(), r.rc), (o.as_str(), e.as_str(), rc), "input {input}");
    }
}
