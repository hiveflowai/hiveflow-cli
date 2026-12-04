# Port del CLI a Rust (`rust/`)

Objetivo: reemplazar `hiveflow.sh` + `lib/` (~17 mil líneas de bash) por un solo
binario `hiveflow` en Rust con **el mismo comportamiento**: mismos comandos y
flags, misma salida, mismo `~/.config/hiveflow/config.json`, mismas peticiones al
backend. Ambos CLIs conviven mientras dura la migración.

## Estrategia de verificación (3 capas)

1. **Paridad de caja negra** (`rust/tests/parity/run_case.sh`): corre el mismo
   comando con bash y con Rust contra un backend falso (`mock_backend.py`) que
   registra cada petición. Compara código de salida, stdout sin colores y la
   lista exacta de peticiones (método, ruta, query, headers de auth/org/workspace
   y body). Es la prueba que manda: si bash y Rust hacen las mismas peticiones y
   dicen lo mismo, el módulo está portado.
2. **Pruebas unitarias en Rust** (`cargo test`): la lógica pura (parseo,
   permisos, globs, edición de archivos, sesiones, frontmatter de skills…) y las
   suites de `tests/test_*.sh` portadas caso por caso.
3. **Checklist por endpoint y por módulo** (`CHECKLIST.md`, `ENDPOINTS.md`):
   cada función de bash → su equivalente en Rust, y cada endpoint del backend que
   usa el CLI → verificado contra `hiveflow-backend/src/routes` y cubierto por
   un caso de paridad.

## Estado de cada ítem
- `[x]` portado y verificado (paridad o prueba unitaria que lo cubre)
- `[~]` portado, sin prueba automática (dice por qué)
- `[ ]` pendiente
- `[-]` diferencia intencional (dice cuál y por qué)

## Grupos de trabajo
| Grupo | Módulos de bash | Documento |
|---|---|---|
| tools | `lib/agent/tools/*`, `permissions.sh`, `hooks.sh`, `mcp_client.sh` | `groups/tools.md` |
| engine | `tool_calling.sh`, `sessions.sh`, `skills.sh`, `llm_dynamic_models.sh`, `core/agent.sh`, `core/llm.sh` | `groups/engine.md` |
| devops | `tickets.sh`, `workers.sh`, `metrics.sh`, `intake.sh`, `loop.sh`, `deploy.sh`, `review.sh`, `eval.sh`, `prompts.sh`, `tools.sh`, `router.sh` | `groups/devops.md` |
| account | `agents.sh`, `memory.sh`, `tabs.sh`, `mail.sh`, `blurb.sh`, `update.sh`, `engine.sh` | `groups/account.md` |
| shell | `repl.sh`, `remote.sh` | `groups/shell.md` |
| núcleo | `hiveflow.sh`, `config.sh`, `i18n.sh`, `ui.sh`, `auth.sh`, `hf_api` | `groups/core.md` |

## Windows (x86_64 y aarch64 MSVC)
El binario compila para `x86_64-pc-windows-msvc` y `aarch64-pc-windows-msvc`
(CI: `.github/workflows/rust-ci.yml`). Todo lo específico del sistema operativo
vive en dos módulos:
- `core/sys.rs`: procesos (vivo/terminar/árbol), grupo de procesos del daemon,
  hostname/usuario, permisos de archivo, `/dev/tty`, lectura cruda del teclado,
  `trap` del daemon. En unix hace lo mismo que antes (kill/waitpid/termios…);
  en Windows: `taskkill /PID <pid> /T /F` (con `TerminateProcess` de respaldo),
  `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`, `%COMPUTERNAME%`/`%USERNAME%`,
  chmod sin efecto, teclado con crossterm.
- `core/shell.rs`: el único lugar que corre scripts. unix: `bash -c` como
  siempre. Windows: Git Bash (`HIVEFLOW_BASH`, `Program Files\Git\bin\bash.exe`,
  o un `bash` del PATH que no sea el de WSL); sin bash, `bash_exec` y los tests
  de `loop` usan `powershell -NoProfile -Command`, y hooks / motor swarm dan un
  error claro (EN/ES). Los programas externos (`claude`, `npm`, `npx`…) se
  resuelven con `which` (los `.cmd` de npm).

Sin bash funciona el núcleo: login, config, `--version`, agentes/cuenta, REPL,
los CLIs de IA (en Windows se lanzan sin shell: `tools::tool_argv`) y Remote
Control (`remote control`, `remote __rc-daemon`, `remote stop`,
`remote sessions`). La carpeta de config sigue siendo `<home>/.config/hiveflow`
(home = `%USERPROFILE%`); si `HOME` no existe, se fija al arrancar.
`tests/remote_control_smoke.rs` lo prueba de punta a punta en las tres
plataformas (en Windows, con bash oculto). Las pruebas que dependen de bash,
`#!/bin/sh` o señales POSIX están marcadas `#[cfg(unix)]`.
Distribución del binario (releases, instaladores, auto-actualización, npm): [DISTRIBUTION.md](DISTRIBUTION.md).
