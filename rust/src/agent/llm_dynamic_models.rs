//! Port de lib/agent/llm_dynamic_models.sh — lista dinámica de modelos por proveedor.
//!
//! Cada `fetch_<provider>_models(api_key)` devuelve Ok(ids) o Err(rc):
//!   1 = HTTP/parseo/lista vacía, 2 = api_key vacía. Los diagnósticos van a stderr
//! con los mismos textos que bash.
//!
//! Mismas variables de entorno: ANTHROPIC_MODELS_URL, ANTHROPIC_MODELS_VERSION_HEADER,
//! OPENAI_MODELS_URL, CODER_DYNAMIC_MODELS_OPENAI_FILTER, GEMINI_MODELS_URL,
//! CODER_DYNAMIC_MODELS_CURL_BIN, CODER_DYNAMIC_MODELS_TIMEOUT, CODER_DYNAMIC_MODELS_MAX_PAGES.
//! Si CODER_DYNAMIC_MODELS_CURL_BIN está definido se invoca ese binario con los
//! mismos argumentos que bash (`-sS -m T -w %{http_code} -o FILE -H … URL`);
//! si no, la petición la hace reqwest.
use serde_json::Value;
use std::time::Duration;

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
}

/// GET → Ok((http_code, body)) | Err(curl_rc)
fn http_get(url: &str, headers: &[(&str, String)]) -> Result<(String, String), i32> {
    let timeout = env_or("CODER_DYNAMIC_MODELS_TIMEOUT", "10");
    if let Ok(bin) = std::env::var("CODER_DYNAMIC_MODELS_CURL_BIN") {
        if !bin.is_empty() {
            let tmp = tempfile::NamedTempFile::new().map_err(|_| 1)?;
            let mut cmd = std::process::Command::new(&bin);
            cmd.args(["-sS", "-m", &timeout, "-w", "%{http_code}", "-o"]).arg(tmp.path());
            for (k, v) in headers { cmd.arg("-H").arg(format!("{k}: {v}")); }
            cmd.arg(url).stderr(std::process::Stdio::null());
            let out = cmd.output().map_err(|_| 127)?;
            let rc = out.status.code().unwrap_or(1);
            if rc != 0 { return Err(rc); }
            let code = String::from_utf8_lossy(&out.stdout).to_string();
            let body = String::from_utf8_lossy(&std::fs::read(tmp.path()).unwrap_or_default()).to_string();
            return Ok((code, body));
        }
    }
    let secs: u64 = timeout.parse().unwrap_or(10);
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(secs)).build().map_err(|_| 1)?;
    let mut req = client.get(url);
    for (k, v) in headers { req = req.header(*k, v); }
    match req.send() {
        Ok(r) => { let c = r.status().as_u16().to_string(); Ok((c, r.text().unwrap_or_default())) }
        Err(e) => Err(if e.is_timeout() { 28 } else { 7 }),
    }
}

fn http_check(fname: &str, res: Result<(String, String), i32>) -> Result<String, i32> {
    let (code, body) = match res {
        Ok((c, b)) if !c.is_empty() => (c, b),
        Ok(_) => { eprintln!("{fname}: curl failed (rc=0)"); return Err(1); }
        Err(rc) => { eprintln!("{fname}: curl failed (rc={rc})"); return Err(1); }
    };
    if code != "200" {
        eprintln!("{fname}: HTTP {code}");
        if !body.is_empty() {
            let b = body.as_bytes();
            eprintln!("{}", String::from_utf8_lossy(&b[..b.len().min(512)]));
        }
        return Err(1);
    }
    Ok(body)
}

fn has_key(body: &str, k: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(body).ok()?;
    if v.as_object().map(|o| o.contains_key(k)).unwrap_or(false) { Some(v) } else { None }
}

fn str_of(v: &Value) -> Option<String> {
    match v { Value::Null | Value::Bool(false) => None, Value::String(s) => Some(s.clone()), o => Some(o.to_string()) }
}

/// `awk 'NF && !seen[$0]++'`
fn dedupe(ids: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter().filter(|s| !s.trim().is_empty() && seen.insert(s.clone())).collect()
}

/// _dynamic_fetch_anthropic_models <api_key>
pub fn fetch_anthropic_models(api_key: &str) -> Result<Vec<String>, i32> {
    const F: &str = "_dynamic_fetch_anthropic_models";
    if api_key.is_empty() { eprintln!("{F}: empty api_key"); return Err(2); }
    let max_pages: i64 = env_or("CODER_DYNAMIC_MODELS_MAX_PAGES", "5").parse().unwrap_or(5);
    let base = env_or("ANTHROPIC_MODELS_URL", "https://api.anthropic.com/v1/models");
    let ver = env_or("ANTHROPIC_MODELS_VERSION_HEADER", "2023-06-01");
    let (mut all, mut cursor, mut seen) = (Vec::<String>::new(), String::new(), Vec::<String>::new());
    let mut page = 0;
    while page < max_pages {
        let mut url = format!("{base}?limit=100");
        if !cursor.is_empty() { url.push_str(&format!("&after_id={cursor}")); }
        let body = http_check(F, http_get(&url, &[("x-api-key", api_key.into()), ("anthropic-version", ver.clone())]))?;
        let Some(v) = has_key(&body, "data") else { eprintln!("{F}: response missing 'data' field"); return Err(1) };
        if let Some(a) = v["data"].as_array() {
            all.extend(a.iter().filter_map(|m| m.get("id").and_then(str_of)));
        }
        if v.get("has_more") != Some(&Value::Bool(true)) { break; }
        let Some(next) = v.get("last_id").and_then(str_of).filter(|s| !s.is_empty()) else { break };
        if seen.contains(&next) { eprintln!("{F}: cursor loop detected ('{next}')"); return Err(1); }
        seen.push(next.clone());
        cursor = next;
        page += 1;
    }
    let all = dedupe(all);
    if all.is_empty() { eprintln!("{F}: empty model list"); return Err(1); }
    Ok(all)
}

/// _dynamic_fetch_openai_models <api_key>
pub fn fetch_openai_models(api_key: &str) -> Result<Vec<String>, i32> {
    const F: &str = "_dynamic_fetch_openai_models";
    if api_key.is_empty() { eprintln!("{F}: empty api_key"); return Err(2); }
    let base = env_or("OPENAI_MODELS_URL", "https://api.openai.com/v1/models");
    let filter = env_or("CODER_DYNAMIC_MODELS_OPENAI_FILTER", "^(gpt-|chatgpt-|o[0-9])");
    let body = http_check(F, http_get(&base, &[("Authorization", format!("Bearer {api_key}"))]))?;
    let Some(v) = has_key(&body, "data") else { eprintln!("{F}: response missing 'data' field"); return Err(1) };
    let ids: Vec<String> = v["data"].as_array().map(|a| a.iter().filter_map(|m| m.get("id").and_then(str_of)).collect()).unwrap_or_default();
    if ids.iter().all(|s| s.is_empty()) { eprintln!("{F}: empty model list"); return Err(1); }
    let re = regex::Regex::new(&filter).ok();
    let filtered: Vec<String> = ids.into_iter().filter(|s| re.as_ref().map(|r| r.is_match(s)).unwrap_or(false)).collect();
    if filtered.is_empty() {
        eprintln!("{F}: no chat-capable models after filter '{filter}'");
        return Err(1);
    }
    Ok(dedupe(filtered))
}

/// _dynamic_fetch_gemini_models <api_key>
pub fn fetch_gemini_models(api_key: &str) -> Result<Vec<String>, i32> {
    const F: &str = "_dynamic_fetch_gemini_models";
    if api_key.is_empty() { eprintln!("{F}: empty api_key"); return Err(2); }
    let max_pages: i64 = env_or("CODER_DYNAMIC_MODELS_MAX_PAGES", "5").parse().unwrap_or(5);
    let base = env_or("GEMINI_MODELS_URL", "https://generativelanguage.googleapis.com/v1beta/models");
    let (mut all, mut cursor, mut seen) = (Vec::<String>::new(), String::new(), Vec::<String>::new());
    let mut page = 0;
    while page < max_pages {
        let mut url = format!("{base}?pageSize=100");
        if !cursor.is_empty() { url.push_str(&format!("&pageToken={cursor}")); }
        let body = http_check(F, http_get(&url, &[("x-goog-api-key", api_key.into())]))?;
        let Some(v) = has_key(&body, "models") else { eprintln!("{F}: response missing 'models' field"); return Err(1) };
        if let Some(a) = v["models"].as_array() {
            for m in a {
                let gen = m.get("supportedGenerationMethods").and_then(|x| x.as_array())
                    .map(|x| x.iter().any(|y| y == "generateContent")).unwrap_or(false);
                if !gen { continue; }
                if let Some(n) = m.get("name").and_then(str_of) {
                    all.push(n.strip_prefix("models/").unwrap_or(&n).to_string());
                }
            }
        }
        let Some(next) = v.get("nextPageToken").and_then(str_of).filter(|s| !s.is_empty()) else { break };
        if seen.contains(&next) { eprintln!("{F}: cursor loop detected ('{next}')"); return Err(1); }
        seen.push(next.clone());
        cursor = next;
        page += 1;
    }
    let all = dedupe(all);
    if all.is_empty() { eprintln!("{F}: empty model list (no models with generateContent)"); return Err(1); }
    Ok(all)
}

#[cfg(all(test, unix))]
mod tests {
    //! Port de tests/test_dynamic_models.sh: mismo curl falso (script bash) vía
    //! CODER_DYNAMIC_MODELS_CURL_BIN, cuerpos por env CODER_TEST_MOCK_*.
    use super::*;
    use crate::agent::tool_calling::test_env_lock;

    const MOCK: &str = r#"#!/bin/bash
output_file=""; url=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) output_file="$2"; shift 2 ;; -w|-m|-H) shift 2 ;; -s|-S|-sS) shift ;;
    http://*|https://*) url="$1"; shift ;; *) shift ;;
  esac
done
if [[ "$url" == *"after_id="* || "$url" == *"pageToken="* ]] && [ -n "${CODER_TEST_MOCK_BODY_PAGE2:-}" ]; then
  body="$CODER_TEST_MOCK_BODY_PAGE2"; http="${CODER_TEST_MOCK_HTTP_CODE_PAGE2:-200}"
elif [ -n "${CODER_TEST_MOCK_BODY_PAGE1:-}" ]; then
  body="$CODER_TEST_MOCK_BODY_PAGE1"; http="${CODER_TEST_MOCK_HTTP_CODE_PAGE1:-200}"
else
  body="${CODER_TEST_MOCK_BODY:-}"; http="${CODER_TEST_MOCK_HTTP_CODE:-200}"
fi
[ -n "$output_file" ] && printf '%s' "$body" > "$output_file"
printf '%s' "$http"
"#;

    fn setup() -> tempfile::TempDir {
        let td = tempfile::tempdir().unwrap();
        let p = td.path().join("mock_curl.sh");
        std::fs::write(&p, MOCK).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("CODER_DYNAMIC_MODELS_CURL_BIN", &p);
        for k in ["CODER_TEST_MOCK_BODY", "CODER_TEST_MOCK_HTTP_CODE", "CODER_TEST_MOCK_BODY_PAGE1", "CODER_TEST_MOCK_BODY_PAGE2",
                  "CODER_TEST_MOCK_HTTP_CODE_PAGE1", "CODER_TEST_MOCK_HTTP_CODE_PAGE2", "CODER_DYNAMIC_MODELS_MAX_PAGES", "CODER_DYNAMIC_MODELS_OPENAI_FILTER"] {
            std::env::remove_var(k);
        }
        td
    }
    fn body(b: &str, code: &str) { std::env::set_var("CODER_TEST_MOCK_BODY", b); std::env::set_var("CODER_TEST_MOCK_HTTP_CODE", code); }
    fn pages(p1: &str, p2: &str) {
        std::env::remove_var("CODER_TEST_MOCK_BODY");
        std::env::set_var("CODER_TEST_MOCK_BODY_PAGE1", p1);
        std::env::set_var("CODER_TEST_MOCK_BODY_PAGE2", p2);
    }

    #[test]
    fn anthropic() {
        let _g = test_env_lock();
        let _td = setup();
        assert_eq!(fetch_anthropic_models(""), Err(2));
        body(r#"{"type":"error"}"#, "401");
        assert_eq!(fetch_anthropic_models("k"), Err(1));
        body("{}", "500");
        assert_eq!(fetch_anthropic_models("k"), Err(1));
        body(r#"{"data":[{"id":"claude-opus-4-20250514"},{"id":"claude-3-5-sonnet-20241022"},{"id":"claude-3-5-haiku-20241022"}],"has_more":false}"#, "200");
        assert_eq!(fetch_anthropic_models("k").unwrap(), vec!["claude-opus-4-20250514", "claude-3-5-sonnet-20241022", "claude-3-5-haiku-20241022"]);
        body(r#"{"data":[],"has_more":false}"#, "200");
        assert_eq!(fetch_anthropic_models("k"), Err(1));
        body(r#"{"oops":1}"#, "200");
        assert_eq!(fetch_anthropic_models("k"), Err(1));
        body("<html>", "200");
        assert_eq!(fetch_anthropic_models("k"), Err(1));
        pages(r#"{"data":[{"id":"a"},{"id":"b"}],"has_more":true,"last_id":"b"}"#, r#"{"data":[{"id":"b"},{"id":"c"}],"has_more":false}"#);
        assert_eq!(fetch_anthropic_models("k").unwrap(), vec!["a", "b", "c"]);
        std::env::set_var("CODER_DYNAMIC_MODELS_MAX_PAGES", "2");
        pages(r#"{"data":[{"id":"m1"}],"has_more":true,"last_id":"m1"}"#, r#"{"data":[{"id":"m2"}],"has_more":true,"last_id":"m2"}"#);
        assert_eq!(fetch_anthropic_models("k").unwrap(), vec!["m1", "m2"]);
        std::env::remove_var("CODER_DYNAMIC_MODELS_MAX_PAGES");
        pages(r#"{"data":[{"id":"m1"}],"has_more":true,"last_id":"stuck"}"#, r#"{"data":[{"id":"m1"}],"has_more":true,"last_id":"stuck"}"#);
        assert_eq!(fetch_anthropic_models("k"), Err(1));
        std::env::remove_var("CODER_DYNAMIC_MODELS_CURL_BIN");
    }

    #[test]
    fn openai() {
        let _g = test_env_lock();
        let _td = setup();
        assert_eq!(fetch_openai_models(""), Err(2));
        body("{}", "401");
        assert_eq!(fetch_openai_models("k"), Err(1));
        body(r#"{"data":[{"id":"gpt-4o"},{"id":"text-embedding-3-small"},{"id":"gpt-4o-mini"},{"id":"chatgpt-4o-latest"},{"id":"o1"},{"id":"o3-mini"},{"id":"omni-moderation-latest"},{"id":"gpt-4o"}]}"#, "200");
        assert_eq!(fetch_openai_models("k").unwrap(), vec!["gpt-4o", "gpt-4o-mini", "chatgpt-4o-latest", "o1", "o3-mini"]);
        body(r#"{"data":[]}"#, "200");
        assert_eq!(fetch_openai_models("k"), Err(1));
        body(r#"{"x":1}"#, "200");
        assert_eq!(fetch_openai_models("k"), Err(1));
        body(r#"{"data":[{"id":"whisper-1"}]}"#, "200");
        assert_eq!(fetch_openai_models("k"), Err(1));
        std::env::set_var("CODER_DYNAMIC_MODELS_OPENAI_FILTER", "^text-");
        body(r#"{"data":[{"id":"gpt-4o"},{"id":"text-embedding-3-small"}]}"#, "200");
        assert_eq!(fetch_openai_models("k").unwrap(), vec!["text-embedding-3-small"]);
        std::env::remove_var("CODER_DYNAMIC_MODELS_OPENAI_FILTER");
        std::env::remove_var("CODER_DYNAMIC_MODELS_CURL_BIN");
    }

    /// Sin curl falso: peticiones HTTP reales (reqwest) contra un servidor local vía
    /// ANTHROPIC_MODELS_URL / OPENAI_MODELS_URL / GEMINI_MODELS_URL, y las mismas
    /// funciones de bash contra el mismo servidor: método, ruta + query (paginación
    /// after_id / pageToken), cabeceras de auth y resultado idénticos.
    #[test]
    fn real_http_requests_match_bash() {
        use crate::agent::tools::util::testing::{bash, HttpServer};
        let _g = test_env_lock();
        let _td = setup();
        std::env::remove_var("CODER_DYNAMIC_MODELS_CURL_BIN");
        let srv = HttpServer::start(|r| {
            let b = match r.path.as_str() {
                "/a/models?limit=100" => r#"{"data":[{"id":"claude-a"}],"has_more":true,"last_id":"claude-a"}"#,
                "/a/models?limit=100&after_id=claude-a" => r#"{"data":[{"id":"claude-b"}],"has_more":false}"#,
                "/o/models" => r#"{"data":[{"id":"gpt-4o"},{"id":"whisper-1"},{"id":"o3-mini"}]}"#,
                "/g/models?pageSize=100" => r#"{"models":[{"name":"models/g1","supportedGenerationMethods":["generateContent"]}],"nextPageToken":"t1"}"#,
                "/g/models?pageSize=100&pageToken=t1" => r#"{"models":[{"name":"models/g2","supportedGenerationMethods":["generateContent"]}]}"#,
                _ => "{}",
            };
            (200, vec![("Content-Type".into(), "application/json".into())], b.as_bytes().to_vec())
        });
        std::env::set_var("ANTHROPIC_MODELS_URL", format!("{}/a/models", srv.url));
        std::env::set_var("OPENAI_MODELS_URL", format!("{}/o/models", srv.url));
        std::env::set_var("GEMINI_MODELS_URL", format!("{}/g/models", srv.url));
        assert_eq!(fetch_anthropic_models("sk-ant").unwrap(), vec!["claude-a", "claude-b"]);
        assert_eq!(fetch_openai_models("sk-oai").unwrap(), vec!["gpt-4o", "o3-mini"]);
        assert_eq!(fetch_gemini_models("g-key").unwrap(), vec!["g1", "g2"]);
        let n = srv.requests().len();
        assert_eq!(n, 5);
        let (out, err, rc) = bash(r#"source "$REPO/lib/agent/llm_dynamic_models.sh"
            _dynamic_fetch_anthropic_models sk-ant && _dynamic_fetch_openai_models sk-oai && _dynamic_fetch_gemini_models g-key"#);
        assert_eq!(rc, 0, "{err}");
        assert_eq!(out, "claude-a\nclaude-b\ngpt-4o\no3-mini\ng1\ng2\n");
        let reqs = srv.requests();
        assert_eq!(reqs.len(), 2 * n, "bash hace las mismas 5 peticiones");
        let keys = ["x-api-key", "anthropic-version", "authorization", "x-goog-api-key"];
        let view = |r: &crate::agent::tools::util::testing::Req| {
            (r.method.clone(), r.path.clone(), keys.iter().map(|k| r.header(k)).collect::<Vec<_>>())
        };
        for i in 0..n { assert_eq!(view(&reqs[i]), view(&reqs[n + i]), "petición {i}"); }
        assert_eq!(view(&reqs[0]).2, vec![Some("sk-ant".into()), Some("2023-06-01".into()), None, None]);
        assert_eq!(view(&reqs[2]).2, vec![None, None, Some("Bearer sk-oai".into()), None]);
        assert_eq!(view(&reqs[4]).2, vec![None, None, None, Some("g-key".into())]);
        for k in ["ANTHROPIC_MODELS_URL", "OPENAI_MODELS_URL", "GEMINI_MODELS_URL"] { std::env::remove_var(k); }
    }

    #[test]
    fn gemini() {
        let _g = test_env_lock();
        let _td = setup();
        assert_eq!(fetch_gemini_models(""), Err(2));
        body("{}", "401");
        assert_eq!(fetch_gemini_models("k"), Err(1));
        body(r#"{"models":[{"name":"models/gemini-1.5-pro","supportedGenerationMethods":["generateContent"]},{"name":"models/embedding-001","supportedGenerationMethods":["embedContent"]},{"name":"models/gemini-2.0-flash","supportedGenerationMethods":["countTokens","generateContent"]}]}"#, "200");
        assert_eq!(fetch_gemini_models("k").unwrap(), vec!["gemini-1.5-pro", "gemini-2.0-flash"]);
        body(r#"{"models":[{"name":"models/e","supportedGenerationMethods":["embedContent"]}]}"#, "200");
        assert_eq!(fetch_gemini_models("k"), Err(1));
        body(r#"{"x":[]}"#, "200");
        assert_eq!(fetch_gemini_models("k"), Err(1));
        pages(r#"{"models":[{"name":"models/a","supportedGenerationMethods":["generateContent"]}],"nextPageToken":"t1"}"#,
              r#"{"models":[{"name":"models/b","supportedGenerationMethods":["generateContent"]}]}"#);
        assert_eq!(fetch_gemini_models("k").unwrap(), vec!["a", "b"]);
        pages(r#"{"models":[],"nextPageToken":"s"}"#, r#"{"models":[],"nextPageToken":"s"}"#);
        assert_eq!(fetch_gemini_models("k"), Err(1));
        std::env::remove_var("CODER_DYNAMIC_MODELS_CURL_BIN");
    }
}
