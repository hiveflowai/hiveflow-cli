//! Port de lib/core/metrics.sh — telemetría del harness (JSONL), informe,
//! reconciliación de PRs del bot, routing adaptativo, autonomía graduada y gate de CI.
use crate::core::i18n::t;
use crate::core::tickets::{self, alt, chomp, gh_in, has_cmd, pad, repos_catalog, take_chars, tostring, truthy, NULL};
use crate::core::{config, ui};
use serde_json::{Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// hf_metrics_file: HF_METRICS_FILE o <config>/metrics.jsonl
pub fn metrics_file() -> PathBuf {
    std::env::var("HF_METRICS_FILE").ok().filter(|s| !s.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| config::dir().join("metrics.jsonl"))
}

/// Objeto `{k: v}` con números sin comillas (`^-?[0-9]+$`) y el resto como string.
pub fn kv_object(kvs: &[(&str, String)], max_len: Option<usize>) -> Map<String, Value> {
    let re = regex::Regex::new(r"^-?[0-9]+$").unwrap();
    let mut m = Map::new();
    for (k, v) in kvs {
        if re.is_match(v) {
            // jq --argjson: un número JSON válido (sin ceros a la izquierda) o error
            match serde_json::from_str::<Value>(v) { Ok(n) => { m.insert((*k).into(), n); } Err(_) => {} }
        } else {
            let s = match max_len { Some(n) => take_chars(v, n), None => v.clone() };
            m.insert((*k).into(), Value::String(s));
        }
    }
    m
}

/// hf_metric <evento> <ticket> [k=v …]
pub fn metric(event: &str, ticket: &str, kvs: &[(&str, String)]) {
    let mut o = Map::new();
    o.insert("ts".into(), Value::String(tickets::date_iso()));
    o.insert("event".into(), Value::String(event.into()));
    o.insert("ticket".into(), Value::String(ticket.into()));
    for (k, v) in kv_object(kvs, None) { o.insert(k, v); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(metrics_file()) {
        let _ = writeln!(f, "{}", Value::Object(o));
    }
}

/// hf_timer_start
pub fn timer_start() -> i64 { chrono::Utc::now().timestamp() }
/// hf_timer_end <t0>
pub fn timer_end(t0: i64) -> i64 { chrono::Utc::now().timestamp() - t0 }

/// Eventos del JSONL (como `jq -c .` línea a línea: se detiene en la primera inválida).
pub fn read_events(f: &Path) -> Vec<Value> {
    let s = std::fs::read_to_string(f).unwrap_or_default();
    let mut v = Vec::new();
    for r in serde_json::Deserializer::from_str(&s).into_iter::<Value>() {
        match r { Ok(x) => v.push(x), Err(_) => break }
    }
    v
}

/// `jq -s` sobre el archivo: None si alguna línea es inválida.
pub fn slurp(f: &Path) -> Option<Vec<Value>> {
    let s = std::fs::read_to_string(f).ok()?;
    let mut v = Vec::new();
    for r in serde_json::Deserializer::from_str(&s).into_iter::<Value>() { v.push(r.ok()?); }
    Some(v)
}

fn ev_is(e: &Value, name: &str) -> bool { e.get("event") == Some(&Value::String(name.into())) }
fn count(evs: &[Value], name: &str) -> i64 { evs.iter().filter(|e| ev_is(e, name)).count() as i64 }

/// `date -v-Nd -Iseconds`
pub fn since_iso(days: i64, hours: i64) -> String {
    let d = chrono::Local::now() - chrono::Duration::days(days) - chrono::Duration::hours(hours);
    d.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// group_by + conteo + sort_by(-n) (estable): "    k: n"
fn grouped(vals: Vec<String>) -> Vec<(String, i64)> {
    let mut vals = vals;
    vals.sort();
    let mut g: Vec<(String, i64)> = Vec::new();
    for v in vals {
        match g.last_mut() { Some((k, n)) if *k == v => *n += 1, _ => g.push((v, 1)) }
    }
    g.sort_by_key(|(_, n)| -*n);
    g
}

/// hf_metrics_report [días]
pub fn metrics_report(days_arg: Option<&str>) -> i32 {
    let f = metrics_file();
    let days = days_arg.filter(|s| !s.is_empty()).unwrap_or("7").to_string();
    if !f.is_file() { ui::warn(&crate::tr!("No metrics yet ({})", "Aún no hay métricas ({})"; f.display())); return 0; }
    let since = days.parse::<i64>().map(|d| since_iso(d, 0)).unwrap_or_default();
    let events: Vec<Value> = read_events(&f).into_iter()
        .filter(|e| matches!(e.get("ts"), Some(Value::String(s)) if s.as_str() >= since.as_str())).collect();
    if events.is_empty() { ui::warn(&crate::tr!("No events in the last {} days", "Sin eventos en los últimos {} días"; days)); return 0; }

    println!();
    println!("  {}📊 {}{}", ui::BOLD, crate::tr!("Harness — last {} days", "Harness — últimos {} días"; days), ui::RESET);
    println!();
    let started = count(&events, "fix_started");
    let prs = count(&events, "pr_created");
    let merged = count(&events, "pr_merged");
    let rejected = count(&events, "pr_rejected");
    let blocked = count(&events, "blocked");
    let triaged = count(&events, "triaged_out");
    let failed = count(&events, "fix_failed");
    let row = |l: String, v: String| println!("  {} {}", pad(&l, 26), v);
    row(t("Tickets worked:", "Tickets abordados:"), started.to_string());
    row(t("  → filtered in triage:", "  → filtrados en triaje:"), triaged.to_string());
    row(t("  → blocked by guard:", "  → bloqueados por guard:"), blocked.to_string());
    row(t("  → failed:", "  → fallidos:"), failed.to_string());
    row(t("PRs created:", "PRs creados:"), prs.to_string());
    println!("  {} {}{}{}", pad(&t("  → merged:", "  → mergeados:"), 26), ui::GREEN, merged, ui::RESET);
    println!("  {} {}{}{}", pad(&t("  → rejected:", "  → rechazados:"), 26), ui::RED, rejected, ui::RESET);

    let decided = merged + rejected;
    if decided > 0 {
        println!();
        println!("  {}{} {}%{}  {}", ui::BOLD, pad(&t("Acceptance rate:", "Tasa de aceptación:"), 26), merged * 100 / decided, ui::RESET,
            crate::tr!("(of {} PRs already decided)", "(de {} PRs ya decididos)"; decided));
    }
    let no_test = count(&events, "no_repro_test");
    if prs > 0 {
        let with = prs - no_test;
        println!("  {} {}%  {}", pad(&t("With repro test:", "Con test de reproducción:"), 26), with * 100 / prs,
            crate::tr!("({} of {} PRs)", "({} de {} PRs)"; with, prs));
    }
    let durs: Vec<f64> = events.iter().filter(|e| ev_is(e, "pr_created"))
        .filter_map(|e| e.get("duration_s").filter(|x| truthy(x)).and_then(|x| x.as_f64())).collect();
    if !durs.is_empty() {
        let avg = (durs.iter().sum::<f64>() / durs.len() as f64).floor() as i64;
        println!("  {} {} min", pad(&t("Avg time to PR:", "Tiempo medio a PR:"), 26), avg / 60);
    }
    let by_repo = grouped(events.iter().filter(|e| ev_is(e, "fix_failed") || ev_is(e, "blocked"))
        .filter_map(|e| e.get("repo").filter(|x| truthy(x)).map(tostring)).collect());
    if !by_repo.is_empty() {
        println!();
        println!("  {}", t("Failures/blocks by repo:", "Fallos/bloqueos por repo:"));
        for (r, n) in by_repo { println!("    {r}: {n}"); }
    }
    let reasons = grouped(events.iter().filter(|e| ev_is(e, "blocked") || ev_is(e, "triaged_out"))
        .filter_map(|e| e.get("reason").filter(|x| truthy(x)).map(tostring)).collect());
    if !reasons.is_empty() {
        println!();
        println!("  {}", t("Filtering reasons:", "Motivos de filtrado:"));
        for (r, n) in reasons { println!("    {r}: {n}"); }
    }
    let nc = t("no comment", "sin comentario");
    let rej: Vec<String> = events.iter().filter(|e| ev_is(e, "pr_rejected")).map(|e| {
        let repo = { let x = alt(e, &["repo"]); if truthy(x) { tostring(x) } else { "?".into() } };
        let reason = { let x = alt(e, &["reason"]); if truthy(x) { tostring(x) } else { nc.clone() } };
        format!("    [{repo}] {}", take_chars(&reason, 90))
    }).collect();
    if !rej.is_empty() {
        println!();
        println!("  {}{}{} {}{}{}:", ui::BOLD, t("Why they were rejected", "Por qué se rechazaron"), ui::RESET, ui::DIM, t("(what to fix in prompts/routing)", "(qué corregir en prompts/routing)"), ui::RESET);
        for l in rej { println!("{l}"); }
    }
    let by_tool = acceptance_by(&events, |_| true);
    if !by_tool.is_empty() {
        println!();
        println!("  {}", t("Acceptance by CLI:", "Aceptación por CLI:"));
        let acc = t("accepted", "aceptados");
        for (tool, ok, n) in by_tool { println!("    {tool}: {ok}/{n} {acc}"); }
    }
    println!();
    ui::dim(&crate::tr!("raw detail: {}", "detalle crudo: {}"; f.display()));
    0
}

/// PRs creados agrupados por tool → (tool, aceptados, total).
fn acceptance_by(events: &[Value], keep: impl Fn(&Value) -> bool) -> Vec<(String, i64, i64)> {
    let merged: Vec<&Value> = events.iter().filter(|e| ev_is(e, "pr_merged")).map(|e| e.get("ticket").unwrap_or(&NULL)).collect();
    let mut created: Vec<(String, bool)> = events.iter().filter(|e| ev_is(e, "pr_created") && keep(e)).map(|e| {
        let tool = { let x = alt(e, &["tool"]); if truthy(x) { tostring(x) } else { "?".into() } };
        (tool, merged.contains(&e.get("ticket").unwrap_or(&NULL)))
    }).collect();
    created.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out: Vec<(String, i64, i64)> = Vec::new();
    for (tool, ok) in created {
        match out.last_mut() {
            Some((k, o, n)) if *k == tool => { *n += 1; if ok { *o += 1; } }
            _ => out.push((tool, ok as i64, 1)),
        }
    }
    out
}

/// `hiveflow tickets stats [días]`
pub fn report(args: &[String]) -> i32 { metrics_report(args.first().map(String::as_str)) }

/// _hf_outcome_seen <tid>
pub fn outcome_seen(tid: &str) -> bool {
    let f = metrics_file();
    if !f.is_file() { return false; }
    slurp(&f).map(|evs| evs.iter().any(|e| e.get("ticket") == Some(&Value::String(tid.into())) && (ev_is(e, "pr_merged") || ev_is(e, "pr_rejected")))).unwrap_or(false)
}

/// hf_metrics_reconcile: cierra el lazo de los PRs del bot (mergeados / rechazados).
pub fn metrics_reconcile() -> i32 {
    if !has_cmd("gh") { return 0; }
    for (name, path) in repos_catalog() {
        let (_, out) = gh_in(Path::new(&path), &["pr", "list", "--state", "closed", "--limit", "50", "--json", "headRefName,state,url",
            "--jq", ".[] | select(.headRefName | startswith(\"fix/HF-\")) | \"\\(.headRefName)\\t\\(.state)\\t\\(.url)\""]);
        for line in out.lines() {
            let mut it = line.split('\t');
            let branch = it.next().unwrap_or("");
            let st = it.next().unwrap_or("");
            if branch.is_empty() { continue; }
            let tid = branch.strip_prefix("fix/").unwrap_or(branch).to_string();
            if outcome_seen(&tid) { continue; }
            match st {
                "MERGED" => {
                    metric("pr_merged", &tid, &[("repo", name.clone())]);
                    tickets::notify_ticket(&tid, &crate::tr!("✅ The fix for ticket {} was merged into {}. Thanks for reporting it!", "✅ El fix del ticket {} se integró en {}. ¡Gracias por reportarlo!"; tid, name));
                    tickets::ticket_move(&tid, &tickets::col_shipped(), &tickets::no_extra);
                    println!("{}", crate::tr!("[reconcile] {} merged → '{}' + user notified", "[reconcile] {} mergeado → '{}' + usuario notificado"; tid, tickets::col_shipped()));
                }
                "CLOSED" => {
                    let (_, b) = gh_in(Path::new(&path), &["pr", "view", branch, "--json", "comments", "--jq", "[.comments[].body] | last // \"\""]);
                    // `| tr '\n' ' ' | cut -c1-300`
                    let body = chomp(&take_chars(&b.replace('\n', " "), 300));
                    let reason = if body.is_empty() { "sin_comentario".to_string() } else { body.clone() };
                    metric("pr_rejected", &tid, &[("repo", name.clone()), ("reason", reason)]);
                    let shown = if body.is_empty() { t("(no comment)", "（sin comentario）") } else { body };
                    println!("{}", crate::tr!("[reconcile] {} rejected — reason: {}", "[reconcile] {} rechazado — motivo: {}"; tid, shown));
                }
                _ => {}
            }
        }
    }
    0
}

/// `hiveflow tickets stats` (primera mitad)
pub fn reconcile(_args: &[String]) -> i32 { metrics_reconcile() }

fn decided_created(evs: &[Value]) -> Vec<(Value, bool)> {
    let merged: Vec<&Value> = evs.iter().filter(|e| ev_is(e, "pr_merged")).map(|e| e.get("ticket").unwrap_or(&NULL)).collect();
    let rejected: Vec<&Value> = evs.iter().filter(|e| ev_is(e, "pr_rejected")).map(|e| e.get("ticket").unwrap_or(&NULL)).collect();
    evs.iter().filter(|e| ev_is(e, "pr_created")).filter_map(|e| {
        let tk = e.get("ticket").unwrap_or(&NULL);
        let ok = merged.contains(&tk);
        if ok || rejected.contains(&tk) { Some((e.clone(), ok)) } else { None }
    }).collect()
}

/// Orden de jq para group_by: null < false < true < números < strings < …
fn jq_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    fn rank(v: &Value) -> u8 { match v { Value::Null => 0, Value::Bool(false) => 1, Value::Bool(true) => 2, Value::Number(_) => 3, Value::String(_) => 4, Value::Array(_) => 5, Value::Object(_) => 6 } }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64().partial_cmp(&y.as_f64()).unwrap_or(std::cmp::Ordering::Equal),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)).then_with(|| tostring(a).cmp(&tostring(b))),
    }
}

fn group_by_key(items: Vec<(Value, bool)>, key: &str) -> Vec<(Value, Vec<(Value, bool)>)> {
    let mut items = items;
    items.sort_by(|a, b| jq_cmp(a.0.get(key).unwrap_or(&NULL), b.0.get(key).unwrap_or(&NULL)));
    let mut out: Vec<(Value, Vec<(Value, bool)>)> = Vec::new();
    for it in items {
        let k = it.0.get(key).cloned().unwrap_or(Value::Null);
        match out.last_mut() { Some((kk, v)) if *kk == k => v.push(it), _ => out.push((k, vec![it])) }
    }
    out
}

fn min_samples() -> i64 { std::env::var("HF_ADAPTIVE_MIN_SAMPLES").ok().and_then(|s| s.parse().ok()).unwrap_or(4) }

/// hf_best_tool_for_repo <repo>: mejor CLI por tasa de aceptación (≥ min muestras, ≥ 60 %).
pub fn best_tool_for_repo(repo: &str) -> Option<String> {
    let f = metrics_file();
    if !f.is_file() { return None; }
    let evs = slurp(&f)?;
    let evs: Vec<Value> = evs.into_iter().filter(|e| !ev_is(e, "pr_created") || e.get("repo") == Some(&Value::String(repo.into()))).collect();
    let min = min_samples();
    let mut rows: Vec<(Value, i64, i64)> = group_by_key(decided_created(&evs), "tool").into_iter().map(|(k, v)| {
        let n = v.len() as i64;
        let ok = v.iter().filter(|x| x.1).count() as i64;
        (k, n, ok)
    }).filter(|(_, n, _)| *n >= min).collect();
    rows.sort_by(|a, b| { let ra = a.2 as f64 * 100.0 / a.1 as f64; let rb = b.2 as f64 * 100.0 / b.1 as f64; rb.partial_cmp(&ra).unwrap_or(std::cmp::Ordering::Equal) });
    let first = rows.first()?;
    if first.2 as f64 * 100.0 / first.1 as f64 >= 60.0 { return Some(tickets::rstr(&first.0)); }
    None
}

/// hf_adaptive_report
pub fn adaptive_report() -> i32 {
    let f = metrics_file();
    if !f.is_file() { ui::warn(&t("No metrics yet", "Sin métricas aún")); return 0; }
    let min = min_samples();
    println!();
    println!("  {}🧭 {}{} {}{}{}", ui::BOLD, t("Learned routing", "Routing aprendido"), ui::RESET, ui::DIM,
        crate::tr!("(min. {} decided PRs)", "(mín. {} PRs decididos)"; min), ui::RESET);
    println!();
    let acc = t("accepted", "aceptados");
    let insuf = t("  (not enough samples)", "  (muestras insuficientes)");
    let mut lines = Vec::new();
    if let Some(evs) = slurp(&f) {
        for (repo, items) in group_by_key(decided_created(&evs), "repo") {
            for (tool, v) in group_by_key(items, "tool") {
                let n = v.len() as i64;
                let ok = v.iter().filter(|x| x.1).count() as i64;
                lines.push(format!("    {}: {} → {}/{} {}{}", tostring(&repo), tostring(&tool), ok, n, acc, if n >= min { "" } else { insuf.as_str() }));
            }
        }
    }
    if lines.is_empty() { println!("    {}", t("(no decided PRs yet)", "(aún sin PRs decididos)")); } else { for l in lines { println!("{l}"); } }
    println!();
    0
}

/// _hf_change_class <wt> <base> → docs | deps | code
pub fn change_class(wt: &Path, base: &str) -> String {
    let files = tickets::changed_files(wt, base);
    if files.is_empty() { return "code".into(); }
    let deps = ["package.json", "package-lock.json", "yarn.lock", "pnpm-lock.yaml"];
    let all_docs = files.iter().all(|f| f.ends_with(".md") || f.ends_with(".mdx") || f.ends_with(".txt") || f.ends_with(".rst") || f.starts_with("docs/"));
    let all_deps = files.iter().all(|f| deps.contains(&f.as_str()) || deps.iter().any(|d| f.ends_with(&format!("/{d}"))));
    if all_docs { "docs".into() } else if all_deps { "deps".into() } else { "code".into() }
}

/// _hf_class_acceptance <clase>: 0-100, -1 si hay < 5 decididos
pub fn class_acceptance(class: &str) -> i64 {
    let f = metrics_file();
    let Some(evs) = (if f.is_file() { slurp(&f) } else { None }) else { return -1 };
    let cc = |e: &Value| e.get("change_class") == Some(&Value::String(class.into()));
    let merged = evs.iter().filter(|e| ev_is(e, "pr_merged") && cc(e)).count() as i64;
    let rejected = evs.iter().filter(|e| ev_is(e, "pr_rejected") && cc(e)).count() as i64;
    let total = merged + rejected;
    if total < 5 { return -1; }
    merged * 100 / total
}

/// hf_automerge_eligible <wt> <base> → (sí/no, motivo)
pub fn automerge_eligible(wt: &Path, base: &str) -> (bool, String) {
    let class = change_class(wt, base);
    if class == "code" { return (false, t("code change (never automatic)", "cambio de código (nunca automático)")); }
    if config::get_str(&format!(".tickets.automerge.{class}")) != "true" {
        return (false, crate::tr!("automerge disabled for class '{}'", "automerge desactivado para clase '{}'"; class));
    }
    let acc = class_acceptance(&class);
    if acc < 0 { return (false, crate::tr!("class '{}' lacks history (<5 decided PRs)", "clase '{}' sin historial suficiente (<5 PRs decididos)"; class)); }
    let min = std::env::var("HF_AUTOMERGE_MIN_ACCEPTANCE").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "90".into());
    if acc < min.parse::<i64>().unwrap_or(90) {
        return (false, crate::tr!("'{}' acceptance is {}% (<{}%)", "aceptación de '{}' es {}% (<{}%)"; class, acc, min));
    }
    (true, crate::tr!("{} (historical acceptance {}%)", "{} (aceptación histórica {}%)"; class, acc))
}

/// hf_ci_gate <wt> <rama> [timeout]: 0 verde · 1 rojo · 2 pendiente · 3 sin checks
pub fn ci_gate(wt: &Path, branch: &str, timeout_s: i64) -> i32 {
    if !has_cmd("gh") { return 3; }
    let env_i = |k: &str, d: i64| std::env::var(k).ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or(d);
    let interval = env_i("HF_CI_POLL_INTERVAL", 30);
    let grace = env_i("HF_CI_NO_CHECKS_GRACE", 120);
    let mut waited = 0;
    loop {
        let out = chomp(&gh_in(wt, &["pr", "checks", branch, "--json", "bucket", "--jq", ".[].bucket"]).1);
        if out.is_empty() {
            if waited >= grace { return 3; }
        } else if out.lines().any(|l| l == "fail") {
            return 1;
        } else if !out.lines().any(|l| l == "pending") {
            return 0;
        }
        waited += interval;
        if waited >= timeout_s { return 2; }
        std::thread::sleep(std::time::Duration::from_secs(interval.max(0) as u64));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kv_numbers() {
        let m = kv_object(&[("a", "12".into()), ("b", "x".into()), ("c", "-3".into()), ("d", "007".into())], None);
        assert_eq!(Value::Object(m), serde_json::json!({"a": 12, "b": "x", "c": -3}));
    }
    #[test]
    fn grouping() {
        let g = grouped(vec!["b".into(), "a".into(), "b".into(), "c".into(), "a".into()]);
        assert_eq!(g, vec![("a".to_string(), 2), ("b".to_string(), 2), ("c".to_string(), 1)]);
    }
}
