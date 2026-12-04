//! Port de lib/core/prompts.sh — prompt-pack dinámico.
//!   prompts_sync(force)        → cachea <config>/prompts.json (GET /api/cli/prompts, 1 h)
//!   prompt(key, vars)          → plantilla renderizada (None si no hay pack/clave: fallback)
use crate::core::{auth, config, tools};
use serde_json::Value;
use std::time::{Duration, SystemTime};

fn pack_file() -> std::path::PathBuf { config::dir().join("prompts.json") }

/// hf_prompts_sync [--force]. true si el pack quedó al día.
pub fn prompts_sync(force: bool) -> bool {
    let f = pack_file();
    if !force {
        let fresh = std::fs::metadata(&f).and_then(|m| m.modified()).ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .map(|d| d < Duration::from_secs(3600)).unwrap_or(false);
        if fresh { return true; }
    }
    let tok = auth::token();
    if tok.is_empty() { return false; }
    // bash: ${HIVEFLOW_API_URL:-https://api.hiveflow.ai} (solo el entorno, no `.api.url`)
    let api = std::env::var("HIVEFLOW_API_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "https://api.hiveflow.ai".into());
    let url = format!("{}/api/cli/prompts", api.trim_end_matches('/'));
    let resp = crate::core::api::client(10).get(&url).header("Authorization", format!("Bearer {tok}")).send().and_then(|r| r.text());
    let Ok(body) = resp else { return false };
    let ok = serde_json::from_str::<Value>(&body).ok().map(|v| v.get("prompts").map(|p| p.is_object()).unwrap_or(false)).unwrap_or(false);
    if !ok { return false; }
    // tmp + rename (como el mktemp + mv de bash): un hilo cortado al salir no deja el pack a medias
    let tmp = f.with_extension(format!("json.tmp{}", std::process::id()));
    if std::fs::write(&tmp, body).is_err() { return false; }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &f).is_ok()
}

/// Render puro: reemplazo literal de cada `{{NAME}}`.
pub fn render(tpl: &str, vars: &[(&str, String)]) -> String {
    let mut s = tpl.to_string();
    for (name, val) in vars {
        s = tools::str_replace(&s, &format!("{{{{{name}}}}}"), val);
    }
    s
}

/// hf_prompt <key> VAR=valor …: None si no hay pack o falta la clave (el
/// llamador usa su fallback). Sincroniza en segundo plano para la próxima vez.
pub fn prompt(key: &str, vars: &[(&str, String)]) -> Option<String> {
    std::thread::spawn(|| { let _ = prompts_sync(false); });
    let raw = std::fs::read_to_string(pack_file()).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let tpl = v.get("prompts").and_then(|p| p.get(key)).cloned().unwrap_or(Value::Null);
    let tpl = crate::core::tickets::rstr_empty(&tpl);
    // `$(jq -r …)` quita los saltos finales
    let tpl = tpl.trim_end_matches('\n').to_string();
    if tpl.is_empty() { return None; }
    Some(render(&tpl, vars).trim_end_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn render_literal() {
        let url = "https://b/x.png?a=1&b=2";
        assert_eq!(render("Archivo: {{url}} | otra vez {{url}} | {{n}}", &[("url", url.into()), ("n", "a\\b&c".into())]),
            format!("Archivo: {url} | otra vez {url} | a\\b&c"));
    }

    /// GET {api}/api/cli/prompts con Bearer: la misma petición que hf_prompts_sync
    /// (bash corre contra el mismo servidor local) y el mismo pack cacheado.
    #[cfg(unix)]
    #[test]
    fn sync_request_matches_bash() {
        use crate::agent::tools::util::testing::*;
        let sb = Sandbox::new();
        let pack = r#"{"prompts":{"saludo":"hola {{X}}"}}"#;
        let srv = HttpServer::start(move |r| {
            let b = if r.path == "/api/cli/prompts" { pack.as_bytes().to_vec() } else { b"{}".to_vec() };
            (200, vec![("Content-Type".into(), "application/json".into())], b)
        });
        auth::set_api_url(&srv.url);
        config::init();
        auth::save_token("hf_prompts_tok");
        assert!(prompts_sync(true));
        assert!(prompts_sync(false), "fresco (< 1 h): no vuelve a pedir");
        let f = format!("{}/hf/prompts.json", sb.root());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), pack);
        std::fs::remove_file(&f).unwrap();
        let (_, err, rc) = bash(r#"for m in i18n ui config auth prompts; do source "$REPO/lib/core/$m.sh"; done; hf_prompts_sync --force"#);
        assert_eq!(rc, 0, "{err}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), pack, "bash cachea el mismo pack");
        let reqs = srv.requests();
        assert_eq!(reqs.len(), 2, "1 de Rust (la 2ª llamada usa la caché) + 1 de bash");
        for r in &reqs {
            assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", "/api/cli/prompts"));
            assert_eq!(r.header("authorization").as_deref(), Some("Bearer hf_prompts_tok"));
            assert!(r.body.is_empty());
        }
    }
}
