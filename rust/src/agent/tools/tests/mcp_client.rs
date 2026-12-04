//! Port de tests/test_mcp_client.sh, test_mcp_tools.sh, test_mcp_registry.sh,
//! test_mcp_autoconnect.sh y test_mcp_cli.sh contra tests/fixtures/mcp_stub_server.sh.
//! Los escenarios se corren igual en el bash original (en un mismo proceso) y se
//! compara la transcripción completa: stdout, stderr y rc de cada operación.
use super::*;
use crate::agent::tools;
use crate::agent::tools::util::{strip_trailing_newlines as strip, testing::*};

fn stub() -> String {
    std::env::set_var("CODER_MCP_TIMEOUT", "3");
    format!("{}/tests/fixtures/mcp_stub_server.sh", repo_root())
}

/// Una operación en Rust → (stdout, stderr, rc) con los saltos finales quitados, como `$(cat …)`.
fn rust_op(op: &[&str]) -> (String, String, i32) {
    let s = |i: usize| op.get(i).copied().unwrap_or("").to_string();
    let rest = |i: usize| op.iter().skip(i).map(|x| x.to_string()).collect::<Vec<_>>();
    let o: ToolOutput = match op[0] {
        "env" => { std::env::set_var(op[1], op[2]); ToolOutput::ok(String::new()) }
        "unenv" => { std::env::remove_var(op[1]); ToolOutput::ok(String::new()) }
        "mcp_connect" => connect(&s(1), &s(2), &rest(3)),
        "mcp_send_request" => send_request(&s(1), &s(2), &s(3)),
        "mcp_send_notification" => send_notification(&s(1), &s(2), &s(3)),
        "mcp_close" => close(&s(1)),
        "mcp_list_tools" => list_tools(&s(1)),
        "mcp_call_tool" => call_tool(&s(1), &s(2), &s(3)),
        "mcp_is_connected" => if is_connected(&s(1)) { ToolOutput::ok(String::new()) } else { ToolOutput::fail(1, String::new()) },
        "mcp_list_connections" => ToolOutput::ok(list_connections().iter().map(|(n, p)| format!("{n}\t{p}\n")).collect::<String>()),
        "mcp_register_tools_for_connection" => register_tools_for_connection(&s(1)),
        "mcp_unregister_tools_for_connection" => unregister_tools_for_connection(&s(1)),
        "mcp_register_all_tools" => { register_all_tools(); ToolOutput::ok(String::new()) }
        "_mcp_register_proxy" => register_proxy(&s(1), &serde_json::from_str(&s(2)).unwrap_or(serde_json::Value::Null)),
        "registered" => ToolOutput::ok(tools::list().iter().map(|n| format!("{n}\n")).collect::<String>()),
        "defs" => ToolOutput::ok(tools::all_definitions().to_string()),
        "handler" => match tools::call_handler(&s(1), &serde_json::from_str(&s(2)).unwrap_or_default()) {
            Some(o) => o,
            None => ToolOutput::fail(127, String::new()),
        },
        "mcp_autoconnect_enabled_servers" => { let mut e = String::new(); autoconnect_to(&mut e); ToolOutput { stdout: String::new(), rc: 0, stderr: e } }
        "mcp_cli" => { let (o, e, rc) = rust_cli(cli_to, &op[1..]); ToolOutput { stdout: o, rc, stderr: e } }
        other => panic!("op desconocida {other}"),
    };
    (strip(&o.stdout), strip(&o.stderr), o.rc)
}

const BASH_OPS: &str = r#"
op() { "$@" >"$T/o" 2>"$T/e"; local rc=$?; printf '%s\x1e%s\x1e%s\x1d' "$(cat "$T/o")" "$(cat "$T/e")" "$rc"; }
env() { export "$1=$2"; }
unenv() { unset "$1"; }
registered() { printf '%s\n' "${REGISTERED_TOOLS[@]}"; }
defs() { get_all_tool_definitions_json | jq -c .; }
handler() { "tool_$1_handler" "$2"; }
mcp_list_connections_tab() { mcp_list_connections; }
"#;

/// Corre el mismo escenario en el bash original (un solo proceso).
fn bash_ops(ops: &[Vec<&str>]) -> Vec<(String, String, i32)> {
    let t = tempfile::tempdir().unwrap();
    let mut script = format!("{BASH_PRELUDE} source \"$REPO/lib/agent/mcp_client.sh\"; T='{}'; {BASH_OPS}\n", t.path().display());
    for op in ops {
        let q: Vec<String> = op.iter().map(|a| format!("'{}'", a.replace('\'', "'\\''"))).collect();
        script.push_str(&format!("op {}\n", q.join(" ")));
    }
    script.push_str("for c in $(mcp_list_connections | cut -f1); do mcp_close \"$c\" >/dev/null 2>&1; done\n");
    let (o, e, _) = bash(&script);
    assert!(!o.is_empty(), "bash falló: {e}");
    o.split('\x1d').filter(|r| !r.is_empty()).map(|r| {
        let p: Vec<&str> = r.split('\x1e').collect();
        (p[0].to_string(), p[1].to_string(), p[2].parse().unwrap())
    }).collect()
}

/// Corre en Rust y en bash y compara op por op. `normalize` limpia lo no determinista (pids).
fn same_as_bash(ops: &[Vec<&str>]) -> Vec<(String, String, i32)> {
    let ours: Vec<_> = ops.iter().map(|o| rust_op(o)).collect();
    for (name, _) in list_connections() { close(&name); }
    tools::clear();
    for v in ["MCP_STUB_PAGINATE", "MCP_STUB_TOOLS_LIST_FAIL", "CODER_MCP_AUTOCONNECT"] { std::env::remove_var(v); }
    std::env::set_var("CODER_MCP_TIMEOUT", "3");
    let theirs = bash_ops(ops);
    assert_eq!(ours.len(), theirs.len());
    let pid = regex::Regex::new(r"\t\d+").unwrap();
    for (i, op) in ops.iter().enumerate() {
        let n = |x: &(String, String, i32)| (pid.replace_all(&x.0, "\tPID").to_string(), x.1.clone(), x.2);
        assert_eq!(n(&ours[i]), n(&theirs[i]), "op #{i} {op:?}");
    }
    ours
}

macro_rules! ops { ($([$($a:expr),*]),* $(,)?) => { vec![$(vec![$($a),*]),*] } }

#[test]
fn transport_helpers() {
    let _sb = Sandbox::new();
    let r: serde_json::Value = serde_json::from_str(&build_request(1, "ping", "").unwrap()).unwrap();
    assert_eq!(r, serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    let r: serde_json::Value = serde_json::from_str(&build_request(42, "echo", r#"{"hi":"there"}"#).unwrap()).unwrap();
    assert_eq!(r["params"]["hi"], "there");
    assert!(build_request(1, "", "").is_err());
    let n: serde_json::Value = serde_json::from_str(&build_notification("notifications/initialized", "").unwrap()).unwrap();
    assert!(n.get("id").is_none());
    assert!(build_notification("", "").is_err());
    assert_eq!(parse_message(r#"{"jsonrpc":"2.0","id":7,"result":{"x":1}}"#), Msg::Response("7".into()));
    assert_eq!(parse_message(r#"{"jsonrpc":"2.0","method":"server/tick","params":{}}"#), Msg::Notification);
    assert_eq!(parse_message(r#"{"jsonrpc":"2.0","id":9,"method":"server/ask","params":{}}"#), Msg::Request("9".into()));
    assert_eq!(parse_message(r#"{"jsonrpc":"2.0","id":5,"error":{"code":-32601,"message":"x"}}"#), Msg::Response("5".into()));
    assert_eq!(parse_message("not json at all"), Msg::Invalid);
    assert_eq!(parse_message(r#"{"foo":"bar"}"#), Msg::Invalid);
    assert_eq!(sanitize_name("my-server.v2"), "my_server_v2");
    assert_eq!(sanitize_name("ñ a/b"), "___a_b");
    // JSON inválido en params: mismo rc/mensaje final (bash además arrastra el ruido de jq)
    std::env::set_var("CODER_MCP_TIMEOUT", "3");
    assert!(connect("v", "bash", &[stub()]).rc == 0);
    let r = send_request("v", "echo", "not json");
    assert_eq!((r.rc, r.stderr.as_str()), (1, "mcp_send_request: failed to build request\n"));
    close("v");
    // bytewise, como `tr -c 'A-Za-z0-9_' '_'`
}

#[test]
fn client_matches_bash() {
    let _sb = Sandbox::new();
    let st = stub();
    let out = same_as_bash(&ops![
        ["mcp_connect", "", "bash"], ["mcp_connect", "noargs"], ["mcp_connect", "stub1", "bash", &st],
        ["mcp_is_connected", "stub1"], ["mcp_list_connections"], ["mcp_connect", "stub1", "bash", &st],
        ["mcp_send_request", "stub1", "ping"], ["mcp_send_request", "stub1", "echo", r#"{"k":"v","n":3}"#],
        ["mcp_send_request", "stub1", "echo", r#"{"i":"a"}"#], ["mcp_send_request", "stub1", "echo", r#"{"i":"b"}"#],
        ["mcp_send_request", "stub1", "error_method"], ["mcp_send_request", "", "ping"], ["mcp_send_request", "stub1", ""],
        ["mcp_send_request", "ghost", "ping"],
        ["mcp_send_notification", "stub1", "log/info", r#"{"msg":"hello"}"#], ["mcp_send_notification", "", "x"],
        ["mcp_send_notification", "stub1", ""], ["mcp_send_notification", "ghost", "x"],
        ["mcp_send_request", "stub1", "stray_notification"], ["mcp_send_request", "stub1", "bad_json_response"],
        ["mcp_send_request", "stub1", "ping"],
        ["mcp_connect", "stub2", "bash", &st], ["mcp_send_request", "stub2", "echo", r#"{"who":"two"}"#],
        ["mcp_send_request", "stub1", "echo", r#"{"who":"one"}"#], ["mcp_close", "stub2"],
        ["env", "CODER_MCP_TIMEOUT", "1"], ["mcp_send_request", "stub1", "slow", r#"{"seconds":3}"#], ["env", "CODER_MCP_TIMEOUT", "3"],
        ["mcp_close", "stub1"], ["mcp_is_connected", "stub1"], ["mcp_list_connections"], ["mcp_close", "stub1"], ["mcp_close", ""],
        ["mcp_connect", "nope", "/no/such/binary"],
    ]);
    // ids crecientes
    let id = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap()["id"].as_i64().unwrap();
    assert!(id(&out[9].0) > id(&out[8].0));
}

#[test]
fn tools_api_matches_bash() {
    let _sb = Sandbox::new();
    let st = stub();
    same_as_bash(&ops![
        ["mcp_list_tools", ""], ["mcp_list_tools", "ghost"],
        ["mcp_connect", "single", "bash", &st], ["mcp_list_tools", "single"], ["mcp_close", "single"],
        ["env", "MCP_STUB_PAGINATE", "1"], ["mcp_connect", "paged", "bash", &st], ["unenv", "MCP_STUB_PAGINATE"],
        ["mcp_list_tools", "paged"], ["mcp_close", "paged"],
        ["env", "MCP_STUB_TOOLS_LIST_FAIL", "1"], ["mcp_connect", "fail", "bash", &st], ["unenv", "MCP_STUB_TOOLS_LIST_FAIL"],
        ["mcp_list_tools", "fail"], ["mcp_register_tools_for_connection", "fail"], ["mcp_close", "fail"],
        ["mcp_call_tool", "", "x"], ["mcp_call_tool", "anything", ""], ["mcp_call_tool", "ghost", "x"],
        ["mcp_connect", "c", "bash", &st], ["mcp_call_tool", "c", "x", "not json"], ["mcp_call_tool", "c", "x", "[]"],
        ["mcp_call_tool", "c", "tool_a", r#"{"x":1}"#], ["mcp_call_tool", "c", "tool_a"], ["mcp_call_tool", "c", "tool_a", ""],
        ["mcp_call_tool", "c", "error_tool", "{}"], ["mcp_call_tool", "c", "server_error", "{}"],
        ["mcp_call_tool", "c", "tool_b", r#"{"nested":{"a":[1,2]},"s":"ñ \"q\""}"#], ["mcp_close", "c"],
    ]);
}

#[test]
fn registry_matches_bash() {
    let _sb = Sandbox::new();
    let st = stub();
    same_as_bash(&ops![
        ["_mcp_register_proxy", "", "{}"], ["_mcp_register_proxy", "c", r#"{"description":"x"}"#],
        ["_mcp_register_proxy", "my-conn", r#"{"name":"do.it","description":"D","inputSchema":{"type":"object","properties":{"a":{"type":"string"}}}}"#],
        ["_mcp_register_proxy", "my-conn", r#"{"name":"bare"}"#], ["_mcp_register_proxy", "my-conn", r#"{"name":"do.it"}"#],
        ["registered"], ["defs"], ["handler", "mcp__my_conn__do_it", "{}"],
        ["mcp_register_tools_for_connection", ""], ["mcp_register_tools_for_connection", "ghost"],
        ["mcp_connect", "alpha", "bash", &st], ["mcp_register_tools_for_connection", "alpha"], ["registered"],
        ["handler", "mcp__alpha__tool_a", r#"{"x":1}"#],
        ["mcp_register_all_tools"], ["registered"],
        ["mcp_connect", "beta", "bash", &st], ["mcp_register_all_tools"], ["registered"], ["defs"],
        ["mcp_unregister_tools_for_connection", ""], ["mcp_unregister_tools_for_connection", "nobody"],
        ["mcp_unregister_tools_for_connection", "alpha"], ["registered"], ["handler", "mcp__beta__tool_b", r#"{"q":"ok"}"#],
        ["mcp_close", "beta"], ["handler", "mcp__beta__tool_b", "{}"], ["mcp_close", "alpha"],
    ]);
}

#[test]
fn proxy_error_paths() {
    // Los proxies de tools que el servidor no tiene (server_error/error_tool) no
    // vienen en tools/list del stub; se registran a mano para cubrir esas ramas.
    let _sb = Sandbox::new();
    let st = stub();
    same_as_bash(&ops![
        ["mcp_connect", "s", "bash", &st],
        ["_mcp_register_proxy", "s", r#"{"name":"server_error"}"#], ["_mcp_register_proxy", "s", r#"{"name":"error_tool"}"#],
        ["handler", "mcp__s__server_error", "{}"], ["handler", "mcp__s__error_tool", "{}"], ["mcp_close", "s"],
    ]);
}

fn write_mcp_cfg(sb: &Sandbox, json: &str) -> String {
    let p = format!("{}/mcp.json", sb.root());
    std::fs::write(&p, json).unwrap();
    std::env::set_var("CODER_MCP_CONFIG", &p);
    p
}

#[test]
fn autoconnect_matches_bash() {
    let sb = Sandbox::new();
    let st = stub();
    std::env::set_var("CODER_MCP_CONFIG", format!("{}/missing.json", sb.root()));
    same_as_bash(&ops![["mcp_autoconnect_enabled_servers"], ["mcp_list_connections"]]);
    write_mcp_cfg(&sb, "{not json");
    same_as_bash(&ops![["mcp_autoconnect_enabled_servers"], ["mcp_list_connections"]]);
    write_mcp_cfg(&sb, "{}");
    same_as_bash(&ops![["mcp_autoconnect_enabled_servers"], ["mcp_list_connections"]]);
    write_mcp_cfg(&sb, &serde_json::json!({"servers": {
        "on": {"command": "bash", "args": [st], "enabled": true},
        "off": {"command": "bash", "args": [st], "enabled": false},
        "default": {"command": "bash", "args": [st]},
        "broken": {"command": "/no/such/cmd", "args": []},
        "nocmd": {"command": "", "args": [st]},
        "noargs": {"command": st},
        "emptyargs": {"command": st, "args": []},
    }}).to_string());
    same_as_bash(&ops![
        ["mcp_autoconnect_enabled_servers"], ["mcp_is_connected", "on"], ["mcp_is_connected", "off"], ["mcp_is_connected", "default"],
        ["mcp_is_connected", "broken"], ["mcp_is_connected", "noargs"], ["mcp_is_connected", "emptyargs"],
        ["mcp_autoconnect_enabled_servers"], ["mcp_close", "on"],
        ["env", "CODER_MCP_AUTOCONNECT", "0"], ["mcp_autoconnect_enabled_servers"], ["mcp_is_connected", "on"],
        ["unenv", "CODER_MCP_AUTOCONNECT"], ["mcp_autoconnect_enabled_servers"], ["mcp_is_connected", "on"],
        ["mcp_register_all_tools"], ["registered"],
    ]);
}

#[test]
fn cli_matches_bash() {
    let sb = Sandbox::new();
    let st = stub();
    let p = format!("{}/mcp.json", sb.root());
    std::env::set_var("CODER_MCP_CONFIG", &p);
    let seq = ops![
        ["mcp_cli"], ["mcp_cli", "help"], ["mcp_cli", "-h"], ["mcp_cli", "frob"], ["mcp_cli", "list"], ["mcp_cli", "list", "x"],
        ["mcp_cli", "add"], ["mcp_cli", "add", "a"], ["mcp_cli", "add", "bad name", "x"], ["mcp_cli", "add", "a/b", "x"],
        ["mcp_cli", "add", "stub", "bash", &st], ["mcp_cli", "add", "stub", "bash"], ["mcp_cli", "add", "stub", "bash", "--force", &st],
        ["mcp_cli", "add", "solo", "/bin/echo"], ["mcp_cli", "add", "tabs", "c\tmd", "a b", "\"q\""], ["mcp_cli", "list"],
        ["mcp_cli", "remove"], ["mcp_cli", "remove", "bad name"], ["mcp_cli", "remove", "ghost"], ["mcp_cli", "remove", "solo"],
        ["mcp_cli", "test"], ["mcp_cli", "test", "ghost"], ["mcp_cli", "test", "stub"], ["mcp_cli", "add", "dead", "/no/such/cmd"],
        ["mcp_cli", "test", "dead"], ["mcp_cli", "list"], ["mcp_list_connections"],
    ];
    let ours: Vec<_> = seq.iter().map(|o| rust_op(o)).collect();
    let rust_file = std::fs::read(&p).unwrap();
    std::fs::remove_file(&p).unwrap();
    let theirs = bash_ops(&seq);
    for i in 0..seq.len() { assert_eq!(ours[i], theirs[i], "{:?}", seq[i]); }
    assert_eq!(rust_file, std::fs::read(&p).unwrap());
    // enabled=false → avisa pero corre; config malformada en list/add
    let mut v: serde_json::Value = serde_json::from_slice(&rust_file).unwrap();
    v["servers"]["stub"]["enabled"] = false.into();
    std::fs::write(&p, v.to_string()).unwrap();
    same_as_bash(&ops![["mcp_cli", "test", "stub"]]);
    std::fs::write(&p, "{bad").unwrap();
    same_as_bash(&ops![["mcp_cli", "list"], ["mcp_cli", "add", "x", "y"], ["mcp_cli", "remove", "x"], ["mcp_cli", "test", "x"]]);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "{bad");
}

#[test]
fn config_helpers() {
    let sb = Sandbox::new();
    assert_eq!(config_path(), format!("{}/cfg/mcp.json", sb.root()));
    let p = write_mcp_cfg(&sb, r#"{"servers":{"b":{"command":"x"},"a":{"command":"y","args":["1"]}}}"#);
    assert_eq!(config_list_servers().unwrap(), vec!["a", "b"]);
    assert_eq!(config_get_server("a").unwrap()["args"][0], "1");
    assert!(config_get_server("zz").is_none());
    std::fs::remove_file(&p).unwrap();
    assert!(config_init());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&p).unwrap()).unwrap(), serde_json::json!({"servers": {}}));
}
