//! Port de tests/test_edit_file.sh y de los casos de reemplazo literal de
//! tests/test_literal_replace.sh (hf_str_replace_into) sobre `replace_all`.
use super::*;
use crate::agent::permissions;
use crate::agent::tools::util::testing::*;

fn bytes(p: &str) -> String { String::from_utf8(std::fs::read(p).unwrap()).unwrap() }

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"edit_file".to_string()));
    let d = definition();
    let mut req: Vec<String> = d["input_schema"]["required"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    req.sort();
    assert_eq!(req.join(","), "new_string,old_string,path");
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool edit_file; tool_edit_file_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&d).unwrap(), o.trim_end());
}

#[test]
fn replacements() {
    let sb = Sandbox::new();
    let w = sb.work();
    sb.write("single.txt", "foo\nbar\nbaz\n");
    let r = call(handler, r#"{"path":"single.txt","old_string":"bar","new_string":"BAR"}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("replaced 1 occurrence") && r.stdout.contains("backup:"));
    assert_eq!(bytes(&format!("{w}/single.txt")), "foo\nBAR\nbaz\n");

    let r = call(handler, r#"{"path":"single.txt","old_string":"NOPE","new_string":"x"}"#);
    assert_eq!((r.rc, r.stderr.contains("not found")), (1, true));

    sb.write("dup.txt", "aa\nbb\naa\n");
    let r = call(handler, r#"{"path":"dup.txt","old_string":"aa","new_string":"AA"}"#);
    assert_eq!(r.rc, 1);
    assert!(r.stderr.contains("not unique") && r.stderr.contains("2 matches"));
    assert_eq!(bytes(&format!("{w}/dup.txt")), "aa\nbb\naa\n");
    let r = call(handler, r#"{"path":"dup.txt","old_string":"aa","new_string":"AA","replace_all":true}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("replaced 2 occurrence"));
    assert_eq!(bytes(&format!("{w}/dup.txt")), "AA\nbb\nAA\n");

    sb.write("del.txt", "keep this delete this\n");
    assert_eq!(call(handler, r#"{"path":"del.txt","old_string":" delete this","new_string":""}"#).rc, 0);
    assert_eq!(bytes(&format!("{w}/del.txt")), "keep this\n");

    sb.write("multi.txt", "alpha\nbeta\ngamma\ndelta\n");
    let r = handler(&serde_json::json!({"path":"multi.txt","old_string":"beta\ngamma","new_string":"BETA\nGAMMA"}));
    assert_eq!(r.rc, 0);
    assert_eq!(bytes(&format!("{w}/multi.txt")), "alpha\nBETA\nGAMMA\ndelta\n");

    sb.write("regex.txt", "a.b*c?d[e]f\n");
    assert_eq!(call(handler, r#"{"path":"regex.txt","old_string":".b*c?d[e]","new_string":"X"}"#).rc, 0);
    assert_eq!(bytes(&format!("{w}/regex.txt")), "aXf\n");

    sb.write("notrail.txt", "one\ntwo");
    assert_eq!(call(handler, r#"{"path":"notrail.txt","old_string":"two","new_string":"TWO"}"#).rc, 0);
    assert_eq!(bytes(&format!("{w}/notrail.txt")), "one\nTWO");

    sb.write("backup.txt", "before\n");
    let r = call(handler, r#"{"path":"backup.txt","old_string":"before","new_string":"after"}"#);
    let bp = r.stdout.split("backup: ").nth(1).unwrap().trim_end().trim_end_matches(')');
    assert_eq!(bytes(bp), "before\n");
}

#[test]
fn dry_run() {
    let sb = Sandbox::new();
    sb.write("dryrun.txt", "hello\nworld\n");
    let r = call(handler, r#"{"path":"dryrun.txt","old_string":"world","new_string":"WORLD","dry_run":true}"#);
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("dry_run") && r.stdout.contains("-world") && r.stdout.contains("+WORLD"));
    assert_eq!(bytes(&format!("{}/dryrun.txt", sb.work())), "hello\nworld\n");
    // dry_run no pide permiso
    std::env::set_var("CODER_YES", "0");
    sb.write("dry_noperm.txt", "dry\n");
    let r = call(handler, r#"{"path":"dry_noperm.txt","old_string":"dry","new_string":"WET","dry_run":true}"#);
    assert_eq!(r.rc, 0);
    assert_eq!(bytes(&format!("{}/dry_noperm.txt", sb.work())), "dry\n");
}

#[test]
fn validation_containment_permissions() {
    let sb = Sandbox::new();
    sb.write("single.txt", "x\n");
    let r = call(handler, r#"{"old_string":"x","new_string":"y"}"#);
    assert_eq!((r.rc, r.stderr.contains("missing required field 'path'")), (2, true));
    let r = call(handler, r#"{"path":"single.txt","new_string":"y"}"#);
    assert_eq!((r.rc, r.stderr.contains("missing required field 'old_string'")), (2, true));
    let r = call(handler, r#"{"path":"single.txt","old_string":"x"}"#);
    assert_eq!((r.rc, r.stderr.contains("missing required field 'new_string'")), (2, true));
    let r = call(handler, r#"{"path":"single.txt","old_string":"","new_string":"y"}"#);
    assert_eq!((r.rc, r.stderr.contains("must be a non-empty string")), (2, true));

    let ext = format!("{}/outside.txt", sb.root());
    std::fs::write(&ext, "external content with marker\n").unwrap();
    let r = handler(&serde_json::json!({"path": ext, "old_string":"marker","new_string":"x"}));
    assert_eq!((r.rc, r.stderr.contains("outside cwd")), (1, true));
    assert!(bytes(&ext).contains("marker"));

    let t = format!("{}/symtarget.txt", sb.root());
    std::fs::write(&t, "target original\n").unwrap();
    std::os::unix::fs::symlink(&t, format!("{}/sym.txt", sb.work())).unwrap();
    let r = call(handler, r#"{"path":"sym.txt","old_string":"original","new_string":"clobber"}"#);
    assert_eq!((r.rc, r.stderr.contains("symlink")), (1, true));
    assert!(bytes(&t).contains("original"));
    let r = call(handler, r#"{"path":"ghost.txt","old_string":"x","new_string":"y"}"#);
    assert_eq!((r.rc, r.stderr.contains("file not found")), (1, true));
    std::fs::create_dir_all(format!("{}/somedir", sb.work())).unwrap();
    let r = call(handler, r#"{"path":"somedir","old_string":"x","new_string":"y"}"#);
    assert_eq!((r.rc, r.stderr.contains("not a regular file")), (1, true));

    sb.write("perm.txt", "foo\n");
    std::env::set_var("CODER_YES", "0");
    assert_eq!(call(handler, r#"{"path":"perm.txt","old_string":"foo","new_string":"FOO"}"#).rc, 1);
    assert_eq!(bytes(&format!("{}/perm.txt", sb.work())), "foo\n");

    std::env::set_var("CODER_YES", "1");
    sb.write("blocked.txt", "foo\n");
    permissions::deny("edit_file", "*/blocked.txt");
    assert_eq!(call(handler, r#"{"path":"blocked.txt","old_string":"foo","new_string":"FOO"}"#).rc, 1);
    assert_eq!(bytes(&format!("{}/blocked.txt", sb.work())), "foo\n");

    std::env::set_var("CODER_YES", "0");
    sb.write("allowed.txt", "foo\n");
    permissions::allow("edit_file", "*/allowed.txt");
    assert_eq!(call(handler, r#"{"path":"allowed.txt","old_string":"foo","new_string":"FOO"}"#).rc, 0);
    assert_eq!(bytes(&format!("{}/allowed.txt", sb.work())), "FOO\n");
}

#[test]
fn same_output_as_bash() {
    let sb = Sandbox::new();
    std::env::set_var("CODER_BACKUP_DIR", format!("{}/backups", sb.root()));
    let cases = [
        r#"{"path":"f.txt","old_string":"b","new_string":"B"}"#,
        r#"{"path":"f.txt","old_string":"a","new_string":"A"}"#,
        r#"{"path":"f.txt","old_string":"a","new_string":"A","replace_all":true}"#,
        r#"{"path":"f.txt","old_string":"zz","new_string":"A"}"#,
        r#"{"path":"f.txt","old_string":"\n","new_string":"A"}"#,
        r#"{"path":"f.txt","old_string":"a\nb","new_string":"X\n\n"}"#,
        r#"{"path":"f.txt","old_string":"ñ","new_string":"&\\1$"}"#,
        r#"{"path":"f.txt","old_string":"aa","new_string":"x"}"#,
    ];
    for input in cases {
        sb.write("f.txt", "a\nb\naaa ñ\n");
        let r = call(handler, input);
        let rust_file = bytes(&format!("{}/f.txt", sb.work()));
        sb.write("f.txt", "a\nb\naaa ñ\n");
        let (o, e, rc) = bash_tool("edit_file", input);
        let bash_file = bytes(&format!("{}/f.txt", sb.work()));
        let norm = |s: &str| s.split(" (").next().unwrap_or("").to_string() + &s.matches(" bytes").count().to_string();
        assert_eq!((norm(&r.stdout), r.stderr.as_str(), r.rc), (norm(&o), e.as_str(), rc), "input {input}");
        assert_eq!(rust_file, bash_file, "input {input}");
    }
}

#[test]
fn literal_replace_cases() {
    // tests/test_literal_replace.sh — hf_str_replace_into: el reemplazo es literal.
    let rep = |s: &str, p: &str, r: &str| String::from_utf8(replace_all(s.as_bytes(), p.as_bytes(), r.as_bytes())).unwrap();
    let url = "https://bucket.s3.amazonaws.com/rc/a%20b.png?X-Amz-Algorithm=AWS4&X-Amz-Credential=AK%2F1&X-Amz-Date=2026&X-Amz-Signature=ab&cd";
    let tricky = format!("mira esto: {url}\ny esto: back\\slash \\& \\\\ 'simple' \"doble\" $HOME `id` & && fin&");
    assert_eq!(rep("a{P}b{P}c", "{P}", "x&y"), "ax&ybx&yc");
    assert_eq!(rep("pre {P} post", "{P}", &tricky), format!("pre {tricky} post"));
    assert_eq!(rep("sin marcador", "{P}", "x&y"), "sin marcador");
    assert_eq!(rep("{P}", "{P}", ""), "");
    assert_eq!(rep("{P}{P}", "{P}", "{P}"), "{P}{P}");
    assert_eq!(rep("a*b?c[d]", "*", "&"), "a&b?c[d]");
    assert_eq!(rep("linea\n{P}\n", "{P}", "v"), "linea\nv\n");
    assert_eq!(count_occurrences(b"aaa", b"aa"), 1);
}
