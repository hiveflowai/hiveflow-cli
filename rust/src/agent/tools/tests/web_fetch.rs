//! Port de tests/test_web_fetch.sh contra un servidor HTTP local (en bash se
//! sustituía _web_fetch_curl por fixtures), + comparación con el bash real
//! (curl de verdad contra el mismo servidor).
use super::*;
use crate::agent::permissions;
use crate::agent::tools::util::testing::*;

const PAGE: &str = "<!DOCTYPE html>\n<html>\n<head>\n  <title>Demo</title>\n  <style>body{color:red}</style>\n  <script>alert(\"XSS_PAYLOAD\")</script>\n</head>\n<body>\n  <h1>Hola Mundo</h1>\n  <p>Esto es un parrafo &amp; con entidades &lt;br&gt;.</p>\n  <script>console.log(\"MORE_SCRIPT\")</script>\n</body>\n</html>\n";

fn server() -> HttpServer {
    HttpServer::start(|r| {
        let ct = |v: &str| vec![("Content-Type".to_string(), v.to_string())];
        match r.path.as_str() {
            "/plain" => (200, ct("text/plain; charset=utf-8"), b"hello world\n".to_vec()),
            "/page" => (200, ct("text/html; charset=utf-8"), PAGE.as_bytes().to_vec()),
            "/api" => (200, ct("application/json"), b"{\"foo\":\"bar\",\"n\":42}\n".to_vec()),
            "/missing" => (404, ct("text/plain"), b"not found\n".to_vec()),
            "/big" => (200, ct("text/plain"), "abcdefghij\n".repeat(466).as_bytes()[..5120].to_vec()),
            "/notype" => (200, vec![], b"x\n\n\n".to_vec()),
            "/empty" => (204, vec![], vec![]),
            "/redir" => (302, vec![("Location".into(), "/plain".into())], vec![]),
            "/loop" => (302, vec![("Location".into(), "/loop".into())], vec![]),
            "/ua" => (200, ct("text/plain"), r.header("user-agent").unwrap_or_default().into_bytes()),
            "/tricky" => (200, ct("application/xhtml+xml"), b"<p>a<!-- c -->b</p>  \n\n\n<style\n>x</style>after\n<SCRIPT src=x>\nhidden\n</script>shown &nbsp;&quot;q&quot;&#39;&apos;\n".to_vec()),
            _ => (500, ct("text/plain"), b"?".to_vec()),
        }
    })
}

fn has_external_renderer() -> bool { ["lynx", "w3m", "pandoc"].iter().any(|c| crate::agent::tools::util::in_path(c)) }

#[test]
fn registration_and_definition() {
    let _sb = Sandbox::new();
    register();
    assert!(crate::agent::tools::list().contains(&"web_fetch".to_string()));
    let d = definition();
    assert_eq!(d["input_schema"]["properties"]["format"]["enum"], serde_json::json!(["text", "markdown", "raw"]));
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool web_fetch; tool_web_fetch_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&d).unwrap(), o.trim_end());
}

#[test]
fn input_validation() {
    let _sb = Sandbox::new();
    let r = call(handler, "{}");
    assert_eq!((r.rc, r.stderr.contains("missing required field 'url'")), (2, true));
    let r = call(handler, r#"{"url":""}"#);
    assert_eq!((r.rc, r.stderr.contains("non-empty string")), (2, true));
    let r = call(handler, r#"{"url":"http://x","format":"yaml"}"#);
    assert_eq!((r.rc, r.stderr.contains("must be one of text|markdown|raw")), (2, true));
    let r = call(handler, r#"{"url":"http://x","max_bytes":100}"#);
    assert_eq!((r.rc, r.stderr.contains("out of range")), (2, true));
    for bad in [r#"{"url":"http://x","max_bytes":99999999}"#, r#"{"url":"http://x","timeout_seconds":0}"#,
                r#"{"url":"http://x","timeout_seconds":3600}"#, r#"{"url":"http://x","timeout_seconds":"abc"}"#] {
        assert_eq!(call(handler, bad).rc, 2, "{bad}");
    }
}

#[test]
fn scheme_and_metadata_guards() {
    let _sb = Sandbox::new();
    let r = call(handler, r#"{"url":"file:///etc/passwd"}"#);
    assert_eq!((r.rc, r.stderr.contains("only http:// and https://")), (1, true));
    for u in ["ftp://ftp.example.com/x", "javascript:alert(1)", "data:text/html,foo", "gopher://host:70/x", "example.com/x"] {
        assert_eq!(handler(&serde_json::json!({"url": u})).rc, 1, "{u}");
    }
    let r = call(handler, r#"{"url":"http://169.254.169.254/latest/meta-data"}"#);
    assert_eq!((r.rc, r.stderr.contains("cloud metadata endpoint")), (1, true));
    assert_eq!(call(handler, r#"{"url":"http://169.254.169.254:80/iam"}"#).rc, 1);
    assert_eq!(call(handler, r#"{"url":"https://169.254.169.254/computeMetadata/v1/"}"#).rc, 1);
    permissions::allow("web_fetch", "*");
    assert_eq!(call(handler, r#"{"url":"http://169.254.169.254/"}"#).rc, 1);
    assert!(scheme_ok("https://example.com/x"));
}

#[test]
fn happy_paths() {
    let _sb = Sandbox::new();
    let s = server();
    let r = handler(&serde_json::json!({"url": format!("{}/plain", s.url), "format":"raw"}));
    assert_eq!(r.rc, 0);
    for x in ["status=200", "content_type=text/plain", "renderer=raw", "--- body ---", "hello world"] { assert!(r.stdout.contains(x), "{x}"); }
    let r = handler(&serde_json::json!({"url": format!("{}/page", s.url), "format":"text"}));
    assert_eq!(r.rc, 0);
    assert!(r.stdout.contains("status=200") && r.stdout.contains("Hola Mundo") && r.stdout.contains("parrafo"));
    for x in ["XSS_PAYLOAD", "MORE_SCRIPT", "<h1>", "&amp;"] { assert!(!r.stdout.contains(x), "{x}"); }
    assert!(r.stdout.contains("parrafo &"));
    if !has_external_renderer() { assert!(r.stdout.contains("renderer=fallback-strip")); }
    let r = handler(&serde_json::json!({"url": format!("{}/api", s.url)}));
    assert!(r.stdout.contains("renderer=passthrough") && r.stdout.contains("\"foo\":\"bar\""));
    let r = handler(&serde_json::json!({"url": format!("{}/missing", s.url), "format":"raw"}));
    assert!(r.rc == 0 && r.stdout.contains("status=404"));
    let r = handler(&serde_json::json!({"url": format!("{}/big", s.url), "format":"raw", "max_bytes":1024}));
    assert!(r.stdout.contains("truncated") && r.stdout.contains("of 5120 bytes"));
    let r = handler(&serde_json::json!({"url": format!("{}/redir", s.url), "format":"raw"}));
    assert!(r.stdout.contains(&format!("final_url={}/plain", s.url)) && r.stdout.contains("hello world"));
    let r = handler(&serde_json::json!({"url": format!("{}/ua", s.url), "format":"raw"}));
    assert!(r.stdout.contains("asis-coder/dev"));
}

#[test]
fn network_errors_map_to_curl_codes() {
    let _sb = Sandbox::new();
    let s = server();
    let dead = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
    let r = handler(&serde_json::json!({"url": format!("http://127.0.0.1:{dead}/x"), "format":"raw"}));
    assert_eq!(r.rc, 1);
    assert!(r.stderr.contains("curl failed with exit 7"), "{}", r.stderr);
    let r = handler(&serde_json::json!({"url": format!("{}/loop", s.url), "format":"raw"}));
    assert!(r.stderr.contains("curl failed with exit 47"), "{}", r.stderr);
    std::env::set_var("CODER_WEB_FETCH_MAX_REDIRECTS", "x");
    let r = handler(&serde_json::json!({"url": format!("{}/plain", s.url)}));
    assert!(r.rc == 1 && r.stderr.contains("CODER_WEB_FETCH_MAX_REDIRECTS must be a non-negative integer"));
}

#[test]
fn permission_gating() {
    let _sb = Sandbox::new();
    let s = server();
    let host = s.url.clone();
    permissions::deny("web_fetch", &format!("{host}/blocked*"));
    let r = handler(&serde_json::json!({"url": format!("{host}/blocked"), "format":"raw"}));
    assert_eq!((r.rc, r.stderr.contains("permission denied")), (1, true));
    std::env::set_var("CODER_YES", "0");
    permissions::allow("web_fetch", &format!("{host}/plain"));
    let r = handler(&serde_json::json!({"url": format!("{host}/plain"), "format":"raw"}));
    assert_eq!((r.rc, r.stdout.contains("hello world")), (0, true));
    permissions::remove("allow", "web_fetch", &format!("{host}/plain"));
    assert_eq!(handler(&serde_json::json!({"url": format!("{host}/plain"), "format":"raw"})).rc, 1);
    assert!(s.requests().len() == 1, "denied fetches must not hit the network");
}

#[test]
fn fallback_strip_matches_bash_pipeline() {
    let _sb = Sandbox::new();
    for html in [PAGE, "<p>a<!-- c -->b</p>  \n\n\n<style\n>x</style>after\n<SCRIPT src=x>\nhidden\n</script>shown &nbsp;&quot;q&quot;&#39;&apos;\n",
                 "", "plain\n", "<script>a</script><style>b</style>c<script>d\n</style>e</script>f\n\t \n\nend"] {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), html).unwrap();
        // lynx/w3m/pandoc que fallan al frente del PATH: bash cae al strip nativo
        // aunque el sistema los tenga (en Linux suelen estar en /usr/bin).
        let nobin = tempfile::tempdir().unwrap();
        for b in ["lynx", "w3m", "pandoc"] {
            let f = nobin.path().join(b);
            std::fs::write(&f, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let script = format!("{BASH_PRELUDE} register_tool web_fetch >/dev/null; out=$(PATH={}:/usr/bin:/bin _web_fetch_render_html '{}' text); printf '%s' \"$out\" | sed '1d'", nobin.path().display(), tmp.path().display());
        let (o, _, _) = bash(&script);
        assert_eq!(fallback_strip(html.as_bytes()), crate::agent::tools::util::strip_trailing_newlines(&o), "html {html:?}");
    }
}

#[test]
fn same_output_as_bash_curl() {
    let _sb = Sandbox::new();
    let s = server();
    if has_external_renderer() { return; }
    for (path, fmt) in [("/plain", "raw"), ("/page", "text"), ("/page", "markdown"), ("/api", "text"), ("/missing", "raw"),
                        ("/notype", "text"), ("/redir", "raw"), ("/tricky", "text"), ("/ua", "raw"), ("/empty", "raw")] {
        let input = serde_json::json!({"url": format!("{}{path}", s.url), "format": fmt}).to_string();
        let r = call(handler, &input);
        let (o, e, rc) = bash_tool("web_fetch", &input);
        assert_eq!((r.stdout.as_str(), r.stderr.as_str(), r.rc), (o.as_str(), e.as_str(), rc), "{path} {fmt}");
    }
    let input = serde_json::json!({"url": format!("{}/big", s.url), "format": "raw", "max_bytes": 1024}).to_string();
    let r = call(handler, &input);
    let (o, _, _) = bash_tool("web_fetch", &input);
    assert_eq!(r.stdout, o);
}
