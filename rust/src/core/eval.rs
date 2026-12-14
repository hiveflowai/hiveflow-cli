//! Port de lib/core/eval.sh — banco de evaluación del agente: casos desde
//! commits de fix reales, ejecución puntuada (0-100) y comparación de corridas.
use crate::core::i18n::{is_es, t};
use crate::core::tickets::{self, chomp, git, pad, rstr, take_chars, tostring, NULL};
use crate::core::{config, intake, metrics, prompts, router, tools, ui};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// hf_eval_dir
pub fn eval_dir() -> PathBuf {
    std::env::var("HF_EVAL_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| config::dir().join("eval"))
}
/// hf_eval_cases
pub fn eval_cases() -> PathBuf { eval_dir().join("cases.jsonl") }
/// hf_eval_runs
pub fn eval_runs() -> PathBuf { eval_dir().join("runs") }

const PROD_EXCL: &str = r"(^|/)(tests?|__tests__|spec)/|\.(test|spec)\.[jt]sx?$";
const TEST_RE: &str = r"(?i)(^|/)(tests?|__tests__|spec)/|\.(test|spec)\.[jt]sx?$|_test\.(py|go|rb)$|test_.*\.py$";

/// hf_eval_add <repo> <sha>
pub fn eval_add(repo: &str, sha: &str) -> i32 {
    if repo.is_empty() || sha.is_empty() { ui::err(&t("Usage: /eval add <repo> <fix-sha>", "Uso: /eval add <repo> <sha-del-fix>")); return 1; }
    let path = tickets::repo_path(repo);
    if path.is_empty() { ui::err(&crate::tr!("Repo '{}' is not in the catalog", "Repo '{}' no está en el catálogo"; repo)); return 1; }
    let p = Path::new(&path);
    if !tickets::git_quiet(p, &["cat-file", "-e", &format!("{sha}^{{commit}}")]) { ui::err(&crate::tr!("SHA not found in {}", "SHA no encontrado en {}"; repo)); return 1; }
    let subject = chomp(&git(p, &["log", "-1", "--format=%s", sha]).1);
    let body = chomp(&git(p, &["log", "-1", "--format=%b", sha]).1.split('\n').take(20).collect::<Vec<_>>().join("\n"));
    let base = chomp(&git(p, &["rev-parse", &format!("{sha}^")]).1);
    let re = regex::Regex::new(PROD_EXCL).unwrap();
    let files: Vec<Value> = git(p, &["show", "--name-only", "--format=", sha]).1.lines()
        .filter(|l| !re.is_match(l) && !l.is_empty()).map(|l| json!(l)).collect();
    let _ = std::fs::create_dir_all(eval_dir());
    let id = format!("EV-{}", &intake::md5_hex(format!("{repo}{sha}").as_bytes())[..8]);
    if let Some(cases) = metrics::slurp(&eval_cases()) {
        if cases.iter().any(|c| c.get("id") == Some(&json!(id))) {
            ui::warn(&crate::tr!("Case {} is already in the bench", "El caso {} ya está en el banco"; id));
            return 0;
        }
    }
    let line = json!({"id": id, "repo": repo, "fix_sha": sha, "base_sha": base, "title": subject, "description": body, "expected_files": files});
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(eval_cases()) { let _ = writeln!(f, "{line}"); }
    ui::ok(&crate::tr!("Case {} added: {}", "Caso {} añadido: {}"; id, subject));
    0
}

/// hf_eval_list
pub fn eval_list() -> i32 {
    let f = eval_cases();
    if !f.is_file() { ui::warn(&t("Bench is empty. Add cases with /eval add <repo> <sha>", "Banco vacío. Añade casos con /eval add <repo> <sha>")); return 0; }
    println!();
    println!("  {} {} {}", pad(&t("CASE", "CASO"), 12), pad("REPO", 22), t("TITLE", "TÍTULO"));
    for c in metrics::read_events(&f) {
        let fld = |k: &str| tickets::tsv_esc(&match c.get(k) { None | Some(Value::Null) => String::new(), Some(v) => tostring(v) });
        let title = tickets::tsv_esc(&take_chars(&tostring(c.get("title").unwrap_or(&NULL)), 60));
        let line = format!("{}\t{}\t{}", fld("id"), fld("repo"), if c.get("title").map(|x| x.is_null()).unwrap_or(true) { String::new() } else { title });
        let parts: Vec<&str> = line.split('\t').filter(|x| !x.is_empty()).collect();
        let g = |i: usize| parts.get(i).copied().unwrap_or("");
        let rest = if parts.len() > 2 { parts[2..].join("\t") } else { String::new() };
        println!("  {} {} {}", pad(g(0), 12), pad(g(1), 22), rest);
    }
    println!();
    let n = std::fs::read_to_string(&f).unwrap_or_default().matches('\n').count();
    ui::dim(&crate::tr!("{} cases · run with /eval run", "{} casos · ejecuta con /eval run"; tickets::wc_l(n)));
    0
}

/// hf_eval_run [n]: worktree en el commit previo al fix → agente → puntuación.
pub fn eval_run(limit: i64) -> i32 {
    let f = eval_cases();
    if !f.is_file() { ui::err(&t("Bench is empty", "Banco vacío")); return 1; }
    let runs = eval_runs();
    let _ = std::fs::create_dir_all(&runs);
    let run_id = format!("run-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let out = runs.join(format!("{run_id}.jsonl"));
    let mut tool = config::active_tool();
    if tool.is_empty() || tool == "auto" { tool = router::route("complex-refactor").unwrap_or_default(); }
    println!();
    ui::info(&crate::tr!("Running bench with tool='{}' → {}", "Ejecutando banco con tool='{}' → {}"; tool, run_id));
    println!();
    let (mut n, mut total, mut count) = (0i64, 0i64, 0i64);
    let test_re = regex::Regex::new(TEST_RE).unwrap();
    for case in metrics::read_events(&f) {
        if limit > 0 && n >= limit { break; }
        n += 1;
        let g = |k: &str| rstr(case.get(k).unwrap_or(&NULL));
        let (id, repo, base, title, desc) = (g("id"), g("repo"), g("base_sha"), g("title"), g("description"));
        let mut expected: Vec<String> = match case.get("expected_files") { Some(Value::Array(a)) => a.iter().map(rstr).collect(), _ => vec![] };
        expected.sort();
        expected.dedup();
        expected.retain(|x| !x.is_empty());
        let path = tickets::repo_path(&repo);
        if path.is_empty() { ui::warn(&crate::tr!("{}: repo '{}' unavailable — skipped", "{}: repo '{}' no disponible — saltado"; id, repo)); continue; }
        println!("  {} {}", pad(&id, 12), take_chars(&title, 60));
        let p = Path::new(&path);
        let bn = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        let wt = tickets::wt_root().join(format!("eval--{bn}--{id}"));
        tickets::git_quiet(p, &["worktree", "remove", "--force", &wt.to_string_lossy()]);
        let _ = std::fs::remove_dir_all(&wt);
        let _ = std::fs::create_dir_all(tickets::wt_root());
        if !tickets::git_quiet(p, &["worktree", "add", "--force", "--detach", &wt.to_string_lossy(), &base]) {
            ui::warn(&crate::tr!("{}: could not prepare the worktree", "{}: no se pudo preparar el worktree"; id));
            continue;
        }
        tickets::wt_prepare_env(&path, &wt);
        let prompt = prompts::prompt("eval_fix", &[("REPO", repo.clone()), ("TITLE", title.clone()), ("DESC", desc.clone())])
            .unwrap_or_else(|| format!("Arregla este bug en '{repo}': {title} — {desc}. Escribe también un test que lo reproduzca. No hagas commit."));
        tools::run_tool(&tool, &prompt, crate::core::unattended::run_mode(), Some(&wt), tickets::agent_timeout(), false);

        let touched = tickets::changed_files(&wt, "");
        let n_touched = touched.len() as i64;
        let n_expected = expected.len() as i64;
        let hits = expected.iter().filter(|e| touched.contains(e)).count() as i64;
        let mut score = 0;
        let mut detail;
        if hits > 0 { score += 40; detail = t("hit-files", "acertó-archivos"); } else { detail = t("missed-files", "falló-archivos"); }
        if n_expected > 0 && n_touched <= n_expected * 2 { score += 20; detail = format!("{detail},{}", t("precise", "preciso")); }
        let has_test_script = std::fs::read_to_string(wt.join("package.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|v| tickets::truthy(v.get("scripts").and_then(|s| s.get("test")).unwrap_or(&NULL))).unwrap_or(false);
        if has_test_script {
            let mut c = crate::core::shell::cmd("npm");
            c.args(["test", "--silent"]).current_dir(&wt);
            if tools::run_with_timeout(c, 900, false, false).0 == 0 { score += 25; detail.push_str(",tests-ok"); } else { detail = format!("{detail},{}", t("tests-fail", "tests-fallan")); }
        } else {
            score += 25;
            detail = format!("{detail},{}", t("no-suite", "sin-suite"));
        }
        if touched.iter().any(|x| test_re.is_match(x)) { score += 15; detail = format!("{detail},{}", t("with-test", "con-test")); } else { detail = format!("{detail},{}", t("no-test", "sin-test")); }
        let rec = json!({"case": id, "repo": repo, "tool": tool, "score": score, "detail": detail, "files_hit": hits, "files_expected": n_expected, "files_touched": n_touched});
        if let Ok(mut fo) = std::fs::OpenOptions::new().create(true).append(true).open(&out) { let _ = writeln!(fo, "{rec}"); }
        println!("      → {score}/100  ({detail})");
        total += score;
        count += 1;
        tickets::git_quiet(p, &["worktree", "remove", "--force", &wt.to_string_lossy()]);
        let _ = std::fs::remove_dir_all(&wt);
    }
    println!();
    if count > 0 {
        ui::ok(&crate::tr!("Average: {}/100 over {} cases (tool={})", "Media: {}/100 sobre {} casos (tool={})"; total / count, count, tool));
        ui::dim(&crate::tr!("result: {}", "resultado: {}"; out.display()));
    } else {
        ui::warn(&t("No runnable cases", "Ningún caso ejecutable"));
    }
    0
}

fn mean_floor(evs: &[Value]) -> i64 {
    let s: Vec<f64> = evs.iter().map(|e| e.get("score").and_then(|x| x.as_f64()).unwrap_or(0.0)).collect();
    if s.is_empty() { 0 } else { (s.iter().sum::<f64>() / s.len() as f64).floor() as i64 }
}

/// hf_eval_compare: compara las dos últimas corridas.
pub fn eval_compare() -> i32 {
    let runs = eval_runs();
    if !runs.is_dir() { ui::warn(&t("No runs yet", "Sin ejecuciones aún")); return 0; }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&runs).map(|rd| rd.flatten().map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "jsonl").unwrap_or(false)).collect()).unwrap_or_default();
    files.sort();
    let Some(last) = files.last().cloned() else { ui::warn(&t("No runs yet", "Sin ejecuciones aún")); return 0; };
    let prev = if files.len() >= 2 { files[files.len() - 2].clone() } else { last.clone() };
    if last == prev {
        ui::warn(&t("Only one run exists; repeat /eval run after changing something to compare", "Solo hay una ejecución; repite /eval run tras cambiar algo para comparar"));
        return 0;
    }
    let pe = metrics::slurp(&prev).unwrap_or_default();
    let le = metrics::slurp(&last).unwrap_or_default();
    let (ma, mb) = (mean_floor(&pe), mean_floor(&le));
    let stem = |p: &Path| p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let tool0 = |e: &[Value]| e.first().map(|x| rstr(x.get("tool").unwrap_or(&NULL))).unwrap_or_else(|| "null".into());
    println!();
    println!("  {}{}{}", ui::BOLD, t("Comparison", "Comparación"), ui::RESET);
    println!("    {} {}: {ma}/100 (tool={})", t("before", "antes "), stem(&prev), tool0(&pe));
    println!("    {} {}: {mb}/100 (tool={})", t("now   ", "ahora "), stem(&last), tool0(&le));
    let delta = mb - ma;
    if delta > 0 {
        println!("    {}{}{}", ui::GREEN, crate::tr!("▲ +{} points — the change improves things", "▲ +{} puntos — el cambio mejora"; delta), ui::RESET);
    } else if delta < 0 {
        println!("    {}{}{}", ui::RED, crate::tr!("▼ {} points — the change makes things worse, review it", "▼ {} puntos — el cambio empeora, revísalo"; delta), ui::RESET);
    } else {
        println!("    {}", t("= no difference", "= sin diferencia"));
    }
    println!();
    println!("  {}", t("Cases that changed:", "Casos que cambiaron:"));
    let mut before: serde_json::Map<String, Value> = serde_json::Map::new();
    for e in &pe { before.insert(tostring(e.get("case").unwrap_or(&NULL)), e.get("score").cloned().unwrap_or(Value::Null)); }
    let changed: Vec<String> = le.iter().filter_map(|e| {
        let k = tostring(e.get("case").unwrap_or(&NULL));
        let b = before.get(&k).cloned().unwrap_or(Value::Null);
        let s = e.get("score").cloned().unwrap_or(Value::Null);
        if !b.is_null() && b != s { Some(format!("    {k}: {} → {}", tostring(&b), tostring(&s))) } else { None }
    }).collect();
    if changed.is_empty() { println!("    {}", t("(none)", "(ninguno)")); } else { for c in changed { println!("{c}"); } }
    println!();
    0
}

/// hf_eval_cmd
pub fn cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("help") {
        "add" => eval_add(args.get(1).map(String::as_str).unwrap_or(""), args.get(2).map(String::as_str).unwrap_or("")),
        "list" | "ls" => eval_list(),
        "run" => eval_run(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0)),
        "compare" | "cmp" => eval_compare(),
        _ => {
            println!();
            if is_es() {
                println!("  🧪 Eval — medir si un cambio mejora o empeora el agente");
                println!();
                println!("    /eval add <repo> <sha>   Añade un commit de fix real como caso");
                println!("    /eval list               Casos del banco");
                println!("    /eval run [n]            Ejecuta el banco y puntúa (0-100)");
                println!("    /eval compare            Compara las dos últimas ejecuciones");
                println!();
                ui::dim("Flujo: /eval run → cambia prompt o /use <tool> → /eval run → /eval compare");
            } else {
                println!("  🧪 Eval — measure whether a change improves or degrades the agent");
                println!();
                println!("    /eval add <repo> <sha>   Add a real fix commit as a case");
                println!("    /eval list               Cases in the bench");
                println!("    /eval run [n]            Run the bench and score (0-100)");
                println!("    /eval compare            Compare the last two runs");
                println!();
                ui::dim("Flow: /eval run → change prompt or /use <tool> → /eval run → /eval compare");
            }
            println!();
            0
        }
    }
}
