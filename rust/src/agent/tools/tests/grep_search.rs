//! Port de tests/test_grep_search.sh (+ comparación con el handler de bash en modo grep).
use super::*;
use crate::agent::tools::util::testing::*;

fn fixture(sb: &Sandbox) {
    let src = std::fs::read_to_string(format!("{}/tests/fixtures/sample_config.sh", repo_root())).unwrap();
    sb.write("tests/fixtures/sample_config.sh", &src);
    sb.write("lib/a.sh", "function a() {\n  echo function\n}\nfunction b() { :; }\n");
    sb.write("lib/b.sh", "# function\nfunction c() { :; }\n");
    sb.write("lib/readme.md", "nothing here\n");
    sb.write(".git/HEAD", "ref: refs/heads/main\n");
}

fn matches(out: &str) -> usize { out.split("matches=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap() }

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"grep_search".to_string()));
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool grep_search; tool_grep_search_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&definition()).unwrap(), o.trim_end());
}

#[test]
fn validation() {
    let sb = Sandbox::new();
    fixture(&sb);
    assert_eq!(call(handler, "{}").rc, 2);
    assert_eq!(call(handler, r#"{"pattern":""}"#).rc, 2);
    for bad in [r#"{"pattern":"x","max_results":0}"#, r#"{"pattern":"x","max_results":-1}"#, r#"{"pattern":"x","max_results":1001}"#,
                r#"{"pattern":"x","case_insensitive":"yes"}"#, r#"{"pattern":"x","fixed_strings":1}"#] {
        assert_eq!(call(handler, bad).rc, 2, "{bad}");
    }
    assert_eq!(call(handler, r#"{"pattern":"x","path":"nope"}"#).rc, 1);
    let r = handler(&serde_json::json!({"pattern":"x","path": sb.root()}));
    assert_eq!((r.rc, r.stderr.contains("outside cwd")), (1, true));
    std::os::unix::fs::symlink(format!("{}/lib/a.sh", sb.work()), format!("{}/ln.sh", sb.work())).unwrap();
    let r = call(handler, r#"{"pattern":"x","path":"ln.sh"}"#);
    assert_eq!((r.rc, r.stderr.contains("symlink")), (1, true));
    std::env::set_var("CODER_GREP_FORCE_TOOL", "bogus");
    let r = call(handler, r#"{"pattern":"x","path":"tests/fixtures/sample_config.sh"}"#);
    assert_eq!((r.rc, r.stderr.contains("CODER_GREP_FORCE_TOOL")), (2, true));
}

#[test]
fn grep_mode() {
    let sb = Sandbox::new();
    fixture(&sb);
    std::env::set_var("CODER_GREP_FORCE_TOOL", "grep");
    let r = call(handler, r#"{"pattern":"init_config_directories","path":"tests/fixtures/sample_config.sh"}"#);
    assert_eq!(r.rc, 0);
    for s in ["tool=grep", "matches=", "--- matches ---", "init_config_directories", "tests/fixtures/sample_config.sh:"] { assert!(r.stdout.contains(s), "{s}"); }
    let r = call(handler, r#"{"pattern":"zzzzzzNUNCAMATCHzzzzzz","path":"tests/fixtures/sample_config.sh"}"#);
    assert!(r.stdout.contains("matches=0") && r.stdout.contains("(no matches)") && r.stdout.contains("truncated=false"));
    let s = matches(&call(handler, r#"{"pattern":"FUNCTION","path":"lib"}"#).stdout);
    let i = matches(&call(handler, r#"{"pattern":"FUNCTION","path":"lib","case_insensitive":true}"#).stdout);
    assert!(i > s);
    sb.write(".ralph_grep_fixtures/a.txt", "foo.bar literal\nfooXbar regex match\n");
    assert_eq!(matches(&call(handler, r#"{"pattern":"foo.bar","path":".ralph_grep_fixtures"}"#).stdout), 2);
    assert_eq!(matches(&call(handler, r#"{"pattern":"foo.bar","path":".ralph_grep_fixtures","fixed_strings":true}"#).stdout), 1);
    assert_eq!(matches(&call(handler, r#"{"pattern":"function","path":"lib","glob":"*.md"}"#).stdout), 0);
    assert!(matches(&call(handler, r#"{"pattern":"function","path":"lib","glob":"*.sh"}"#).stdout) > 0);
    let r = call(handler, r#"{"pattern":"function","path":"lib","max_results":3}"#);
    assert!(r.stdout.contains("truncated=true"));
    assert_eq!(r.stdout.split("--- matches ---\n").nth(1).unwrap().lines().count(), 3);
    let r = call(handler, r#"{"pattern":"init_config_directories"}"#);
    assert!(r.rc == 0 && r.stdout.contains("init_config_directories"));
    let r = call(handler, r#"{"pattern":"ref: refs/heads/","path":"."}"#);
    assert!(r.stdout.contains("matches=0") && !r.stdout.contains(".git/"));
    let r = call(handler, r##"{"pattern":"#!/bin/bash","path":"tests/fixtures/sample_config.sh"}"##);
    assert!(r.rc == 0 && r.stdout.contains("path=tests/fixtures/sample_config.sh"));
}

#[test]
fn auto_detection_and_rg_mode() {
    let sb = Sandbox::new();
    fixture(&sb);
    let r = call(handler, r#"{"pattern":"init_config_directories","path":"tests/fixtures/sample_config.sh"}"#);
    assert_eq!(r.rc, 0);
    let want = if crate::agent::tools::util::in_path("rg") { "tool=rg" } else { "tool=grep" };
    assert!(r.stdout.contains(want));
    // Forzar rg sin rg en PATH cae a grep, igual que bash.
    std::env::set_var("CODER_GREP_FORCE_TOOL", "rg");
    let r = call(handler, r#"{"pattern":"function","path":"lib","max_results":3}"#);
    assert!(r.stdout.contains(want) && r.stdout.contains("truncated=true"));
}

#[test]
fn rg_semantics() {
    // Emulación de rg (sin depender de que rg esté instalado).
    let sb = Sandbox::new();
    fixture(&sb);
    sb.write(".gitignore", "ignored.txt\n");
    sb.write("ignored.txt", "function\n");
    sb.write("bin.dat", "function\0\n");
    std::process::Command::new("git").arg("init").arg("-q").current_dir(sb.work()).status().unwrap();
    let re = regex::bytes::Regex::new("function").unwrap();
    let all = super::run_rg(&re, ".", "");
    assert!(all.iter().any(|l| l.starts_with("./lib/a.sh:1:")));
    assert!(!all.iter().any(|l| l.contains("ignored.txt") || l.contains("bin.dat") || l.contains(".git/")));
    assert_eq!(super::run_rg(&re, "lib/a.sh", ""), vec!["1:function a() {", "2:  echo function", "4:function b() { :; }"]);
    assert!(super::run_rg(&re, ".", "*.md").is_empty());
}

#[test]
fn same_output_as_bash_grep_mode() {
    let sb = Sandbox::new();
    fixture(&sb);
    sb.write("sub/deep/x.txt", "alpha\nBeta\n\n");
    sb.write("sub/bin.dat", "alpha\0\n");
    std::env::set_var("CODER_GREP_FORCE_TOOL", "grep");
    for input in [
        r#"{"pattern":"function","path":"lib"}"#, r#"{"pattern":"beta","case_insensitive":true,"path":"sub"}"#,
        r#"{"pattern":"^$","path":"sub/deep/x.txt"}"#, r#"{"pattern":"a|B","path":"sub"}"#, r#"{"pattern":"function","path":"lib","glob":"a.*"}"#,
        r#"{"pattern":"[","fixed_strings":true,"path":"lib"}"#, r#"{"pattern":"echo","path":"./lib"}"#, r#"{"pattern":"zz"}"#,
        r#"{"pattern":"x","path":"nope"}"#,
    ] {
        let r = call(handler, input);
        let (o, e, rc) = bash_tool("grep_search", input);
        // grep recorre en orden de readdir; el nuestro es alfabético → comparar ordenado
        // (por eso no hay casos con truncado aquí: qué líneas sobreviven depende del orden).
        let sort = |s: &str| { let mut v: Vec<&str> = s.lines().collect(); v.sort(); v.join("\n") };
        assert_eq!((sort(&r.stdout), r.stderr.as_str(), r.rc), (sort(&o), e.as_str(), rc), "input {input}");
    }
}
