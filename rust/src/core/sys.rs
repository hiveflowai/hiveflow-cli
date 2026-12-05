//! Primitivas del sistema operativo: lo único que cambia entre unix y Windows
//! (procesos, señales, permisos, hostname, terminal). El resto del CLI llama
//! aquí en vez de usar `libc` o `std::os::unix` directamente.
//!
//! En unix cada función hace exactamente lo que hacía el código original
//! (kill/waitpid/gethostname/chmod…). En Windows:
//!   · "señales": no hay SIGTERM; terminar = `taskkill /PID <pid> /T /F`
//!     (mata el árbol de procesos), con `TerminateProcess` como respaldo.
//!   · procesos en segundo plano: `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`
//!     (sin ventana, Ctrl+C de la terminal no los alcanza, y sus hijos de consola
//!     heredan la consola oculta en vez de abrir ventanas nuevas).
//!   · permisos de archivo (chmod): no aplican; se ignoran.
use std::path::Path;
use std::process::Command;

/// `$HOSTNAME` de bash: el del entorno o el de la máquina.
pub fn hostname() -> String {
    if let Ok(h) = std::env::var("HOSTNAME") { if !h.is_empty() { return h; } }
    machine_hostname()
}

#[cfg(unix)]
fn machine_hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: gethostname escribe como mucho buf.len() bytes.
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r != 0 { return String::new(); }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).to_string()
}

#[cfg(windows)]
fn machine_hostname() -> String { std::env::var("COMPUTERNAME").unwrap_or_default() }

/// `$USER` (en Windows `%USERNAME%` si no hay USER).
pub fn user() -> String {
    let u = std::env::var("USER").unwrap_or_default();
    if !u.is_empty() || cfg!(unix) { return u; }
    std::env::var("USERNAME").unwrap_or_default()
}

/// ¿Sigue vivo el proceso? (`kill -0 pid`)
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    // SAFETY: kill(pid, 0) solo comprueba que el proceso existe.
    pid > 0 && pid <= i32::MAX as u32 && unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 { return false; }
    // SAFETY: OpenProcess/GetExitCodeProcess/CloseHandle sobre un handle que abrimos aquí.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return false; }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Pide al proceso que termine (SIGTERM). En Windows no hay forma "amable" para
/// un proceso sin ventana: se termina el árbol completo (taskkill /T /F).
#[cfg(unix)]
pub fn terminate(pid: u32) {
    // SAFETY: SIGTERM a un pid concreto (> 0: nunca a un grupo).
    if pid > 0 && pid <= i32::MAX as u32 { unsafe { libc::kill(pid as i32, libc::SIGTERM); } }
}

#[cfg(windows)]
pub fn terminate(pid: u32) { kill_tree(pid) }

/// SIGKILL (Windows: árbol completo, igual que `terminate`).
#[cfg(unix)]
pub fn kill_hard(pid: u32) {
    // SAFETY: SIGKILL a un pid concreto.
    if pid > 0 && pid <= i32::MAX as u32 { unsafe { libc::kill(pid as i32, libc::SIGKILL); } }
}

#[cfg(windows)]
pub fn kill_hard(pid: u32) { kill_tree(pid) }

/// Windows: `taskkill /PID <pid> /T /F` (el proceso y todos sus descendientes);
/// si taskkill no está o falla, `TerminateProcess` sobre el proceso.
#[cfg(windows)]
pub fn kill_tree(pid: u32) {
    use std::process::Stdio;
    if pid == 0 { return; }
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let tk = Path::new(&sysroot).join("System32").join("taskkill.exe");
    let prog = if tk.is_file() { tk } else { "taskkill".into() };
    let ok = Command::new(prog).args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().map(|s| s.success()).unwrap_or(false);
    if ok || !pid_alive(pid) { return; }
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: handle propio, cerrado al terminar.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() { TerminateProcess(h, 1); CloseHandle(h); }
    }
}

/// Cosecha un hijo ya terminado sin bloquear (`waitpid(pid, WNOHANG)`): evita
/// zombis en unix. En Windows no hay zombis: no hace nada.
pub fn reap(pid: u32) {
    #[cfg(unix)]
    // SAFETY: waitpid no bloqueante; si no es hijo nuestro, solo falla.
    unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG); }
    #[cfg(windows)]
    let _ = pid;
}

/// Proceso hijo desacoplado de la terminal: Ctrl+C no lo mata.
/// unix: líder de su propio grupo de procesos (`process_group(0)`).
/// Windows: grupo nuevo y sin ventana (CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW).
pub fn detach(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std_handles_not_inheritable();
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
    }
}

/// Windows lanza los hijos heredando TODOS los handles heredables. Nuestros
/// stdin/stdout/stderr lo son (los heredamos así): sin esto, el daemon se quedaría
/// con el pipe de salida de quien lanzó `hiveflow remote control` (p. ej. la app de
/// escritorio) y ese lector nunca vería EOF. Los hijos con `Stdio::inherit` no se
/// ven afectados: std duplica el handle como heredable al lanzarlos.
#[cfg(windows)]
fn std_handles_not_inheritable() {
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: solo cambia el flag de herencia de un handle propio del proceso.
        unsafe {
            let h = GetStdHandle(id);
            if !h.is_null() && h != INVALID_HANDLE_VALUE { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0); }
        }
    }
}

/// Código de salida al estilo shell: el código, o 128+señal si murió por señal.
pub fn exit_code(st: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0))
    }
    #[cfg(windows)]
    { st.code().unwrap_or(1) }
}

/// chmod (Windows: no aplica, no hace nada).
pub fn set_mode(p: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(windows)]
    let _ = (p, mode);
}

/// Bits de permiso (Windows: 0o444 si es de solo lectura, si no 0o644/0o755).
pub fn mode(m: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode()
    }
    #[cfg(windows)]
    {
        let base = if m.is_dir() { 0o755 } else { 0o644 };
        if m.permissions().readonly() { base & 0o555 } else { base }
    }
}

/// Modos de `access(2)`.
pub const R_OK: i32 = 4;
pub const W_OK: i32 = 2;
pub const X_OK: i32 = 1;

/// `access(2)`: `[ -r ]`, `[ -w ]`, `[ -x ]`.
#[cfg(unix)]
pub fn access(p: &str, mode: i32) -> bool {
    let Ok(c) = std::ffi::CString::new(p) else { return false };
    let m = (if mode & R_OK != 0 { libc::R_OK } else { 0 })
        | (if mode & W_OK != 0 { libc::W_OK } else { 0 })
        | (if mode & X_OK != 0 { libc::X_OK } else { 0 });
    // SAFETY: cadena C válida terminada en NUL.
    unsafe { libc::access(c.as_ptr(), m) == 0 }
}

/// Windows: legible = existe; escribible = sin atributo de solo lectura;
/// ejecutable = carpeta, o archivo con extensión de PATHEXT (.exe, .cmd, …).
#[cfg(windows)]
pub fn access(p: &str, mode: i32) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    if mode & W_OK != 0 && m.permissions().readonly() && !m.is_dir() { return false; }
    if mode & X_OK != 0 && !m.is_dir() {
        let ext = Path::new(p).extension().map(|e| format!(".{}", e.to_string_lossy()).to_ascii_lowercase()).unwrap_or_default();
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).to_ascii_lowercase();
        if ext.is_empty() || !pathext.split(';').any(|x| x == ext) { return false; }
    }
    true
}

/// `ln -s <dir> <dst>` para carpetas. En Windows los symlinks pueden requerir
/// modo desarrollador; si falla, el llamador sigue sin el enlace.
pub fn symlink_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    { std::os::unix::fs::symlink(src, dst) }
    #[cfg(windows)]
    { std::os::windows::fs::symlink_dir(src, dst) }
}

/// La terminal de control (`/dev/tty`; en Windows la consola, `CONOUT$`).
pub const TTY: &str = if cfg!(windows) { "CONOUT$" } else { "/dev/tty" };

/// Abre una URL en el navegador. false si no se pudo.
pub fn open_url(url: &str) -> bool {
    use std::process::Stdio;
    #[cfg(windows)]
    {
        // rundll32 no pasa por cmd.exe: los `&` de la URL no se interpretan.
        Command::new("rundll32.exe").arg("url.dll,FileProtocolHandler").arg(url)
            .stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    }
    #[cfg(unix)]
    {
        for cmd in ["open", "xdg-open"] {
            if which::which(cmd).is_ok() {
                if let Ok(s) = Command::new(cmd).arg(url).stdout(Stdio::null()).stderr(Stdio::null()).status() {
                    if s.success() { return true; }
                }
            }
        }
        false
    }
}

/// Mientras vive, Ctrl+C no afecta a este proceso (sí a los hijos ya lanzados,
/// que comparten la terminal). unix: SIGINT → SIG_IGN; Windows:
/// `SetConsoleCtrlHandler(NULL, TRUE)`.
pub struct IgnoreSigint {
    #[cfg(unix)]
    prev: libc::sighandler_t,
}

impl IgnoreSigint {
    pub fn new() -> Self {
        #[cfg(unix)]
        {
            // SAFETY: cambiar la disposición de SIGINT del proceso.
            let prev = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
            IgnoreSigint { prev }
        }
        #[cfg(windows)]
        {
            // SAFETY: con handler nulo solo cambia el atributo "ignorar Ctrl+C".
            unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1); }
            IgnoreSigint {}
        }
    }
}

impl Default for IgnoreSigint { fn default() -> Self { Self::new() } }

impl Drop for IgnoreSigint {
    fn drop(&mut self) {
        #[cfg(unix)]
        // SAFETY: restaurar la disposición anterior.
        unsafe { libc::signal(libc::SIGINT, self.prev); }
        #[cfg(windows)]
        // SAFETY: ver `new`.
        unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0); }
    }
}

/// `trap 'f' INT TERM` para un proceso de larga vida (el daemon del espejo): al
/// llegar la señal corre `f` en un hilo y sale con 0.
/// unix: SIGTERM/SIGINT por un pipe (el manejador solo escribe un byte).
/// Windows: eventos de consola (Ctrl+C/Ctrl+Break/cierre) vía `ctrlc`; un
/// `taskkill /F` no se puede atrapar, por eso `remote stop` desconecta él mismo.
pub fn on_terminate<F: FnOnce() + Send + 'static>(f: F) {
    #[cfg(unix)]
    unix_trap::install(Box::new(f));
    #[cfg(windows)]
    {
        let f = std::sync::Mutex::new(Some(f));
        let _ = ctrlc::set_handler(move || {
            if let Some(f) = f.lock().ok().and_then(|mut g| g.take()) { f(); }
            std::process::exit(0);
        });
    }
}

#[cfg(unix)]
mod unix_trap {
    use std::sync::atomic::{AtomicI32, Ordering};
    static SIG_W: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_term(_: libc::c_int) {
        let fd = SIG_W.load(Ordering::Relaxed);
        if fd >= 0 {
            let b = 1u8;
            // SAFETY: write(2) es async-signal-safe.
            unsafe { libc::write(fd, &b as *const u8 as *const libc::c_void, 1); }
        }
    }

    pub fn install(f: Box<dyn FnOnce() + Send>) {
        let mut fds = [0i32; 2];
        // SAFETY: pipe(2) sobre un arreglo de dos enteros.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 { return; }
        SIG_W.store(fds[1], Ordering::Relaxed);
        // SAFETY: instalar un manejador que solo escribe en el pipe.
        unsafe {
            libc::signal(libc::SIGTERM, on_term as extern "C" fn(libc::c_int) as libc::sighandler_t);
            libc::signal(libc::SIGINT, on_term as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
        let rfd = fds[0];
        std::thread::spawn(move || {
            let mut b = [0u8; 1];
            // SAFETY: lectura bloqueante del extremo de lectura del pipe.
            unsafe { libc::read(rfd, b.as_mut_ptr() as *mut libc::c_void, 1); }
            f();
            std::process::exit(0);
        });
    }
}

/// Espera hasta `ms` milisegundos a que haya un byte en stdin (TTY) y lo lee.
/// `ms = None`: bloquea. unix: poll(2) + read(2) sobre el fd 0 (el TTY ya está
/// en modo crudo). Windows: crossterm en modo crudo (solo teclas, sin eventos).
#[cfg(unix)]
pub fn tty_read_byte(timeout_ms: Option<i32>) -> Option<u8> {
    if let Some(ms) = timeout_ms {
        let mut fds = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // SAFETY: poll sobre el fd 0 con una estructura válida.
        let n = unsafe { libc::poll(&mut fds, 1, ms) };
        if n <= 0 { return None; }
    }
    let mut b = [0u8; 1];
    // SAFETY: lectura de 1 byte al búfer local.
    let n = unsafe { libc::read(0, b.as_mut_ptr() as *mut libc::c_void, 1) };
    if n == 1 { Some(b[0]) } else { None }
}

#[cfg(windows)]
pub fn tty_read_byte(timeout_ms: Option<i32>) -> Option<u8> {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    // Una tecla puede traducirse a varios bytes (UTF-8 o secuencias ESC [ A):
    // los que sobran quedan en cola para la siguiente lectura.
    static QUEUE: Mutex<VecDeque<u8>> = Mutex::new(VecDeque::new());
    if let Some(b) = QUEUE.lock().ok().and_then(|mut q| q.pop_front()) { return Some(b); }
    let deadline = timeout_ms.map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms.max(0) as u64));
    loop {
        let wait = match deadline {
            Some(d) => { let now = std::time::Instant::now(); if now >= d { return None; } d - now }
            None => std::time::Duration::from_secs(3600),
        };
        if !crossterm::event::poll(wait).ok()? { if deadline.is_some() { return None; } continue; }
        let bytes = match crossterm::event::read().ok()? {
            crossterm::event::Event::Key(k) => key_bytes(&k),
            _ => continue,
        };
        if bytes.is_empty() { continue; }
        let mut q = QUEUE.lock().ok()?;
        q.extend(bytes);
        return q.pop_front();
    }
}

/// Bytes que mandaría una terminal unix por una tecla (para el lector de teclas).
#[cfg(windows)]
fn key_bytes(k: &crossterm::event::KeyEvent) -> Vec<u8> {
    use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers};
    if k.kind == KeyEventKind::Release { return vec![]; }
    match k.code {
        KeyCode::Char(c) if k.modifiers.contains(KeyModifiers::CONTROL) && c.is_ascii_alphabetic() => vec![(c.to_ascii_lowercase() as u8) & 0x1f],
        KeyCode::Char(c) => { let mut b = [0u8; 4]; c.encode_utf8(&mut b).as_bytes().to_vec() }
        KeyCode::Enter => vec![b'\n'],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        _ => vec![],
    }
}

/// Lee sin bloquear lo que el usuario ya tecleó en el TTY (modo no canónico,
/// sin eco), para la cola de mensajes del agente. Vacío si no hay nada.
#[cfg(unix)]
pub fn tty_read_pending() -> Option<Vec<u8>> {
    let mut buf = [0u8; 4096];
    // SAFETY: termios local; se restaura el modo anterior antes de salir.
    let n = unsafe {
        let mut saved: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &mut saved) != 0 { return None; }
        let mut raw = saved;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO);
        raw.c_cc[libc::VMIN] = 0;
        raw.c_cc[libc::VTIME] = 0;
        libc::tcsetattr(0, libc::TCSANOW, &raw);
        let n = libc::read(0, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
        libc::tcsetattr(0, libc::TCSANOW, &saved);
        n
    };
    Some(if n > 0 { buf[..n as usize].to_vec() } else { vec![] })
}

#[cfg(windows)]
pub fn tty_read_pending() -> Option<Vec<u8>> {
    let was_raw = crossterm::terminal::is_raw_mode_enabled().unwrap_or(false);
    if !was_raw && crossterm::terminal::enable_raw_mode().is_err() { return None; }
    let mut out = vec![];
    while let Some(b) = tty_read_byte(Some(0)) { out.push(b); if out.len() >= 4096 { break; } }
    if !was_raw { let _ = crossterm::terminal::disable_raw_mode(); }
    Some(out)
}
