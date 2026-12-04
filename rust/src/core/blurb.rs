//! Port de lib/core/blurb.sh — Blurb, la mascota física de HiveFlow (placa RP2350).
//!   hiveflow blurb status | emotion <nombre> [ms] | state <nombre> | send '<json>' | list
//! Habla con el blurb-bridge local (http://127.0.0.1:4243); sin bridge escribe directo
//! al puerto serie USB de la placa (una línea JSON por mensaje).
//!
//! `HF_BLURB_DEVS` (lista separada por ':') reemplaza los puertos candidatos; es solo
//! para pruebas, para no tocar nunca una placa real.
use crate::core::i18n::{is_es, t};
use std::io::Write;
use std::time::Duration;

pub const EMOTIONS: &str = "normal happy glee excited proud love shy sad crying worried scared frustrated annoyed angry furious disgusted unimpressed bored tired sleepy sleeping closed focused determined suspicious skeptic squint curious confused thinking surprised awe mischievous embarrassed dizzy dead";
pub const STATES: &str = "idle running thinking listening speaking success error offline low-credits paused loading saving waiting not-found crashed";

/// HF_BLURB_URL: HIVEFLOW_BLURB_URL o http://127.0.0.1:${BLURB_BRIDGE_PORT:-4243}
pub fn url() -> String {
    match std::env::var("HIVEFLOW_BLURB_URL") {
        Ok(u) if !u.is_empty() => u,
        _ => format!("http://127.0.0.1:{}", std::env::var("BLURB_BRIDGE_PORT").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| "4243".into())),
    }
}

/// hf_blurb_port: primer /dev/cu.usbmodem* o /dev/ttyACM* que exista.
pub fn port() -> Option<String> {
    if let Ok(list) = std::env::var("HF_BLURB_DEVS") {
        return list.split(':').filter(|p| !p.is_empty()).find(|p| std::path::Path::new(p).exists()).map(String::from);
    }
    for (dir, prefix) in [("/dev", "cu.usbmodem"), ("/dev", "ttyACM")] {
        let mut hits: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten()
            .filter_map(|e| e.file_name().to_str().map(String::from))
            .filter(|n| n.starts_with(prefix)).collect();
        hits.sort();
        if let Some(h) = hits.first() { return Some(format!("{dir}/{h}")); }
    }
    None
}

/// hf_blurb_send <json>: primero el bridge, si no el puerto serie.
pub fn send(json: &str) -> i32 {
    let base = url();
    let r = crate::core::api::client(2).post(format!("{base}/send")).header("Content-Type", "application/json").body(json.to_string()).send();
    if let Ok(r) = r {
        let out = r.text().unwrap_or_default();
        if !out.is_empty() { println!("{out}"); return 0; }
    }
    let Some(dev) = port() else {
        eprintln!("{}", if is_es() { format!("blurb: no hay bridge en {base} ni placa por USB") } else { format!("blurb: no bridge on {base} and no board on USB") });
        return 1;
    };
    if which::which("stty").is_ok() {
        let quiet = |a: &str| std::process::Command::new("stty").args([a, &dev, "115200", "raw", "-echo"])
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        let _ = quiet("-f") || quiet("-F");
    }
    match std::fs::OpenOptions::new().write(true).truncate(true).create(false).open(&dev).and_then(|mut f| writeln!(f, "{json}")) {
        Ok(_) => { println!("{{\"ok\":true,\"via\":\"{dev}\"}}"); 0 }
        Err(e) => { eprintln!("{dev}: {e}"); 1 }
    }
}

/// `curl … /status | jq .`: cada valor JSON con sangría; error si no es JSON.
fn jq_pretty(body: &str) -> Option<String> {
    let mut out = vec![];
    for v in serde_json::Deserializer::from_str(body).into_iter::<serde_json::Value>() {
        out.push(crate::core::memory::pretty(&v.ok()?));
    }
    Some(out.join("\n"))
}

/// hf_blurb
pub fn cmd(args: &[String]) -> i32 {
    let a1 = args.get(1).cloned().unwrap_or_default();
    match args.first().map(String::as_str).unwrap_or("") {
        "status" => {
            let body = crate::core::api::client(2).get(format!("{}/status", url())).timeout(Duration::from_secs(2)).send()
                .and_then(|r| r.text()).unwrap_or_default();
            // Como en bash: sin respuesta, `jq .` recibe nada y sale 0 sin imprimir.
            match jq_pretty(&body) {
                Some(p) => { if !p.is_empty() { println!("{p}"); } 0 }
                None => {
                    match port() { Some(d) => println!("{{\"bridge\":false,\"board\":\"{d}\"}}"), None => println!("{{\"bridge\":false,\"board\":null}}") }
                    0
                }
            }
        }
        "emotion" => {
            if a1.is_empty() { eprintln!("{}", t("usage: hiveflow blurb emotion <name> [ms]", "uso: hiveflow blurb emotion <nombre> [ms]")); return 1; }
            let ms = args.get(2).filter(|m| !m.is_empty()).cloned().unwrap_or_else(|| "3000".into());
            send(&format!("{{\"t\":\"emotion\",\"v\":\"{a1}\",\"ms\":{ms}}}"))
        }
        "state" => {
            if a1.is_empty() { eprintln!("{}", t("usage: hiveflow blurb state <name>", "uso: hiveflow blurb state <nombre>")); return 1; }
            send(&format!("{{\"t\":\"state\",\"v\":\"{a1}\"}}"))
        }
        "send" => {
            if a1.is_empty() { eprintln!("usage: hiveflow blurb send '<json>'"); return 1; }
            send(&a1)
        }
        "list" => {
            println!("emotions: {EMOTIONS}");
            println!("states:   {STATES}");
            0
        }
        _ => {
            println!("{}", t("Blurb — HiveFlow's physical mascot", "Blurb — la mascota física de HiveFlow"));
            println!("  hiveflow blurb status");
            println!("  hiveflow blurb emotion <name> [ms]");
            println!("  hiveflow blurb state <name>");
            println!("  hiveflow blurb send '<json>'");
            println!("  hiveflow blurb list");
            println!("{}", t("Bridge: npx @hiveflow/blurb-bridge (or the desktop app → Settings → Hardware).", "Bridge: npx @hiveflow/blurb-bridge (o la app de escritorio → Ajustes → Hardware)."));
            0
        }
    }
}
