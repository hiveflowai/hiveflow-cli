//! Port de lib/core/review.sh — auto-review de PRs humanos (comentarios
//! informativos, nunca REQUEST_CHANGES).
use crate::core::i18n::t;
use crate::core::tickets::{self, chomp, gh_in, has_cmd, read_p};
use crate::core::{metrics, prompts, router, tools, ui};
use std::io::IsTerminal;
use std::path::Path;

/// _hf_human_prs <ruta> → líneas "num\ttítulo\tautor" (ramas que no son fix/HF-*)
pub fn human_prs(path: &str) -> Vec<(String, String, String)> {
    let (_, out) = gh_in(Path::new(path), &["pr", "list", "--state", "open", "--json", "number,title,headRefName,author",
        "--jq", ".[] | select(.headRefName | startswith(\"fix/HF-\") | not) | \"\\(.number)\\t\\(.title)\\t\\(.author.login)\""]);
    out.lines().map(|l| {
        // `IFS=$'\t' read -r num title author`: los tabs consecutivos colapsan
        let parts: Vec<&str> = l.split('\t').filter(|x| !x.is_empty()).collect();
        let g = |i: usize| parts.get(i).map(|s| s.to_string()).unwrap_or_default();
        let author = if parts.len() > 3 { parts[2..].join("\t") } else { g(2) };
        (g(0), g(1), author)
    }).collect()
}

/// _hf_already_reviewed <ruta> <num>
pub fn already_reviewed(path: &str, num: &str) -> bool {
    let (_, out) = gh_in(Path::new(path), &["pr", "view", num, "--json", "comments", "--jq",
        "[.comments[].body] | map(select(startswith(\"🤖 **Automated review**\") or startswith(\"🤖 **Revisión automática**\"))) | length"]);
    out.lines().any(|l| l != "0")
}

/// hf_review_pr <ruta> <nombre> <num>
pub fn review_pr(path: &str, name: &str, num: &str) -> i32 {
    let p = Path::new(path);
    let _base = tickets::repo_base(path);
    let title = chomp(&gh_in(p, &["pr", "view", num, "--json", "title", "--jq", ".title"]).1);
    let (_, d) = gh_in(p, &["pr", "diff", num]);
    let diff = chomp(&d.split('\n').take(1200).collect::<Vec<_>>().join("\n"));
    if diff.is_empty() { ui::warn(&crate::tr!("[{}#{}] no readable diff", "[{}#{}] sin diff legible"; name, num)); return 1; }
    let Some(tool) = router::route("security-audit") else { ui::err(&t("No CLI available", "Ningún CLI disponible")); return 1; };
    let prompt = prompts::prompt("pr_review", &[("NUM", num.into()), ("NAME", name.into()), ("TITLE", title.clone()), ("DIFF", diff.clone())])
        .unwrap_or_else(|| format!("Revisa el PR #{num} de {name} ('{title}'). Diff: {diff}. Reporta máx 5 hallazgos reales (bugs, seguridad, tests faltantes); si no hay nada: 'Sin hallazgos.'"));
    let (_, out) = tools::run_tool(&tool, &prompt, "safe", Some(p), 600, true);
    let out = chomp(&out);
    if out.is_empty() { ui::warn(&crate::tr!("[{}#{}] the reviewer returned nothing", "[{}#{}] el revisor no devolvió nada"; name, num)); return 1; }
    let body = crate::tr!("🤖 **Automated review** (Hiveflow CLI · {})\n\n{}\n\n---\n*Informational comment: approval remains human.*",
        "🤖 **Revisión automática** (Hiveflow CLI · {})\n\n{}\n\n---\n*Comentario informativo: la aprobación sigue siendo humana.*"; tool, out);
    let mut c = std::process::Command::new("gh");
    c.current_dir(p).args(["pr", "comment", num, "--body", &body]);
    if tickets::cmd_quiet(&mut c) {
        ui::ok(&crate::tr!("[{}#{}] reviewed", "[{}#{}] revisado"; name, num));
        metrics::metric("pr_reviewed", "", &[("repo", name.into()), ("pr", num.into()), ("tool", tool.clone())]);
        0
    } else {
        ui::err(&crate::tr!("[{}#{}] could not post the comment", "[{}#{}] no se pudo publicar el comentario"; name, num));
        1
    }
}

/// hf_review_cmd [repo <name> | <n> | all]
pub fn cmd(args: &[String]) -> i32 {
    if !has_cmd("gh") { ui::err(&t("gh not installed", "gh no instalado")); return 1; }
    if std::io::stdin().is_terminal() {
        let c = read_p(&format!("  {}", t("This will review open PRs in your repos and POST comments on GitHub. Continue? [y/N]: ", "Esto revisará PRs abiertos de tus repos y PUBLICARÁ comentarios en GitHub. ¿Continuar? [y/N]: "))).unwrap_or_default();
        if !matches!(c.as_str(), "y" | "Y" | "s" | "S") { ui::dim(&t("Cancelled.", "Cancelado.")); return 0; }
    }
    let (mut filter_repo, mut only_pr) = (String::new(), String::new());
    match args.first().map(String::as_str).unwrap_or("") {
        "repo" => filter_repo = args.get(1).cloned().unwrap_or_default(),
        "" | "all" => {}
        x => only_pr = x.to_string(),
    }
    let mut found = 0;
    for (name, path) in tickets::repos_unique() {
        if !filter_repo.is_empty() && name != filter_repo { continue; }
        for (num, title, author) in human_prs(&path) {
            if num.is_empty() { continue; }
            if !only_pr.is_empty() && num != only_pr { continue; }
            if already_reviewed(&path, &num) {
                ui::dim(&crate::tr!("[{}#{}] already reviewed — skipped", "[{}#{}] ya revisado — omitido"; name, num));
                continue;
            }
            ui::info(&crate::tr!("[{}#{}] {} (by {})", "[{}#{}] {} (por {})"; name, num, title, author));
            review_pr(&path, &name, &num);
            found += 1;
        }
    }
    if found == 0 { ui::dim(&t("No human PRs pending review", "No hay PRs humanos pendientes de revisar")); }
    0
}
