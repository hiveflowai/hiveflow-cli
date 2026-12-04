//! Port de tests/test_write_file.sh (+ comparación con el handler de bash).
use super::*;
use crate::agent::permissions;
use crate::agent::tools::util::testing::*;

fn read(p: &str) -> String { std::fs::read_to_string(p).unwrap() }

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"write_file".to_string()));
    let d = definition();
    assert_eq!(d["name"], "write_file");
    let req = d["input_schema"]["required"].as_array().unwrap();
    assert!(req.contains(&"path".into()) && req.contains(&"content".into()));
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool write_file; tool_write_file_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&d).unwrap(), o.trim_end());
}

#[test]
fn new_file_overwrite_backup_empty_multiline() {
    let sb = Sandbox::new();
    std::env::set_var("CODER_BACKUP_DIR", format!("{}/backups", sb.root()));
    let w = sb.work();
    let r = call(handler, r#"{"path":"new.txt","content":"hello world"}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("wrote 11 bytes") && r.stdout.contains("new file, no backup"));
    assert_eq!(read(&format!("{w}/new.txt")), "hello world");

    let r = call(handler, r#"{"path":"new.txt","content":"version 2"}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("backup:"));
    assert_eq!(read(&format!("{w}/new.txt")), "version 2");
    let bp = r.stdout.split("backup: ").nth(1).unwrap().trim_end().trim_end_matches(')');
    assert_eq!(read(bp), "hello world");
    assert!(std::fs::read_dir(format!("{}/backups", sb.root())).unwrap().count() >= 1);

    let r = call(handler, r#"{"path":"empty.txt","content":""}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("wrote 0 bytes"));
    assert_eq!(std::fs::metadata(format!("{w}/empty.txt")).unwrap().len(), 0);

    let r = handler(&serde_json::json!({"path":"multi.txt","content":"line1\nline2\nline3"}));
    assert_eq!(r.rc, 0);
    assert_eq!(read(&format!("{w}/multi.txt")).matches('\n').count(), 2);
}

#[test]
fn bash_quirks_preserved() {
    // $(jq -re .content) quita los saltos finales y mktemp deja el archivo 0600.
    let sb = Sandbox::new();
    let r = handler(&serde_json::json!({"path":"t.txt","content":"a\n\n"}));
    assert!(r.stdout.contains("wrote 1 bytes"));
    assert_eq!(read(&format!("{}/t.txt", sb.work())), "a");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(format!("{}/t.txt", sb.work())).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn validation_and_containment() {
    let sb = Sandbox::new();
    let r = call(handler, r#"{"content":"x"}"#);
    assert_eq!((r.rc, r.stderr.contains("missing required field 'path'")), (2, true));
    let r = call(handler, r#"{"path":"x.txt"}"#);
    assert_eq!((r.rc, r.stderr.contains("missing required field 'content'")), (2, true));
    assert_eq!(call(handler, r#"{"path":"","content":"x"}"#).rc, 2);

    let ext = format!("{}/outside.txt", sb.root());
    let r = handler(&serde_json::json!({"path": ext, "content":"x"}));
    assert_eq!((r.rc, r.stderr.contains("outside cwd")), (1, true));
    assert!(!std::path::Path::new(&ext).exists());

    let target = format!("{}/target.txt", sb.root());
    std::fs::write(&target, "target").unwrap();
    std::os::unix::fs::symlink(&target, format!("{}/link.txt", sb.work())).unwrap();
    let r = call(handler, r#"{"path":"link.txt","content":"clobber"}"#);
    assert_eq!((r.rc, r.stderr.contains("symlink")), (1, true));
    assert_eq!(read(&target), "target");

    std::fs::create_dir_all(format!("{}/subdir", sb.work())).unwrap();
    let r = call(handler, r#"{"path":"subdir","content":"x"}"#);
    assert_eq!((r.rc, r.stderr.contains("not a regular file")), (1, true));
    let r = call(handler, r#"{"path":"nonexistent/foo.txt","content":"x"}"#);
    assert_eq!((r.rc, r.stderr.contains("parent directory")), (1, true));
}

#[test]
fn permissions_gate() {
    let sb = Sandbox::new();
    std::env::set_var("CODER_YES", "0");
    let r = call(handler, r#"{"path":"needs_confirm.txt","content":"x"}"#);
    assert_eq!(r.rc, 1);
    assert!(r.stderr.contains("DENIED: non-interactive shell") && r.stderr.contains("write_file: permission denied"));
    assert!(!std::path::Path::new(&format!("{}/needs_confirm.txt", sb.work())).exists());

    std::env::set_var("CODER_YES", "1");
    permissions::deny("write_file", "*/blocked.txt");
    let r = call(handler, r#"{"path":"blocked.txt","content":"x"}"#);
    assert_eq!(r.rc, 1);
    assert!(!std::path::Path::new(&format!("{}/blocked.txt", sb.work())).exists());
    permissions::remove("deny", "write_file", "*/blocked.txt");

    std::env::set_var("CODER_YES", "0");
    permissions::allow("write_file", "*/allowed.txt");
    let r = call(handler, r#"{"path":"allowed.txt","content":"ok"}"#);
    assert_eq!(r.rc, 0);
    assert_eq!(read(&format!("{}/allowed.txt", sb.work())), "ok");
}

#[test]
fn same_output_as_bash() {
    let sb = Sandbox::new();
    std::env::set_var("CODER_BACKUP_DIR", format!("{}/backups", sb.root()));
    std::fs::create_dir_all(format!("{}/d", sb.work())).unwrap();
    for (i, input) in [
        r#"{"path":"a.txt","content":"x\ny\n"}"#, r#"{"path":"d","content":"x"}"#, r#"{"path":"no/x","content":"x"}"#,
        r#"{"path":"a.txt","content":null}"#, r#"{"path":"n.txt","content":12}"#, r#"{"path":"/tmp/x","content":"x"}"#,
    ].iter().enumerate() {
        // mismo archivo de partida para ambos
        let _ = std::fs::remove_file(format!("{}/a.txt", sb.work()));
        let _ = std::fs::remove_file(format!("{}/n.txt", sb.work()));
        let r = call(handler, input);
        let rust_file = std::fs::read(format!("{}/a.txt", sb.work())).ok();
        let _ = std::fs::remove_file(format!("{}/a.txt", sb.work()));
        let _ = std::fs::remove_file(format!("{}/n.txt", sb.work()));
        let (o, e, rc) = bash_tool("write_file", input);
        let bash_file = std::fs::read(format!("{}/a.txt", sb.work())).ok();
        assert_eq!((r.stdout.as_str(), r.stderr.as_str(), r.rc), (o.as_str(), e.as_str(), rc), "case {i}: {input}");
        assert_eq!(rust_file, bash_file, "case {i}");
    }
    // sin permiso: mismos mensajes DENIED
    std::env::set_var("CODER_YES", "0");
    let input = r#"{"path":"p.txt","content":"x"}"#;
    let r = call(handler, input);
    let (o, e, rc) = bash_tool("write_file", input);
    assert_eq!((r.stdout, r.stderr, r.rc), (o, e, rc));
}
