# Grupo tools: herramientas del agente, permisos, hooks y MCP

Módulos de bash: `lib/agent/tools/*.sh`, `lib/agent/permissions.sh`,
`lib/agent/hooks.sh` y `lib/agent/mcp_client.sh`.
Módulos de Rust: `rust/src/agent/tools/*.rs`, `rust/src/agent/permissions.rs`,
`rust/src/agent/hooks.rs` y `rust/src/agent/mcp_client.rs`.

## Cómo se verifica

Nada de este grupo se alcanza con un comando de primer nivel. En bash se llega
por los slash commands del REPL (`/permissions`, `/hooks`, `/mcp` en
`lib/core/repl.sh`) y por el motor agéntico (`hiveflow agent`). Ambos son de otros
grupos (shell y engine) y todavía no están portados. Por eso la paridad se
comprueba **dentro del crate**: los tests de `rust/src/agent/tools/tests/*.rs`
corren el código original de bash (lo cargan con `source` desde `lib/`) y comparan
byte a byte stdout, stderr, código de salida y los archivos que quedan en disco.

- Definiciones: `serde_json::to_string(definition())` es igual a
  `tool_X_definition | jq -c .` en las 9 tools. Los JSON están en
  `rust/src/agent/tools/defs/*.json`, copiados tal cual de los heredocs.
- Handlers: los tests `same_output_as_bash*` pasan las mismas entradas a
  `tool_X_handler` de bash y al handler de Rust.
- Permisos, hooks y MCP: comparan secuencias completas de la CLI
  (`permissions_cli`, `hooks_cli`, `mcp_cli`) y escenarios de MCP corridos en un
  solo proceso de bash contra `tests/fixtures/mcp_stub_server.sh`.
- Aislamiento: `util::testing::Sandbox` pone `HOME`, `HF_CONFIG_DIR`,
  `HIVEFLOW_CONFIG_DIR`, `HF_CONFIG_FILE`, `HIVEFLOW_ENGINE_DIR` y
  `PERMISSIONS_CONFIG` en un directorio temporal. También fija el cwd y manda
  stdin a `/dev/null`. La única red es `127.0.0.1`: `HttpServer` de pruebas para
  web_fetch y hiveflow_mode, y puertos cerrados para los errores de conexión.

Paridad de caja negra: `rust/tests/parity/cases/tools.sh` tiene 3 casos que
alimentan el REPL por stdin (`tools/repl_{permissions,hooks,mcp}.txt`, con
`tools/config.json` que trae un token falso para saltar el onboarding). Del lado de
bash funcionan. Del lado de Rust **fallan hoy**, porque el REPL todavía no está
portado ("Invalid option"). Pasarán cuando el grupo shell despache
`/permissions`, `/hooks` y `/mcp` a `permissions::cli`, `hooks::cli` y
`mcp_client::cli`. Ojo: el REPL de bash hace `permissions_cli $args` sin comillas,
así que parte los argumentos por palabras y expande globs. Los casos lo ejercitan
a propósito.

## Contrato con el motor (grupo engine)

- `ToolOutput { stdout, rc, stderr }`. bash le pasa al LLM `stdout+stderr`
  (`2>&1`) y al hook `tool_post` solo stdout. En Rust, el motor debe darle
  `out.combined()` al LLM y `out.stdout` al hook. Los mensajes de error (incluidos
  los `DENIED: …` de `confirm_permission`) van en `stderr`. Construir con
  `ToolOutput::ok`, `fail` o `err`, no con un literal del struct.
- JSON inválido en la entrada: lo rechaza `dispatch_tool` (rc 2, grupo engine).
  Los handlers reciben un `serde_json::Value` ya parseado.
- `subagent` lanza `std::env::current_exe()` (o `CODER_SUBAGENT_BIN`) como
  `<bin> -agent <prompt>`, con `CODER_SUBAGENT_DEPTH=<depth+1>`. El binario de Rust
  ya acepta `-agent`.

## Checklist: función de bash → Rust

### lib/agent/tools/*.sh
| bash | Rust | estado |
|---|---|---|
| `tool_read_file_definition` / `_handler` | `tools::read_file::{definition, handler, register}` | [x] |
| `tool_write_file_definition` / `_handler` | `tools::write_file::{definition, handler, register}` | [x] |
| `tool_edit_file_definition` / `_handler` | `tools::edit_file::{definition, handler, register}` (+ `count_occurrences`, `replace_all`) | [x] |
| `tool_glob_files_definition` / `_handler` (`find`) | `tools::glob_files::{definition, handler, register}` (`find` nativo) | [x] |
| `tool_grep_search_definition` / `_handler` | `tools::grep_search::{definition, handler, register}` | [x] |
| `_grep_search_pick_tool` | `grep_search::pick_tool` | [x] |
| rg / grep externos | `grep_search::run_rg` / `run_grep` (nativos, crate `regex`) | [-] ver diferencias |
| `tool_bash_exec_definition` / `_handler` | `tools::bash_exec::{definition, handler, register}` | [x] |
| `_bash_exec_truncate` / `_subagent_truncate` | `util::truncate_bytes` | [x] |
| `_bash_exec_emit_section` / `_subagent_emit_section` | `util::emit_section` | [x] |
| watchdog (`sleep` + `kill -TERM` + gracia + `kill -KILL`), `CODER_TOOL_LIVE_STREAM` con `tee` | `util::run_with_watchdog` | [x] |
| `tool_subagent_definition` / `_handler` | `tools::subagent::{definition, handler, register}` | [x] |
| `_subagent_resolve_bin` | `subagent::resolve_bin` (`CODER_SUBAGENT_BIN`, si no `current_exe()`) | [x] |
| recorte del recurso para el permiso | `subagent::resource_of` | [x] |
| `tool_web_fetch_definition` / `_handler` | `tools::web_fetch::{definition, handler, register}` | [x] |
| `_web_fetch_url_scheme_ok` | `web_fetch::scheme_ok` | [x] |
| `_web_fetch_url_blocks_metadata` | `web_fetch::blocks_metadata` | [x] |
| `_web_fetch_curl` | `web_fetch::fetch` (reqwest, códigos de salida de curl) | [x] |
| `_web_fetch_render_html` (pandoc / lynx / w3m / fallback-strip) | `web_fetch::render_html`, `fallback_strip` | [x] (el fallback está comparado con el pipeline awk/sed) / [~] renderers externos: no están instalados en esta máquina |
| `_web_fetch_truncate_string` | `util::truncate_bytes` | [x] |
| `tool_hiveflow_mode_definition` / `_handler` | `tools::hiveflow_mode::{definition, handler, register}` | [x] |

### lib/agent/permissions.sh
| bash | Rust | estado |
|---|---|---|
| `_permissions_match_pattern` | `util::glob_match` (semántica de `[[ == ]]`, comparada con bash) | [x] |
| `_permissions_is_read_only_tool` | `READ_ONLY_TOOLS` | [x] |
| `_permissions_check_hard_deny` | `check_hard_deny` + `HARD_DENY_PATTERNS` | [x] |
| `_permissions_check_user_list` | `check_user_list` | [x] |
| `permissions_init` | `init() -> Result<(), String>` | [x] |
| `check_permission` + `PERMISSION_REASON` | `check()` + `last_reason()` | [x] |
| `_permissions_atomic_jq_update` | `atomic_update` (mktemp + rename, JSON con 2 espacios) | [x] |
| `permissions_allow` / `permissions_deny` | `allow` / `deny` (`unique_by` → orden + dedup) | [x] |
| `permissions_remove` | `remove` | [x] |
| `permissions_list` | `list` | [x] |
| `confirm_permission` | `confirm` / `confirm_to(…, &mut err)` / `coder_yes()` | [x] (sin TTY; [~] prompt interactivo `[y/N/a]`, sin prueba automática: necesita una TTY) |
| `_permissions_cli_usage` / `permissions_cli` | `usage` / `cli` / `cli_to` | [x] |

### lib/agent/hooks.sh
| bash | Rust | estado |
|---|---|---|
| `hooks_config_path` / `hooks_init` | `config_path` / `init` | [x] |
| `_hooks_valid_event` | `valid_event` | [x] |
| `hooks_list_for` | `list_for() -> Result<Vec<String>, i32>` | [x] |
| `hooks_run` | `run(event, tool, input, Option<exit>, Option<output>) -> i32` | [x] |
| `_hooks_exec_one` (variables `CODER_HOOK_*`, recorte, reporte de fallas) | `exec_one` | [x] |
| `_hooks_cli_usage` / `_write` / `_load` / `hooks_cli` | `usage` / `write` / `load` / `cli` / `cli_to` | [x] |

### lib/agent/mcp_client.sh
| bash | Rust | estado |
|---|---|---|
| `_mcp_conn_index` / `_mcp_alloc_fds` / `_mcp_registry_remove` | `CONNS` (Vec de `(nombre, pid, Arc<Mutex<Conn>>)`) + `find` | [x] (sin fds: hilo lector + canal) |
| `_mcp_next_id` | `Conn::next_id` | [x] |
| `_mcp_build_request` / `_mcp_build_notification` | `build_request` / `build_notification` | [x] |
| `_mcp_parse_message` | `parse_message -> Msg` | [x] |
| `_mcp_write_line` / `_mcp_read_line` | `write_line` / `rx.recv_timeout` | [x] |
| `mcp_is_connected` / `mcp_list_connections` | `is_connected` / `list_connections` | [x] |
| `mcp_connect` (handshake `initialize` + `notifications/initialized`) | `connect` | [x] |
| `mcp_send_request` / `mcp_send_notification` / `mcp_close` | `send_request` / `send_notification` / `close` | [x] |
| `mcp_list_tools` (paginación) / `mcp_call_tool` | `list_tools` / `call_tool` | [x] |
| `_mcp_sanitize_name` / `_mcp_proxy_index` / `_mcp_proxy_definition` / `_mcp_proxy_handler` | `sanitize_name` / `PROXIES` / `proxy_definition` / `proxy_handler` | [x] |
| `_mcp_register_proxy` (`eval` de `tool_mcp__…`) | `register_proxy` (closure registrada en `tools`) | [x] |
| `mcp_register_tools_for_connection` / `mcp_register_all_tools` / `mcp_unregister_tools_for_connection` | mismas funciones sin el prefijo `mcp_` | [x] |
| `mcp_config_path` / `_load` / `_write` / `_init` / `_list_servers` / `_get_server` | `config_*` | [x] |
| `mcp_autoconnect_enabled_servers` | `autoconnect_enabled_servers` / `autoconnect_to(&mut err)` | [x] |
| `_mcp_cli_valid_name` / `_mcp_cli_usage` / `mcp_cli` | `valid_name` / `usage` / `cli` / `cli_to` | [x] |

## Diferencias intencionales [-]

- **grep_search:** la búsqueda es nativa. Emula rg (respeta `.gitignore`, se
  salta binarios y ocultos) si `rg` está en el PATH; si no, emula `grep -rnE`. La
  salida va ordenada por ruta: grep sigue el orden de `readdir`. Por eso, con
  `max_results`, puede quedarse con líneas distintas. Las regex son las del crate
  `regex`, no ERE de POSIX (casi siempre coinciden; las clases POSIX tipo
  `[[:alpha:]]` sí se soportan).
- **glob_files:** une rutas con una sola barra, como GNU find. El `find` de BSD en
  macOS imprime `dir//x` cuando `path` termina en `/`.
- **bash_exec / subagent:** la duración no arrastra la latencia de 1 s del
  sondeo del watchdog de bash. Una salida que no es UTF-8 se convierte con
  pérdida (`from_utf8_lossy`).
- **web_fetch:** ya no existe el error "curl not found", porque el HTTP es
  nativo. Los códigos de salida de curl se reproducen (6, 7, 28, 47, 3, 60, 56).
- **subagent:** el recurso que se muestra en el permiso se corta en un límite de
  carácter, no de byte.
- **MCP:** con JSON inválido en `params`, bash muestra además el ruido de
  `jq --argjson`. Rust da solo el mensaje final, con el mismo rc.
- **"permissions.sh no cargado":** esos casos de bash no aplican, porque en Rust
  el módulo de permisos siempre está enlazado.
- **Timeout de hooks:** `CODER_HOOK_TIMEOUT` solo se aplica si hay `timeout` o
  `gtimeout` en el PATH, igual que en bash. Esta Mac no tiene ninguno de los dos.
- **Glob con `[` sin cerrar:** en Rust se toma como literal. bash 3.2 no lo hace
  coincidir. Es un caso límite que nadie usa.

Rarezas de bash que se conservan a propósito:
- `$(jq -re …)` quita los saltos de línea finales de `content`, `old_string` y
  `new_string`.
- Los archivos escritos por mktemp + mv quedan con permisos 0600.
- `unique_by` ordena el allowlist y el denylist.
- hooks.json y mcp.json se escriben compactos; permissions.json, con 2 espacios.
- El escape `@tsv` en los listados de hooks y MCP.
- Los índices de `/hooks remove` empiezan en 1.

## Variables de entorno y archivos

- Directorio del motor: `CONFIG_DIR = ${HIVEFLOW_ENGINE_DIR:-$HOME/.config/coder-cli}`.
- Archivos:
  - `PERMISSIONS_CONFIG` (default `$CONFIG_DIR/permissions.json`)
  - `CODER_HOOKS_CONFIG` (`hooks.json`)
  - `CODER_MCP_CONFIG` (`mcp.json`)
  - `CODER_BACKUP_DIR` (`$CONFIG_DIR/backups`)
- Generales: `CODER_YES`, `CODER_TOOL_LIVE_STREAM`.
- bash_exec: `CODER_BASH_EXEC_MAX_OUTPUT_BYTES`, `CODER_BASH_EXEC_KILL_GRACE_SECONDS`.
- grep_search: `CODER_GREP_FORCE_TOOL`.
- web_fetch: `CODER_WEB_FETCH_{USER_AGENT,MAX_REDIRECTS,DEFAULT_MAX_BYTES}`; también `VERSION` para el User-Agent `asis-coder/${VERSION:-dev}`.
- subagent: `CODER_SUBAGENT_{BIN,DEPTH,MAX_DEPTH,MAX_OUTPUT_BYTES,KILL_GRACE_SECONDS}`.
- hooks: `CODER_HOOK_{INPUT_MAX,OUTPUT_MAX,TIMEOUT}`.
- MCP: `CODER_MCP_{TIMEOUT,AUTOCONNECT,SERVER_STDERR_LOG,TOOLS_LIST_MAX_PAGES,PROTOCOL_VERSION,CLIENT_NAME,CLIENT_VERSION}`.

## Endpoints

| Tool | Petición | Base |
|---|---|---|
| hiveflow_mode | `POST /api/hiveflow-mode/run`, `Authorization: Bearer <token>`, body `{code, intent, timeoutSeconds}` (JSON con 2 espacios, como `jq`). 401/403 → "not authorized", 402 → "not enough credits", 404 → "does not support", 503 → "sandboxes are disabled" | `auth::api_url()` |
| web_fetch | `GET` a la URL que pide el modelo (solo http/https; bloquea `169.254.169.254`), `Accept: */*`, sin gzip, redirecciones limitadas | — |

## Tests portados (bash → Rust)

Baseline de bash en esta máquina (`CODER_TESTS_OFFLINE=1`, stdin `/dev/null`):
todas las suites pasan (grep_search: 46 pasan y 4 se saltan, porque no hay rg).

| Suite de bash | Tests de Rust (`agent::…::tests::`) |
|---|---|
| test_read_file.sh (18) | `tools::read_file::{registration_and_definition, definition_matches_bash_byte_for_byte, happy_path_limit_and_offset, errors, same_output_as_bash}` |
| test_write_file.sh (40) | `tools::write_file::{registration_and_definition, new_file_overwrite_backup_empty_multiline, bash_quirks_preserved, validation_and_containment, permissions_gate, same_output_as_bash}` |
| test_edit_file.sh (60) | `tools::edit_file::{registration_and_definition, replacements, dry_run, validation_containment_permissions, same_output_as_bash}` |
| test_literal_replace.sh (20; solo la parte de `hf_str_replace_into`) | `tools::edit_file::literal_replace_cases`. El resto de la suite es de `core/tools.sh`, prompts, skills y remote (otros grupos) |
| test_glob_files.sh (63) | `tools::glob_files::{registration_and_definition, validation, happy_paths, same_output_as_bash}` |
| test_grep_search.sh (46+4 skip) | `tools::grep_search::{registration_and_definition, validation, grep_mode, auto_detection_and_rg_mode, rg_semantics, same_output_as_bash_grep_mode}` |
| test_bash_exec.sh (50) | `tools::bash_exec::{registration_and_definition, happy_paths, timeout_and_truncation, validation, permissions_and_denylist, same_output_as_bash}` |
| test_bash_exec_stream.sh (23) | `tools::bash_exec::live_stream` |
| test_web_fetch.sh (66) | `tools::web_fetch::{registration_and_definition, input_validation, scheme_and_metadata_guards, happy_paths, network_errors_map_to_curl_codes, permission_gating, fallback_strip_matches_bash_pipeline, same_output_as_bash_curl}` |
| test_subagent.sh (54) | `tools::subagent::{registration_and_definition, default_bin_is_this_executable, happy_paths_and_depth, timeout_and_truncation, validation_and_permissions, same_output_as_bash}` |
| test_smoke_subagent_offline.sh (19) | Parte de la tool: `tools::subagent::happy_paths_and_depth` (header, depth, "refusing to spawn child" en `combined()`). El loop con un LLM simulado es del grupo engine |
| test_hiveflow_mode.sh (16) | `tools::hiveflow_mode::{definition_is_valid, runs_and_maps_errors, validation_session_permission}` |
| test_permissions.sh (60) | `permissions::{defaults_and_check_semantics, confirm_semantics, check_matches_bash}` |
| test_permissions_cli.sh (32) | `permissions::{cli_cases, cli_matches_bash}` |
| test_hooks.sh | `hooks::{config_path_and_init, list_for_semantics, run_behaviour, failure_report_matches_bash}` |
| test_hooks_cli.sh (83) | `hooks::{cli_cases, cli_matches_bash}` |
| test_hooks_dispatch.sh (38) / test_hooks_parallel.sh (47) | Son del grupo engine: prueban el cableado de hooks en `dispatch_tool` y `_dispatch_tools_parallel`. `hooks::run` ya da lo que necesitan |
| test_mcp_client.sh (77) | `mcp_client::{transport_helpers, client_matches_bash}` |
| test_mcp_tools.sh (46) | `mcp_client::tools_api_matches_bash` |
| test_mcp_registry.sh (85) | `mcp_client::{registry_matches_bash, proxy_error_paths}`. La integración con `_register_agentic_tools` es del grupo engine |
| test_mcp_autoconnect.sh (61) | `mcp_client::autoconnect_matches_bash` (T16/T17, la integración con `_register_agentic_tools`, es del grupo engine) |
| test_mcp_cli.sh | `mcp_client::{cli_matches_bash, config_helpers}` |
| — (utilidades) | `tools::util::{posix_dirname_basename, bash_glob_semantics, bash_glob_matches_bash, jq_extraction, truncation_marker}` |
