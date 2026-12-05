//! Port de lib/agent/tools/web_fetch.sh: GET http(s) con permiso obligatorio,
//! hard-deny de esquemas no http(s) y del servicio de metadata
//! (169.254.169.254), render HTML → texto y truncado a max_bytes.
//!
//! El GET es nativo (en bash era curl: `--max-time --max-redirs --location
//! --user-agent`, sin compresión); los errores se reportan con el mismo código
//! de salida que habría dado curl (6 DNS, 7 conexión, 28 timeout, 47 redirects…).
//! Los renderers externos (pandoc, lynx, w3m) se usan si están en PATH, igual
//! que en bash; si no, el fallback nativo `fallback-strip` es un port exacto del
//! pipeline awk/sed.
use super::util::*;
use super::{register as reg, ToolOutput};
use crate::agent::permissions;
use serde_json::Value;
use std::sync::Arc;

pub fn definition() -> Value { serde_json::from_str(include_str!("defs/web_fetch.json")).unwrap() }

/// `_web_fetch_url_scheme_ok`: `^https?://[^[:space:]]+$`
pub fn scheme_ok(url: &str) -> bool {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"));
    match rest { Some(r) => !r.is_empty() && !r.chars().any(|c| c.is_whitespace()), None => false }
}

/// `_web_fetch_url_blocks_metadata`
pub fn blocks_metadata(url: &str) -> bool { url.to_lowercase().contains("://169.254.169.254") }

pub struct Fetched { pub status: String, pub content_type: String, pub final_url: String, pub body: Vec<u8> }

/// `_web_fetch_curl`: Err(rc de curl).
pub fn fetch(url: &str, timeout: u64, max_redirects: usize, user_agent: &str) -> Result<Fetched, i32> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout))
        .redirect(reqwest::redirect::Policy::limited(max_redirects))
        .user_agent(user_agent)
        .no_gzip()
        .build()
        .map_err(|_| 2)?;
    let resp = client.get(url).header("Accept", "*/*").send().map_err(|e| curl_rc(&e))?;
    let status = format!("{:03}", resp.status().as_u16());
    let content_type = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let final_url = resp.url().to_string();
    let body = resp.bytes().map_err(|e| curl_rc(&e))?.to_vec();
    Ok(Fetched { status, content_type, final_url, body })
}

fn curl_rc(e: &reqwest::Error) -> i32 {
    if e.is_timeout() { return 28; }
    if e.is_redirect() { return 47; }
    if e.is_builder() { return 3; }
    let mut chain = String::new();
    let mut s: Option<&dyn std::error::Error> = Some(e);
    while let Some(x) = s { chain.push_str(&x.to_string().to_lowercase()); chain.push(' '); s = x.source(); }
    if e.is_connect() {
        if chain.contains("dns") || chain.contains("lookup") || chain.contains("resolve") { return 6; }
        if chain.contains("certificate") || chain.contains("tls") || chain.contains("ssl") { return 60; }
        return 7;
    }
    if chain.contains("timed out") { return 28; }
    56
}

/// Corre un renderer externo (rc 0 → Some(stdout sin saltos finales)).
fn external(cmd: &str, args: &[&str], stdin_file: Option<&str>) -> Option<String> {
    if !in_path(cmd) { return None; }
    let mut c = crate::core::shell::cmd(cmd); // Windows: resuelve .cmd/.exe
    c.args(args).stderr(std::process::Stdio::null());
    if let Some(f) = stdin_file { c.stdin(std::fs::File::open(f).ok()?); } else { c.stdin(std::process::Stdio::null()); }
    let o = c.output().ok()?;
    if !o.status.success() { return None; }
    Some(strip_trailing_newlines(&String::from_utf8_lossy(&o.stdout)))
}

fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() { return None; }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

/// Fallback nativo (`fallback-strip`): port exacto del pipeline awk + sed + awk.
pub fn fallback_strip(html: &[u8]) -> String {
    let comment = regex::bytes::Regex::new(r"<!--[^>]*-->").unwrap();
    let tag = regex::bytes::Regex::new(r"<[^>]+>").unwrap();
    let mut lines: Vec<Vec<u8>> = Vec::new();
    let mut in_skip = false;
    let mut src: &[u8] = html;
    if src.last() == Some(&b'\n') { src = &src[..src.len() - 1]; }
    if !html.is_empty() {
        for raw in src.split(|b| *b == b'\n') {
            let mut line = raw.to_vec();
            loop {
                if in_skip {
                    if let Some(i) = find_ci(&line, b"</script>") { line = line[i + 9..].to_vec(); in_skip = false; continue; }
                    if let Some(i) = find_ci(&line, b"</style>") { line = line[i + 8..].to_vec(); in_skip = false; continue; }
                    line.clear();
                    break;
                }
                let s = find_ci(&line, b"<script");
                let t = find_ci(&line, b"<style");
                let (pick, script) = match (s, t) {
                    (Some(a), Some(b)) if a < b => (a, true),
                    (Some(a), None) => (a, true),
                    (_, Some(b)) => (b, false),
                    (None, None) => break,
                };
                let before = line[..pick].to_vec();
                let rest = &line[pick..];
                let Some(gt) = rest.iter().position(|b| *b == b'>') else { line = before; in_skip = true; break };
                let rest = rest[gt + 1..].to_vec();
                let close: &[u8] = if script { b"</script>" } else { b"</style>" };
                match find_ci(&rest, close) {
                    Some(ci) => { let mut l = before; l.extend_from_slice(&rest[ci + close.len()..]); line = l; }
                    None => { line = before; in_skip = true; }
                }
            }
            let l = comment.replace_all(&line, &b""[..]).into_owned();
            let l = tag.replace_all(&l, &b""[..]).into_owned();
            lines.push(l);
        }
    }
    // sed: entidades + quitar espacios finales; awk: colapsar líneas en blanco.
    let mut out = String::new();
    let mut blank = false;
    for l in lines {
        let s = String::from_utf8_lossy(&l)
            .replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
            .replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&");
        let s = s.trim_end_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b').to_string();
        if s.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b').is_empty() {
            if !blank { out.push('\n'); }
            blank = true;
            continue;
        }
        out.push_str(&s);
        out.push('\n');
        blank = false;
    }
    strip_trailing_newlines(&out)
}

/// `_web_fetch_render_html` → (renderer, texto).
pub fn render_html(file: &str, body: &[u8], format: &str) -> (String, String) {
    if format == "markdown" {
        if let Some(r) = external("pandoc", &["-f", "html", "-t", "markdown_strict", "--wrap=none", file], None) {
            return ("pandoc-markdown".into(), r);
        }
    }
    if let Some(r) = external("lynx", &["-dump", "-nolist", "-nonumbers", "-width=120", "-stdin"], Some(file)) { return ("lynx".into(), r); }
    if let Some(r) = external("w3m", &["-dump", "-T", "text/html", "-cols", "120", file], None) { return ("w3m".into(), r); }
    if let Some(r) = external("pandoc", &["-f", "html", "-t", "plain", "--wrap=none", file], None) { return ("pandoc-plain".into(), r); }
    ("fallback-strip".into(), fallback_strip(body))
}

pub fn handler(input: &Value) -> ToolOutput {
    let Some(url) = jq_re(input, "url") else { return ToolOutput::err(2, "web_fetch: missing required field 'url'") };
    if url.is_empty() { return ToolOutput::err(2, "web_fetch: field 'url' must be a non-empty string"); }
    let format = jq_default(input, "format", "text");
    if !matches!(format.as_str(), "text" | "markdown" | "raw") {
        return ToolOutput::err(2, format!("web_fetch: 'format' must be one of text|markdown|raw (got: {format})"));
    }
    let dmax = std::env::var("CODER_WEB_FETCH_DEFAULT_MAX_BYTES").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "204800".into());
    if !is_pos_int(&dmax) { return ToolOutput::err(1, format!("web_fetch: CODER_WEB_FETCH_DEFAULT_MAX_BYTES must be a positive integer (got: {dmax})")); }
    let max_bytes = jq_default(input, "max_bytes", &dmax);
    if !is_pos_int(&max_bytes) { return ToolOutput::err(2, format!("web_fetch: 'max_bytes' must be a positive integer (got: {max_bytes})")); }
    if !(1024..=2097152).contains(&num(&max_bytes)) { return ToolOutput::err(2, format!("web_fetch: 'max_bytes' out of range [1024, 2097152] (got: {max_bytes})")); }
    let timeout = jq_default(input, "timeout_seconds", "30");
    if !is_pos_int(&timeout) { return ToolOutput::err(2, format!("web_fetch: 'timeout_seconds' must be a positive integer (got: {timeout})")); }
    if !(1..=300).contains(&num(&timeout)) { return ToolOutput::err(2, format!("web_fetch: 'timeout_seconds' out of range [1, 300] (got: {timeout})")); }

    if !scheme_ok(&url) { return ToolOutput::err(1, format!("web_fetch: only http:// and https:// URLs are allowed (got: {url})")); }
    if blocks_metadata(&url) { return ToolOutput::err(1, format!("web_fetch: refusing to fetch cloud metadata endpoint (169.254.169.254): {url}")); }

    let mut err = String::new();
    if !permissions::confirm_to("web_fetch", &url, permissions::coder_yes(), &mut err) {
        err.push_str("web_fetch: permission denied\n");
        return ToolOutput { stdout: String::new(), rc: 1, stderr: err };
    }
    let fail = |m: String| { let mut e = err.clone(); e.push_str(&m); e.push('\n'); ToolOutput { stdout: String::new(), rc: 1, stderr: e } };

    let ua = std::env::var("CODER_WEB_FETCH_USER_AGENT").ok().filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("asis-coder/{}", std::env::var("VERSION").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "dev".into())));
    let maxr = std::env::var("CODER_WEB_FETCH_MAX_REDIRECTS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "5".into());
    if !is_uint(&maxr) { return fail(format!("web_fetch: CODER_WEB_FETCH_MAX_REDIRECTS must be a non-negative integer (got: {maxr})")); }

    let f = match fetch(&url, num(&timeout) as u64, num(&maxr).min(10_000) as usize, &ua) {
        Ok(f) => f,
        Err(rc) => return fail(format!("web_fetch: curl failed with exit {rc} for {url}")),
    };
    let content_type = if f.content_type.is_empty() { "(unknown)".to_string() } else { f.content_type.clone() };
    let final_url = if f.final_url.is_empty() { url.clone() } else { f.final_url.clone() };

    let (renderer, body): (String, Vec<u8>) = if format == "raw" {
        ("raw".into(), f.body.clone())
    } else if content_type.contains("text/html") || content_type.contains("application/xhtml") {
        let tmp = tempfile::NamedTempFile::new().ok();
        let path = tmp.as_ref().map(|t| { let _ = std::fs::write(t.path(), &f.body); path_str(t.path()) }).unwrap_or_default();
        let (r, b) = render_html(&path, &f.body, &format);
        (r, b.into_bytes())
    } else {
        ("passthrough".into(), f.body.clone())
    };
    // rendered_body=$(…) quita saltos finales, igual que tras el truncado.
    let mut body = body;
    while body.last() == Some(&b'\n') { body.pop(); }
    let mut body = truncate_bytes(body, num(&max_bytes) as usize);
    while body.last() == Some(&b'\n') { body.pop(); }

    let mut out = format!("web_fetch: status={} bytes={} content_type={content_type} final_url={final_url} renderer={renderer}\n--- body ---\n", f.status, body.len());
    if body.is_empty() { out.push_str("(empty)\n"); } else { out.push_str(&String::from_utf8_lossy(&body)); out.push('\n'); }
    ToolOutput { stdout: out, rc: 0, stderr: err }
}

pub fn register() { reg("web_fetch", definition(), Arc::new(handler)); }

#[cfg(all(test, unix))]
#[path = "tests/web_fetch.rs"]
mod tests;
