//! Helpers compartidos por las tools (equivalentes nativos de lo que en bash
//! hacían jq, `cd … && pwd -P`, `mktemp`, `[[ x == $pat ]]` y el watchdog de
//! bash_exec/subagent).
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ───────────────────────── jq ─────────────────────────

/// Render de `jq -r`: strings tal cual, el resto como JSON (objetos/arrays con
/// la indentación de jq: 2 espacios).
pub fn jq_raw(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string_pretty(v).unwrap_or_default(),
        other => other.to_string(),
    }
}

/// `$(…)` quita TODOS los saltos de línea finales.
pub fn strip_trailing_newlines(s: &str) -> String { s.trim_end_matches('\n').to_string() }

fn truthy(v: &Value) -> bool { !matches!(v, Value::Null | Value::Bool(false)) }

/// `x=$(echo "$input" | jq -re '.key')`: None si falta, es null o false (jq -e falla).
pub fn jq_re(input: &Value, key: &str) -> Option<String> {
    let v = input.as_object()?.get(key)?;
    if !truthy(v) { return None; }
    Some(strip_trailing_newlines(&jq_raw(v)))
}

/// `x=$(echo "$input" | jq -r '.key // <default>')`. Si el input no es objeto jq
/// falla y el resultado es "" (igual que en bash).
pub fn jq_default(input: &Value, key: &str, default: &str) -> String {
    let Some(o) = input.as_object() else { return String::new() };
    match o.get(key) {
        Some(v) if truthy(v) => strip_trailing_newlines(&jq_raw(v)),
        _ => default.to_string(),
    }
}

/// `[[ "$s" =~ ^[1-9][0-9]*$ ]]`
pub fn is_pos_int(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && (b'1'..=b'9').contains(&b[0]) && b.iter().all(|c| c.is_ascii_digit())
}

/// `[[ "$s" =~ ^[0-9]+$ ]]`
pub fn is_uint(s: &str) -> bool { !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) }

/// Comparación numérica de bash sobre un string ya validado como entero.
pub fn num(s: &str) -> u128 { s.parse::<u128>().unwrap_or(u128::MAX) }

// ───────────────────────── rutas ─────────────────────────

/// POSIX dirname.
pub fn dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() { return if p.is_empty() { ".".into() } else { "/".into() }; }
    match t.rfind('/') {
        None => ".".into(),
        Some(i) => {
            let d = t[..i].trim_end_matches('/');
            if d.is_empty() { "/".into() } else { d.to_string() }
        }
    }
}

/// POSIX basename.
pub fn basename(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() { return if p.is_empty() { String::new() } else { "/".into() }; }
    match t.rfind('/') { None => t.to_string(), Some(i) => t[i + 1..].to_string() }
}

pub fn access(p: &str, mode: i32) -> bool { crate::core::sys::access(p, mode) }

/// `[ -L p ]`
pub fn is_symlink(p: &str) -> bool { std::fs::symlink_metadata(p).map(|m| m.file_type().is_symlink()).unwrap_or(false) }
/// `[ -e p ]`
pub fn exists(p: &str) -> bool { std::fs::metadata(p).is_ok() }
/// `[ -d p ]`
pub fn is_dir(p: &str) -> bool { std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false) }
/// `[ -f p ]`
pub fn is_file(p: &str) -> bool { std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false) }
/// `[ -r p ]`
pub fn readable(p: &str) -> bool { access(p, crate::core::sys::R_OK) }
/// `[ -w p ]`
pub fn writable(p: &str) -> bool { access(p, crate::core::sys::W_OK) }
/// `[ -x p ]`
pub fn executable(p: &str) -> bool { access(p, crate::core::sys::X_OK) }

/// `$(cd "$dir" 2>/dev/null && pwd -P)`
pub fn cd_pwd_p(dir: &str) -> Option<String> {
    if !is_dir(dir) || !executable(dir) { return None; }
    std::fs::canonicalize(dir).ok().map(|p| p.to_string_lossy().into_owned())
}

/// `$(cd "$PWD" && pwd -P)`
pub fn real_pwd() -> String {
    std::env::current_dir()
        .and_then(std::fs::canonicalize)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `real_path="$parent/$(basename "$path")"` con parent = `cd "$(dirname "$path")" && pwd -P`.
/// Devuelve (parent, real_path) o None si el padre no se puede resolver.
pub fn resolve_in_parent(path: &str) -> Option<(String, String)> {
    let parent = cd_pwd_p(&dirname(path))?;
    let real = format!("{}/{}", parent, basename(path));
    Some((parent, real))
}

/// `case "$real" in "$pwd"|"$pwd"/*)`
pub fn inside(real: &str, pwd: &str) -> bool {
    real == pwd || real.starts_with(&format!("{pwd}/"))
}

// ───────────────────────── mktemp / cp -p ─────────────────────────

fn rand_suffix() -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let u = uuid::Uuid::new_v4();
    u.as_bytes().iter().take(6).map(|b| A[(*b as usize) % A.len()] as char).collect()
}

/// `mktemp "<prefix>.XXXXXX"` / `mktemp "<template-sin-XXXXXX>"`: archivo nuevo 0600.
pub fn mktemp_file(prefix: &str) -> std::io::Result<String> {
    for _ in 0..100 {
        let p = format!("{prefix}{}", rand_suffix());
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
        match o.open(&p) {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("mktemp: too many collisions"))
}

/// `mktemp -d "<prefix>XXXXXX"`: directorio nuevo 0700.
pub fn mktemp_dir(prefix: &str) -> std::io::Result<String> {
    for _ in 0..100 {
        let p = format!("{prefix}{}", rand_suffix());
        #[allow(unused_mut)]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        { use std::os::unix::fs::DirBuilderExt; b.mode(0o700); }
        match b.create(&p) {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("mktemp: too many collisions"))
}

/// `cp -p src dst`: contenido + permisos + fechas.
pub fn cp_p(src: &str, dst: &str) -> std::io::Result<()> {
    std::fs::copy(src, dst)?;
    let m = std::fs::metadata(src)?;
    let f = std::fs::OpenOptions::new().write(true).open(dst)?;
    let mut t = std::fs::FileTimes::new();
    if let Ok(a) = m.accessed() { t = t.set_accessed(a); }
    if let Ok(md) = m.modified() { t = t.set_modified(md); }
    f.set_times(t)
}

/// Directorio de backups de write_file/edit_file:
/// `${CODER_BACKUP_DIR:-$CONFIG_DIR/backups}`.
pub fn backup_root() -> String {
    match std::env::var("CODER_BACKUP_DIR") {
        Ok(d) if !d.is_empty() => d,
        _ => format!("{}/backups", crate::agent::permissions::coder_config_dir()),
    }
}

/// Crea `<root>/<YYYYmmdd-HHMMSS>-XXXXXX/` y copia ahí el archivo con cp -p.
/// Err = mensaje (sin el prefijo de la tool).
pub fn make_backup(real_path: &str) -> Result<String, String> {
    let root = backup_root();
    if std::fs::create_dir_all(&root).is_err() {
        return Err(format!("cannot create backup root: {root}"));
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let Ok(sub) = mktemp_dir(&format!("{root}/{stamp}-")) else {
        return Err(format!("cannot create backup subdir under {root}"));
    };
    let bp = format!("{sub}/{}", basename(real_path));
    if cp_p(real_path, &bp).is_err() {
        return Err(format!("backup copy failed: {real_path} -> {bp}"));
    }
    Ok(bp)
}

// ───────────────────────── patrones de bash ─────────────────────────

/// `[[ "$s" == $pattern ]]` sin extglob (y fnmatch(3) sin flags, que es lo que
/// usa `find -name/-path`): `*` (incluye `/`), `?`, `[...]` con `!`/`^`, rangos y
/// clases `[:alpha:]`, y `\` escapa el siguiente carácter.
pub fn glob_match(pattern: &str, s: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = s.chars().collect();
    match_from(&p, 0, &t, 0)
}

/// Variante sin distinción de mayúsculas (find -iname / -ipath).
pub fn glob_match_ci(pattern: &str, s: &str) -> bool {
    glob_match(&pattern.to_lowercase(), &s.to_lowercase())
}

fn match_from(p: &[char], mut pi: usize, t: &[char], mut ti: usize) -> bool {
    // backtracking clásico de `*`
    let mut star: Option<(usize, usize)> = None;
    loop {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    while pi < p.len() && p[pi] == '*' { pi += 1; }
                    if pi == p.len() { return true; }
                    star = Some((pi, ti));
                    continue;
                }
                '?' if ti < t.len() => { pi += 1; ti += 1; continue; }
                '[' if ti < t.len() => {
                    if let Some((ok, len)) = bracket(&p[pi..], t[ti]) {
                        if ok { pi += len; ti += 1; continue; }
                    } else if t[ti] == '[' { pi += 1; ti += 1; continue; }
                }
                '\\' if pi + 1 < p.len() && ti < t.len() && p[pi + 1] == t[ti] => { pi += 2; ti += 1; continue; }
                '\\' if pi + 1 == p.len() && ti < t.len() && t[ti] == '\\' => { pi += 1; ti += 1; continue; }
                c if c != '*' && c != '?' && c != '[' && c != '\\' && ti < t.len() && c == t[ti] => { pi += 1; ti += 1; continue; }
                _ => {}
            }
        } else if ti == t.len() {
            return true;
        }
        match star {
            Some((sp, st)) if st < t.len() => { star = Some((sp, st + 1)); pi = sp; ti = st + 1; }
            _ => return false,
        }
    }
}

/// Evalúa una expresión `[...]` al inicio de `p` contra `c`.
/// None si no está bien cerrada (entonces `[` es literal).
fn bracket(p: &[char], c: char) -> Option<(bool, usize)> {
    let mut i = 1;
    let neg = i < p.len() && (p[i] == '!' || p[i] == '^');
    if neg { i += 1; }
    let mut matched = false;
    let mut first = true;
    loop {
        if i >= p.len() { return None; }
        let ch = p[i];
        if ch == ']' && !first { i += 1; break; }
        first = false;
        if ch == '[' && i + 1 < p.len() && p[i + 1] == ':' {
            // clase [:name:]
            let rest: String = p[i + 2..].iter().collect();
            if let Some(end) = rest.find(":]") {
                let name = &rest[..end];
                if class_match(name, c) { matched = true; }
                i += 2 + name.chars().count() + 2;
                continue;
            }
        }
        let (lo, adv) = if ch == '\\' && i + 1 < p.len() { (p[i + 1], 2) } else { (ch, 1) };
        i += adv;
        if i + 1 < p.len() && p[i] == '-' && p[i + 1] != ']' {
            let (hi, adv2) = if p[i + 1] == '\\' && i + 2 < p.len() { (p[i + 2], 3) } else { (p[i + 1], 2) };
            i += adv2;
            if lo <= c && c <= hi { matched = true; }
        } else if lo == c {
            matched = true;
        }
    }
    Some((matched != neg, i))
}

fn class_match(name: &str, c: char) -> bool {
    match name {
        "alpha" => c.is_alphabetic(),
        "digit" => c.is_ascii_digit(),
        "alnum" => c.is_alphanumeric(),
        "upper" => c.is_uppercase(),
        "lower" => c.is_lowercase(),
        "space" => c.is_whitespace(),
        "blank" => c == ' ' || c == '\t',
        "punct" => c.is_ascii_punctuation(),
        "print" => !c.is_control(),
        "graph" => !c.is_control() && !c.is_whitespace(),
        "cntrl" => c.is_control(),
        "xdigit" => c.is_ascii_hexdigit(),
        "word" => c.is_alphanumeric() || c == '_',
        _ => false,
    }
}

// ───────────────────────── salida truncada ─────────────────────────

/// `_bash_exec_truncate` / `_subagent_truncate` / `_web_fetch_truncate_string`:
/// corta a `max` bytes y añade `\n[...truncated N of M bytes...]\n`.
pub fn truncate_bytes(mut b: Vec<u8>, max: usize) -> Vec<u8> {
    let size = b.len();
    if size <= max { return b; }
    b.truncate(max);
    b.extend_from_slice(format!("\n[...truncated {} of {} bytes...]\n", size - max, size).as_bytes());
    b
}

/// `_bash_exec_emit_section`: `--- label ---` + contenido crudo (o `(empty)`).
pub fn emit_section(out: &mut String, label: &str, content: &[u8]) {
    out.push_str(&format!("--- {label} ---\n"));
    if content.is_empty() { out.push_str("(empty)\n"); } else { out.push_str(&String::from_utf8_lossy(content)); }
}

// ───────────────────────── proceso con watchdog ─────────────────────────

pub struct RunResult {
    pub exit: i32,
    pub timed_out: bool,
    pub duration: u64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn epoch_secs() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

pub fn exit_code(st: std::process::ExitStatus) -> i32 { crate::core::sys::exit_code(st) }

/// Corre `cmd` en segundo plano con stdin=/dev/null (como `cmd &` en bash no
/// interactivo), stdout/stderr a archivos temporales y un watchdog: al pasar
/// `timeout` segundos manda SIGTERM, espera `grace` y luego SIGKILL.
/// `live`: además copia stdout/stderr del hijo a nuestro stderr en vivo
/// (CODER_TOOL_LIVE_STREAM=1). Err = el spawn falló.
pub fn run_with_watchdog(mut cmd: std::process::Command, timeout: u64, grace: u64, live: bool) -> std::io::Result<RunResult> {
    use std::process::Stdio;
    use wait_timeout::ChildExt;
    cmd.stdin(Stdio::null());
    let start = epoch_secs();
    let (mut child, out_f, err_f, readers) = if live {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        let so = child.stdout.take().unwrap();
        let se = child.stderr.take().unwrap();
        let tee = |mut r: Box<dyn std::io::Read + Send>| {
            std::thread::spawn(move || {
                let mut acc = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    match r.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            acc.extend_from_slice(&buf[..n]);
                            let mut e = std::io::stderr().lock();
                            let _ = e.write_all(&buf[..n]);
                            let _ = e.flush();
                        }
                    }
                }
                acc
            })
        };
        let h1 = tee(Box::new(so));
        let h2 = tee(Box::new(se));
        (child, None, None, Some((h1, h2)))
    } else {
        let out_f = tempfile::tempfile()?;
        let err_f = tempfile::tempfile()?;
        cmd.stdout(Stdio::from(out_f.try_clone()?)).stderr(Stdio::from(err_f.try_clone()?));
        let child = cmd.spawn()?;
        (child, Some(out_f), Some(err_f), None)
    };
    let mut timed_out = false;
    let status = match child.wait_timeout(Duration::from_secs(timeout))? {
        Some(st) => st,
        None => {
            timed_out = true;
            let pid = child.id();
            crate::core::sys::terminate(pid);
            let st = if grace > 0 { child.wait_timeout(Duration::from_secs(grace))? } else { child.try_wait()? };
            match st {
                Some(st) => st,
                None => { crate::core::sys::kill_hard(pid); child.wait()? }
            }
        }
    };
    let (stdout, stderr) = if let Some((h1, h2)) = readers {
        (h1.join().unwrap_or_default(), h2.join().unwrap_or_default())
    } else {
        (read_all(out_f.unwrap()), read_all(err_f.unwrap()))
    };
    Ok(RunResult { exit: exit_code(status), timed_out, duration: epoch_secs().saturating_sub(start), stdout, stderr })
}

fn read_all(mut f: std::fs::File) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut v = Vec::new();
    let _ = f.seek(SeekFrom::Start(0));
    let _ = f.read_to_end(&mut v);
    v
}

/// ¿Existe `name` como ejecutable en PATH? (`command -v name`)
pub fn in_path(name: &str) -> bool { which::which(name).is_ok() }

pub fn path_str(p: &Path) -> String { p.to_string_lossy().into_owned() }

// ───────────────────────── soporte de pruebas ─────────────────────────

/// Escribe directo al fd 2 (sin el `eprint!` que el arnés de tests captura).
pub fn eprint_raw(s: &str) {
    use std::io::Write;
    let _ = std::io::stderr().write_all(s.as_bytes());
}

#[cfg(test)]
pub mod testing {
    //! Las pruebas cambian cwd y variables de entorno (estado global del
    //! proceso): se serializan con un candado y restauran todo al terminar.
    use std::sync::Mutex;
    #[cfg(unix)]
    use std::sync::MutexGuard;

    /// Un solo candado para todas las pruebas que tocan cwd o env (también
    /// `tool_calling::test_env_lock`): si cada grupo tuviera el suyo, se pisan.
    pub static LOCK: Mutex<()> = Mutex::new(());

    #[cfg(unix)]
    pub struct Sandbox {
        _g: MutexGuard<'static, ()>,
        pub dir: tempfile::TempDir,
        old_cwd: std::path::PathBuf,
        old_env: Vec<(String, Option<String>)>,
        old_stdin: i32,
    }

    /// Variables que las pruebas pueden tocar: se guardan y restauran.
    #[cfg(unix)]
    const VARS: &[&str] = &[
        "HOME", "HF_CONFIG_DIR", "HF_CONFIG_FILE", "HIVEFLOW_CONFIG_DIR", "HIVEFLOW_ENGINE_DIR", "HIVEFLOW_API_URL",
        "PERMISSIONS_CONFIG", "CODER_YES", "CODER_BACKUP_DIR", "CODER_HOOKS_CONFIG", "CODER_MCP_CONFIG",
        "CODER_HOOK_INPUT_MAX", "CODER_HOOK_OUTPUT_MAX", "CODER_HOOK_TIMEOUT", "CODER_GREP_FORCE_TOOL",
        "CODER_BASH_EXEC_MAX_OUTPUT_BYTES", "CODER_BASH_EXEC_KILL_GRACE_SECONDS", "CODER_TOOL_LIVE_STREAM",
        "CODER_WEB_FETCH_USER_AGENT", "CODER_WEB_FETCH_MAX_REDIRECTS", "CODER_WEB_FETCH_DEFAULT_MAX_BYTES",
        "CODER_SUBAGENT_BIN", "CODER_SUBAGENT_DEPTH", "CODER_SUBAGENT_MAX_DEPTH", "CODER_SUBAGENT_MAX_OUTPUT_BYTES",
        "CODER_SUBAGENT_KILL_GRACE_SECONDS", "CODER_MCP_TIMEOUT", "CODER_MCP_AUTOCONNECT", "CODER_MCP_SERVER_STDERR_LOG",
        "CODER_MCP_TOOLS_LIST_MAX_PAGES", "MCP_STUB_PAGINATE", "MCP_STUB_TOOLS_LIST_FAIL", "CODER_MCP_PROTOCOL_VERSION", "CODER_MCP_CLIENT_NAME", "CODER_MCP_CLIENT_VERSION",
        "MCP_STUB_PAGINATE", "MCP_STUB_TOOLS_LIST_FAIL", "HIVEFLOW_LANG", "HF_API_STUB",
    ];

    #[cfg(unix)]
    impl Sandbox {
        /// HOME, config de hiveflow y config del motor (permisos, hooks, MCP,
        /// backups) apuntan a un directorio temporal; cwd = `<tmp>/work`.
        pub fn new() -> Self {
            let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let old_env = VARS.iter().map(|k| (k.to_string(), std::env::var(k).ok())).collect();
            let old_cwd = std::env::current_dir().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            for k in VARS { std::env::remove_var(k); }
            let r = root.to_string_lossy().to_string();
            std::fs::create_dir_all(root.join("home")).unwrap();
            std::fs::create_dir_all(root.join("hf")).unwrap();
            std::fs::create_dir_all(root.join("work")).unwrap();
            std::env::set_var("HOME", format!("{r}/home"));
            std::env::set_var("HF_CONFIG_DIR", format!("{r}/hf"));
            std::env::set_var("HIVEFLOW_CONFIG_DIR", format!("{r}/hf"));
            std::env::set_var("HF_CONFIG_FILE", format!("{r}/hf/config.json"));
            std::env::set_var("HIVEFLOW_ENGINE_DIR", format!("{r}/cfg"));
            std::env::set_var("PERMISSIONS_CONFIG", format!("{r}/permissions.json"));
            std::env::set_var("CODER_YES", "1");
            std::env::set_current_dir(root.join("work")).unwrap();
            crate::agent::tools::clear();
            // stdin = /dev/null: los casos "sin TTY" no dependen de cómo se corre cargo test.
            let old_stdin = unsafe {
                let saved = libc::dup(0);
                let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
                libc::dup2(null, 0);
                libc::close(null);
                saved
            };
            Sandbox { _g: g, dir, old_cwd, old_env, old_stdin }
        }

        pub fn root(&self) -> String { std::fs::canonicalize(self.dir.path()).unwrap().to_string_lossy().to_string() }
        pub fn work(&self) -> String { format!("{}/work", self.root()) }
        pub fn write(&self, rel: &str, content: &str) -> String {
            let p = format!("{}/{}", self.work(), rel);
            if let Some(d) = std::path::Path::new(&p).parent() { std::fs::create_dir_all(d).unwrap(); }
            std::fs::write(&p, content).unwrap();
            p
        }
    }

    #[cfg(unix)]
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.old_cwd);
            unsafe { libc::dup2(self.old_stdin, 0); libc::close(self.old_stdin); }
            for (k, v) in &self.old_env {
                match v { Some(v) => std::env::set_var(k, v), None => std::env::remove_var(k) }
            }
            crate::agent::tools::clear();
        }
    }

    /// Raíz del repo (para correr el bash original y comparar).
    pub fn repo_root() -> String {
        std::fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/..")).unwrap().to_string_lossy().to_string()
    }

    /// Corre un script de bash (con el entorno y cwd actuales) y devuelve (stdout, stderr, rc).
    pub fn bash(script: &str) -> (String, String, i32) {
        let o = std::process::Command::new("bash").arg("-c").arg(script)
            .env("REPO", repo_root())
            .stdin(std::process::Stdio::null())
            .output().unwrap();
        (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
    }

    /// Prefijo de bash que carga el motor original: tool_calling + permisos (+ hooks/mcp si se piden).
    /// CONFIG_DIR del bash = HIVEFLOW_ENGINE_DIR (lo mismo que hace lib/core/engine.sh).
    pub const BASH_PRELUDE: &str = r#"CONFIG_DIR="$HIVEFLOW_ENGINE_DIR"; source "$REPO/lib/agent/tool_calling.sh"; source "$REPO/lib/agent/permissions.sh"; "#;

    /// Corre `<func> "$@"` del bash original (con `extra` = módulos extra de lib/agent a cargar).
    pub fn bash_fn(extra: &[&str], func: &str, args: &[&str]) -> (String, String, i32) {
        let mut script = BASH_PRELUDE.to_string();
        for m in extra { script.push_str(&format!("source \"$REPO/lib/agent/{m}.sh\"; ")); }
        script.push_str(&format!("{func} \"$@\""));
        let o = std::process::Command::new("bash").arg("-c").arg(&script).arg("bash").args(args)
            .env("REPO", repo_root()).stdin(std::process::Stdio::null()).output().unwrap();
        (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
    }

    /// Lo mismo para una CLI Rust con la forma `cli_to(args, out, err)`.
    pub fn rust_cli(f: fn(&[String], &mut String, &mut String) -> i32, args: &[&str]) -> (String, String, i32) {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut o, mut e) = (String::new(), String::new());
        let rc = f(&a, &mut o, &mut e);
        (o, e, rc)
    }

    /// `bash -c 'tool_<name>_handler <input>'` con el código original, para comparar.
    pub fn bash_tool(name: &str, input: &str) -> (String, String, i32) {
        let script = format!("{BASH_PRELUDE} register_tool {name} >/dev/null; tool_{name}_handler \"$1\"");
        let o = std::process::Command::new("bash").arg("-c").arg(script).arg("bash").arg(input)
            .env("REPO", repo_root())
            .stdin(std::process::Stdio::null())
            .output().unwrap();
        (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
    }

    /// Captura lo que se escribe al fd 2 (stderr real) mientras corre `f`.
    #[cfg(unix)]
    pub fn capture_fd2<R>(f: impl FnOnce() -> R) -> (R, String) {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = tempfile::tempfile().unwrap();
        let saved = unsafe { libc::dup(2) };
        unsafe { libc::dup2(std::os::unix::io::AsRawFd::as_raw_fd(&file), 2); }
        let r = f();
        unsafe { libc::dup2(saved, 2); libc::close(saved); }
        let mut s = String::new();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.read_to_string(&mut s).unwrap();
        (r, s)
    }

    /// Petición recibida por el servidor HTTP de pruebas.
    #[derive(Clone, Debug)]
    pub struct Req { pub method: String, pub path: String, pub headers: Vec<(String, String)>, pub body: String }
    impl Req {
        pub fn header(&self, k: &str) -> Option<String> {
            self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|x| x.1.clone())
        }
    }
    pub type Resp = (u16, Vec<(String, String)>, Vec<u8>);

    /// Servidor HTTP/1.1 mínimo en 127.0.0.1 (un hilo; Connection: close).
    pub struct HttpServer { pub url: String, pub log: std::sync::Arc<std::sync::Mutex<Vec<Req>>> }

    impl HttpServer {
        pub fn start(f: impl Fn(&Req) -> Resp + Send + 'static) -> Self {
            use std::io::{BufRead, BufReader, Read, Write};
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
            let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let log2 = log.clone();
            std::thread::spawn(move || {
                for s in l.incoming() {
                    let Ok(mut s) = s else { continue };
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let mut first = String::new();
                    if r.read_line(&mut first).is_err() { continue; }
                    let mut it = first.split_whitespace();
                    let (method, path) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                    let mut headers = Vec::new();
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).unwrap_or(0) == 0 { break; }
                        let h = h.trim_end();
                        if h.is_empty() { break; }
                        if let Some((k, v)) = h.split_once(':') { headers.push((k.trim().to_string(), v.trim().to_string())); }
                    }
                    let n: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|x| x.1.parse().ok()).unwrap_or(0);
                    let mut body = vec![0u8; n];
                    let _ = r.read_exact(&mut body);
                    let req = Req { method, path, headers, body: String::from_utf8_lossy(&body).into() };
                    log2.lock().unwrap().push(req.clone());
                    let (st, hs, b) = f(&req);
                    let mut out = format!("HTTP/1.1 {st} X\r\nContent-Length: {}\r\nConnection: close\r\n", b.len());
                    for (k, v) in hs { out.push_str(&format!("{k}: {v}\r\n")); }
                    out.push_str("\r\n");
                    let _ = s.write_all(out.as_bytes());
                    let _ = s.write_all(&b);
                    let _ = s.flush();
                }
            });
            HttpServer { url, log }
        }
        pub fn requests(&self) -> Vec<Req> { self.log.lock().unwrap().clone() }
    }

    /// Llama al handler Rust con un JSON en texto.
    pub fn call(h: fn(&serde_json::Value) -> super::super::ToolOutput, input: &str) -> super::super::ToolOutput {
        h(&serde_json::from_str(input).unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_dirname_basename() {
        assert_eq!(dirname("a/b"), "a");
        assert_eq!(dirname("a/b/"), "a");
        assert_eq!(dirname("foo"), ".");
        assert_eq!(dirname("/x"), "/");
        assert_eq!(dirname("/"), "/");
        assert_eq!(basename("a/b/"), "b");
        assert_eq!(basename("/"), "/");
        assert_eq!(basename("x"), "x");
    }

    #[test]
    fn bash_glob_semantics() {
        assert!(glob_match("*rm -rf /*", "sudo rm -rf / --no-preserve-root"));
        assert!(glob_match("/tmp/*", "/tmp/a/b/c"));
        assert!(!glob_match("/tmp/*", "/var/tmp/a"));
        assert!(glob_match("*:(){:|:&};:*", ":(){:|:&};:"));
        assert!(glob_match("a?c", "abc"));
        assert!(glob_match("[a-c]x", "bx"));
        assert!(!glob_match("[!a-c]x", "bx"));
        assert!(glob_match("[[:digit:]]*", "9z"));
        assert!(glob_match("\\*", "*"));
        assert!(!glob_match("\\*", "a"));
        assert!(glob_match("[", "["));
        assert!(glob_match("*", ""));
        assert!(glob_match_ci("CONFIG.SH", "config.sh"));
    }

    #[cfg(unix)]
    #[test]
    fn bash_glob_matches_bash() {
        // Diferencial contra `[[ s == $p ]]` del bash real. (Un `[` sin cerrar es
        // literal aquí; bash 3.2 no lo hace coincidir: caso límite sin uso real.)
        let _sb = testing::Sandbox::new();
        let cases = [("*rm -rf /*", "rm -rf /"), ("a*b*c", "aXbYc"), ("a*b*c", "abX"), ("[]a]", "]"),
            ("*.sh", "x.sh"), ("?", ""), ("*[!x]", "abx"), ("\\[x]", "[x]"), ("*dd *of=/dev/sd*", "sudo dd if=x of=/dev/sda")];
        for (p, s) in cases {
            let o = std::process::Command::new("bash").arg("-c").arg("[[ \"$2\" == $1 ]]").arg("bash").arg(p).arg(s).status().unwrap();
            assert_eq!(glob_match(p, s), o.success(), "pattern {p:?} vs {s:?}");
        }
    }

    #[test]
    fn jq_extraction() {
        let v: Value = serde_json::json!({"a": "x\n\n", "b": false, "c": 0, "d": {"k": 1}});
        assert_eq!(jq_re(&v, "a").as_deref(), Some("x"));
        assert_eq!(jq_re(&v, "b"), None);
        assert_eq!(jq_re(&v, "z"), None);
        assert_eq!(jq_default(&v, "c", "1"), "0");
        assert_eq!(jq_default(&v, "b", "1"), "1");
        assert_eq!(jq_default(&v, "d", "1"), "{\n  \"k\": 1\n}");
        assert_eq!(jq_default(&serde_json::json!([1]), "c", "1"), "");
    }

    #[test]
    fn truncation_marker() {
        assert_eq!(truncate_bytes(b"abcdef".to_vec(), 4), b"abcd\n[...truncated 2 of 6 bytes...]\n".to_vec());
        assert_eq!(truncate_bytes(b"ab".to_vec(), 4), b"ab".to_vec());
    }
}
