//! Port de tests/test_glob_files.sh (+ comparación con el `find` del handler de bash).
use super::*;
use crate::agent::tools::util::testing::*;

/// Árbol parecido al del repo para los casos que en bash usaban lib/ y tests/.
fn tree(sb: &Sandbox) {
    for f in ["lib/core/config.sh", "lib/agent/hooks.sh", "lib/agent/tool_calling.sh", "lib/agent/tools/read_file.sh",
              "lib/agent/tools/x.md", "tests/test_grep_search.sh", "BACKLOG.md", ".git/HEAD", ".git/inside.sh", ".hidden.sh"] {
        sb.write(f, "x\n");
    }
}

fn matches(out: &str) -> usize {
    out.split("matches=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()
}

fn body(out: &str) -> Vec<&str> { out.split("--- files ---\n").nth(1).unwrap().lines().collect() }

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"glob_files".to_string()));
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool glob_files; tool_glob_files_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&definition()).unwrap(), o.trim_end());
}

#[test]
fn validation() {
    let sb = Sandbox::new();
    tree(&sb);
    assert_eq!(call(handler, "{}").rc, 2);
    assert_eq!(call(handler, r#"{"pattern":""}"#).rc, 2);
    for bad in [r#"{"pattern":"*","max_results":0}"#, r#"{"pattern":"*","max_results":-1}"#, r#"{"pattern":"*","max_results":1001}"#,
                r#"{"pattern":"*","case_insensitive":"yes"}"#, r#"{"pattern":"*","type":"link"}"#] {
        assert_eq!(call(handler, bad).rc, 2, "{bad}");
    }
    assert_eq!(call(handler, r#"{"pattern":"*","path":"nope"}"#).rc, 1);
    assert_eq!(call(handler, r#"{"pattern":"*","path":"BACKLOG.md"}"#).rc, 1);
    let r = handler(&serde_json::json!({"pattern":"*","path": sb.root()}));
    assert_eq!((r.rc, r.stderr.contains("outside cwd")), (1, true));
    std::os::unix::fs::symlink(format!("{}/lib", sb.work()), format!("{}/linkdir", sb.work())).unwrap();
    let r = call(handler, r#"{"pattern":"*","path":"linkdir"}"#);
    assert_eq!((r.rc, r.stderr.contains("symlink")), (1, true));
}

#[test]
fn happy_paths() {
    let sb = Sandbox::new();
    tree(&sb);
    let r = call(handler, r#"{"pattern":"*.sh","path":"lib"}"#);
    assert_eq!(r.rc, 0);
    for s in ["pattern=*.sh", "path=lib", "type=file", "matches=", "--- files ---", "lib/core/config.sh", "lib/agent/tool_calling.sh", "lib/agent/tools/read_file.sh"] {
        assert!(r.stdout.contains(s), "{s}");
    }
    let r = call(handler, r#"{"pattern":"config.sh","path":"lib"}"#);
    assert_eq!(matches(&r.stdout), 1);
    let r = call(handler, r#"{"pattern":"zzzzz_no_match__.bla","path":"lib"}"#);
    assert!(r.stdout.contains("matches=0") && r.stdout.contains("(no matches)") && r.stdout.contains("truncated=false"));
    let r = call(handler, r#"{"pattern":"tests/test_grep_search.sh"}"#);
    assert_eq!(matches(&r.stdout), 1);
    let r = call(handler, r#"{"pattern":"**/test_grep_search.sh"}"#);
    assert!(matches(&r.stdout) == 1 && r.stdout.contains("tests/test_grep_search.sh"));
    assert_eq!(matches(&call(handler, r#"{"pattern":"CONFIG.SH","path":"lib"}"#).stdout), 0);
    assert!(matches(&call(handler, r#"{"pattern":"CONFIG.SH","path":"lib","case_insensitive":true}"#).stdout) >= 1);
    let r = call(handler, r#"{"pattern":"tools","path":"lib","type":"dir"}"#);
    assert!(r.stdout.contains("type=dir") && matches(&r.stdout) == 1 && r.stdout.contains("lib/agent/tools"));
    assert_eq!(matches(&call(handler, r#"{"pattern":"tools","path":"lib"}"#).stdout), 0);
    sb.write(".ralph_glob_fixtures/sub/leaf.txt", "");
    sb.write(".ralph_glob_fixtures/file_one.txt", "");
    assert!(matches(&call(handler, r#"{"pattern":"*","path":".ralph_glob_fixtures","type":"any"}"#).stdout) >= 3);
    let r = call(handler, r#"{"pattern":"*.sh","path":"lib","max_results":3}"#);
    assert!(r.stdout.contains("truncated=true"));
    assert_eq!(body(&r.stdout).len(), 3);
    assert_eq!(body(&r.stdout)[0], "lib/agent/hooks.sh");
    let r = call(handler, r#"{"pattern":"BACKLOG.md"}"#);
    assert!(r.stdout.contains("path=.") && r.stdout.contains("BACKLOG.md") && !r.stdout.contains("./BACKLOG.md"));
    sb.write(".ralph_glob_fixtures/.git/inside_git.sh", "");
    sb.write(".ralph_glob_fixtures/outside_git.sh", "");
    let r = call(handler, r#"{"pattern":"*.sh","path":".ralph_glob_fixtures"}"#);
    assert!(r.stdout.contains("outside_git.sh") && !r.stdout.contains("inside_git.sh"));
}

#[test]
fn same_output_as_bash() {
    let sb = Sandbox::new();
    tree(&sb);
    std::os::unix::fs::symlink(format!("{}/lib", sb.work()), format!("{}/lib/agent/ln", sb.work())).unwrap();
    for input in [
        r#"{"pattern":"*.sh"}"#, r#"{"pattern":"*","type":"any"}"#, r#"{"pattern":"*","type":"dir"}"#,
        r#"{"pattern":"lib/*/*.sh"}"#, r#"{"pattern":"*.SH","case_insensitive":true,"path":"lib"}"#,
        r#"{"pattern":"[ht]*","path":"lib/agent"}"#, r#"{"pattern":"*","path":"lib","type":"any","max_results":4}"#,
        r#"{"pattern":"ln","type":"any"}"#, r#"{"pattern":".*"}"#, r#"{"pattern":"x","path":"./lib"}"#,
        r#"{"pattern":"*","max_results":"5"}"#, r#"{"pattern":"*","path":"nope"}"#,
    ] {
        let r = call(handler, input);
        let (o, e, rc) = bash_tool("glob_files", input);
        assert_eq!((r.stdout.as_str(), r.stderr.as_str(), r.rc), (o.as_str(), e.as_str(), rc), "input {input}");
    }
}
