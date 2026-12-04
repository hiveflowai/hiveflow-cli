# Grupo shell — REPL y Remote Control

Módulos de bash: `lib/core/repl.sh` y `lib/core/remote.sh` →
`rust/src/core/repl.rs` y `rust/src/core/remote.rs`.

Estados: `[x]` portado y probado · `[~]` portado con una diferencia menor (explicada) ·
`[ ]` sin portar · `[-]` diferencia intencional.

## Cómo se verifica

| Capa | Dónde | Qué cubre |
|---|---|---|
| Paridad bash ↔ Rust | `rust/tests/parity/cases/shell.sh` (+ `shell/`: stdin del REPL, reglas del backend, CLIs de IA falsos en `shell/bin`, runs en `shell/runs`) | **36 casos**, todos verdes (rc, stdout, peticiones y config). Cubren el REPL por stdin: cada slash command, `/help` y sus temas en EN/ES, `/lang`, `/mode`, `/use`, `/route`, `/status`, comando desconocido, `exit`/`quit`/EOF, texto libre y `-p` con `claude`/`gemini` falsos. También `remote` como subcomando (ayuda EN/ES, relay, add/list/remove, status/logs con runs de ejemplo, sessions con array y con 500, stop, control sin cuenta, con registro fallido y con agente inexistente) y Remote Control con relay local dentro del REPL (conectar, ya conectada, sessions, stop). Además (cierre de ENDPOINTS.md): `/docs` (GET `/llms.txt`), `/ask` con proveedor hiveflow y ollama, `/llm` → ollama (GET `/api/tags`), `/tickets setup` (GET `/app-instances?appType=kanban|chat` con headers de org y workspace) y `/install gemini|codex|aider` con npm/python3 falsos y un PATH mínimo. El script normaliza lo que cambia entre corridas: ids de sesión e hilo, `sess-…`, `run-…`, la ruta `bash/`↔`rust/` y el 2.º tip, que es aleatorio. |
| Login (pendientes de core) | `rust/tests/parity/cases/core.sh` | Los 7 casos `core-login-*` (device ok/denied/404, token ok/bad/empty, opción inválida) están activos y verdes. `core.sh.pending` se borró. |
| REPL en tools | `rust/tests/parity/cases/tools.sh` | `/permissions`, `/hooks` y `/mcp` por stdin: 3/3. |
| Suites de bash portadas | `rust/tests/shell_remote.rs` | Corre el binario contra un relay HTTP falso en proceso que registra cada petición. Porta, caso por caso, test_remote_agent, test_remote_auth_stop, test_remote_web_output y test_rc_service_resume. Agrega el relay local (inbox → outbox), el latido que re-registra y el espejo de un turno local (`/append` + `/activity` + stop al salir). |
| Unitarias | `#[cfg(test)]` en remote.rs y repl.rs | split_status, poll (web/agent/legacy), strip_send, etime/descendientes de `ps`, candidatos a adjunto, sessions (las dos formas y el error), run-id, instrucciones por origen. TCC es el port de test_rc_tcc_permissions: un `ls` falso se queda colgado en el Escritorio, más carpeta sin permiso, sondeo en paralelo, permissions en register, vigilante con fifos, hint y menciones. En repl.rs: transcript/contexto, filtro de la paleta, palabras y sufijo del hilo. |

Correr: `cd rust && cargo build && cargo test && bash tests/parity/cases/shell.sh`.

Baseline de bash: test_remote_agent 34/34, test_remote_auth_stop 37/37,
test_remote_web_output 37/37, test_rc_service_resume 5/5, test_rc_tcc_permissions 29/29.
Hay dos suites que no son de este grupo:
- `tests/test_hiveflow_mode.sh` es del grupo tools (sale 0 y no imprime resumen).
- `tests/test_slash_expand.sh` prueba `_modo_agentico_expand_slash` del motor (55/55, grupo engine).

Seguridad de las pruebas:
- HOME, `HF_CONFIG_DIR` y `HF_RC_TCC_HOME` siempre apuntan a carpetas temporales.
- El backend es falso y local: `mock_backend.py` o el relay en proceso.
- Los CLIs de IA, `ls` y `ssh` son scripts falsos en PATH.
- El harness pone un `open` que no hace nada.
- Los daemons se matan al terminar: Drop en Rust y `daemon.pid` en `shell.sh`.
- No se usan launchd ni systemd. remote.sh no instala unidades; el servicio se reconoce solo por `HF_RC_RESTART_ON_UPDATE=1`, así que no hubo unidades que portar.
- No hay websocket: el relay es long-poll HTTP.

## Diferencias de proceso `[-]`

En bash, el CLI corre trabajo en subshells en segundo plano. Un binario no puede hacer fork de
su propio intérprete, así que Rust usa procesos hijos del mismo ejecutable, con subcomandos
ocultos:

| bash | Rust |
|---|---|
| `( _hf_rc_daemon "$sid" ) </dev/null >>daemon.log 2>&1 &` + `daemon.pid` | `hiveflow remote __rc-daemon <sid>`. Hereda HF_RC_SID, HF_RC_SESSION_SEED, HF_REPL_SESSION y HF_AUTO_UPDATED=1. Corre en su propio grupo de procesos (Ctrl+C no lo mata), pero no hace `setsid`, así que `/dev/tty` sigue disponible. Un hilo lo recoge para que no quede zombi. |
| La tarea de la web (`HF_RUN_FROM_RC=1 hf_run_request …` / `hf_handle_slash`) en un subshell con la salida a un archivo | `hiveflow remote __rc-exec run|slash <texto>` con HIVEFLOW_NO_SPINNER=1, HF_RUN_FROM_RC=1 y HF_RUN_INSTRUCTIONS en el entorno. El daemon lo vigila igual: progreso, latido y TCC. |
| Runner de `/remote run` (`( … ; _hf_run_finish ) &`) | `hiveflow remote __run-node <meta> <log> -- <cmd…>` |
| Envíos "fire and forget" `( _hf_rc_append … ) &`, `( _hf_rc_activity … ) &`, backfill | Hilos (`remote::bg`) que se esperan antes de salir (`remote::join_bg`). En bash seguían vivos después de que el CLI salía; en Rust morirían con el proceso. |
| `trap '_hf_relay_disconnect; exit 0' INT TERM` en el daemon | self-pipe + hilo: al recibir SIGTERM/SIGINT manda `/disconnect` y sale con 0 |

## Checklist por función

### repl.sh → repl.rs

| bash | Rust | St | Pruebas |
|---|---|---|---|
| hf_active_tool | `active_tool` | [x] | paridad status_mode, p-claude |
| hf_active_mode | `active_mode` | [x] | paridad status_mode |
| hf_prompt_label | `prompt_label` | [x] | en el prompt del daemon (tty) y en paridad (sin TTY no se pinta, igual que bash) |
| hf_help_topic / _en / _es | `help_topic`, `help_topic_en`, `help_topic_es` | [x] | paridad help_topics, help_es |
| hf_help / _en / _es | `help`, `help_en`, `help_es` (+ `engine::loaded()` para la sección swarm) | [x] | paridad help, help_es |
| hf_status | `status` | [x] | paridad status_mode, help_es |
| _hf_ed_redraw / _hf_ed_clear / hf_read_line | `TtyEditor` (rustyline) + `read_plain_line` | [~] | Sin TTY, `read_plain_line` lee línea por línea y sale en EOF; eso es lo que cubre toda la paridad. Con TTY se usa rustyline en lugar del editor propio de bash, con los mismos atajos: `/` con el buffer vacío abre la paleta, shift+tab cambia el modo y Ctrl+C con el buffer vacío sale (130). El repintado y el historial son de rustyline. |
| hf_env_tag | `env_tag` (→ `auth::env_tag`) | [x] | paridad remote-control-regfail |
| hf_status_line / _draw / _clear | `status_line`, `status_line_draw`, `status_line_clear` | [x] | Solo se pinta con TTY (igual que bash). Se probó a mano; la paridad no puede llegar ahí. |
| hf_palette | `palette`, `palette_entries`, `palette_filter` | [x] | unitaria palette_filter_prefix_then_substring. Con TTY, a mano. |
| hf_tip | `tip` | [x] | paridad freetext (el 1.º tip es fijo y los siguientes son aleatorios, como `$RANDOM`) |
| hf_session_transcript | `session_transcript`, `transcript_lines` | [x] | unitaria transcript_and_context; paridad slash_more (/resume) |
| hf_agent_resume / hf_resume_picker | `agent_resume`, `resume_picker`, `resume_rows` | [x] | paridad slash_more (picker sin TTY consumiendo stdin, idéntico a bash) |
| hf_mode_banner | `mode_banner`, `toggle_mode` | [x] | paridad status_mode |
| hf_lang_cmd | `lang_cmd` | [x] | paridad help_es |
| hf_session_context / hf_session_last_assistant | `session_context`, `context_of`, `session_last_assistant`, `message_text` | [x] | unitaria transcript_and_context |
| _hf_native_turn | `native_turn`, `native_or_run` | [x] | paridad slash_more (/agent) |
| _hf_run_chrome | `chrome` (con HF_RUN_FROM_RC escribe en /dev/tty, nunca en la salida que va a la web) | [x] | shell_remote web_prompt_runs_and_responds (sin Router, sin eco ni "exit 0") |
| hf_run_request | `run_request` (+ `run_request_inner`, `run_tee`, `run_with_spinner`, `record_exchange`, `strip_ansi_cr`) | [x] | paridad p-claude, p-es, freetext; shell_remote web_prompt_* y local_turn_is_mirrored_with_append |
| hf_split_shell_words | `split_shell_words` (→ `agents::split_shell_words`) | [x] | unitaria words_and_suffix; agents.rs |
| hf_handle_slash | `handle_slash` (devuelve 42 para salir) | [x] | paridad misc, slash_more, help*, status_mode y los 3 casos de tools.sh (`/permissions`, `/hooks`, `/mcp` → `permissions::cli`, `hooks::cli`, `mcp_client::cli`) |
| hf_repl | `repl` | [x] | paridad (todos los casos `shell-repl-*`, login de core); al salir detiene el espejo (`rc_stop`) y espera los envíos |

### remote.sh → remote.rs

| bash | Rust | St | Pruebas |
|---|---|---|---|
| hf_remote_nodes / hf_runs_dir | `nodes`, `runs_dir` | [x] | paridad remote-list-empty, status-runs |
| hf_remote_add / hf_remote_remove / hf_remote_list | `remote_add`, `remote_remove`, `remote_list` | [x] | paridad add-local/bad/usage, repl misc. Para `user@host` usa `ssh -o BatchMode=yes` igual que bash; no se probó contra un nodo real. |
| _hf_node_field / _hf_run_id | `node_field`, `run_id` | [x] | unitaria run_ids |
| hf_remote_run / _hf_run_finish | `remote_run`, `run_node` (`__run-node`), `run_finish` | [x] / [-] | El runner es un proceso hijo (ver arriba). La meta y la métrica son las mismas. |
| hf_remote_status / hf_remote_logs | `remote_status`, `remote_logs` | [x] | paridad status-none, status-runs, logs-none, logs-tail |
| hf_remote_relay / _hf_relay_local_dir | `relay`, `local_dir`, `http_url` | [x] | paridad relay, relay-set, control-noauth |
| hf_remote_session / _hf_rc_state_dir / hf_rc_mirror_active | `remote_session`, `session_seed`, `state_dir`, `mirror_active` | [x] | paridad rc-local; shell_remote service_resumes_its_conversation |
| _hf_relay_register | `relay_register`, `register_body`, `Reg` (en lugar de las variables HF_RC_*) | [x] | shell_remote agent_link_and_start_ack, service_resumes…, heartbeat_reregisters…; unitaria TCC |
| _hf_relay_start_ack | `relay_start_ack` | [x] | shell_remote register_failure_acks_the_request |
| _hf_rc_resolve_agent | `resolve_agent` | [x] | shell_remote agent_link…; paridad control-agent404 |
| _hf_rc_split_status / _hf_rc_note_status / _hf_rc_last_status / _hf_rc_is_auth_rejection | `split_status`, `note_status`, `last_status`, `is_auth_rejection` | [x] | unitaria split_status_cases. Rust recibe el código HTTP aparte; `split_status` se conserva para la misma semántica. |
| _hf_rc_auth_stop | `auth_stop` | [x] | shell_remote auth_rejection_stops_the_daemon (401, 403, HF_RC_AUTH_FAIL_MAX) |
| _hf_rc_update_due / _hf_rc_update_stop | `update_due`, `update_stop` | [x] | Mismo flujo (HF_RC_RESTART_ON_UPDATE, HF_RC_UPDATE_CHECK_SECS). No hay prueba automática: necesita un servidor de versiones; bash tampoco la tiene. |
| _hf_rc_tcc_enabled / _dir / _label / _labels / _app / _hint / _warn / _mentioned | `tcc_enabled`, `tcc_dir`, `tcc_label`, `tcc_labels`, `tcc_app`, `tcc_hint`, `tcc_warn`, `tcc_mentioned` | [x] | unitaria tcc_probe_permissions_hint_and_watch |
| _hf_rc_probe_folder / _hf_rc_probe_permissions | `probe_folder`, `probe_permissions` (las tres en hilos) | [x] | ídem (ok / blocked con `ls` colgado / denied con chmod 000 / inexistente) |
| _hf_rc_permissions_json / _arg / _missing / _mark | `permissions_json`, `permissions_arg`, `permissions_missing`, `permissions_mark` | [x] | ídem; shell_remote heartbeat_reregisters_and_carries_permissions |
| _hf_rc_descendants / _hf_rc_tcc_watch | `descendants_of`, `etime_secs`, `tcc_watch` (lee `ps -A -o pid=,ppid=,etime=,command=`) | [x] | unitarias etime_and_descendants y TCC (vigilante con fifos) |
| _hf_relay_heartbeat / _hf_relay_disconnect | `relay_heartbeat`, `relay_disconnect` | [x] | shell_remote heartbeat_reregisters…, local_relay_inbox_to_outbox, agent_link… |
| _hf_relay_poll | `relay_poll`, `parse_poll`, `Pending` | [x] | unitaria poll_parsing; shell_remote web_prompt_*, local_relay… |
| _hf_rc_strip_send | `strip_send` | [x] | unitaria strip_send_lines; shell_remote web_prompt_runs_and_responds |
| _hf_relay_respond / _hf_relay_progress | `relay_respond`, `relay_progress` | [x] | shell_remote web_prompt_*, local_relay… |
| _hf_rc_activity | `rc_activity` | [x] | shell_remote local_turn_is_mirrored_with_append |
| _hf_rc_resolve_path / _hf_rc_upload_one / _hf_rc_mtime / _hf_rc_collect_files | `resolve_path`, `upload_one` (multipart con reqwest), `mtime`, `file_candidates`, `collect_files` | [x] | unitaria candidates; shell_remote web_prompt_runs_and_responds (sube el archivo marcado con HF_SEND) |
| _hf_rc_instructions / _hf_rc_prompt_with_files | `rc_instructions`, `prompt_with_files` | [x] | unitaria instructions_by_origin; shell_remote (el motor recibe la nota) |
| hf_rc_send | `rc_send` | [x] | paridad misc (`/send` sin ruta y sin espejo) |
| _hf_rc_append / _hf_rc_backfill / hf_rc_attach_thread | `rc_append`, `backfill`, `attach_thread` | [x] | shell_remote local_turn_is_mirrored_with_append; también "sin /append en turnos de la web" en web_prompt_* |
| hf_rc_stop | `rc_stop(quiet)` | [x] | paridad stop-none, rc-local; shell_remote heartbeat_reregisters… |
| hf_remote_control | `remote_control`, `spawn_daemon` | [x] / [-] | paridad rc-local, control-noauth/regfail/agent404; shell_remote. El daemon es un hijo (ver arriba). |
| _hf_rc_daemon | `daemon`, `handle_pending`, `spawn_task`, `trap_disconnect` | [x] / [-] | shell_remote auth_*, transient_failures_keep_it_alive (401 aislado, 500 con backoff, sin red), web_prompt_*, local_relay… |
| hf_remote_sessions | `remote_sessions`, `sessions_lines`, `sessions_cmd` | [-] | Ver abajo. Unitaria sessions_both_shapes; paridad sessions-array y sessions-500. |
| hf_remote_cmd | `cmd` (+ `help`) | [x] | paridad remote-help, remote-help-es y todos los `shell-remote-*` |

`GET {rc}/sessions` `[-]`: el backend responde `{sessions:[…]}` (ENDPOINTS.md, sección 4).
El `jq '.[] | … .status'` de bash recorre los valores de ese objeto, así que falla con rc 5 y no
imprime nada. Rust recorre `sessions` cuando viene así. Con cualquier otra forma hace lo mismo
que jq: un array se lista, un objeto de error falla con rc 5, y un cuerpo vacío o una falla de
red no imprimen nada y salen con rc 0. El caso de paridad `sessions-500` confirma rc 5 en los dos.

## Ediciones fuera de repl.rs / remote.rs

- `rust/src/core/engine.rs`: se agregó `pub fn loaded()` (equivale a `HF_ENGINE_LOADED`). El `/help` del REPL lo usa para decidir si muestra la sección swarm.
- `rust/src/core/ui.rs`: `read_line` y `read_secret` imprimen el prompt como `read -p`, es decir, en stderr y solo si stdin es una terminal. Antes iba a stdout siempre, y por eso los 7 casos de login pendientes no daban paridad.
- `rust/src/core/tools.rs`: la línea `────` del encabezado de `/tools` se rellena por bytes (`tickets::pad`), igual que `printf %-8s` en bash 3.2. Lo detectó la paridad `shell-repl-misc`.
