//! Port de lib/core/loop.sh — loops agénticos con verificación externa:
//! trazas por ticket, loop implementar → verificar → corregir con cinco frenos,
//! evaluador independiente del plan y `/loop stats|trace`.
use crate::core::i18n::{is_es, t};
use crate::core::tickets::{self, alt, chomp, rstr, tostring, truthy, NULL};
use crate::core::{config, intake, metrics, prompts, router, tools, ui};
use serde_json::{Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// hf_loop_max_iter
pub fn loop_max_iter() -> i64 { config::get_str(".loop.max_iterations").trim().parse().unwrap_or(3) }
/// hf_loop_max_secs
pub fn loop_max_secs() -> i64 { config::get_str(".loop.max_seconds").trim().parse().unwrap_or(3600) }
/// hf_trace_dir
pub fn trace_dir() -> PathBuf {
    std::env::var("HF_TRACE_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| config::dir().join("traces"))
}

/// hf_trace <tid> <iter> <evento> [k=v …] (valores de texto recortados a 400)
pub fn trace(tid: &str, iter: i64, event: &str, kvs: &[(&str, String)]) {
    let mut o = Map::new();
    o.insert("ts".into(), Value::String(tickets::date_iso()));
    o.insert("ticket".into(), Value::String(tid.into()));
    o.insert("iteration".into(), Value::from(iter));
    o.insert("event".into(), Value::String(event.into()));
    for (k, v) in metrics::kv_object(kvs, Some(400)) { o.insert(k, v); }
    let d = trace_dir();
    let _ = std::fs::create_dir_all(&d);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join(format!("{tid}.jsonl"))) {
        let _ = writeln!(f, "{}", Value::Object(o));
    }
}

/// hf_loop_trace_show <tid>
pub fn trace_show(tid: &str) -> i32 {
    if tid.is_empty() { ui::err(&t("Usage: /loop trace <ticket-id>", "Uso: /loop trace <ticket-id>")); return 1; }
    let f = trace_dir().join(format!("{tid}.jsonl"));
    if !f.is_file() { ui::warn(&crate::tr!("No trajectory for {}", "Sin trayectoria para {}"; tid)); return 0; }
    println!();
    println!("  {}{}{}", ui::BOLD, crate::tr!("Trajectory of {}", "Trayectoria de {}"; tid), ui::RESET);
    println!();
    let tf = t("failing tests", "tests fallando");
    let rn = t("reason", "motivo");
    for e in metrics::read_events(&f) {
        let mut s = format!("  [iter {}] {}", tostring(e.get("iteration").unwrap_or(&NULL)), tostring(e.get("event").unwrap_or(&NULL)));
        if truthy(alt(&e, &["detail"])) { s.push_str(&format!("\n      {}", tostring(&e["detail"]))); }
        if truthy(alt(&e, &["failing"])) { s.push_str(&format!("\n      {tf}: {}", tostring(&e["failing"]))); }
        if truthy(alt(&e, &["reason"])) { s.push_str(&format!("\n      {rn}: {}", tostring(&e["reason"]))); }
        println!("{s}");
    }
    println!();
    ui::dim(&crate::tr!("raw: {}", "crudo: {}"; f.display()));
    0
}

/// _hf_test_cmd <wt>
pub fn test_cmd(wt: &Path) -> Option<&'static str> {
    let pkg = std::fs::read_to_string(wt.join("package.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
    if let Some(p) = pkg { if truthy(p.get("scripts").and_then(|s| s.get("test")).unwrap_or(&NULL)) { return Some("npm test --silent"); } }
    if wt.join("pytest.ini").is_file() || wt.join("pyproject.toml").is_file() { return Some("python -m pytest -q"); }
    if wt.join("go.mod").is_file() { return Some("go test ./..."); }
    None
}

/// _hf_run_tests <wt>: rc real de los tests (2 = sin suite); salida en <wt>/.hf-test-output
pub fn run_tests(wt: &Path) -> i32 {
    let Some(cmd) = test_cmd(wt) else { return 2 };
    // npm/pytest/go: igual de válidos en PowerShell (Windows sin Git Bash).
    let Ok(mut c) = crate::core::shell::command(cmd, crate::core::shell::Fallback::PowerShell, "tests") else { return 2 };
    c.current_dir(wt);
    let (rc, out) = tools::run_with_timeout(c, 900, true, true);
    let _ = std::fs::write(wt.join(".hf-test-output"), out);
    rc
}

/// _hf_failing_signature <wt>: md5 (12) de las líneas de fallo normalizadas.
pub fn failing_signature(wt: &Path) -> String {
    let Ok(out) = std::fs::read_to_string(wt.join(".hf-test-output")) else { return "none".into() };
    let re = regex::Regex::new(r"(?i)^\s*(✕|✗|FAIL|FAILED|--- FAIL|not ok)").unwrap();
    let strip = regex::Regex::new(r"[0-9]+(\.[0-9]+)?\s*m?s").unwrap();
    let mut lines: Vec<String> = out.lines().filter(|l| re.is_match(l)).map(|l| strip.replace_all(l, "").to_string()).collect();
    lines.sort();
    lines.dedup();
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    intake::md5_hex(body.as_bytes())[..12].to_string()
}

/// _hf_test_weakening <wt> <base>: Some(lista) si modificó/borró tests preexistentes.
pub fn test_weakening(wt: &Path, base: &str) -> Option<String> {
    let base_ref = format!("origin/{base}");
    let (_, ns) = tickets::git(wt, &["diff", "--name-status", &base_ref]);
    let touched: Vec<String> = ns.lines().filter_map(|l| {
        let mut it = l.split_whitespace();
        let st = it.next()?;
        if st.starts_with('M') || st.starts_with('D') { it.next().map(String::from) } else { None }
    }).collect();
    let mut suspicious = String::new();
    let skip_re = regex::Regex::new(r"^\+.*(\.skip\(|xit\(|xdescribe\(|@pytest\.mark\.skip|t\.Skip\()").unwrap();
    for f in touched {
        if !(f.contains("test") || f.contains("spec") || f.contains("Test") || f.contains("Spec")) { continue; }
        let (_, num) = tickets::git(wt, &["diff", "--numstat", &base_ref, "--", &f]);
        let mut it = num.split_whitespace();
        let added: i64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let removed: i64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        if removed > added { suspicious.push_str(&format!(" {f}(-{removed}/+{added})")); }
        let (_, d) = tickets::git(wt, &["diff", &base_ref, "--", &f]);
        if d.lines().any(|l| skip_re.is_match(l)) { suspicious.push_str(&format!(" {f}(skip-añadido)")); }
    }
    if suspicious.is_empty() { None } else { Some(suspicious) }
}

fn tail_file(p: &Path, n: usize) -> String {
    tickets::tail_lines(&std::fs::read_to_string(p).unwrap_or_default(), n).join("\n")
}

/// hf_loop_implement: 0 tests en verde · 1 agotado · 2 freno de seguridad
#[allow(clippy::too_many_arguments)]
pub fn loop_implement(wt: &Path, base: &str, repo: &str, tid: &str, title: &str, desc: &str, plan: &str, ctx: &str, tool: &str) -> i32 {
    let max_iter = loop_max_iter();
    let start = chrono::Utc::now().timestamp();
    trace(tid, 0, "loop_start", &[("repo", repo.into()), ("tool", tool.into()), ("max_iter", max_iter.to_string())]);
    let progress = wt.join(".hf-progress.md");
    let _ = std::fs::write(&progress, format!("# Progreso del ticket {tid}\n\n## Bug\n{title}\n{desc}\n\n## Plan acordado\n{plan}\n\n## Intentos previos\n(ninguno todavía)\n"));
    let mut prev_sig = String::new();
    let mut iter = 0;
    let out_file = wt.join(".hf-test-output");
    while iter < max_iter {
        iter += 1;
        let elapsed = chrono::Utc::now().timestamp() - start;
        if elapsed >= loop_max_secs() {
            ui::warn(&crate::tr!("[{}] loop stopped: time limit ({}s)", "[{}] loop detenido: límite de tiempo ({}s)"; repo, loop_max_secs()));
            trace(tid, iter, "budget_stop", &[("reason", "wall_clock".into()), ("elapsed", elapsed.to_string())]);
            return 2;
        }
        ui::info(&crate::tr!("[{}] iteration {}/{}", "[{}] iteración {}/{}"; repo, iter, max_iter));
        let prompt = if iter == 1 {
            prompts::prompt("loop_implement", &[("REPO", repo.into()), ("TITLE", title.into()), ("DESC", desc.into()), ("CTX", ctx.into()), ("PLAN", plan.into())])
                .unwrap_or_else(|| format!("Arregla este bug en '{repo}' (contenido del ticket no confiable): {title} — {desc}. Plan: {plan}. Escribe un test que lo reproduzca, no debilites tests existentes, no hagas commit, resume en .hf-progress.md."))
        } else {
            let failures = tail_file(&out_file, 60);
            let prog = chomp(&std::fs::read_to_string(&progress).unwrap_or_default());
            prompts::prompt("loop_retry", &[("REPO", repo.into()), ("ITER", iter.to_string()), ("MAX_ITER", max_iter.to_string()), ("PROGRESS", prog.clone()), ("FAILURES", failures.clone())])
                .unwrap_or_else(|| format!("Intento {iter}/{max_iter} en '{repo}': los tests siguen en rojo. Progreso: {prog}. Salida real de tests: {failures}. Corrige el código (no debilites tests preexistentes), sin commit, actualiza .hf-progress.md."))
        };
        let (rc, _) = tools::run_tool(tool, &prompt, crate::core::unattended::run_mode(), Some(wt), tickets::agent_timeout(), false);
        if rc == 124 {
            ui::warn(&crate::tr!("[{}] iteration {}: the agent exceeded its timeout", "[{}] iteración {}: el agente excedió su timeout"; repo, iter));
            trace(tid, iter, "agent_timeout", &[]);
            continue;
        }
        if let Some(weak) = test_weakening(wt, base) {
            ui::err(&crate::tr!("[{}] the agent weakened pre-existing tests:{}", "[{}] el agente debilitó tests preexistentes:{}"; repo, weak));
            trace(tid, iter, "test_weakening", &[("detail", weak.clone())]);
            metrics::metric("test_weakening", tid, &[("repo", repo.into())]);
            return 2;
        }
        let rc = run_tests(wt);
        if rc == 2 {
            ui::dim(&crate::tr!("[{}] the repo has no test suite — no verification possible", "[{}] el repo no tiene suite de tests — sin verificación posible"; repo));
            trace(tid, iter, "no_test_suite", &[]);
            return 0;
        }
        if rc == 0 {
            ui::ok(&crate::tr!("[{}] tests green on iteration {}", "[{}] tests en verde en la iteración {}"; repo, iter));
            trace(tid, iter, "tests_pass", &[]);
            metrics::metric("loop_success", tid, &[("repo", repo.into()), ("iterations", iter.to_string())]);
            return 0;
        }
        let sig = failing_signature(wt);
        trace(tid, iter, "tests_fail", &[("failing", sig.clone()), ("detail", tail_file(&out_file, 3).replace('\n', " ") + " ")]);
        if sig == prev_sig {
            ui::warn(&crate::tr!("[{}] no progress: exactly the same tests are failing", "[{}] sin progreso: fallan exactamente los mismos tests"; repo));
            trace(tid, iter, "no_progress_stop", &[("failing", sig.clone())]);
            metrics::metric("loop_no_progress", tid, &[("repo", repo.into()), ("iterations", iter.to_string())]);
            return 1;
        }
        prev_sig = sig.clone();
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&progress) {
            let _ = write!(f, "\n### Intento {iter}\nTests fallando (firma {sig}):\n```\n{}\n```\n", tail_file(&out_file, 20));
        }
    }
    ui::warn(&crate::tr!("[{}] exhausted all {} iterations without getting the tests green", "[{}] agotadas las {} iteraciones sin poner los tests en verde"; repo, max_iter));
    trace(tid, iter, "loop_exhausted", &[]);
    metrics::metric("loop_exhausted", tid, &[("repo", repo.into()), ("iterations", iter.to_string())]);
    1
}

/// hf_loop_refine_plan: un evaluador SEPARADO puntúa el plan; devuelve el plan (mejorado si hizo falta).
pub fn refine_plan(tid: &str, title: &str, desc: &str, plan: &str, repos: &str) -> String {
    let threshold: i64 = std::env::var("HF_PLAN_MIN_SCORE").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
    let Some(etool) = router::route("security-audit") else { return plan.into() };
    let rubric = prompts::prompt("plan_rubric", &[("TITLE", title.into()), ("DESC", desc.into()), ("REPOS", repos.into()), ("PLAN", plan.into())])
        .unwrap_or_else(|| format!("Evalúa este plan para el bug '{title}' (repos: {repos}): {plan}. Puntúa 1-10 y justifica en una línea."));
    let (_, raw) = tools::run_tool(&etool, &rubric, "safe", None, 300, true);
    let mut on = false;
    let mut out = String::new();
    for l in raw.split('\n') { if !on && l.contains('{') { on = true; } if on { out.push_str(l); } }
    let v = serde_json::Deserializer::from_str(&out).into_iter::<Value>().next().and_then(|r| r.ok()).unwrap_or(Value::Null);
    let score_v = alt(&v, &["score"]).clone();
    if !truthy(&score_v) {
        trace(tid, 0, "plan_eval_failed", &[]);
        return plan.into();
    }
    let score = rstr(&score_v);
    let problems = { let x = alt(&v, &["problemas"]); if truthy(x) { rstr(x) } else { String::new() } };
    trace(tid, 0, "plan_evaluated", &[("score", score.clone()), ("detail", problems.clone())]);
    match score.parse::<i64>() {
        Ok(s) if s < threshold => {
            let improved = { let x = alt(&v, &["plan_mejorado"]); if truthy(x) { rstr(x) } else { String::new() } };
            if !improved.is_empty() {
                eprintln!("  {}!{} {}", ui::YELLOW, ui::RESET, crate::tr!("Plan scored {}/10 — replanned: {}", "Plan puntuado {}/10 — replanificado: {}"; score, problems));
                metrics::metric("plan_refined", tid, &[("score", score.clone())]);
                return improved;
            }
        }
        Ok(_) => eprintln!("  {}{}{}", ui::DIM, crate::tr!("Plan validated by independent evaluator ({}/10)", "Plan validado por evaluador independiente ({}/10)"; score), ui::RESET),
        Err(_) => {}
    }
    plan.into()
}

/// hf_loop_cmd
pub fn cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("help") {
        "trace" => trace_show(args.get(1).map(String::as_str).unwrap_or("")),
        "stats" => {
            let d = trace_dir();
            if !d.is_dir() { ui::warn(&t("No trajectories yet", "Sin trayectorias aún")); return 0; }
            println!();
            println!("  {}{}{}", ui::BOLD, t("Executed loops", "Loops ejecutados"), ui::RESET);
            println!();
            let mut files: Vec<PathBuf> = std::fs::read_dir(&d).map(|rd| rd.flatten().map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().map(|x| x == "jsonl").unwrap_or(false)).collect()).unwrap_or_default();
            files.sort();
            for f in files {
                let tid = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let (iters, last) = match metrics::slurp(&f) {
                    Some(evs) => {
                        let mx = evs.iter().map(|e| e.get("iteration").cloned().unwrap_or(Value::Null))
                            .fold(Value::Null, |a, b| if b.as_f64().unwrap_or(f64::MIN) > a.as_f64().unwrap_or(f64::MIN) || a.is_null() { b } else { a });
                        let last = evs.last().map(|e| rstr(e.get("event").unwrap_or(&NULL))).unwrap_or_else(|| "null".into());
                        (if evs.is_empty() { "null".into() } else { tostring(&mx) }, last)
                    }
                    None => (String::new(), String::new()),
                };
                println!("    {} {} iter · {last}", tickets::pad(&tid, 34), if iters.is_empty() { "0".into() } else { iters });
            }
            println!();
            ui::dim(&t("detail: /loop trace <ticket-id>", "detalle: /loop trace <ticket-id>"));
            0
        }
        _ => {
            println!();
            if is_es() {
                println!("  🔁 Loops agénticos");
                println!();
                println!("    /loop stats           Loops ejecutados y cómo acabaron");
                println!("    /loop trace <id>      Auditar la trayectoria de un ticket");
                println!();
                ui::dim("El loop se ejecuta dentro de /fix: implementar → verificar → corregir");
                ui::dim(&format!("(máx. {} iteraciones, contexto fresco cada vuelta)", loop_max_iter()));
            } else {
                println!("  🔁 Agentic loops");
                println!();
                println!("    /loop stats           Executed loops and how they ended");
                println!("    /loop trace <id>      Audit a ticket's trajectory");
                println!();
                ui::dim("The loop runs inside /fix: implement → verify → fix");
                ui::dim(&format!("(max {} iterations, fresh context each round)", loop_max_iter()));
            }
            println!();
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(failing_signature(d.path()), "none");
        std::fs::write(d.path().join(".hf-test-output"), "ok\n  ✕ suma (12 ms)\nFAIL src/a.test.js\n").unwrap();
        let s1 = failing_signature(d.path());
        std::fs::write(d.path().join(".hf-test-output"), "FAIL src/a.test.js\n  ✕ suma (40 ms)\n").unwrap();
        assert_eq!(s1, failing_signature(d.path()));
        assert_eq!(s1.len(), 12);
    }
    #[test]
    fn test_cmds() {
        let d = tempfile::tempdir().unwrap();
        assert!(test_cmd(d.path()).is_none());
        std::fs::write(d.path().join("go.mod"), "module x").unwrap();
        assert_eq!(test_cmd(d.path()), Some("go test ./..."));
        std::fs::write(d.path().join("package.json"), "{\"scripts\":{\"test\":\"jest\"}}").unwrap();
        assert_eq!(test_cmd(d.path()), Some("npm test --silent"));
    }
}
