//! Port de lib/core/deploy.sh — verificación post-deploy: salud de endpoints y
//! correlación con merges recientes del bot.
use crate::core::i18n::{is_es, t};
use crate::core::tickets::{self, alt, pad, read_p, tostring, truthy, NULL};
use crate::core::{config, metrics, ui};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// hf_deploy_targets
pub fn deploy_targets() -> Vec<Value> {
    match config::get(".deploy.targets") { Some(Value::Array(a)) => a, _ => vec![] }
}

/// hf_deploy_setup (interactivo)
pub fn deploy_setup() -> i32 {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Endpoints to watch after each deploy", "Endpoints a vigilar tras cada deploy"), ui::RESET);
    ui::dim(&t("One per line, format: name=url  ·  empty line to finish", "Uno por línea, formato: nombre=url  ·  línea vacía para terminar"));
    println!();
    let mut targets: Vec<Value> = Vec::new();
    while let Some(line) = read_p("  > ") {
        if line.is_empty() { break; }
        let (name, url) = match line.split_once('=') { Some((n, u)) => (n.to_string(), u.to_string()), None => (line.clone(), line.clone()) };
        if name == url { ui::err(&t("Format: name=url", "Formato: nombre=url")); continue; }
        ui::ok(&format!("{name} → {url}"));
        targets.push(json!({"name": name, "url": url}));
    }
    let n = targets.len();
    config::set_value(".deploy.targets", Value::Array(targets));
    ui::ok(&crate::tr!("{} endpoints configured", "{} endpoints configurados"; n));
    0
}

/// _hf_health_probe <url> [timeout]: ("<código> <segundos>s", sano). Sin seguir
/// redirecciones (como curl sin -L): 2xx y 3xx son sanos; sin respuesta = 000.
pub fn health_probe(url: &str, timeout: u64) -> (String, bool) {
    let c = reqwest::blocking::Client::builder().timeout(Duration::from_secs(timeout)).redirect(reqwest::redirect::Policy::none()).build();
    let t0 = Instant::now();
    let code = match c.ok().and_then(|c| c.get(url).send().ok()) {
        Some(r) => { let s = r.status().as_u16(); let _ = r.bytes(); format!("{s:03}") }
        None => "000".into(),
    };
    let secs = t0.elapsed().as_secs_f64();
    let healthy = code.starts_with('2') || code.starts_with('3');
    (format!("{code} {secs:.6}s"), healthy)
}

/// hf_deploy_check → nº de servicios degradados (rc de bash)
pub fn deploy_check() -> i32 {
    let targets = deploy_targets();
    if targets.is_empty() { ui::warn(&t("No endpoints configured (/deploy setup)", "Sin endpoints configurados (/deploy setup)")); return 0; }
    let mut unhealthy = 0;
    println!();
    println!("  {} {} {}", pad(&t("SERVICE", "SERVICIO"), 20), pad(&t("STATUS", "ESTADO"), 12), t("DETAIL", "DETALLE"));
    for tg in targets {
        let name = tostring(tg.get("name").unwrap_or(&NULL));
        let url = tostring(tg.get("url").unwrap_or(&NULL));
        // `"\(.name)\t\(.url)" | IFS=$'\t' read`: un nombre vacío corre los campos
        let (name, url) = if name.is_empty() { (url, String::new()) } else { (name, url) };
        if url.is_empty() { continue; }
        let (result, ok) = health_probe(&url, 10);
        if ok {
            println!("  {} {}{}{} {result}", pad(&name, 20), ui::GREEN, pad(&t("healthy", "sano"), 12), ui::RESET);
            metrics::metric("health_ok", "", &[("service", name.clone())]);
        } else {
            println!("  {} {}{}{} {result}", pad(&name, 20), ui::RED, pad(&t("DEGRADED", "DEGRADADO"), 12), ui::RESET);
            metrics::metric("health_fail", "", &[("service", name.clone()), ("detail", result.clone())]);
            unhealthy += 1;
        }
    }
    println!();
    unhealthy
}

/// hf_deploy_watch: check + correlación con merges del bot en las últimas 2 h.
pub fn deploy_watch() -> i32 {
    let unhealthy = deploy_check();
    if unhealthy == 0 { return 0; }
    let since = metrics::since_iso(0, 2);
    let recent: Vec<String> = metrics::slurp(&metrics::metrics_file()).unwrap_or_default().into_iter()
        .filter(|e| e.get("event") == Some(&json!("pr_merged")) && matches!(e.get("ts"), Some(Value::String(s)) if s.as_str() >= since.as_str()))
        .map(|e| {
            let repo = { let x = alt(&e, &["repo"]); if truthy(x) { tostring(x) } else { "?".into() } };
            format!("{} ({repo})", tostring(e.get("ticket").unwrap_or(&NULL)))
        }).collect();
    if !recent.is_empty() {
        ui::err(&crate::tr!("{} degraded service(s) after recent bot merges:", "{} servicio(s) degradado(s) tras merges recientes del bot:"; unhealthy));
        for r in &recent { println!("      {r}"); }
        ui::warn(&t("Prime suspect: revert those PRs if the degradation persists", "Primer sospechoso: revertir esos PRs si la degradación persiste"));
        let first = recent[0].split_whitespace().next().unwrap_or("").to_string();
        tickets::notify_ticket(&first, &crate::tr!("🚨 Production degraded after merging {}. Review and consider a revert.", "🚨 Producción degradada tras el merge de {}. Revisar y considerar revert."; first));
        metrics::metric("deploy_regression_suspected", &first, &[]);
    } else {
        ui::warn(&crate::tr!("{} degraded service(s), no bot merges in the last 2h — external cause", "{} servicio(s) degradado(s), sin merges del bot en las últimas 2h — causa externa"; unhealthy));
    }
    1
}

/// hf_deploy_cmd
pub fn cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("check") {
        "setup" => deploy_setup(),
        "check" => deploy_check() % 256,
        "watch" => deploy_watch(),
        _ => {
            println!();
            if is_es() {
                println!("  🚀 Deploy — verificar que lo mergeado no rompió producción");
                println!();
                println!("    /deploy setup   Configurar endpoints de salud");
                println!("    /deploy check   Comprobar ahora");
                println!("    /deploy watch   Comprobar y correlacionar con merges recientes");
            } else {
                println!("  🚀 Deploy — verify that merged code did not break production");
                println!();
                println!("    /deploy setup   Configure health endpoints");
                println!("    /deploy check   Check now");
                println!("    /deploy watch   Check and correlate with recent merges");
            }
            println!();
            0
        }
    }
}
