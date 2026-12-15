# Checklist final del port a Rust (para revisión humana)

Estado al 2026-12-03, rama `feat/rust-cli`. Estrategia en [README.md](README.md); mapa de endpoints en
[ENDPOINTS.md](ENDPOINTS.md); detalle por función en `groups/*.md`.

Leyenda: `[x]` verificado por paridad bash ↔ Rust o prueba en Rust · `[~]` portado, sin prueba
automática (se prueba a mano, abajo) · `[ ]` pendiente · `[-]` diferencia intencional o fuera del CLI.

## 1. Por módulo

Conteo de las filas de los checklists de cada grupo, por el **primer** estado de la fila. Una fila `[x]`
puede tener además una rama `[~]` o `[-]`; esas ramas están en las secciones 3 y 4.

| Módulo de bash | Rust | [x] | [~] | [ ] | [-] | Doc |
|---|---|---|---|---|---|---|
| `hiveflow.sh` | `rust/src/main.rs` | 7 | 1 | 0 | 2 | [core](groups/core.md) |
| `lib/core/config.sh` | `rust/src/core/config.rs` | 4 | 1 | 0 | 0 | [core](groups/core.md) |
| `lib/core/i18n.sh` | `rust/src/core/i18n.rs` | 2 | 0 | 0 | 0 | [core](groups/core.md) |
| `lib/core/ui.sh` | `rust/src/core/ui.rs` | 2 | 2 | 0 | 0 | [core](groups/core.md) |
| `lib/core/auth.sh` | `rust/src/core/auth.rs` | 8 | 0 | 0 | 0 | [core](groups/core.md) |
| `hf_api` (en tickets.sh) | `rust/src/core/api.rs` | 5 | 0 | 0 | 0 | [core](groups/core.md) |
| `lib/core/tickets.sh` | `rust/src/core/tickets.rs` | 16 | 1 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/workers.sh` | `rust/src/core/workers.rs` | 19 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/metrics.sh` | `rust/src/core/metrics.rs` | 5 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/intake.sh` | `rust/src/core/intake.rs` | 3 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/loop.sh` | `rust/src/core/loops.rs` | 4 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/deploy.sh` | `rust/src/core/deploy.rs` | 2 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/review.sh` | `rust/src/core/review.rs` | 1 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/eval.sh` | `rust/src/core/eval.rs` | 2 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/prompts.sh` | `rust/src/core/prompts.rs` | 2 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/tools.sh` | `rust/src/core/tools.rs` | 5 | 2 | 0 | 1 | [devops](groups/devops.md) |
| `lib/core/router.sh` | `rust/src/core/router.rs` | 3 | 0 | 0 | 0 | [devops](groups/devops.md) |
| `lib/core/agents.sh` | `rust/src/core/agents.rs` | 8 | 0 | 0 | 1 | [account](groups/account.md) |
| `lib/core/memory.sh` | `rust/src/core/memory.rs` | 10 | 0 | 0 | 0 | [account](groups/account.md) |
| `lib/core/brain.sh` | `rust/src/core/brain.rs` | 9 | 0 | 0 | 0 | [account](groups/account.md) |
| `lib/core/tabs.sh` | `rust/src/core/tabs.rs` | 13 | 0 | 0 | 0 | [account](groups/account.md) |
| `lib/core/mail.sh` | `rust/src/core/mail.rs` | 13 | 0 | 0 | 0 | [account](groups/account.md) |
| `lib/core/blurb.sh` | `rust/src/core/blurb.rs` | 4 | 0 | 0 | 0 | [account](groups/account.md) |
| `lib/core/update.sh` | `rust/src/core/update.rs` | 9 | 1 | 0 | 1 | [account](groups/account.md) |
| `lib/core/engine.sh` | `rust/src/core/engine.rs` | 4 | 0 | 0 | 1 | [account](groups/account.md) |
| `lib/agent/tool_calling.sh` | `rust/src/agent/tool_calling.rs` | 23 | 2 | 0 | 2 | [engine](groups/engine.md) |
| `lib/agent/sessions.sh` | `rust/src/agent/sessions.rs` | 9 | 0 | 0 | 0 | [engine](groups/engine.md) |
| `lib/agent/skills.sh (+ lib/skills/builtin/*.md)` | `rust/src/agent/skills.rs` | 5 | 0 | 0 | 0 | [engine](groups/engine.md) |
| `lib/agent/llm_dynamic_models.sh` | `rust/src/agent/llm_dynamic_models.rs` | 3 | 0 | 0 | 0 | [engine](groups/engine.md) |
| `lib/core/agent.sh` | `rust/src/core/agent.rs` | 13 | 1 | 0 | 0 | [engine](groups/engine.md) |
| `lib/core/llm.sh` | `rust/src/core/llm.rs` | 2 | 1 | 0 | 0 | [engine](groups/engine.md) |
| `lib/core/repl.sh` | `rust/src/core/repl.rs` | 21 | 1 | 0 | 0 | [shell](groups/shell.md) |
| `lib/core/remote.sh` | `rust/src/core/remote.rs` | 30 | 0 | 0 | 1 | [shell](groups/shell.md) |
| `lib/agent/tools/*.sh (9: read_file, write_file, edit_file, glob_files, grep_search, bash_exec, web_fetch, subagent, hiveflow_mode)` | `rust/src/agent/tools/*.rs` | 20 | 0 | 0 | 1 | [tools](groups/tools.md) |
| `lib/agent/permissions.sh` | `rust/src/agent/permissions.rs` | 12 | 0 | 0 | 0 | [tools](groups/tools.md) |
| `lib/agent/hooks.sh` | `rust/src/agent/hooks.rs` | 6 | 0 | 0 | 0 | [tools](groups/tools.md) |
| `lib/agent/mcp_client.sh` | `rust/src/agent/mcp_client.rs` | 15 | 0 | 0 | 0 | [tools](groups/tools.md) |
| **Total (36 filas, 43 archivos de bash)** | | **310** | **13** | **0** | **10** | |

No queda ninguna fila `[ ]`.

## 2. Endpoints

[ENDPOINTS.md](ENDPOINTS.md): 123 filas. **107 `[x]` · 2 `[~]` · 0 `[ ]` · 14 `[-]`.** Cada fila trae su evidencia (caso de paridad o prueba).

**`[~]`**
- `GET https://claude.ai/install.sh | sh` (`/install claude`): baja y ejecuta el instalador real de internet.
- `git ls-remote --quiet origin HEAD` / `git pull --ff-only` (updater, canal git): necesita un clon real con remoto.

**`[-]`**
- 10 recetas de `lib/skills/builtin/domotica.md` (Hue, SwitchBot, Home Assistant, Nextcloud) y `npm install playwright` / `npx playwright install chromium` de `carrusel.md`: no son código del CLI. Las corre el agente con `bash_exec`; el markdown se copia tal cual.
- `curl https://hiveflow.ai/install.sh | bash` y `npm install -g @hiveflow/cli@latest` (instalar la versión nueva): Rust todavía no se reemplaza a sí mismo (ver diferencias, account).
- `GET {rc}/sessions`: Rust lee `{sessions:[…]}`; bash no (ver abajo).

**Hallazgos contra el backend (copiados de ENDPOINTS.md §7)**
- `GET /api/rc/sessions` devuelve `{sessions:[…]}`; bash itera `.[]` como si fuera un array, así que `/remote sessions` por HTTP no imprime nada o da error de jq. Rust lo lee bien.
- `hf_api` usa `.tickets.api_url` como base, pero el token sale del host de `HIVEFLOW_API_URL`; `/tickets setup` guarda `http://localhost:3001` por defecto. Tickets, workers e intake pueden pegarle a otro entorno con el token de otro.
- Scoping de org distinto por módulo: `hf_api` manda org/workspace de `.tickets.*`; memory, tabs y mail solo `$HIVEFLOW_ORG_ID`; agents, remote, auth, engine, prompts, llm, hiveflow_mode y tool_calling no mandan ninguno.
- Escrituras al kanban como lectura-modificación-escritura del tablero completo (`op:"set"` y `updateCard` con `existingCards`): pierden ediciones concurrentes de la web.
- `hf_api` nunca mira el código HTTP: 403/401/402 llegan como datos.
- Gemini: `/ask` manda la key en `?key=`; tool_calling y llm_dynamic_models en `x-goog-api-key`.
- Device flow: body armado por interpolación (un `"` en el hostname da JSON inválido); los device codes viven en un Map en memoria del backend (varias instancias rompen el polling).
- `/api/hiveflow-mode/run` solo existe en develop, gasta créditos y el scope de API key lo trata como `write`, no `execute` (igual `generate-worker-playbook` y `goals {plan:true}`, sin `creditCheckFor`).
- `/api/cli/llm`: tope de `max_tokens` 16384, rechaza `stream` y solo acepta modelos `claude-*`.
- `llm_dynamic_models.sh` no tiene llamadores fuera de sus pruebas; el User-Agent de web_fetch sigue siendo `asis-coder/<VERSION>`; agents.sh baja la conversación completa cada 3 s (existe `/conversation/status`); leer un mail lo marca como leído.
- Receta domotica: `date +%s%3N` no funciona con el `date` de macOS; la plantilla fija `HUE_BRIDGE_IP=10.0.0.55`.

**Hallazgos del cierre (en el CLI y en el harness)**
- **Casos de paridad vacíos (arreglado).** El `/bin/bash` 3.2 de macOS expande llaves dentro de `"$(… "{\"a\":1,\"b\":2}" …)"`. En `devops.sh` eso rompía el `rules.json` de los workers (el backend falso no arrancaba: worker_run_claude(_es), worker_flows(_all) y worker_flow_* pasaban sin una sola petición) y cinco configs (tickets_list_es, tickets_fix_dry_es, intake_alert_es, deploy_check, deploy_watch). Ahora pasan con peticiones reales; `rules()`/`cfg()` validan el JSON y `run_case.sh` falla si el backend falso no arranca.
- **`/tickets setup` en bash no lista tableros ni inboxes** con la respuesta real del backend (jq falla en `.instances` sobre un array y el error se descarta). Rust sí lista.
- **`false` booleano en la config no apaga nada** (`hf_config_get` = `jq -r '… // empty'`): `.tickets.ci_gate`, `.tickets.require_test` o `.loop.plan_eval` solo se apagan con el texto `"false"`. El README del CLI documenta `.tickets.ci_gate = false`. Rust conserva el comportamiento.

## 3. Diferencias intencionales

**Núcleo** ([core.md](groups/core.md))
- Binario compilado: no hay `source` de módulos ni chequeo de `jq`/`curl` (no los necesita).

**devops** ([devops.md](groups/devops.md))
- Timeout nativo para agentes, tests, `npm audit` y CI (bash usa `timeout(1)`, que macOS no trae).
- El motor nativo de workers y tickets corre como proceso hijo `hiveflow agent --yes`.
- `prompts.json` se sincroniza en un hilo y se escribe con temporal + rename (modo 600).
- `eval run`: se corrige el `n_touched` `"0\n0"` de bash.
- Catálogo de repos ordenado por bytes.
- Descargas y subidas con reqwest (30 s de conexión, 2 reintentos como `curl --retry 2`).
- `worker import`: la primera pasada es un proceso `hiveflow worker run`.
- Cards en paralelo en hilos; los resultados se aplican en orden, como en bash.
- `/tickets setup` lista tableros e inboxes (bash no, ver hallazgos).

**account** ([account.md](groups/account.md))
- `hiveflow update` y el auto-update: en el binario standalone (canal `binary`) bajan la release de GitHub, verifican `SHA256SUMS` y reemplazan el ejecutable (ver [DISTRIBUTION.md](DISTRIBUTION.md)); desde un clon git, npm o `~/.hiveflow/cli` avisan pero no instalan (rc 1, "Self-update is not available yet…").
- `--version` / banner: el binario es la versión de Cargo (2.x), bash sigue en 1.x; la paridad normaliza cada una a `<VERSION>`.
- `swarm`: corre en un bash 4+ aparte con un shim que carga los mismos módulos (exit 197 si uno no carga).
- `/open N` en `/agents <nombre>` funciona (en bash siempre decía "No attachment N").
- Ganchos solo para pruebas: `HF_MAIL_TTY`, `HF_BLURB_DEVS`, `HF_NPM_REGISTRY`, `HF_RELEASES_URL`, `HIVEFLOW_RELEASES_BASE`, `HF_AGENTS_POLL_SECS`, `HIVEFLOW_BASH`.
- No se replica el `echo -e` sobre textos del backend (`\n` literal).
- `bg_check` del updater en un hilo (si el proceso termina antes, se repite en la próxima apertura).

**engine** ([engine.md](groups/engine.md))
- `dispatch_tool` consulta el registro (tras el reset de plan mode responde `tool not registered`).
- `CODER_SUBAGENT_BIN` apunta al binario actual, no a `hiveflow.sh`.
- `TOOL_LOOP_MAX_ITERATIONS` = 25 por defecto (el valor efectivo en bash).
- Error de red: `…: curl failed: curl: <error de reqwest>` (solo stderr, mismo rc).
- `hf_docs_sync` en segundo plano corre en un hilo.
- Modo interactivo con rustyline en TTY; Ctrl-C en el prompt se ignora.
- `/ask`: overrides de URL solo para pruebas (`HF_ASK_*`); tipos raros en `.error.message` se imprimen como JSON.
- `_gemini_transform_tools` conserva el orden de claves.
- `llm_dynamic_models`: reqwest salvo que se defina `CODER_DYNAMIC_MODELS_CURL_BIN`.

**shell** ([shell.md](groups/shell.md))
- Daemon de Remote Control: `hiveflow remote __rc-daemon <sid>` (proceso hijo, no subshell).
- Tareas de la web: `hiveflow remote __rc-exec run|slash`.
- Runner de `/remote run`: `hiveflow remote __run-node`.
- Envíos "fire and forget" en hilos que se esperan antes de salir.
- `trap` del daemon → self-pipe: SIGTERM/SIGINT mandan `/disconnect` y salen con 0.
- `/remote sessions` lee `{sessions:[…]}` del backend.
- Editor del REPL con TTY: rustyline (mismos atajos).

**tools** ([tools.md](groups/tools.md))
- `grep_search` nativo (emula rg o `grep -rnE`; salida ordenada por ruta; regex del crate `regex`).
- `glob_files` une rutas con una sola barra.
- `bash_exec`/`subagent`: la duración no suma la latencia del watchdog; salida no UTF-8 con pérdida.
- `web_fetch`: HTTP nativo (no existe "curl not found"; mismos códigos de salida de curl).
- `subagent`: el recurso del permiso se corta por carácter.
- MCP con `params` inválido: sin el ruido de `jq --argjson`.
- Permisos siempre enlazados (no aplica "permissions.sh no cargado").
- Glob con `[` sin cerrar: literal.

**Endpoints** ([ENDPOINTS.md](ENDPOINTS.md)): self-update por tarball/npm y `/rc/sessions` (arriba).

## 4. Prueba manual de lo `[~]`

Usar una config y un HOME de prueba para no tocar la cuenta real:

```bash
cd rust && cargo build --release && export HF=$PWD/target/release/hiveflow
export HOME=$(mktemp -d) HIVEFLOW_CONFIG_DIR=$HOME/.config/hiveflow
$HF env dev        # backend de desarrollo, nunca prod
```

| # | Qué | Cómo | Esperado |
|---|---|---|---|
| 1 | Login: device code vencido y backend caído (`auth.rs`) | `$HF` → opción de suscripción y no aprobar en 10 min. Luego `$HF env localhost:9` y `$HF` | "expired" / mensaje de "sin respuesta" (000), igual que bash |
| 2 | `/logout` | en el REPL: `/logout`, luego `jq .auth $HIVEFLOW_CONFIG_DIR/config.json` | sin token del entorno; el siguiente `$HF` pide login |
| 3 | Selector con flechas (`ui::pick`) | en una terminal real: `$HF worker add` | ↑/↓ mueven, Enter elige, Esc cancela ("Cancelled.") |
| 4 | Enlaces OSC 8 | `$HF` → `/help` en iTerm2 o VS Code y en Terminal.app; luego `HF_LINKS=0 $HF` | clicables en iTerm/VS Code; URL en texto en Terminal.app y con `HF_LINKS=0` |
| 5 | `HIVEFLOW_ROOT` por symlink | `ln -s $HF /usr/local/bin/hf-rs && hf-rs` → `/skills` | lista las skills builtin (carrusel, domotica…) |
| 6 | Modelo por defecto | `/llm` → `1` → Enter | guarda `claude-sonnet-4-6` (o `HIVEFLOW_DEFAULT_CLAUDE_MODEL`) |
| 7 | `/llm` con key secreta | `/llm` → `2` → pegar una key | no se ve al teclear; queda en `.llm.key` |
| 8 | `/tools` y `/health` | en el REPL | lista y versión de los CLIs instalados en la máquina, igual que `./hiveflow.sh` |
| 9 | `/install claude` | en una VM o máquina sin Claude Code: `/install claude` | baja `claude.ai/install.sh`, instala y dice "claude installed." |
| 10 | Editor del REPL (rustyline) | `$HF`: `/` con el buffer vacío, shift+tab, ↑ (historial), Ctrl+C con buffer vacío | paleta de comandos, cambia el modo, historial, sale con 130 |
| 11 | Agente interactivo: spinner, Esc y `/cost` | `$HF agent` en TTY, pedir algo largo, pulsar Esc; luego `/cost` | "thinking… Ns", Esc interrumpe el turno, `/cost` muestra tokens |
| 12 | Permiso interactivo `[y/N/a]` | `$HF agent "crea /tmp/hf-x.txt con hola"` (sin `--yes`) | pregunta antes de `write_file`; `a` lo agrega al allowlist |
| 13 | web_fetch con renderer externo | `brew install lynx`; `$HF agent --yes "lee https://example.com con web_fetch format text"` | `renderer=lynx` |
| 14 | `/fix` real: ramas de triage, diff guard, CI rojo/pendiente, reintentos del loop | tablero de prueba en dev + repo de prueba en GitHub; `$HF` → `/tickets setup`, crear tickets que provoquen `needs_info`, `duplicate`, `too_large`, un fix que toque `.env` y uno con tests en rojo; `$HF tickets fix <id>` | mismos movimientos de card, mensajes al chat y métricas que `./hiveflow.sh tickets fix <id>` |
| 15 | `hf_tickets_gc` | tras un `$HF tickets watch` real | `~/.cache/hiveflow/worktrees` sin worktrees viejos |
| 16 | `eval run` con casos | `$HF eval add <repo> <sha>` y `$HF eval run` con claude real | archivo `runs/run-*.jsonl` con puntuaciones |
| 17 | Updater por git y aviso al abrir | instalación desde un clon git con `origin` adelantado: `$HF update` y abrir `$HF` | detecta la versión nueva (`git ls-remote`), avisa una vez por hora; no instala (diferencia intencional) |

## 5. Cómo correr toda la verificación

```bash
cd rust && . ~/.cargo/env
cargo build && cargo test                              # 182 pruebas (146 unitarias + 36 de integración)
bash tests/parity/cases/core.sh                        # 25
bash tests/parity/cases/account.sh                     # 123
bash tests/parity/cases/devops.sh                      # 97   (PARITY_KEEP=1 conserva artefactos)
bash tests/parity/cases/shell.sh                       # 36
bash tests/parity/cases/tools.sh                       # 3
ENGINE_PARITY_WITH_TOOLS=1 bash tests/parity/cases/engine.sh   # 22
```

Total: 306 casos de paridad. Cada caso corre el mismo comando con `hiveflow.sh` y con el binario contra
`mock_backend.py` y compara rc, stdout, las peticiones exactas y la config resultante. Los artefactos
quedan en `$PARITY_OUT/<caso>/{bash,rust}/` (`requests`, `stdout`, `config`). En `config.json` o en
`STDIN_FILE`, `@PORT@` se reemplaza por el puerto del backend falso. Nada sale de localhost: `gh`,
`claude`, `npm`, `crontab`, `timeout` y el navegador son falsos, y `HOME` y la config son temporales.

## 6. Nuevo en Rust (no existe en bash)

- **`hiveflow worker daemon <name>`**: la misma pasada de `worker run` (mismo lock) en bucle, sin cron. Relee `.every` en cada vuelta, se detiene si se borra el worker y sirve para launchd o systemd. Para pruebas: `HIVEFLOW_WORKER_DAEMON_PASSES=N`, `HIVEFLOW_WORKER_DAEMON_SLEEP=S`. Prueba: `devops_workers::daemon_runs_passes_at_cadence_without_cron`. Detalle en [devops.md](groups/devops.md).

## Plataformas probadas (4 dic 2026, commit 464a530)

Binario: `aarch64-unknown-linux-musl` estático (6.5 MB) compilado en rb000 con
`CC_aarch64_unknown_linux_musl=cc cargo build --release --target aarch64-unknown-linux-musl`;
en macOS el binario nativo arm64 (6.3 MB). Mismas 6 suites de paridad en cada nodo.

| Nodo | Sistema | jq | cargo test | Paridad (306) |
|---|---|---|---|---|
| Mac mini | macOS arm64 | 1.7.1 | 182/182 | 306/306 |
| rb000 | Debian 13, glibc 2.41 | 1.7 | 182/182 | 306/306 |
| rb001–rb003 | Debian 13, glibc 2.41 | 1.7 | — (mismo binario) | 306/306 |
| AGX | Ubuntu 22.04, glibc 2.35 | 1.6 → 1.7.1 en `/tmp/hf-jq` | — | 300/306 con jq 1.6 · **306/306 con jq 1.7.1** |
| Nano | Ubuntu 22.04, glibc 2.35 | 1.6 → 1.7.1 en `/tmp/hf-jq` | — | 300/306 con jq 1.6 · **306/306 con jq 1.7.1** |

En AGX y Nano los 6 casos que difieren (`engine_interactive_claude/gemini`,
`shell-remote-control-regfail`, `shell-repl-freetext`, `shell-repl-rc-local`,
`shell-repl-slash_more`) fallan **del lado de bash**: el CLI de bash usa funciones de
jq 1.7 (`jq: invalid JSON text passed to --argjson`) y con jq 1.6 no crea la sesión,
deja el hilo vacío o registra sin body. El binario de Rust no usa jq y se comporta
igual que en las Raspberry. Con jq 1.7.1 (binario oficial en `/tmp/hf-jq`, sin tocar
el del sistema) los 306 casos pasan también en AGX y Nano.

Bugs encontrados al probar en Linux y ya corregidos: escritura no atómica de los
archivos de estado de Remote Control (la sesión salía `?:?`) y `/remote stop` sin
esperar al daemon (un latido en vuelo la dejaba "connected").
