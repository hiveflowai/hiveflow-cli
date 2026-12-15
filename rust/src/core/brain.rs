//! Port de lib/core/brain.sh — `hiveflow brain`: el cerebro de la organización
//! (notas markdown con [[enlaces]], backlinks, búsqueda y grafo; compartidas con la
//! organización o privadas). Mismas peticiones y misma salida que el CLI de bash.
//!
//!   hiveflow brain ls [carpeta] [--tag t] [--private|--org] [--limit N] [--cursor C] [--json]
//!   hiveflow brain search <texto> [--limit N] [--json]
//!   hiveflow brain read <slug> [--private|--org] [--raw] [--json]
//!   hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private|--org] [--append]
//!   hiveflow brain rm <slug> [--private|--org] [-y]
//!   hiveflow brain graph [--private|--org] [--json]
//!
//! read/write/rm sin --private/--org: el backend usa la nota que nombra el slug
//! (la privada primero, luego la de la organización).
//!
//! Skills: el backend muestra cada skill visible como nota de solo lectura en skills/
//! ({source: "skill", skillId, skillKind, readOnly: true}, tags [skill, tipo]).
//! ls/search/graph las marcan, read dice cómo editarlas (app Skills,
//! `$HIVEFLOW_APP_URL/dashboard/skills?edit=<id>`) y write/rm sobre una skill
//! responden 409 brain.read_only_skill, que se muestra como error claro.
use crate::core::memory::{alt, arr, fail, pretty, raw, read_answer, req, s, slice, uri, Resp};
use crate::core::{auth, i18n::is_es, i18n::t, ui};
use serde_json::{Map, Value};
use std::io::{IsTerminal, Read};

const MAX_BODY: usize = 204_800;

/// `{success, data}` → data; una respuesta sin envoltorio queda igual.
fn unwrap(r: &Resp) -> Value {
    let j = r.json();
    match j.get("data") {
        Some(d @ Value::Object(_)) => d.clone(),
        _ => j,
    }
}

/// Slug para la URL: sin "/" al inicio ni al final, cada segmento con @uri.
pub fn slug_path(slug: &str) -> String {
    slug.trim_start_matches('/').trim_end_matches('/').split('/').map(uri).collect::<Vec<_>>().join("/")
}

fn is_skill(v: &Value) -> bool { v.get("source").and_then(Value::as_str) == Some("skill") }

/// `[skill]` o `[brand skill]` según skillKind.
fn skill_label(v: &Value) -> String {
    if v.get("skillKind").and_then(Value::as_str) == Some("brand") { t("[brand skill]", "[skill de marca]") } else { "[skill]".into() }
}

/// `_hf_brain_skills_url [id]`: dónde se edita una skill (la app Skills de la web).
fn skills_url(id: &str) -> String {
    let base = std::env::var("HIVEFLOW_APP_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://app.hiveflow.ai".into());
    let base = base.strip_suffix('/').unwrap_or(&base).to_string();
    if id.is_empty() { format!("{base}/dashboard/skills") } else { format!("{base}/dashboard/skills?edit={id}") }
}

/// `_hf_brain_fail`: un 409 brain.read_only_skill = write/rm sobre una skill; un 404 sin
/// mensaje = backend sin cerebro; lo demás como memory.
fn brain_fail(r: &Resp, slug: &str) {
    let j = r.json();
    if r.code == 409 && j.get("code").and_then(Value::as_str) == Some("brain.read_only_skill") {
        let sid = s(&j, &["skillId"]);
        let sl = { let x = s(&j, &["slug"]); if x.is_empty() { slug.to_string() } else { x } };
        if !sid.is_empty() {
            let url = skills_url(&sid);
            ui::err(&if is_es() { format!("{sl} es una skill: las skills son de solo lectura en el Cerebro") } else { format!("{sl} is a skill: skills are read-only in the Brain") });
            ui::dim(&if is_es() { format!("Edítala en la app Skills: {url}") } else { format!("Edit it in the Skills app: {url}") });
        } else {
            let url = skills_url("");
            ui::err(&t("The skills/ folder is read-only: it holds the organization's skills", "La carpeta skills/ es de solo lectura: ahí están las skills de la organización"));
            ui::dim(&if is_es() { format!("Crea la skill en la app Skills ({url}) o guarda la nota en otra carpeta") } else { format!("Create the skill in the Skills app ({url}) or save the note in another folder") });
        }
        return;
    }
    if r.code == 404 && r.msg().is_empty() {
        ui::err(&t("This backend does not have the Brain yet (HTTP 404)", "Este backend aún no tiene el Cerebro (HTTP 404)"));
        return;
    }
    fail(r, "");
}

/// ` — title` si hay título distinto del slug.
fn title_suffix(v: &Value, key: &str) -> String {
    let title = s(v, &["title"]);
    if !title.is_empty() && v.get("title") != v.get(key) { format!(" — {title}") } else { String::new() }
}

/// ` · #a #b` (en una skill, sin los [skill, tipo] que pone el backend).
fn tags_suffix(v: &Value) -> String {
    let kind = s(v, &["skillKind"]);
    let skill = is_skill(v);
    let tags: Vec<String> = arr(v, &["tags"]).iter().map(raw).filter(|x| !skill || (x != "skill" && *x != kind)).collect();
    if tags.is_empty() { String::new() } else { format!(" · #{}", tags.join(" #")) }
}

fn slug_or_q(v: &Value, key: &str) -> String {
    alt(v, &[key]).map(raw).unwrap_or_else(|| "?".into())
}

pub fn hf_brain_ls(folder: &str, scope: &str, limit: &str, cursor: &str, json_out: bool, tag: &str) -> i32 {
    let mut q: Vec<String> = vec![];
    if !folder.is_empty() { q.push(format!("folder={}", uri(folder))); }
    if !tag.is_empty() { q.push(format!("tag={}", uri(tag))); }
    q.push(format!("scope={}", if scope.is_empty() { "all" } else { scope }));
    q.push(format!("limit={}", if limit.is_empty() { "50" } else { limit }));
    if !cursor.is_empty() { q.push(format!("cursor={}", uri(cursor))); }
    let r = req("GET", &format!("brain/notes?{}", q.join("&")), None);
    if !r.ok() { brain_fail(&r, ""); return 1; }
    let data = unwrap(&r);
    if json_out { println!("{}", pretty(&data)); return 0; }
    println!();
    if folder.is_empty() {
        println!("  {}{}{}", ui::BOLD, t("Brain", "Cerebro"), ui::RESET);
    } else {
        println!("  {}{} · {folder}/{}", ui::BOLD, t("Brain", "Cerebro"), ui::RESET);
    }
    println!();
    let notes = arr(&data, &["notes"]);
    if notes.is_empty() {
        ui::dim(&t("No notes yet — write one: hiveflow brain write <slug> --file note.md", "Aún no hay notas — escribe una: hiveflow brain write <slug> --file nota.md"));
        println!();
        return 0;
    }
    for n in &notes {
        let mut line = format!("  {}{} · {}", slug_or_q(n, "slug"), title_suffix(n, "slug"), slice(&s(n, &["updatedAt"]), 0, 10));
        if is_skill(n) { line.push_str(&format!(" · {}", skill_label(n))); }
        if n.get("visibility").and_then(Value::as_str) == Some("private") { line.push_str(&format!(" · {}", t("private", "privada"))); }
        line.push_str(&tags_suffix(n));
        println!("{line}");
    }
    println!();
    let k = notes.iter().filter(|n| is_skill(n)).count();
    if k > 0 {
        ui::dim(&format!("{} {} · {k} skills", notes.len() - k, t("notes", "notas")));
    } else {
        ui::dim(&format!("{} {}", notes.len(), t("notes", "notas")));
    }
    let next = s(&data, &["nextCursor"]);
    if !next.is_empty() {
        let f = if folder.is_empty() { String::new() } else { format!(" {folder}") };
        ui::dim(&format!("{}: hiveflow brain ls{f} --cursor {next}", t("More", "Más")));
    }
    println!();
    0
}

pub fn hf_brain_search(text: &str, limit: &str, json_out: bool) -> i32 {
    if text.is_empty() {
        ui::err(&t("Usage: hiveflow brain search <text>", "Uso: hiveflow brain search <texto>"));
        return 1;
    }
    let r = req("GET", &format!("brain/search?q={}&limit={}", uri(text), if limit.is_empty() { "20" } else { limit }), None);
    if !r.ok() { brain_fail(&r, ""); return 1; }
    let data = unwrap(&r);
    if json_out { println!("{}", pretty(&data)); return 0; }
    let results = arr(&data, &["results"]);
    println!();
    if results.is_empty() {
        ui::dim(&if is_es() { format!("Nada en el Cerebro coincide con \"{text}\"") } else { format!("Nothing in the Brain matches \"{text}\"") });
        println!();
        return 0;
    }
    let ws = regex::Regex::new(r"[\t\n\r]+").unwrap();
    for x in &results {
        let mark = if is_skill(x) { format!(" · {}", skill_label(x)) } else { String::new() };
        println!("  {}{}{mark}", slug_or_q(x, "slug"), title_suffix(x, "slug"));
        let snip = s(x, &["snippet"]);
        if !snip.is_empty() { println!("     {}", ws.replace_all(&snip, " ")); }
    }
    println!();
    ui::dim(&format!("{} {}", results.len(), t("results", "resultados")));
    println!();
    0
}

pub fn hf_brain_read(slug: &str, scope: &str, raw_out: bool, json_out: bool) -> i32 {
    if slug.is_empty() {
        ui::err(&t("Usage: hiveflow brain read <slug> [--private]", "Uso: hiveflow brain read <slug> [--private]"));
        return 1;
    }
    let q = if scope.is_empty() { String::new() } else { format!("?scope={scope}") };
    let r = req("GET", &format!("brain/notes/{}{q}", slug_path(slug)), None);
    if !r.ok() { brain_fail(&r, ""); return 1; }
    let data = unwrap(&r);
    if json_out { println!("{}", pretty(&data)); return 0; }
    let note = data.get("note").cloned().unwrap_or(Value::Null);
    let body = s(&note, &["body"]);
    if raw_out { println!("{body}"); return 0; }
    println!();
    let title = alt(&note, &["title"]).or_else(|| alt(&note, &["slug"])).map(raw).unwrap_or_else(|| "?".into());
    println!("  {}{title}{}", ui::BOLD, ui::RESET);
    let ro = if !is_skill(&note) { String::new() }
        else if note.get("skillKind").and_then(Value::as_str) == Some("brand") { format!(" · {}", t("brand skill, read-only", "skill de marca, solo lectura")) }
        else { format!(" · {}", t("skill, read-only", "skill, solo lectura")) };
    let mut meta = format!("{}{ro} · {}", slug_or_q(&note, "slug"),
        if note.get("visibility").and_then(Value::as_str) == Some("private") { t("private", "privada") } else { t("organization", "organización") });
    let upd = s(&note, &["updatedAt"]);
    if !upd.is_empty() { meta.push_str(&format!(" · {} {}", t("updated", "actualizada"), slice(&upd, 0, 10))); }
    meta.push_str(&tags_suffix(&note));
    ui::dim(&meta);
    if is_skill(&note) {
        let url = skills_url(&s(&note, &["skillId"]));
        ui::dim(&if is_es() { format!("Edítala en la app Skills: {url}") } else { format!("Edit it in the Skills app: {url}") });
    }
    println!();
    println!("{body}");
    println!();
    let links: Vec<String> = arr(&note, &["links"]).iter().map(raw).collect();
    let back: Vec<String> = arr(&data, &["backlinks"]).iter().map(|b| {
        let t = s(b, &["title"]);
        let sl = b.get("slug").map(raw).unwrap_or_default();
        let mark = if is_skill(b) { " [skill]" } else { "" };
        if !t.is_empty() && b.get("title") != b.get("slug") { format!("{sl} ({t}){mark}") } else { format!("{sl}{mark}") }
    }).collect();
    if !links.is_empty() { ui::dim(&format!("{}: {}", t("Links", "Enlaces"), links.join(", "))); }
    if !back.is_empty() { ui::dim(&format!("{}: {}", t("Backlinks", "Enlazada desde"), back.join(", "))); }
    if !links.is_empty() || !back.is_empty() { println!(); }
    0
}

/// Cuerpo del PUT: {title?, body, tags?, visibility} (mismo orden que el jq de bash).
pub fn write_body(body: &str, title: &str, tags: &str, vis: &str, append: bool) -> String {
    // vis "" = sin visibility: el backend elige la nota que ya existe (privada primero) o una nueva de la org
    let mut m = Map::new();
    if !title.is_empty() { m.insert("title".into(), Value::String(title.into())); }
    m.insert("body".into(), Value::String(body.into()));
    if !tags.is_empty() {
        let list: Vec<Value> = tags.split(',').map(str::trim).filter(|x| !x.is_empty()).map(|x| Value::String(x.into())).collect();
        m.insert("tags".into(), Value::Array(list));
    }
    if !vis.is_empty() { m.insert("visibility".into(), Value::String(vis.into())); }
    if append { m.insert("append".into(), Value::Bool(true)); }
    Value::Object(m).to_string()
}

pub fn hf_brain_write(slug: &str, file: &str, title: &str, tags: &str, scope: &str, append: bool) -> i32 {
    if slug.is_empty() {
        ui::err(&t("Usage: hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private]", "Uso: hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private]"));
        return 1;
    }
    let vis = if matches!(scope, "private" | "org") { scope } else { "" };
    let bytes: Vec<u8> = if !file.is_empty() && file != "-" {
        match std::fs::read(file) {
            Ok(b) => b,
            Err(_) => {
                ui::err(&if is_es() { format!("No existe el archivo: {file}") } else { format!("File not found: {file}") });
                return 1;
            }
        }
    } else if file == "-" || !std::io::stdin().is_terminal() {
        let mut b = vec![];
        let _ = std::io::stdin().read_to_end(&mut b);
        b
    } else {
        ui::err(&if is_es() {
            format!("Pasa la nota con --file <ruta> o por stdin (p. ej. echo \"…\" | hiveflow brain write {slug})")
        } else {
            format!("Give the note with --file <path> or on stdin (e.g. echo \"…\" | hiveflow brain write {slug})")
        });
        return 1;
    };
    if bytes.is_empty() { ui::err(&t("The note is empty", "La nota está vacía")); return 1; }
    if bytes.len() > MAX_BODY { ui::err(&t("The note is over 200 KB", "La nota pasa de 200 KB")); return 1; }
    let body = String::from_utf8_lossy(&bytes);
    let r = req("PUT", &format!("brain/notes/{}", slug_path(slug)), Some(&write_body(&body, title, tags, vis, append)));
    if !r.ok() { brain_fail(&r, slug); return 1; }
    let data = unwrap(&r);
    let note = data.get("note").filter(|v| !v.is_null()).cloned().unwrap_or(data);
    let saved = s(&note, &["slug"]);
    let shown = if saved.is_empty() { slug.to_string() } else { saved };
    let saved_vis = s(&note, &["visibility"]);
    let is_private = (if saved_vis.is_empty() { vis } else { saved_vis.as_str() }) == "private";
    if append {
        let p = if is_private { t(" (private)", " (privada)") } else { String::new() };
        ui::ok(&if is_es() { format!("Agregado a {shown}{p}") } else { format!("Appended to {shown}{p}") });
    } else if is_private {
        ui::ok(&if is_es() { format!("Guardada {shown} (privada)") } else { format!("Saved {shown} (private)") });
    } else {
        ui::ok(&if is_es() { format!("Guardada {shown}") } else { format!("Saved {shown}") });
    }
    0
}

pub fn hf_brain_rm(slug: &str, scope: &str, yes: bool) -> i32 {
    if slug.is_empty() {
        ui::err(&t("Usage: hiveflow brain rm <slug> [--private|--org] [-y]", "Uso: hiveflow brain rm <slug> [--private|--org] [-y]"));
        return 1;
    }
    let q = if matches!(scope, "private" | "org") { format!("?scope={scope}") } else { String::new() };
    if !yes {
        // `read -p` solo muestra el aviso con una terminal delante (y va a stderr).
        if std::io::stdin().is_terminal() {
            eprint!("  {}", if is_es() { format!("¿Borrar la nota {slug}? [s/N] ") } else { format!("Delete note {slug}? [y/N] ") });
        }
        let ans = read_answer();
        if !matches!(ans.as_str(), "y" | "Y" | "yes" | "s" | "S" | "si" | "sí") {
            ui::dim(&t("Cancelled", "Cancelado"));
            return 1;
        }
    }
    let r = req("DELETE", &format!("brain/notes/{}{q}", slug_path(slug)), None);
    if !r.ok() { brain_fail(&r, slug); return 1; }
    ui::ok(&if is_es() { format!("Nota {slug} borrada") } else { format!("Note {slug} deleted") });
    0
}

fn degree(n: &Value) -> f64 {
    match n.get("degree") {
        Some(Value::Number(x)) => x.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub fn hf_brain_graph(scope: &str, json_out: bool) -> i32 {
    let q = if scope.is_empty() { String::new() } else { format!("?scope={scope}") };
    let r = req("GET", &format!("brain/graph{q}"), None);
    if !r.ok() { brain_fail(&r, ""); return 1; }
    let data = unwrap(&r);
    if json_out { println!("{}", pretty(&data)); return 0; }
    let nodes = arr(&data, &["nodes"]);
    let edges = arr(&data, &["edges"]);
    let folder_of = |n: &Value| s(n, &["folder"]);
    // group_by(folder) | sort_by(-count, folder)
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for n in &nodes { *counts.entry(folder_of(n)).or_default() += 1; }
    let mut fs: Vec<(String, usize)> = counts.into_iter().collect();
    fs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let named = fs.iter().filter(|(f, _)| !f.is_empty()).count();
    println!();
    let k = nodes.iter().filter(|n| is_skill(n)).count();
    let sk = if k > 0 { format!(" · {k} skills") } else { String::new() };
    println!("  {}{} · {} {}{sk} · {} {} · {named} {}{}", ui::BOLD, t("Brain graph", "Grafo del cerebro"), nodes.len() - k, t("notes", "notas"),
        edges.len(), t("links", "enlaces"), t("folders", "carpetas"), ui::RESET);
    println!();
    if nodes.is_empty() {
        println!("  {}", t("The Brain is empty", "El cerebro está vacío"));
    } else {
        println!("  {}", t("Most connected", "Más conectadas"));
        let mut hubs: Vec<&Value> = nodes.iter().filter(|n| degree(n) > 0.0).collect();
        let id_of = |n: &Value| n.get("id").map(raw).unwrap_or_else(|| "null".into());
        hubs.sort_by(|a, b| degree(b).partial_cmp(&degree(a)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| id_of(a).cmp(&id_of(b))));
        for n in hubs.iter().take(10) {
            let mark = if is_skill(n) { format!(" · {}", skill_label(n)) } else { String::new() };
            println!("    {}{} ({}){mark}", id_of(n), title_suffix(n, "id"), n.get("degree").map(raw).unwrap_or_default());
        }
        println!();
        let orphans = nodes.iter().filter(|n| degree(n) == 0.0).count();
        println!("  {}: {orphans}", t("Orphans (no links in or out)", "Huérfanas (sin enlaces)"));
        let root = t("(root)", "(raíz)");
        let list: Vec<String> = fs.iter().map(|(f, c)| format!("{} ({c})", if f.is_empty() { root.as_str() } else { f.as_str() })).collect();
        println!("  {}: {}", t("Folders", "Carpetas"), list.join(", "));
    }
    if data.get("truncated") == Some(&Value::Bool(true)) {
        println!();
        ui::dim(&t("The graph is truncated (only the most recent notes)", "El grafo viene recortado (solo las notas más recientes)"));
    }
    println!();
    0
}

pub fn hf_brain_help() {
    println!();
    println!("  {}{}{}", ui::BOLD, t("The organization's Brain", "El cerebro de la organización"), ui::RESET);
    ui::dim(&t("Markdown notes with [[links]], shared with your organization (or private with --private). \"/\" in a slug is a folder.",
        "Notas markdown con [[enlaces]], compartidas con tu organización (o privadas con --private). \"/\" en un slug es una carpeta."));
    println!();
    println!("  hiveflow brain ls [folder] [--tag t]  {}", t("list notes (all, one folder or one tag)", "lista las notas (todas, de una carpeta o de un tag)"));
    println!("  hiveflow brain search <text>          {}", t("full-text search with snippets", "búsqueda de texto con fragmentos"));
    println!("  hiveflow brain read <slug>            {}", t("a note with its links and backlinks (--raw: body only)", "una nota con sus enlaces y backlinks (--raw: solo el cuerpo)"));
    println!("  hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private] [--append]");
    println!("                                        {}", t("create or replace a note (--append: add to its end)", "crea o reemplaza una nota (--append: agrega al final)"));
    println!("  hiveflow brain rm <slug> [--private] [-y]   {}", t("delete a note (asks first unless -y)", "borra una nota (pregunta antes salvo -y)"));
    println!("  hiveflow brain graph                  {}", t("graph summary: notes, links, hubs, orphans, folders", "resumen del grafo: notas, enlaces, centrales, huérfanas, carpetas"));
    println!();
    println!("  --private / --org   {}", t("only your private notes / only the organization's (read, write, rm: which note)", "solo tus notas privadas / solo las de la organización (read, write, rm: cuál nota)"));
    println!("  --limit N           {}", t("ls and search: how many", "ls y search: cuántas"));
    println!("  --json              {}", t("raw JSON", "JSON tal cual"));
    ui::dim(&t("Organization: your active one; HIVEFLOW_ORG_ID=<id> picks another.", "Organización: la activa; HIVEFLOW_ORG_ID=<id> elige otra."));
    ui::dim(&t("skills/ holds your skills [skill], read-only: edit them in the Skills app.", "skills/ tiene tus skills [skill], de solo lectura: edítalas en la app Skills."));
    println!();
}

/// hf_brain_cmd <sub> [args…]
pub fn cmd(args: &[String]) -> i32 {
    let (mut sub, mut scope, mut yes, mut json_out, mut raw_out, mut append) = (String::new(), String::new(), false, false, false, false);
    let mut tag = String::new();
    let (mut limit, mut cursor, mut file, mut title, mut tags) = (String::new(), String::new(), String::new(), String::new(), String::new());
    let mut pos: Vec<String> = vec![];
    let mut i = 0;
    let next = |i: &mut usize| -> String { *i += 1; args.get(*i).cloned().unwrap_or_default() };
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--private" => scope = "private".into(),
            "--org" => scope = "org".into(),
            "--scope" => scope = next(&mut i),
            x if x.starts_with("--scope=") => scope = x["--scope=".len()..].to_string(),
            "--limit" | "-n" => limit = next(&mut i),
            x if x.starts_with("--limit=") => limit = x["--limit=".len()..].to_string(),
            "--cursor" => cursor = next(&mut i),
            "--file" | "-f" => file = next(&mut i),
            x if x.starts_with("--file=") => file = x["--file=".len()..].to_string(),
            "--title" | "-t" => title = next(&mut i),
            x if x.starts_with("--title=") => title = x["--title=".len()..].to_string(),
            "--tags" => tags = next(&mut i),
            x if x.starts_with("--tags=") => tags = x["--tags=".len()..].to_string(),
            "--tag" => tag = next(&mut i),
            x if x.starts_with("--tag=") => tag = x["--tag=".len()..].to_string(),
            "--append" | "-a" => append = true,
            "-y" | "--yes" => yes = true,
            "--json" => json_out = true,
            "--raw" => raw_out = true,
            "-h" | "--help" => sub = "help".into(),
            "--" => { pos.extend(args[i + 1..].iter().cloned()); break; }
            _ => { if sub.is_empty() { sub = a.to_string(); } else { pos.push(a.to_string()); } }
        }
        i += 1;
    }
    if !matches!(scope.as_str(), "" | "all" | "org" | "private") {
        ui::err(&if is_es() { format!("El alcance debe ser all, org o private (llegó '{scope}')") } else { format!("Scope must be all, org or private (got '{scope}')") });
        return 1;
    }
    if !limit.is_empty() && !limit.bytes().all(|b| b.is_ascii_digit()) {
        ui::err(&t("--limit must be a number", "--limit debe ser un número"));
        return 1;
    }
    if sub.is_empty() { sub = "help".into(); }
    if !auth::is_ok() && sub != "help" {
        ui::err(&t("Not authenticated: run 'hiveflow' and log in.", "No autenticado: ejecuta 'hiveflow' y haz login."));
        return 1;
    }
    let p0 = pos.first().cloned().unwrap_or_default();
    match sub.as_str() {
        "ls" | "list" => hf_brain_ls(&p0, &scope, &limit, &cursor, json_out, &tag),
        "search" | "find" => hf_brain_search(&pos.join(" "), &limit, json_out),
        "read" | "show" | "cat" => hf_brain_read(&p0, &scope, raw_out, json_out),
        "write" | "put" => hf_brain_write(&p0, &file, &title, &tags, &scope, append),
        "rm" | "del" | "delete" | "remove" => hf_brain_rm(&p0, &scope, yes),
        "graph" => hf_brain_graph(&scope, json_out),
        "help" => { hf_brain_help(); 0 }
        other => {
            ui::err(&if is_es() { format!("Subcomando desconocido '{other}' — mira: hiveflow brain help") } else { format!("Unknown subcommand '{other}' — see: hiveflow brain help") });
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slug_path_keeps_folders() {
        assert_eq!(slug_path("/clients/acme/"), "clients/acme");
        assert_eq!(slug_path("Mi nota"), "Mi%20nota");
        assert_eq!(slug_path("a/ñ b"), "a/%C3%B1%20b");
    }
    #[test]
    fn write_body_order_and_tags() {
        assert_eq!(write_body("x", "T", " a, ,b ", "org", false), r#"{"title":"T","body":"x","tags":["a","b"],"visibility":"org"}"#);
        assert_eq!(write_body("x", "", "", "private", false), r#"{"body":"x","visibility":"private"}"#);
        assert_eq!(write_body("x", "", "", "", false), r#"{"body":"x"}"#);
        assert_eq!(write_body("x", "", "", "", true), r#"{"body":"x","append":true}"#);
    }
}
