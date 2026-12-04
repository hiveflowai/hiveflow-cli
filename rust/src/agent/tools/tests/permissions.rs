//! Port de tests/test_permissions.sh y tests/test_permissions_cli.sh, con
//! comparación directa contra check_permission / permissions_cli del bash.
use super::*;
use crate::agent::tools::util::testing::*;

fn cfg() -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(config_path()).unwrap()).unwrap() }
fn reset() { let _ = std::fs::remove_file(config_path()); init().unwrap(); }

const RESOURCES: &[(&str, &str)] = &[
    ("read_file", "any/path.txt"), ("grep_search", "foo"), ("glob_files", "**"), ("write_file", "some/file.txt"),
    ("bash_exec", "echo hello"), ("bash_exec", "rm -rf /"), ("bash_exec", "rm -rf /home/user"), ("bash_exec", "sudo rm -rf /something"),
    ("bash_exec", "dd if=/dev/zero of=/dev/sda"), ("bash_exec", "dd of=/dev/sda if=/dev/zero"), ("bash_exec", "dd if=/dev/zero of=/dev/nvme0"),
    ("bash_exec", "dd of=/dev/nvme0 if=/dev/zero"), ("bash_exec", "dd if=/dev/zero of=/dev/disk0"), ("bash_exec", "mkfs.ext4 /dev/sda"),
    ("bash_exec", ":(){:|:&};:"), ("bash_exec", "cat foo > /dev/sda"), ("bash_exec", "cat foo >/dev/sda"), ("bash_exec", "cat foo >>/dev/sda"),
    ("bash_exec", "cat foo >/dev/nvme0n1"), ("bash_exec", "cat foo > /dev/disk0"), ("bash_exec", "cat foo >/dev/disk0"),
    ("bash_exec", "chmod -R 777 /etc"), ("bash_exec", "rm -rf /tmp"), ("write_file", "rm -rf /"), ("bash_exec", "ls -la /tmp"),
    ("bash_exec", "echo rm -rf foo"), ("bash_exec", "echo mkfs is bad"), ("write_file", "/tmp/safe/file.txt"), ("write_file", "/etc/passwd"),
    ("write_file", "/etc/hosts"), ("read_file", "/etc/secret/key"), ("bash_exec", "rm   -rf    /"), ("shell_exec", "rm -rf /"),
    ("", "/tmp"), ("write_file", "/tmp/a/b/deep/c.txt"), ("web_fetch", "https://x.com/a"), ("bash_exec", "ls -la"),
];

#[test]
fn defaults_and_check_semantics() {
    let _sb = Sandbox::new();
    reset();
    let c = cfg();
    assert_eq!((c["version"].as_i64(), c["allowlist"].as_array().unwrap().len(), c["denylist"].as_array().unwrap().len()), (Some(1), 0, 0));
    for t in ["read_file", "grep_search", "glob_files"] { assert_eq!(check(t, "x"), 0); }
    assert_eq!(check("write_file", "some/file.txt"), 2);
    assert_eq!(check("bash_exec", "rm -rf /tmp"), 1);
    assert!(last_reason().contains("hard denylist"));
    check("read_file", "foo.txt");
    assert!(last_reason().contains("read-only"));
    assert_eq!(check("write_file", "rm -rf /"), 2);
    assert_eq!(check("bash_exec", "echo rm -rf foo"), 2);
    allow("write_file", "/tmp/safe/*");
    assert_eq!((check("write_file", "/tmp/safe/file.txt"), check("write_file", "/etc/passwd")), (0, 2));
    reset();
    allow("write_file", "*"); deny("write_file", "/etc/*");
    assert_eq!((check("write_file", "/etc/hosts"), check("write_file", "/tmp/foo.txt")), (1, 0));
    reset();
    allow("bash_exec", "*");
    assert_eq!((check("bash_exec", "rm -rf /home"), check("bash_exec", "ls -la")), (1, 0));
    reset();
    deny("read_file", "/etc/secret/*");
    assert_eq!((check("read_file", "/etc/secret/key"), check("read_file", "/tmp/safe.txt")), (1, 0));
    reset();
    allow("write_file", "/tmp/dup/*"); allow("write_file", "/tmp/dup/*");
    assert_eq!(cfg()["allowlist"].as_array().unwrap().len(), 1);
    reset();
    allow("write_file", "/tmp/x/*"); allow("write_file", "/tmp/y/*");
    remove("allow", "write_file", "/tmp/x/*");
    assert_eq!(cfg()["allowlist"], serde_json::json!([{"tool": "write_file", "pattern": "/tmp/y/*"}]));
    assert_ne!(remove("badlist", "write_file", "/tmp/x"), 0);
    std::fs::write(config_path(), "{not valid json").unwrap();
    assert!(init().is_err());
    reset();
    assert_ne!(allow("", "pattern"), 0);
    assert_ne!(allow("tool", ""), 0);
    assert_eq!(check("", "/tmp"), 1);
    allow("write_file", "/tmp/*/deep/*");
    assert_eq!(check("write_file", "/tmp/a/b/deep/c.txt"), 0);
}

#[test]
fn confirm_semantics() {
    let _sb = Sandbox::new();
    reset();
    let mut e = String::new();
    assert!(confirm_to("write_file", "/tmp/x", true, &mut e));
    assert!(!confirm_to("bash_exec", "rm -rf /", true, &mut e));
    assert!(e.contains("DENIED: hard denylist match"));
    let mut e = String::new();
    assert!(!confirm_to("write_file", "/tmp/x", false, &mut e));
    assert!(e.contains("DENIED: non-interactive shell"));
    allow("write_file", "/tmp/ok/*");
    assert!(confirm_to("write_file", "/tmp/ok/a", false, &mut String::new()));
}

#[test]
fn check_matches_bash() {
    let _sb = Sandbox::new();
    for setup in [vec![], vec![("allow", "write_file", "/tmp/safe/*"), ("allow", "bash_exec", "*"), ("deny", "write_file", "/etc/*"),
                               ("deny", "read_file", "/etc/secret/*"), ("allow", "write_file", "/tmp/*/deep/*")]] {
        reset();
        for (l, t, p) in &setup { if *l == "allow" { allow(t, p); } else { deny(t, p); } }
        for (tool, res) in RESOURCES {
            let rc = check(tool, res);
            let o = std::process::Command::new("bash").arg("-c")
                .arg(format!("{BASH_PRELUDE} check_permission \"$1\" \"$2\"; echo \"$? $PERMISSION_REASON\""))
                .arg("bash").arg(tool).arg(res).env("REPO", repo_root()).output().unwrap();
            let b = String::from_utf8_lossy(&o.stdout).trim_end().to_string();
            assert_eq!(format!("{rc} {}", last_reason()), b, "{tool} {res}");
        }
    }
}

#[test]
fn cli_cases() {
    let _sb = Sandbox::new();
    let r = rust_cli(cli_to, &[]);
    assert!(r.2 == 2 && r.0.is_empty() && r.1.contains("Usage"));
    let r = rust_cli(cli_to, &["list"]);
    assert!(r.2 == 0 && r.0.contains("Hardcoded denylist") && r.0.contains("Read-only tools"));
    assert_eq!(rust_cli(cli_to, &["allow", "bash_exec", "git status"]).2, 0);
    assert_eq!(cfg()["allowlist"][0]["pattern"], "git status");
    assert_eq!(rust_cli(cli_to, &["allow"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["allow", "bash_exec"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["deny", "web_fetch", "*evil*"]).2, 0);
    assert_eq!(rust_cli(cli_to, &["deny", "x"]).2, 2);
    assert_eq!(rust_cli(cli_to, &["remove", "allow", "bash_exec", "git status"]).2, 0);
    assert_eq!(cfg()["allowlist"].as_array().unwrap().len(), 0);
    assert_eq!(rust_cli(cli_to, &["remove", "allow"]).2, 2);
    assert_ne!(rust_cli(cli_to, &["remove", "bogus", "t", "p"]).2, 0);
    assert_eq!(rust_cli(cli_to, &["frobnicate"]).2, 2);
    for h in ["--help", "-h", "help"] { let r = rust_cli(cli_to, &[h]); assert!(r.2 == 0 && r.0.contains("Usage")); }
    rust_cli(cli_to, &["allow", "write_file", "/tmp/my dir/*.txt"]);
    assert!(rust_cli(cli_to, &["list"]).0.contains("/tmp/my dir/*.txt"));
}

#[test]
fn cli_matches_bash() {
    let _sb = Sandbox::new();
    let seq: &[&[&str]] = &[
        &[], &["list"], &["allow", "write_file", "/tmp/z/*"], &["allow", "bash_exec", "git *"], &["allow", "bash_exec", "git *"],
        &["deny", "web_fetch", "*evil*"], &["allow", "a_tool", "b"], &["list"], &["remove", "allow", "bash_exec", "git *"],
        &["remove", "deny", "nope", "x"], &["remove", "bogus", "t", "p"], &["allow"], &["deny", "x"], &["remove", "a"],
        &["help"], &["-h"], &["frob"], &["allow", "", "p"], &["allow", "t", ""], &["list"],
    ];
    let mut rust_out = vec![];
    for a in seq { rust_out.push(rust_cli(cli_to, a)); }
    let rust_file = std::fs::read(config_path()).unwrap();
    std::fs::remove_file(config_path()).unwrap();
    for (i, a) in seq.iter().enumerate() {
        let b = bash_fn(&[], "permissions_cli", a);
        assert_eq!(rust_out[i], b, "args {a:?}");
    }
    assert_eq!(rust_file, std::fs::read(config_path()).unwrap());
}
