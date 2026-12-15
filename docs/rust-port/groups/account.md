# Grupo account — agents, memory/soul, feed/ideas/goals/proactive, mail, blurb, update, swarm

Módulos de bash: `lib/core/{agents,memory,tabs,mail,blurb,update,engine}.sh` →
`rust/src/core/{agents,memory,tabs,mail,blurb,update,engine}.rs`.

## Cómo se verifica

| Capa | Dónde | Qué cubre |
|---|---|---|
| Paridad bash ↔ Rust | `rust/tests/parity/cases/account.sh` (+ `account/rules.json`, `config.json`, `noauth.json`) | **123 casos**, todos verdes (rc, stdout y peticiones; también stderr con `PARITY_STDERR=1`). Cada comando y subcomando del grupo, EN y ES. |
| Suites de bash portadas | `rust/tests/account_memory.rs` ← `tests/test_memory_cli.sh`; `account_tabs.rs` ← `test_agent_tabs_cli.sh`; `account_mail.rs` ← `test_agent_mail_cli.sh`; `account_update.rs` ← `test_auto_update.sh` | Caso por caso, contra **el mismo backend falso de Python** (copiado tal cual a `rust/tests/parity/cases/account/servers/`). |
| Pruebas nuevas | `rust/tests/account_misc.rs` | agents (lista y conversación con un backend que responde), blurb (bridge falso y "placa" = archivo temporal), motor swarm (bash falso, descarga del motor, passthrough, módulo roto). |
| Unitarias | `#[cfg(test)]` en memory.rs, tabs.rs, mail.rs, agents.rs, update.rs | ayudantes estilo jq, `@uri`, pick por prefijo/sufijo, fechas, tamaños, HTML→texto, palabras de shell, `sort -V`. |

Correr: `cd rust && cargo build && cargo test && bash tests/parity/cases/account.sh`.
Baseline de bash (`HOME` temporal): test_agent_mail_cli 104/104, test_agent_tabs_cli 100/100,
test_memory_cli 52/52, test_auto_update 28/28. `tests/test_swarm_team.sh` no corre en este
checkout: hace `source lib/engine/swarm_common.sh` y `lib/engine/` (propietario) no está; sale
temprano con rc 0 sin probar nada. Su parte de motor es del motor propietario y su parte de
`hf_split_shell_words` / `hf_handle_slash` es del REPL; aquí se cubre `split_shell_words`
(unitaria en agents.rs) y el passthrough (`account_misc.rs::swarm_engine_passthrough`).

Seguridad de las pruebas: HOME y config en carpetas temporales, backend falso local, sin red
(los repos git del updater son locales, el registro de npm es el mock), `HF_BLURB_DEVS` para no
tocar una placa real, `HIVEFLOW_BASH` apunta a un bash falso, `PATH=/nonexistent` en la sesión
de agents para que `/open` no lance el navegador.

## Checklist por función

### agents.sh → agents.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `hf_agents_api` | `agents::api` | [x] | parity agents-* |
| `_hf_agents_get` / `_hf_agents_post` | `get` / `post` (curl -m 20/30, solo Bearer) | [x] | parity agents-*, account_misc |
| `hf_agents_list` | `hf_agents_list` | [x] | parity agents-list/ls/es; account_misc |
| `_hf_agents_resolve` | `resolve` | [x] | parity agents-unknown, agents-session-* |
| `_hf_agents_count` / `_hf_agents_print` / `_hf_agents_render` | `messages` / `print_from` | [x] | parity agents-session-*; account_misc (historial, adjuntos, respuesta) |
| `_hf_agents_url` + `/open N` | `Conv.urls` + `open_url` | [-] | ver diferencias (bug de bash) — account_misc |
| `hf_agents_session` | `hf_agents_session` | [x] | parity agents-session-back/open/tabs; account_misc (chat POST + sondeo) |
| `hf_agents_cmd` | `agents::cmd` | [x] | parity agents-help |
| `hf_split_shell_words` (repl.sh, usado aquí) | `agents::split_shell_words` (copia local) | [x] | unitaria `shell_words`; parity agents-session-tabs (comilla sin cerrar) |

### memory.sh → memory.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `_hf_mem_req` | `memory::req` → `Resp{code, body}` | [x] | todas; parity memory-org (`X-Organization-Id`) |
| `_hf_mem_fail` | `memory::fail` | [x] | parity memory-edit-404, memory-add-soul-400; account_memory (sin red) |
| `_hf_mem_agent` | `memory::resolve_agent` → `Agent` | [x] | parity memory-agent(-suffix/-unknown) |
| `_hf_mem_label`, `_hf_mem_render` | `label`, `render` | [x] | parity memory-list/soul/agent* |
| `hf_memory_list` | `hf_memory_list` | [x] | parity memory-list/json/agent/es |
| `_hf_mem_body`, `_hf_mem_own_hint` | `entry_body`, `own_hint` | [x] | parity memory-add-agent, memory-add-soul-400 |
| `hf_memory_add` / `edit` / `rm` | `hf_memory_add` / `hf_memory_edit` / `hf_memory_rm` | [x] | parity memory-add*, edit*, rm-y/agent/confirm/cancel |
| `hf_memory_mode` | `hf_memory_mode` | [x] | parity memory-mode* |
| `hf_memory_help` | `hf_memory_help` (pub) | [x] | parity memory-help |
| `hf_memory_cmd` (+ `hiveflow soul`) | `memory::cmd` | [x] | parity soul-list, memory-unknown, memory-noauth |

### brain.sh → brain.rs

Written in both CLIs at the same time (Dec 2026), against the `/api/brain` contract v1.

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `_HF_BRAIN_UNWRAP`, `_hf_brain_path`, `_hf_brain_fail` | `unwrap`, `slug_path`, `brain_fail` (reuse `memory::req`/`fail`) | [x] | parity brain-read-private (`Mi%20nota`), brain-read-404; unit slug_path |
| `hf_brain_ls` | `hf_brain_ls` | [x] | parity brain-ls/-folder/-empty/-json/-badlimit |
| `hf_brain_search` | `hf_brain_search` | [x] | parity brain-search/-none/-json |
| `hf_brain_read` | `hf_brain_read` | [x] | parity brain-read/-raw/-private/-404/-es-read |
| `hf_brain_write` | `hf_brain_write`, `write_body` | [x] | parity brain-write-file/-stdin/-nofile; unit write_body |
| `hf_brain_rm` | `hf_brain_rm` | [x] | parity brain-rm-y/-private/-confirm/-cancel/-404 |
| `hf_brain_graph` | `hf_brain_graph` | [x] | parity brain-graph/-graph-empty/-es |
| `hf_brain_help` | `hf_brain_help` | [x] | parity brain-help, brain-nosub |
| `hf_brain_cmd` | `brain::cmd` | [x] | parity brain-unknown, brain-badscope, brain-noauth; `rust/tests/account_brain.rs` ← `tests/test_brain_cli.sh` (servers/brain.py) |

### tabs.sh → tabs.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `_hf_tabs_hint` | `tabs::hint` (`HF_TABS_IN_SESSION=1` → `/cmd`) | [x] | parity agents-session-tabs; account_tabs |
| `_hf_tabs_agent`, `_hf_tabs_req` | `tab_agent`, `req` | [x] | parity feed-noagent |
| `_hf_tabs_fail` | `tabs::fail` | [x] | account_tabs (409, 404 Agent not found), parity goals-404 |
| `_hf_tabs_pick` | `tabs::pick` | [x] | parity feed-pin/unpin/ambiguous/unknown; unitaria |
| `_hf_tabs_confirm` | `tabs::confirm` | [x] | parity feed-rm-cancel, goals-rm-confirm |
| `_hf_tabs_render` (flujo `\x1e`/`\x1d`) | `Row` + `tabs::render` | [x] | parity feed-list, ideas-list, goals-list, mail-list |
| `hf_feed_list` / `hf_feed_action` / `hf_feed_help` / `hf_feed_cmd` | igual nombre / `feed_cmd` | [x] | parity feed-* |
| `hf_ideas_list` / `_hf_ideas_resolve` / `accept` / `dismiss` / `think` / `help` / `cmd` | igual / `ideas_cmd` | [x] | parity ideas-* |
| `_hf_tabs_open_chat_hint` | `open_chat_hint` | [x] | parity ideas-accept; account_tabs (en sesión) |
| `hf_goals_list` / `add` / `patch` / `edit` / `rm` / `help` / `cmd` | igual / `goals_cmd` | [x] | parity goals-* |
| `_hf_goals_check_category` / `_hf_goals_check_due` | `check_category` / `check_due` | [x] | parity goals-add-badcat/baddue; unitaria |
| `hf_local_timezone` | `hf_local_timezone` | [x] | parity proactive-off-hour (TZ); account_tabs (`TZ=:Asia/Tokyo`) |
| `_hf_proactive_print` / `hf_proactive_cmd` | `proactive_print` / `proactive_cmd` | [x] | parity proactive-* |

### mail.sh → mail.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `_hf_mail_fail` / `_hf_mail_locked` | `Mail::fail` / `Mail::locked` | [x] | account_mail (409 taken, handle_locked, 429/502/503); parity mail-setup-other |
| `_hf_mail_tty` | `is_tty` (+ `HF_MAIL_TTY=1/0`, ver diferencias) | [x] | account_mail (setup con/sin terminal) |
| `_hf_mail_mb` / `_hf_mail_size` | `mb` / `size` | [x] | unitaria; parity mail-list, mail-rm-y |
| `_hf_mail_settings` / `_hf_mail_header` | `Mail::load` / `Mail::header` | [x] | parity mail-list, mail-es |
| `_hf_mail_rows` / `hf_mail_list` | `rows` / `list` | [x] | parity mail-list/sent/unread-before/json |
| `_hf_mail_resolve` | `Mail::resolve` | [x] | parity mail-read-ambiguous/unknown |
| `hf_mail_read` | `read` (+ `html_text`) | [x] | parity mail-read/read-json; unitaria HTML |
| `_hf_mail_text` | `text_arg` | [x] | parity mail-send-stdin/notext |
| `hf_mail_send` / `hf_mail_reply` / `hf_mail_unread` / `hf_mail_rm` | `send` / `reply` / `unread` / `rm` | [x] | parity mail-send, reply-all, unread, rm-y/cancel |
| `_hf_mail_patch` / `hf_mail_setup` | `Mail::patch` / `setup` | [x] | parity mail-on/off/wake-*, setup-existing/other; account_mail (claim) |
| `hf_mail_trust_list` / `verify` / `add` / `rm` | `trust_list` / `trust_verify` / `trust_add` / `trust_rm` | [x] | parity mail-trust* |
| `hf_mail_help` | `hf_mail_help` (pub) | [x] | parity mail-help |
| `hf_mail_cmd` | `mail::cmd` | [x] | parity mail-unknown/noagent |

### blurb.sh → blurb.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `HF_BLURB_URL` | `blurb::url` | [x] | account_misc |
| `hf_blurb_port` | `blurb::port` (+ `HF_BLURB_DEVS`, solo pruebas) | [x] | account_misc (placa = archivo temporal) |
| `hf_blurb_send` | `blurb::send` (bridge → `stty` + escritura al puerto) | [x] | account_misc (bridge falso, sin bridge, "placa") |
| `hf_blurb` (status/emotion/state/send/list/uso) | `blurb::cmd` | [x] | parity blurb-*; account_misc |

### update.sh → update.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| `_hf_timeout` | `run_timeout` (wait-timeout) | [x] | account_update (sin red: rápido) |
| `hf_update_channel` | `hf_update_channel` | [x] | account_update (git, npm, tarball) |
| `hf_update_refresh` | `hf_update_refresh` (pub) | [x] | account_update |
| `_hf_update_git_safe` | `git_safe` | [x] | account_update (otra rama, cambios locales) |
| `_hf_update_apply_quiet` | `apply` | [-] | TODO sin efecto, ver diferencias |
| `hf_auto_update_enabled` | `hf_auto_update_enabled` (pub) | [x] | account_update (`HIVEFLOW_NO_AUTO_UPDATE`, `.update.auto`) |
| `hf_auto_update` | `update::auto_update` | [x] (salvo instalar/relanzar [-]) | account_update (al día, nueva versión → aviso, `HF_AUTO_UPDATED`, una vez por hora salvo force, sin red) |
| `hf_update_bg_check` | `update::bg_check` (hilo en vez de subshell) | [~] | sin prueba automática: solo corre al abrir el REPL (grupo shell) |
| `hf_update_available` | `hf_update_available` (pub; `sort -V` → `version_cmp`) | [x] | account_update; unitaria `sort_v` |
| `hf_update_notice` | `update::notice` | [x] | account_update (`update check`) |
| `hf_update_cmd` | `update::update_cmd` | [x] check / [-] instalar | account_update |

### engine.sh → engine.rs

| Bash | Rust | Estado | Prueba |
|---|---|---|---|
| entorno (`CONFIG_DIR`, `CONFIG_FILE`, `DEBUG`, `HF_ENGINE_CACHE`) | shim de bash en `engine::dispatch` | [x] | account_misc (`cfg=$HOME/.config/coder-cli`) |
| `hf_engine_sync` | `hf_engine_sync` | [x] | account_misc (descarga, `.version`, `go-rwx`, rechaza rutas fuera de engine/ y assets/) |
| resolución `HF_ENGINE_SRC` / `HF_RALPH_SRC` | `engine_src` | [x] | account_misc |
| carga de módulos (`source`) | shim → exit 197 si uno falla | [-] | account_misc (módulo roto) |
| `hf_engine_dispatch` | `engine::dispatch` | [x] | parity swarm-status (bash 3.2); account_misc |

## Diferencias intencionales `[-]` y hallazgos

1. **Instalar la versión nueva (update.rs `apply`).** Bash hace `git pull` / `npm install -g` /
   `curl hiveflow.ai/install.sh | bash`; eso no actualiza un binario de Rust. `apply()` es un
   TODO que no hace nada y devuelve false: `auto_update` imprime el mismo "New version
   available … updating…" seguido del aviso "Could not update automatically …" (la rama de
   fallo de bash) y no se relanza; `hiveflow update` imprime la línea del canal y
   "Self-update is not available yet for the native (Rust) build: reinstall the latest
   release." con rc 1. La comprobación, el aviso, el tope de una vez por hora, `force`,
   `HF_AUTO_UPDATED` y el relanzado (`exec` con los mismos argumentos) sí están portados.
2. **Variables para apagar el updater.** Bash honra `HIVEFLOW_NO_AUTO_UPDATE=1` y
   `HIVEFLOW_NO_UPDATE_CHECK=1` (y `.update.auto = "false"`); Rust honra exactamente las mismas.
   `HIVEFLOW_NO_UPDATE`, que pone `run_case.sh`, **no la lee ninguno de los dos**: por eso
   `account.sh` exporta las dos de verdad. Recomendación para el integrador del harness:
   exportar `HIVEFLOW_NO_AUTO_UPDATE=1 HIVEFLOW_NO_UPDATE_CHECK=1` en `run_case.sh`.
3. **Motor swarm.** Bash hace `source` de los módulos en su proceso; Rust corre un bash 4+
   aparte (`HIVEFLOW_BASH` o el `bash` del PATH) con un shim que fija el mismo entorno, carga
   los `lib/core/*.sh` que haya junto al binario (mismo orden que `hiveflow.sh`), los módulos
   del motor y `swarm_router "$@"`. La versión de bash es la de ese bash, no la del proceso.
   Un módulo que no carga se detecta al usarlo (exit 197 → "did not load correctly at
   startup"), no al arrancar.
4. **`/open N` en `/agents <nombre>` (bug de bash, corregido).** `_hf_agents_print … |
   _hf_agents_render` corre el render en un subshell: `HF_AG_URLS`/`HF_AG_N` se pierden, así que
   en bash `/open N` siempre dice "No attachment N" y la numeración vuelve a [1] en cada
   `/refresh`. Rust guarda las URLs y numera de corrido. El caso de paridad solo cubre el
   adjunto inexistente (abrir uno real lanzaría el navegador).
5. **Ganchos solo para pruebas** (no existen en bash): `HF_MAIL_TTY=1|0` (en bash las pruebas
   redefinían `_hf_mail_tty`), `HF_BLURB_DEVS` (puertos candidatos de la placa),
   `HF_NPM_REGISTRY` (URL del registro), `HF_AGENTS_POLL_SECS` (pausa del sondeo de respuesta,
   3 s por defecto; el tope sigue siendo 240 s contados de 3 en 3), `HIVEFLOW_BASH`.
6. **`blurb status` sin bridge** imprime nada y sale 0, igual que bash (`curl | jq .` con
   entrada vacía no falla, así que el respaldo `{"bridge":false,…}` solo aparece si el bridge
   responde algo que no es JSON). Portado tal cual; probablemente no era la intención.
7. **Relleno de columnas en `hiveflow agents`.** El `awk` de macOS rellena `%-26s` por bytes;
   Rust también (gawk rellena por caracteres, así que en Linux bash se ve distinto).
8. **`echo -e` en bash** interpreta `\n`, `\t`… dentro de títulos, nombres y mensajes que
   vienen del backend; Rust imprime el texto literal (no se replica ese efecto lateral).
9. `bg_check` usa un hilo en vez de un subshell desacoplado: si el proceso termina antes, la
   comprobación se pierde (se repite en la próxima apertura, tras el intervalo).

## API interna para el grupo shell (REPL / remote)

- `memory::hf_memory_help`, `tabs::{hf_feed_help, hf_ideas_help, hf_goals_help}`, `mail::hf_mail_help`.
- `update::{hf_update_refresh, hf_auto_update_enabled, hf_update_available, hf_update_channel}`
  (lo que usa `remote.sh::_hf_rc_update_due`), además de `update_cmd`, `auto_update`, `notice`, `bg_check`.
- `agents::{cmd, hf_agents_list, hf_agents_session, tab_in_session, split_shell_words}` —
  `tab_in_session("feed"|"ideas"|"goals"|"proactive"|"mail", id, words)` corre la pestaña con
  `HF_TABS_IN_SESSION=1` (las pistas salen como `/feed`…).
- `engine::{dispatch, hf_engine_sync, engine_src}` para `/swarm`, `/ralph`, `/prd`, `/dashboard`.
- Ayudantes reutilizables en `memory.rs`: `req`/`Resp`/`fail`/`resolve_agent` y los de estilo jq
  (`alt`, `s`, `raw`, `arr`, `slice`, `tail`, `uri`, `pretty`).

Sin cambios de firma en los stubs que usa `main.rs` y sin dependencias nuevas.
