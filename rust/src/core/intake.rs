//! Port de lib/core/intake.sh — intake plural: alertas, deuda técnica y
//! vulnerabilidades entran como cards en la columna trigger.
use crate::core::i18n::{is_es, t};
use crate::core::tickets::{self, alt, cards_flat, chomp, colmap, map_col, rstr, take_chars, tostring, truthy, NULL};
use crate::core::{api, config, metrics, tools, ui};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::Command;

/// MD5 en hex (lo que en bash es `| md5sum`), sin dependencias.
pub fn md5_hex(data: &[u8]) -> String {
    let s: [u32; 64] = [7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = (0..16).map(|i| u32::from_le_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d; d = c; c = b;
            b = b.wrapping_add(f2.rotate_left(s[i]));
        }
        a0 = a0.wrapping_add(a); b0 = b0.wrapping_add(b); c0 = c0.wrapping_add(c); d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0].iter().flat_map(|x| x.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

/// hf_intake_push <origen> <título> <descripción> [prioridad] [repo]: crea una card
/// (id estable por contenido) en la columna trigger. 0 ok / ya existe, 1 error.
pub fn intake_push(source: &str, title: &str, desc: &str, priority: &str, repo: &str) -> i32 {
    let priority = if priority.is_empty() { "medium" } else { priority };
    let kid = config::get_str(".tickets.kanban_id");
    if kid.is_empty() { ui::err(&t("Tickets not configured (/tickets setup)", "Tickets sin configurar (/tickets setup)")); return 1; }
    let hash = &md5_hex(format!("{source}|{repo}|{title}").as_bytes())[..8];
    let tid = format!("HF-{source}-{hash}");
    let fresh = api::get(&format!("/app-instances/{kid}"));
    if fresh.is_null() { ui::err(&t("Could not read the board", "No se pudo leer el tablero")); return 1; }
    let flat = cards_flat(&fresh);
    if flat.iter().any(|c| { let x = alt(c, &["ticketId"]); (if truthy(x) { x.clone() } else { json!("") }) == json!(tid) }) {
        println!("{}", crate::tr!("[intake] {} already exists — skipped", "[intake] {} ya existe — omitido"; tid));
        return 0;
    }
    let trigger = tickets::col_trigger();
    let m = colmap(&fresh);
    let mut cards: Vec<Value> = flat.into_iter().map(|mut c| {
        let col = map_col(&m, c.get("column").unwrap_or(&NULL));
        tickets::set_field(&mut c, "column", col);
        c
    }).collect();
    let mut card = json!({"id": tid, "ticketId": tid, "title": title, "description": desc, "priority": priority, "column": trigger, "source": source});
    if !repo.is_empty() { tickets::set_field(&mut card, "repoHint", json!(repo)); }
    cards.push(card);
    let mut cols = tickets::col_titles(&fresh);
    if !cols.contains(&json!(trigger)) { cols.push(json!(trigger)); }
    api::patch(&format!("/app-instances/{kid}/data"), &json!({"op": "set", "payload": {"fields": {"cards": cards, "columns": cols}}}));
    println!("{}", crate::tr!("[intake] {} created ({}, {}): {}", "[intake] {} creado ({}, {}): {}"; tid, source, priority, title));
    metrics::metric("intake_created", &tid, &[("source", source.into()), ("priority", priority.into())]);
    0
}

/// hf_intake_alert [archivo|-]
pub fn intake_alert(input: &str) -> i32 {
    let input = if input.is_empty() { "-" } else { input };
    let raw = if input == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map(|_| s).ok()
    } else { std::fs::read_to_string(input).ok() };
    let Some(raw) = raw else { ui::err(&t("Could not read the alert", "No se pudo leer la alerta")); return 1; };
    let json = serde_json::Deserializer::from_str(&raw).into_iter::<Value>().next().and_then(|r| r.ok());
    let Some(json) = json.filter(truthy) else { ui::err(&t("The alert is not valid JSON", "La alerta no es JSON válido")); return 1; };
    let f = |keys: &[&str], d: &str| { let x = alt(&json, keys); if truthy(x) { rstr(x) } else { d.to_string() } };
    let title = f(&["title", "error", "message"], &t("Untitled alert", "Alerta sin título"));
    let msg = f(&["message", "culprit"], "");
    let level = f(&["level"], "error");
    let culprit = f(&["culprit", "transaction"], "");
    let project = f(&["project", "repo"], "");
    let priority = match level.as_str() { "fatal" | "critical" => "critical", "error" => "high", "warning" => "medium", _ => "low" };
    let opt = |lbl: &str, v: &str| if v.is_empty() { String::new() } else { format!("{lbl}: {v}") };
    let desc = if is_es() {
        format!("Alerta de producción (nivel: {level}).\n{msg}\n{}\n{}\n\nInvestiga la causa raíz a partir del stack/ubicación y arréglala.", opt("Ubicación", &culprit), opt("Proyecto", &project))
    } else {
        format!("Production alert (level: {level}).\n{msg}\n{}\n{}\n\nInvestigate the root cause from the stack/location and fix it.", opt("Location", &culprit), opt("Project", &project))
    };
    intake_push("alert", &title, &desc, priority, &project)
}

/// hf_intake_debt [n]: FIXME/HACK/XXX de los repos (3 por repo, n en total).
pub fn intake_debt(limit: i64) -> i32 {
    let mut found = 0;
    for (name, path) in tickets::repos_unique() {
        if found >= limit { break; }
        let (_, out) = tickets::git(Path::new(&path), &["grep", "-nIE", "(FIXME|HACK|XXX)[:( ]", "--", ":!*node_modules*", ":!*dist*", ":!*.min.*"]);
        let hits: Vec<&str> = out.lines().take(3).collect();
        if hits.is_empty() { continue; }
        for line in hits {
            if found >= limit { break; }
            let file = line.split(':').next().unwrap_or("");
            let text = take_chars(line.splitn(3, ':').nth(2).unwrap_or("").trim_start(), 160);
            let bn = file.rsplit('/').next().unwrap_or(file);
            let title = crate::tr!("Tech debt in {}: {}", "Deuda técnica en {}: {}"; name, bn);
            let desc = crate::tr!("Debt marker found in {}.\nFile: {}\nContent: {}\n\nCheck whether it is still valid; if so, resolve it and remove the marker. If it no longer applies, remove only the marker.",
                "Marca de deuda encontrada en {}.\nArchivo: {}\nContenido: {}\n\nEvalúa si sigue siendo válida; si lo es, resuélvela y elimina la marca. Si ya no aplica, elimina solo la marca."; name, file, text);
            if intake_push("debt", &title, &desc, "low", &name) == 0 { found += 1; }
        }
    }
    if found == 0 { println!("{}", t("[intake] no new tech debt", "[intake] sin deuda técnica nueva")); }
    0
}

/// hf_intake_audit [n]: `npm audit --json` → vulnerabilidades críticas/altas.
pub fn intake_audit(limit: i64) -> i32 {
    let mut found = 0;
    for (name, path) in tickets::repos_unique() {
        if found >= limit { break; }
        if !Path::new(&path).join("package.json").is_file() { continue; }
        let mut c = Command::new("npm");
        c.args(["audit", "--json"]).current_dir(&path);
        let (_, report) = tools::run_with_timeout(c, 120, true, false);
        let report = chomp(&report);
        if report.is_empty() { continue; }
        let r: Value = serde_json::from_str(&report).unwrap_or(Value::Null);
        let vulns = r.get("metadata").and_then(|m| m.get("vulnerabilities")).cloned().unwrap_or(Value::Null);
        let num = |k: &str| { let x = alt(&vulns, &[k]); if truthy(x) { tostring(x) } else { "0".into() } };
        let (crit, high) = (num("critical"), num("high"));
        let (ci, hi) = (crit.parse::<i64>().unwrap_or(0), high.parse::<i64>().unwrap_or(0));
        if ci == 0 && hi == 0 { continue; }
        let mut tops = Vec::new();
        if let Value::Object(m) = alt(&r, &["vulnerabilities"]) {
            for (k, v) in m {
                let sev = v.get("severity").cloned().unwrap_or(Value::Null);
                if sev == json!("critical") || sev == json!("high") { tops.push(format!("{k} ({})", tostring(&sev))); }
            }
        }
        let top = take_chars(&tops.join(", "), 200);
        let title = crate::tr!("Vulnerabilities in {}: {} critical, {} high", "Vulnerabilidades en {}: {} críticas, {} altas"; name, crit, high);
        let desc = crate::tr!("npm audit found vulnerabilities in {}.\nPackages: {}\n\nUpdate the affected dependencies to safe versions without breaking the build. Run the tests after updating.",
            "npm audit detectó vulnerabilidades en {}.\nPaquetes: {}\n\nActualiza las dependencias afectadas a versiones seguras sin romper la build. Ejecuta los tests tras actualizar."; name, top);
        if intake_push("audit", &title, &desc, if ci > 0 { "critical" } else { "high" }, &name) == 0 { found += 1; }
    }
    if found == 0 { println!("{}", t("[intake] no new critical/high vulnerabilities", "[intake] sin vulnerabilidades críticas/altas nuevas")); }
    0
}

fn num_arg(s: Option<&String>, d: i64) -> i64 { s.filter(|x| !x.is_empty()).and_then(|x| x.parse().ok()).unwrap_or(d) }

/// hf_intake_cmd
pub fn cmd(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("help") {
        "alert" => intake_alert(args.get(1).map(String::as_str).unwrap_or("-")),
        "debt" => intake_debt(num_arg(args.get(1), 5)),
        "audit" => intake_audit(num_arg(args.get(1), 3)),
        "scan" => { intake_debt(num_arg(args.get(1), 5)); intake_audit(num_arg(args.get(2), 3)) }
        _ => {
            println!();
            if is_es() {
                println!("  📥 Intake — alimentar la cola desde otras fuentes");
                println!();
                println!("    /intake alert <fichero.json|->  Alerta de producción (Sentry/webhook)");
                println!("    /intake debt [n]                Escanea FIXME/HACK/XXX en los repos");
                println!("    /intake audit [n]               npm audit: vulns críticas y altas");
                println!("    /intake scan                    debt + audit de una pasada");
                println!();
                ui::dim(&format!("Todo entra como card en '{}' y lo trabaja el mismo pipeline.", tickets::col_trigger()));
            } else {
                println!("  📥 Intake — feed the queue from other sources");
                println!();
                println!("    /intake alert <file.json|->     Production alert (Sentry/webhook)");
                println!("    /intake debt [n]                Scan repos for FIXME/HACK/XXX");
                println!("    /intake audit [n]               npm audit: critical and high vulns");
                println!("    /intake scan                    debt + audit in one pass");
                println!();
                ui::dim(&format!("Everything lands as a card in '{}' and goes through the same pipeline.", tickets::col_trigger()));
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
    fn md5() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(&[b'a'; 200]), "887f30b43b2867f4a9accceee7d16e6c");
    }
}
