//! Un solo lugar para "correr un script de shell" y "lanzar un programa externo".
//!
//! unix: `bash -c <script>` y `Command::new(<nombre>)`, exactamente como antes.
//!
//! Windows (sin bash de serie):
//!   · `bash()` busca Git Bash: `HIVEFLOW_BASH`, `C:\Program Files\Git\bin\bash.exe`
//!     (y variantes), o un `bash` del PATH que no sea el lanzador de WSL
//!     (`System32\bash.exe`, que correría en otro sistema de archivos).
//!   · `command(script, fallback)`: Git Bash si existe; si no, con
//!     `Fallback::PowerShell` usa `powershell -NoProfile -Command <script>`; con
//!     `Fallback::None` devuelve un error claro (EN/ES).
//!   · `program(nombre)`: resuelve con `which` (encuentra los `.cmd`/`.exe` de npm,
//!     que `Command::new("claude")` no encuentra porque solo prueba `.exe`).
use crate::core::i18n::t;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;

/// Qué hacer en Windows si no hay bash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// Error claro: el script es bash de verdad (hooks, loops, motor swarm).
    None,
    /// `powershell -NoProfile -Command`: comandos sueltos del usuario o del agente.
    PowerShell,
}

/// Ruta del bash a usar. unix: `bash` (lo resuelve el PATH al lanzar, como antes).
/// Windows: `HIVEFLOW_BASH`, o Git Bash.
pub fn bash() -> Option<PathBuf> {
    if cfg!(unix) { return Some("bash".into()); }
    if let Ok(b) = std::env::var("HIVEFLOW_BASH") { if !b.is_empty() { return Some(b.into()); } }
    windows_bash()
}

fn windows_bash() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = vec![];
    for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(var) {
            if base.is_empty() { continue; }
            let b = PathBuf::from(base);
            let git = if var == "LOCALAPPDATA" { b.join("Programs").join("Git") } else { b.join("Git") };
            cands.push(git.join("bin").join("bash.exe"));
            cands.push(git.join("usr").join("bin").join("bash.exe"));
        }
    }
    cands.push(PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"));
    if let Some(p) = cands.into_iter().find(|p| p.is_file()) { return Some(p); }
    // `bash` del PATH (MSYS2, Cygwin, Git en otra ruta), salvo el lanzador de WSL.
    which::which_all("bash").ok()?.find(|p| {
        let s = p.to_string_lossy().to_ascii_lowercase();
        !(s.contains(r"\windows\system32\") || s.contains(r"\windowsapps\"))
    })
}

/// ¿Hay bash disponible?
pub fn has_bash() -> bool { bash().is_some() }

/// Mensaje cuando una función necesita bash y no lo hay (solo Windows).
pub fn no_bash_error(what: &str) -> String {
    t(
        &format!("{what} needs bash. Install Git for Windows (https://git-scm.com/download/win) or set HIVEFLOW_BASH to bash.exe."),
        &format!("{what} necesita bash. Instala Git for Windows (https://git-scm.com/download/win) o define HIVEFLOW_BASH con la ruta de bash.exe."),
    )
}

/// `bash -c <script>` (sin `-c` todavía: el llamador agrega `$0`/argumentos si quiere).
/// Err con el mensaje para el usuario si no hay bash.
pub fn bash_command(script: &str, what: &str) -> Result<Command, String> {
    let b = bash().ok_or_else(|| no_bash_error(what))?;
    let mut c = Command::new(b);
    c.arg("-c").arg(script);
    Ok(c)
}

/// PowerShell de Windows (o `pwsh`).
pub fn powershell() -> PathBuf {
    if cfg!(windows) {
        if let Ok(root) = std::env::var("SystemRoot") {
            let p = PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
            if p.is_file() { return p; }
        }
        if let Ok(p) = which::which("powershell") { return p; }
    }
    which::which("pwsh").unwrap_or_else(|_| "powershell".into())
}

/// `powershell -NoProfile -NonInteractive -Command <script>`
pub fn powershell_command(script: &str) -> Command {
    let mut c = Command::new(powershell());
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    c
}

/// Comando para correr un script: bash si existe; en Windows sin bash, según `fb`.
pub fn command(script: &str, fb: Fallback, what: &str) -> Result<Command, String> {
    match bash_command(script, what) {
        Ok(c) => Ok(c),
        Err(e) => match fb {
            Fallback::PowerShell if cfg!(windows) => Ok(powershell_command(script)),
            _ => Err(e),
        },
    }
}

/// ¿El script se va a correr con PowerShell (Windows sin bash)?
pub fn uses_powershell(fb: Fallback) -> bool { cfg!(windows) && fb == Fallback::PowerShell && !has_bash() }

/// Programa externo por nombre. unix: tal cual (lo resuelve el PATH al lanzar).
/// Windows: ruta completa vía `which` (PATHEXT: .exe, .cmd, .bat…); si no se
/// encuentra, el nombre tal cual (el error de spawn queda igual que antes).
pub fn program<S: AsRef<OsStr>>(name: S) -> PathBuf {
    let n = name.as_ref();
    if cfg!(windows) {
        if let Ok(p) = which::which(n) { return p; }
    }
    PathBuf::from(n)
}

/// `Command::new(program(name))`
pub fn cmd<S: AsRef<OsStr>>(name: S) -> Command { Command::new(program(name)) }

/// Windows: un `.cmd`/`.bat` (shim de npm) no puede recibir argumentos con saltos
/// de línea (std lo rechaza: cmd.exe los cortaría). Si hay un `.ps1` hermano
/// (npm crea los tres), se lanza con PowerShell `-File`, que sí los pasa intactos.
/// En unix (o sin ese caso) devuelve `Command::new(prog)` con los argumentos.
pub fn command_with_args(prog: PathBuf, args: &[String]) -> Command {
    if cfg!(windows) {
        let ext = prog.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if (ext == "cmd" || ext == "bat") && args.iter().any(|a| a.contains('\n') || a.contains('\r')) {
            let ps1 = prog.with_extension("ps1");
            if ps1.is_file() {
                let mut c = Command::new(powershell());
                c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(ps1).args(args);
                return c;
            }
        }
    }
    let mut c = Command::new(prog);
    c.args(args);
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn program_unix_is_identity() {
        if cfg!(unix) { assert_eq!(program("claude"), PathBuf::from("claude")); }
    }
    #[test]
    fn bash_command_runs() {
        if !has_bash() { return; }
        let o = bash_command("printf '%s' \"$0-$1\"", "test").unwrap().arg("a").arg("b").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "a-b");
    }
    #[test]
    fn command_with_args_plain() {
        let c = command_with_args(PathBuf::from("x"), &["a\nb".into()]);
        assert_eq!(c.get_program(), "x");
        assert_eq!(c.get_args().count(), 1);
    }
}
