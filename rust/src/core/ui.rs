//! Colores, banner y helpers de salida (port de lib/core/ui.sh).
use crate::core::{config, i18n};
use std::io::{IsTerminal, Read, Write};

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[2m";
pub const YELLOW: &str = "\x1b[33m";
pub const GREEN: &str = "\x1b[32m";
pub const RED: &str = "\x1b[31m";
pub const CYAN: &str = "\x1b[36m";
pub const HONEY: &str = "\x1b[38;5;214m";

pub fn ok(msg: &str) { println!("  {GREEN}✓{RESET} {msg}"); }
pub fn err(msg: &str) { eprintln!("  {RED}✗{RESET} {msg}"); }
pub fn info(msg: &str) { println!("  {CYAN}›{RESET} {msg}"); }
pub fn warn(msg: &str) { println!("  {YELLOW}!{RESET} {msg}"); }
pub fn dim(msg: &str) { println!("  {DIM}{msg}{RESET}"); }

pub fn banner() {
    let truecolor = matches!(std::env::var("COLORTERM").as_deref(), Ok("truecolor") | Ok("24bit"));
    let (p, c): ([&str; 6], [&str; 6]) = if truecolor {
        (
            ["\x1b[38;2;167;139;250m", "\x1b[38;2;147;122;240m", "\x1b[38;2;127;106;231m", "\x1b[38;2;107;89;221m", "\x1b[38;2;87;72;212m", "\x1b[38;2;67;56;202m"],
            ["\x1b[38;2;34;211;238m", "\x1b[38;2;28;195;230m", "\x1b[38;2;21;179;222m", "\x1b[38;2;15;164;215m", "\x1b[38;2;8;148;207m", "\x1b[38;2;2;132;199m"],
        )
    } else {
        (
            ["\x1b[38;5;183m", "\x1b[38;5;141m", "\x1b[38;5;135m", "\x1b[38;5;99m", "\x1b[38;5;63m", "\x1b[38;5;57m"],
            ["\x1b[38;5;51m", "\x1b[38;5;45m", "\x1b[38;5;39m", "\x1b[38;5;38m", "\x1b[38;5;33m", "\x1b[38;5;32m"],
        )
    };
    let rows = [
        ("  ██╗  ██╗██╗██╗   ██╗███████╗███████╗██╗      ██████╗ ██╗    ██╗   ", " ██████╗██╗     ██╗"),
        ("  ██║  ██║██║██║   ██║██╔════╝██╔════╝██║     ██╔═══██╗██║    ██║   ", "██╔════╝██║     ██║"),
        ("  ███████║██║██║   ██║█████╗  █████╗  ██║     ██║   ██║██║ █╗ ██║   ", "██║     ██║     ██║"),
        ("  ██╔══██║██║╚██╗ ██╔╝██╔══╝  ██╔══╝  ██║     ██║   ██║██║███╗██║   ", "██║     ██║     ██║"),
        ("  ██║  ██║██║ ╚████╔╝ ███████╗██║     ███████╗╚██████╔╝╚███╔███╔╝   ", "╚██████╗███████╗██║"),
        ("  ╚═╝  ╚═╝╚═╝  ╚═══╝  ╚══════╝╚═╝     ╚══════╝ ╚═════╝  ╚══╝╚══╝    ", " ╚═════╝╚══════╝╚═╝"),
    ];
    println!();
    for (i, (a, b)) in rows.iter().enumerate() {
        println!("{BOLD}{}{a}{}{b}{RESET}", p[i], c[i]);
    }
    println!();
    println!(
        "  {BOLD}🐝 Hiveflow CLI{RESET} {DIM}v{}{RESET} — {}",
        crate::VERSION,
        i18n::t("AI coding CLI orchestrator", "orquestador de AI coding CLIs")
    );
    println!(
        "  {DIM}{}{RESET}",
        i18n::t("claude · gemini · codex · aider — one entry point", "claude · gemini · codex · aider — un solo punto de entrada")
    );
    println!();
}

pub fn welcome() {
    banner();
    let mut label = std::env::var("HIVEFLOW_USER").unwrap_or_default();
    if label.is_empty() { label = config::get_str(".auth.name"); }
    if label.is_empty() { label = config::get_str(".auth.email"); }
    if !label.is_empty() {
        println!("  {} {BOLD}{label}{RESET} 👋", i18n::t("Welcome back,", "Bienvenido de nuevo,"));
    } else {
        println!("  {BOLD}{}{RESET} 👋", i18n::t("Welcome to Hiveflow", "Bienvenido a Hiveflow"));
    }
    println!();
}

/// hf_pick: selector con flechas. Sin TTY elige el primero (scripts no se bloquean).
/// Devuelve el índice elegido, o None si se canceló.
pub fn pick(title: &str, labels: &[String]) -> Option<usize> {
    if labels.is_empty() { return None; }
    if !std::io::stdin().is_terminal() { return Some(0); }
    use crossterm::event::{read, Event, KeyCode, KeyEventKind};
    use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
    let total = labels.len();
    let rows = total + 2;
    let mut out = std::io::stdout();
    let mut sel = 0usize;
    let _ = write!(out, "\x1b[?25l");
    for _ in 0..rows { let _ = writeln!(out); }
    let _ = write!(out, "\x1b[{rows}A");
    let _ = enable_raw_mode();
    let mut choice = None;
    loop {
        let _ = write!(out, "\r\x1b[K  \x1b[1m{title}\x1b[0m\r\n");
        for (i, l) in labels.iter().enumerate() {
            let _ = write!(out, "\x1b[K");
            if i == sel { let _ = write!(out, "  \x1b[38;5;99m❯ {l}\x1b[0m\r\n"); } else { let _ = write!(out, "    {l}\r\n"); }
        }
        let _ = write!(out, "\x1b[K  \x1b[2m{}\x1b[0m", i18n::t("↑↓ move · enter select · esc cancel", "↑↓ mover · enter elegir · esc cancelar"));
        let _ = out.flush();
        match read() {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                KeyCode::Enter => { choice = Some(sel); break; }
                KeyCode::Esc => break,
                KeyCode::Up => { if sel > 0 { sel -= 1; } }
                KeyCode::Down => { if sel + 1 < total { sel += 1; } }
                KeyCode::Char('c') if k.modifiers.contains(crossterm::event::KeyModifiers::CONTROL) => break,
                _ => {}
            },
            Ok(_) => {}
            Err(_) => break,
        }
        let _ = write!(out, "\r\x1b[{}A", rows - 1);
    }
    let _ = disable_raw_mode();
    let _ = write!(out, "\r\x1b[{}A\x1b[J\x1b[?25h", rows - 1);
    let _ = out.flush();
    choice
}

pub fn links_supported() -> bool {
    match std::env::var("HF_LINKS").as_deref() {
        Ok("0") => return false,
        Ok("1") => return true,
        _ => {}
    }
    if matches!(std::env::var("TERM_PROGRAM").as_deref(), Ok("iTerm.app" | "vscode" | "WezTerm" | "ghostty" | "Hyper")) { return true; }
    std::env::var("KITTY_WINDOW_ID").map(|v| !v.is_empty()).unwrap_or(false)
        || std::env::var("WT_SESSION").map(|v| !v.is_empty()).unwrap_or(false)
}

pub fn link(url: &str, text: Option<&str>) -> String {
    let text = text.unwrap_or(url);
    if links_supported() { format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\") } else { url.to_string() }
}

pub fn linkify(s: &str) -> String {
    if !links_supported() { return s.to_string(); }
    let re = regex::Regex::new(r#"(https?://[^ \t<>"')\]]+)"#).unwrap();
    re.replace_all(s, "\x1b]8;;$1\x1b\\$1\x1b]8;;\x1b\\").to_string()
}

/// `read -r -p prompt`: lee una línea de stdin (sin el salto). Como `read -p`, el
/// prompt va a stderr y solo si stdin es una terminal.
pub fn read_line(prompt: &str) -> Option<String> {
    if std::io::stdin().is_terminal() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
    }
    let mut s = String::new();
    match std::io::stdin().read_line(&mut s) {
        Ok(0) => None,
        Ok(_) => Some(s.trim_end_matches(['\n', '\r']).to_string()),
        Err(_) => None,
    }
}

/// `read -r -s -p prompt`: sin eco si hay TTY.
pub fn read_secret(prompt: &str) -> Option<String> {
    if !std::io::stdin().is_terminal() { return read_line(prompt); }
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let _ = crossterm::terminal::enable_raw_mode();
    let mut s = String::new();
    let mut buf = [0u8; 1];
    let mut stdin = std::io::stdin();
    while let Ok(1) = stdin.read(&mut buf) {
        match buf[0] {
            b'\r' | b'\n' => break,
            3 => { s.clear(); break; }
            127 | 8 => { s.pop(); }
            b => s.push(b as char),
        }
    }
    let _ = crossterm::terminal::disable_raw_mode();
    Some(s)
}
