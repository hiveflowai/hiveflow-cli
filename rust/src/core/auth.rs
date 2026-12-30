//! Autenticación (port de lib/core/auth.sh): token por entorno, /env, login
//! por API token o device flow, logout.
use crate::core::{config, i18n::{is_es, t}, ui};
use std::sync::RwLock;

static API_URL: RwLock<Option<(String, bool)>> = RwLock::new(None);

/// HIVEFLOW_API_URL (env) > config `.api.url` > producción.
pub fn api_url() -> String {
    if let Some((u, _)) = API_URL.read().unwrap().as_ref() { return u.clone(); }
    let (u, from_env) = match std::env::var("HIVEFLOW_API_URL") {
        Ok(u) if !u.is_empty() => (u, true),
        _ => {
            let c = config::get_str(".api.url");
            (if c.is_empty() { "https://api.hiveflow.ai".into() } else { c }, false)
        }
    };
    *API_URL.write().unwrap() = Some((u.clone(), from_env));
    u
}

fn api_url_from_env() -> bool { api_url(); API_URL.read().unwrap().as_ref().map(|x| x.1).unwrap_or(false) }

pub fn set_api_url(u: &str) {
    std::env::set_var("HIVEFLOW_API_URL", u);
    *API_URL.write().unwrap() = Some((u.to_string(), true));
}

/// host[:puerto] del API actual: clave de los tokens por entorno.
pub fn api_host() -> String {
    let u = api_url();
    let h = u.split_once("://").map(|x| x.1).unwrap_or(&u);
    h.split('/').next().unwrap_or("").to_string()
}

pub fn token() -> String {
    let t = config::get_str(&format!(".auth.tokens[\"{}\"]", api_host()));
    if !t.is_empty() { return t; }
    config::get_str(".auth.token")
}

pub fn save_token(tok: &str) {
    config::set(&format!(".auth.tokens[\"{}\"]", api_host()), tok);
    config::set(".auth.token", tok);
}

pub fn method() -> String { config::get_str(".auth.method") }
pub fn email() -> String { config::get_str(".auth.email") }
pub fn is_ok() -> bool { !token().is_empty() }

/// hf_env_tag: "<entorno> · <host>".
pub fn env_tag() -> String {
    let host = api_host();
    let env = if host.starts_with("localhost") || host.starts_with("127.0.0.1") || host.starts_with("0.0.0.0") { "local" }
        else if host == "api.hiveflow.ai" { "prod" }
        else if host.contains("staging") || host.contains("dev") { "staging" }
        else { "custom" };
    format!("{env} · {host}")
}

/// /env
pub fn env_cmd(args: &[String]) -> i32 {
    let r = args.first().map(String::as_str).unwrap_or("");
    let url: String = match r {
        "" => {
            let mut src = if !config::get_str(".api.url").is_empty() { "config (/env)".to_string() } else { t("default", "por defecto") };
            if api_url_from_env() { src = "HIVEFLOW_API_URL".into(); }
            println!("  {}: {}{}{}  {}({src}){}", t("Environment", "Entorno"), ui::BOLD, env_tag(), ui::RESET, ui::DIM, ui::RESET);
            if !token().is_empty() {
                let e = email();
                ui::dim(&format!("{}{}", t("session: yes", "sesión: sí"), if e.is_empty() { String::new() } else { format!(" · {e}") }));
            } else {
                ui::dim(&t("no session here — run /login", "sin sesión aquí — haz /login"));
            }
            println!();
            ui::dim("/env prod · /env local · /env dev · /env <url|host:puerto> · /env reset");
            return 0;
        }
        "reset" => { config::del(".api.url"); "https://api.hiveflow.ai".into() }
        "prod" | "production" => { config::set(".api.url", "https://api.hiveflow.ai"); "https://api.hiveflow.ai".into() }
        "local" => "http://localhost:3001".into(),
        "dev" | "develop" | "staging" => "https://local3001.hiveflow.ai".into(),
        other => {
            let mut u = other.to_string();
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                let local = u.starts_with("localhost") || u.starts_with("127.") || u.starts_with("10.")
                    || u.starts_with("192.168.") || u.starts_with("172.") || u.contains(".local");
                u = if local { format!("http://{u}") } else { format!("https://{u}") };
            }
            u.trim_end_matches('/').to_string()
        }
    };
    if !matches!(r, "reset" | "prod" | "production") { config::set(".api.url", &url); }
    set_api_url(&url);
    ui::ok(&format!("{}: {}{}{}", t("Environment", "Entorno"), ui::BOLD, env_tag(), ui::RESET));
    if token().is_empty() {
        ui::dim(&t("no session for this environment yet: run /login (the other environments keep theirs)",
            "aún sin sesión en este entorno: haz /login (los demás conservan la suya)"));
    }
    0
}

/// Pide la identidad del token y la guarda (.auth.email/.auth.name).
pub fn fetch_identity(tok: Option<&str>) -> bool {
    let tok = tok.map(String::from).unwrap_or_else(token);
    if tok.is_empty() { return false; }
    let r = crate::core::api::client(6)
        .get(format!("{}/api/auth/cli/verify", api_url()))
        .header("Authorization", format!("Bearer {tok}"))
        .send().and_then(|r| r.json::<serde_json::Value>());
    let Ok(body) = r else { return false };
    let e = body.get("email").and_then(|v| v.as_str()).unwrap_or("");
    let n = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if !e.is_empty() { config::set(".auth.email", e); }
    if !n.is_empty() { config::set(".auth.name", n); }
    // Id del usuario de Hiveflow (si el API lo da): distinct_id de la telemetría
    let uid = ["user_id", "userId", "id", "_id"].iter()
        .find_map(|k| body.get(*k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()));
    if let Some(uid) = uid { config::set(".auth.user_id", uid); }
    !e.is_empty()
}

/// Valida contra la API; sin respuesta acepta en modo offline.
pub fn validate(tok: &str) -> bool {
    let r = crate::core::api::client(6)
        .get(format!("{}/api/auth/cli/verify", api_url()))
        .header("Authorization", format!("Bearer {tok}"))
        .send();
    let code = r.as_ref().map(|r| r.status().as_u16()).unwrap_or(0);
    match code {
        200 => true,
        401 | 403 => false,
        _ => {
            let c = if code == 0 { t("no response", "sin respuesta") } else { code.to_string() };
            let u = api_url();
            ui::warn(&if is_es() { format!("No se pudo contactar {u} (HTTP {c}). Token guardado en modo offline.") }
                     else { format!("Could not reach {u} (HTTP {c}). Token saved in offline mode.") });
            true
        }
    }
}

pub fn login() -> bool {
    println!();
    println!("  {}{}{}", ui::BOLD, t("Connect your Hiveflow account", "Conecta tu cuenta de Hiveflow"), ui::RESET);
    if !is_es() { ui::dim("¿Español? Ejecuta: HIVEFLOW_LANG=es hiveflow — o /lang es dentro del REPL"); }
    println!();
    println!("  {}", t("1) API token       — generate one at https://app.hiveflow.ai/cli-login and paste it", "1) API token       — genera uno en https://app.hiveflow.ai/cli-login y pégalo"));
    println!("  {}", t("2) Subscription    — sign in with your browser", "2) Suscripción     — inicia sesión con tu navegador"));
    println!();
    let choice = ui::read_line(&format!("  {} [1/2]: ", t("Method", "Método"))).unwrap_or_default();
    match choice.as_str() {
        "1" => {
            let tok = ui::read_secret("  Token (hf_...): ").unwrap_or_default();
            println!();
            if tok.is_empty() { ui::err(&t("Empty token.", "Token vacío.")); return false; }
            if !validate(&tok) { ui::err(&t("Token rejected by the API.", "Token rechazado por la API.")); return false; }
            save_token(&tok);
            config::set(".auth.method", "api");
            fetch_identity(Some(&tok));
            let e = email();
            ui::ok(&if is_es() { format!("Autenticado por API token{}.", if e.is_empty() { String::new() } else { format!(" como {e}") }) }
                    else { format!("Authenticated via API token{}.", if e.is_empty() { String::new() } else { format!(" as {e}") }) });
            true
        }
        "2" => device_flow(),
        _ => { ui::err(&t("Invalid option.", "Opción inválida.")); false }
    }
}

pub fn device_flow() -> bool {
    use serde_json::{json, Value};
    let base = api_url();
    let device_name = hostname_short();
    let http = crate::core::api::client(10);
    let resp = http.post(format!("{base}/api/auth/cli/device/start")).json(&json!({"device_name": device_name})).send();
    let (code, body): (u16, Value) = match resp {
        Ok(r) => { let c = r.status().as_u16(); (c, r.json().unwrap_or(Value::Null)) }
        Err(_) => (0, Value::Null),
    };
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let device_code = s("device_code");
    let user_code = s("user_code");
    let verification_url = s("verification_url");
    let interval = body.get("interval").and_then(|v| v.as_u64()).unwrap_or(3).max(1);
    let expires_in = body.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(600);
    if device_code.is_empty() || user_code.is_empty() {
        let m = match code {
            404 => if is_es() { format!("El backend en {base} aún no expone el login del CLI (HTTP 404 — ¿deploy pendiente?). Usa la opción 1 (API token).") } else { format!("The backend at {base} does not expose the CLI login yet (HTTP 404 — deploy pending?). Use option 1 (API token).") },
            0 => if is_es() { format!("No se pudo contactar {base} (sin respuesta). Revisa tu conexión o usa la opción 1 (API token).") } else { format!("Could not reach {base} (no response). Check your connection or use option 1 (API token).") },
            503 => t("The login service is busy. Try again in a few seconds.",
                     "El servicio de login está ocupado. Vuelve a intentar en unos segundos."),
            429 => t("Too many login attempts from this network. Wait a minute and try again.",
                     "Demasiados intentos de login desde esta red. Espera un minuto y vuelve a intentar."),
            c => {
                // El backend manda el motivo en `message` (o `error`): mostrarlo en vez de solo el código
                let why = [s("message"), s("error")].into_iter().map(|m| m.trim().trim_end_matches('.').to_string()).find(|m| !m.is_empty()).map(|m| format!(": {m}")).unwrap_or_default();
                if is_es() { format!("No se pudo iniciar el login (HTTP {c} de {base}){why}. Usa la opción 1 (API token).") } else { format!("Could not start the login (HTTP {c} from {base}){why}. Use option 1 (API token).") }
            }
        };
        ui::err(&m);
        return false;
    }
    println!();
    println!("  {}  {}{user_code}{}", t("Your pairing code:", "Tu código de vinculación:"), ui::BOLD, ui::RESET);
    println!();
    if open_browser(&verification_url) {
        ui::info(&t("Browser opened. Check that the code matches and press Authorize.", "Se abrió el navegador. Verifica que el código coincida y pulsa Autorizar."));
    } else {
        println!("  {}", t("No browser available. Open this URL on any device:", "No hay navegador disponible. Abre esta URL en cualquier dispositivo:"));
        println!();
        println!("    {}{verification_url}{}", ui::BOLD, ui::RESET);
        println!();
        println!("  {}", t("and enter the code above.", "e introduce el código de arriba."));
    }
    ui::dim(&t("Waiting for authorization (Ctrl+C to cancel)...", "Esperando autorización (Ctrl+C para cancelar)..."));
    let mut waited = 0;
    while waited < expires_in {
        std::thread::sleep(std::time::Duration::from_secs(interval));
        waited += interval;
        let r: Value = http.post(format!("{base}/api/auth/cli/device/poll")).json(&json!({"device_code": device_code}))
            .send().and_then(|r| r.json()).unwrap_or(Value::Null);
        match r.get("status").and_then(|v| v.as_str()).unwrap_or("") {
            "approved" => {
                let tok = r.get("token").and_then(|v| v.as_str()).unwrap_or("");
                if tok.is_empty() { ui::err(&t("The backend approved but returned no token. Try again.", "El backend aprobó pero no entregó token. Reintenta.")); return false; }
                save_token(tok);
                config::set(".auth.method", "subscription");
                fetch_identity(Some(tok));
                let e = email();
                let as_e = if e.is_empty() { String::new() } else if is_es() { format!(" como {e}") } else { format!(" as {e}") };
                ui::ok(&if is_es() { format!("CLI autorizado{as_e} — conectado como este dispositivo ({device_name}).") } else { format!("CLI authorized{as_e} — connected as this device ({device_name}).") });
                return true;
            }
            "denied" => { ui::err(&t("Request denied from the web.", "Solicitud rechazada desde la web.")); return false; }
            "expired" => { ui::err(&t("The code expired. Try logging in again.", "El código expiró. Vuelve a intentar el login.")); return false; }
            _ => {}
        }
    }
    ui::err(&t("Timed out waiting. Try logging in again.", "Tiempo de espera agotado. Vuelve a intentar el login."));
    false
}

pub fn hostname_short() -> String {
    // Windows: `hostname -s` no existe (hostname.exe no acepta opciones).
    let h = if cfg!(windows) {
        crate::core::sys::hostname().split('.').next().unwrap_or("").to_string()
    } else {
        std::process::Command::new("hostname").arg("-s").output().ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    };
    if h.is_empty() { "terminal".into() } else { h }
}

pub fn open_browser(url: &str) -> bool { crate::core::sys::open_url(url) }

pub fn logout() {
    config::del(".auth");
    ui::ok(&t("Logged out.", "Sesión cerrada."));
}

/// Garantiza auth antes del REPL.
pub fn ensure() -> bool {
    if is_ok() {
        let m = method();
        let mut e = email();
        if e.is_empty() { fetch_identity(None); e = email(); }
        let m = if m.is_empty() { "api".to_string() } else { m };
        ui::dim(&if is_es() {
            format!("Sesión{} ({m}) · /logout para cambiar de cuenta", if e.is_empty() { String::new() } else { format!(" de {e}") })
        } else {
            format!("Signed in{} ({m}) · /logout to switch accounts", if e.is_empty() { String::new() } else { format!(" as {e}") })
        });
        return true;
    }
    login()
}
