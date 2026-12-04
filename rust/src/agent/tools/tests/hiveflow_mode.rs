//! Port de tests/test_hiveflow_mode.sh (servidor HTTP local).
use super::*;
use crate::agent::tools::util::testing::*;
use crate::core::{auth, config};

fn server() -> HttpServer {
    HttpServer::start(|r| {
        let body: serde_json::Value = serde_json::from_str(&r.body).unwrap_or_default();
        let code = body["code"].as_str().unwrap_or("");
        let (st, out) = match code {
            "fail" => (200, serde_json::json!({"success": false, "data": {"ok": false, "output": "error: [denied] no"}})),
            "nocredits" => (402, serde_json::json!({"success": false})),
            "old" => (404, serde_json::json!({})),
            "auth" => (401, serde_json::json!({})),
            "off" => (503, serde_json::json!({})),
            "boom" => (500, serde_json::json!({})),
            "obj" => (200, serde_json::json!({"data": {"ok": true, "output": {"a": 1}}})),
            "none" => (200, serde_json::json!({"data": {"ok": true}})),
            "scalar" => (200, serde_json::json!({"data": 5})),
            "array" => (200, serde_json::json!([1])),
            _ => (200, serde_json::json!({"success": true, "data": {"ok": true, "output": "result: 42"}})),
        };
        (st, vec![("Content-Type".into(), "application/json".into())], out.to_string().into_bytes())
    })
}

fn setup(token: &str) -> HttpServer {
    let s = server();
    auth::set_api_url(&s.url);
    config::init();
    if !token.is_empty() { auth::save_token(token); }
    s
}

#[test]
fn definition_is_valid() {
    let _sb = Sandbox::new();
    assert_eq!(definition()["name"], "hiveflow_mode");
    let (o, _, _) = bash(&format!("{BASH_PRELUDE} register_tool hiveflow_mode; tool_hiveflow_mode_definition | jq -c ."));
    assert_eq!(serde_json::to_string(&definition()).unwrap(), o.trim_end());
}

#[test]
fn runs_and_maps_errors() {
    let _sb = Sandbox::new();
    let s = setup("hf_test");
    let r = call(handler, r#"{"code":"return \"ñ\"; // \"x\"","intent":"probar","timeout_seconds":30}"#);
    assert_eq!((r.rc, r.combined().as_str()), (0, "result: 42\n"));
    let req = s.requests().pop().unwrap();
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/api/hiveflow-mode/run");
    assert_eq!(req.header("authorization").unwrap(), "Bearer hf_test");
    let b: serde_json::Value = serde_json::from_str(&req.body).unwrap();
    assert_eq!(b, serde_json::json!({"code": "return \"ñ\"; // \"x\"", "intent": "probar", "timeoutSeconds": 30}));
    let r = call(handler, r#"{"code":"fail"}"#);
    assert_eq!((r.rc, r.combined().trim_end()), (1, "error: [denied] no"));
    let r = call(handler, r#"{"code":"nocredits"}"#);
    assert_eq!((r.rc, r.combined().trim_end()), (1, "hiveflow_mode: not enough credits"));
    assert_eq!(call(handler, r#"{"code":"old"}"#).combined().trim_end(), "hiveflow_mode: this backend does not support HiveFlow Mode yet");
    assert_eq!(call(handler, r#"{"code":"auth"}"#).combined().trim_end(), "hiveflow_mode: not authorized (HTTP 401); run /login");
    assert_eq!(call(handler, r#"{"code":"off"}"#).combined().trim_end(), "hiveflow_mode: sandboxes are disabled on this backend");
    assert_eq!(call(handler, r#"{"code":"boom"}"#).combined().trim_end(), "hiveflow_mode: HTTP 500");
    assert_eq!(call(handler, r#"{"code":"obj"}"#).stdout, "{\n  \"a\": 1\n}\n");
    assert_eq!(call(handler, r#"{"code":"none"}"#).stdout, "(no output)\n");
    for c in ["scalar", "array"] {
        let r = handler(&serde_json::json!({"code": c}));
        assert_eq!((r.rc, r.stdout.as_str(), r.stderr.as_str()), (1, "", "hiveflow_mode: invalid response\n"), "{c}");
    }
    // intent ausente → null en el body (jq '{code, intent, …}')
    call(handler, r#"{"code":"x"}"#);
    let b: serde_json::Value = serde_json::from_str(&s.requests().pop().unwrap().body).unwrap();
    assert_eq!(b["intent"], serde_json::Value::Null);
    assert_eq!(b["timeoutSeconds"], 120);
}

#[test]
fn validation_session_permission() {
    let _sb = Sandbox::new();
    let _s = setup("");
    assert_eq!(call(handler, "{}").rc, 2);
    assert_eq!(call(handler, r#"{"code":"x","timeout_seconds":5}"#).rc, 2);
    let r = call(handler, r#"{"code":"x"}"#);
    assert_eq!((r.rc, r.stderr.as_str()), (1, "hiveflow_mode: not logged in to HiveFlow (run /login)\n"));
    auth::save_token("t");
    std::env::set_var("CODER_YES", "0");
    let r = call(handler, r#"{"code":"x"}"#);
    assert_eq!(r.rc, 1);
    assert!(r.stderr.ends_with("hiveflow_mode: permission denied\n"));
    let dead = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
    auth::set_api_url(&format!("http://127.0.0.1:{dead}"));
    std::env::set_var("CODER_YES", "1");
    assert_eq!(call(handler, r#"{"code":"x"}"#).stderr, "hiveflow_mode: request failed\n");
}
