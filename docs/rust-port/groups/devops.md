# Grupo devops: tickets, workers, metrics, intake, loop, deploy, review, eval, prompts, tools, router

Port de `lib/core/{tickets,workers,metrics,intake,loop,deploy,review,eval,prompts,tools,router}.sh`
a `rust/src/core/{tickets,workers,metrics,intake,loops,deploy,review,eval,prompts,tools,router}.rs`.

Lo que hacía bash con `jq` y `curl` se hace aquí en Rust: `serde_json` y `reqwest`. Se imitan las
rarezas de jq que se ven en la salida:
- `//` trata `null` y `false` como vacíos;
- `-r` imprime los objetos con sangría;
- `@tsv` escapa;
- `IFS=$'\t' read` junta los campos vacíos seguidos;
- `sort`/`group_by` son estables y usan el orden de jq.

También se imitan algunas rarezas de bash:
- `printf %-Ns` mide en bytes;
- `wc -l` en macOS rellena a 8 columnas;
- `read -p` solo escribe la pregunta si hay TTY.

## Verificación

| Capa | Dónde | Resultado |
|---|---|---|
| Paridad bash ↔ Rust | `rust/tests/parity/cases/devops.sh` (97 casos) | 97 ok |
| Pruebas del binario | `rust/tests/devops_workers.rs` (5), `rust/tests/devops_core.rs` (5) | 10 ok |
| Unitarias | `#[cfg(test)]` en tools, router, tickets, metrics, workers, intake, loops | ok (`cargo test`) |
| Línea base bash | `tests/test_workers_attachments.sh` 48/48, `test_api_large_body.sh` 1/1, `test_literal_replace.sh` 20/20 | ok |

### Cómo corre la paridad devops

`devops.sh` llama a `run_case.sh` y después compara con `devops/normalize.py`.

**Qué normaliza.** Lo que no es determinista:
- fechas `YYYY-MM-DD HH:MM:SS` e ISO;
- la latencia de `curl` (`200 0.0123s`);
- los puertos;
- `at`, `autoLastRun` y `createdAt` de latidos y comentarios;
- los ids `c-<now>`.

**Qué compara.** El código de salida, stdout y las peticiones al backend. Además compara, por caso:
- el crontab falso;
- `gh.log`;
- los argumentos del `claude` falso;
- `metrics.jsonl`;
- los archivos descargados.

**Qué es falso.** Nada sale de la máquina:
- en el PATH: `gh`, `crontab` (archivo en `$HOME`), `claude`, `npm` y `timeout` (macOS no trae `timeout`; el falso solo hace `exec`);
- un servidor de archivos local que hace de S3 y de health (`devops/files_server.py`);
- un repo git con un `origin` bare en una carpeta temporal;
- `HOME` y la config son temporales, por implementación.

Uso: `rust/tests/parity/cases/devops.sh [filtro]`. Con `PARITY_KEEP=1` se conservan los artefactos.

## Endpoints

Todos se verificaron leyendo `hiveflow-backend/src/routes`, sin cambiar nada allí. Abreviaturas: R = `src/routes/`, C = `src/controllers/`. Los montajes están en `src/index.js`: flows en :567, cli/prompts en :580, files en :808, app-instances en :815. Los headers de org y workspace se leen en `src/middleware/orgContext.js` (`X-Organization-Id` en :164, `X-Workspace-Id` en :189).

| Método y ruta | Bash → Rust | Body | Campos usados | Ruta:línea | Caso de paridad |
|---|---|---|---|---|---|
| GET `/api/app-instances?appType=kanban\|chat` | `hf_tickets_setup`, `hf_worker_add` → `tickets::tickets_setup`, `workers::worker_add` | — | `[]` o `.instances`/`.data`: `_id`, `id`, `name` | R/appInstancesRoutes.js:22 → C/appInstancesController.js:29 | worker_add; shell-repl-tickets-setup (`shell.sh`) |
| GET `/api/app-instances/:id` | `hf_tickets_list`, `_hf_tickets_watch_inner`, `hf_fix`, `_hf_conversation_context`, `hf_ticket_move`, `_hf_card_update`, `hf_intake_push`, `_hf_worker_run_inner`, `hf_worker_flow create` → idem | — | `.data.cards` (array u objeto por columna), `.data.columns`, `.data.workerHeartbeats`, `.name`, `.success`, `.error` | R/appInstancesRoutes.js:31 → getById :150 | tickets_list, tickets_watch_*, tickets_fix_*, worker_run_*, intake_alert*, worker_flow_create |
| PATCH `/api/app-instances/:id/data` op `set` | `hf_ticket_move`, `hf_intake_push`, latido de workers → `tickets::ticket_move_on`, `intake::intake_push`, `workers::send_heartbeat` | `{op:"set",payload:{fields:{cards,columns}}}` y `{fields:{workerHeartbeats}}` | — | R/appInstancesRoutes.js:40 → patchData :307 (`buildDataUpdate` :494, `set` :600) | intake_alert, worker_run_claude, worker_run_empty |
| PATCH `/api/app-instances/:id/data` op `updateCard` | `_hf_card_update` → `workers::card_update` | `{op:"updateCard",payload:{cardId,updates:{files,comments},existingCards,source:"worker"}}` | — | patchData :307 (`updateCard` :510) | worker_run_claude, devops_workers |
| POST `/api/app-instances/:id/conversations/:conv/messages` | `_hf_notify_ticket`, aviso de `hf_fix` → `tickets::notify_on` | `{text}` | — | R/appInstancesRoutes.js:55 → addConversationMessage :941 | tickets_watch_dry, tickets_fix_full, tickets_fix_full_notest, stats_reconcile, deploy_watch |
| POST `/api/app-instances/:id/generate-worker-playbook` | `hf_worker_add` → `workers::worker_add` | `{goal,executor:"cli"}` | `.playbook`, que viene en el nivel superior | R/appInstancesRoutes.js:48 → generateWorkerPlaybook :1287 | worker_add. Nota: la ruta no pasa por `checkResourceAccess` |
| POST `/api/files/refresh-url` | `_hf_files_refresh_url` → `workers::files_refresh_url` | `{key}` | `.url` / `.signedUrl` / `.data.url` | R/fileUploadRoutes.js:420 | worker_run_claude, devops_workers |
| POST `/api/files/multipart/init` | `hf_files_upload_multipart` → `workers::upload_multipart` | `{fileName,mimeType,size,folder}` | `uploadId`, `key`, `partSize`, `parts[{partNumber,url}]` | R/fileUploadRoutes.js:262 | worker_run_claude, devops_workers |
| POST `/api/files/multipart/complete` | idem | `{key,uploadId,parts[{PartNumber,ETag}]}` | `id`, `name`, `key`, `url`, `mimeType`, `size` | R/fileUploadRoutes.js:325 | worker_run_claude, devops_workers |
| POST `/api/files/multipart/abort` | `_hf_files_multipart_abort` → `workers::multipart_abort` | `{key,uploadId}` | — | R/fileUploadRoutes.js:389 | worker_run_claude_abort, devops_workers::upload_failure_aborts_and_comments |
| GET `/api/flows/by-app-instance/:id` | `hf_worker_flows` → `workers::worker_flows` | — | `_id`, `name`, `executionState` | R/flows.js:61 → C/flow/flowCrudController.js:1607 | worker_flows, worker_flows_all |
| PATCH `/api/flows/:id/execution-state` | `hf_worker_flow pause\|resume` → `workers::worker_flow` | `{executionState}` | `.executionState`, `.success`, `.message` | R/flows.js:79 → :1199 | worker_flow_pause, worker_flow_pause_bad |
| DELETE `/api/flows/:id` | `hf_worker_flow rm` | — | `.success`, `.message` | R/flows.js:64 → :907 | worker_flow_rm |
| POST `/api/flows` | `hf_worker_flow create` | `{name,nodes[3],edges[2]}` | `._id` (dentro de `data`) | R/flows.js:28 → saveFlow :60 | worker_flow_create |
| GET `/api/cli/prompts` | `hf_prompts_sync` → `prompts::prompts_sync` | — | `.prompts`, sin envoltura | R/cliPromptsRoutes.js:14 | `prompts::tests::sync_request_matches_bash` (Rust y bash contra el mismo servidor local). Los casos de paridad corren sin token y no lo piden, igual que bash |

## Checklist de funciones

Leyenda: `[x]` probada; `[~]` sin prueba automática, con el motivo; `[ ]` pendiente; `[-]` diferencia intencional, con el motivo.

### tools.sh → tools.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_str_replace_into | `tools::str_replace` | [x] unitaria (casos de test_literal_replace.sh) |
| hf_tool_bin / hf_tool_desc / hf_tool_install_cmd / hf_tool_template / hf_tool_flags | `tools::tool_bin` / `tool_desc` / `tool_install_cmd` / `tool_template` / `tool_flags` | [x] unitaria |
| hf_tool_installed | `tools::tool_installed` | [x] indirecta (worker_run_claude) |
| hf_tools_list | `tools::tools_list` | [~] depende de qué CLIs hay instalados en la máquina; lo invoca el grupo shell (`/tools`) |
| hf_tool_install | `tools::tool_install` | [x] shell-repl-install (`shell.sh`; npm/python3 falsos: gemini, codex, aider). [~] `claude` usa `curl https://claude.ai/install.sh \| sh`: prueba manual |
| hf_tools_health | `tools::tools_health` | [~] ejecuta los CLIs reales |
| hf_tool_cmd | `tools::tool_cmd` | [x] unitaria: el prompt llega intacto a los 4 motores a través de bash. [-] `native` no tiene plantilla, igual que en bash; Rust lo corre con `run_tool` como proceso hijo (ver diferencias) |
| (timeout de bash) | `tools::run_with_timeout` | [-] timeout nativo: rc 124 al vencer y 127 si no arranca. Bash usa `timeout(1)`, que no existe en macOS: allí sus llamadas al agente fallan |

### router.sh → router.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_routing_chain | `router::routing_chain` | [x] unitaria |
| hf_infer_task_type | `router::infer_task_type` | [x] unitaria, con el mismo orden del `case` |
| hf_route | `router::route` / `route_with` | [x] unitaria; review_one_pr |

### prompts.sh → prompts.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_prompts_sync | `prompts::prompts_sync` | [x] `prompts::tests::sync_request_matches_bash`. [-] escribe a un temporal y luego renombra con modo 600; en segundo plano corre como hilo, no como subshell |
| hf_prompt | `prompts::prompt` / `render` | [x] indirecta: el fallback local se usa en todos los casos de worker, review y loop |

### tickets.sh → tickets.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_col_trigger / hf_col_working / hf_col_done / hf_col_error / hf_col_info / hf_col_shipped | `tickets::col_*` | [x] tickets_watch_*, intake_alert |
| hf_watch_cap / hf_flood_threshold / hf_agent_timeout / hf_max_files | `tickets::watch_cap` / `flood_threshold` / `agent_timeout` / `max_files` | [x] tickets_watch_flood |
| hf_api | `core::api` (no es de este grupo) | — |
| hf_repos_catalog / _hf_repo_path / _hf_repo_base | `tickets::repos_catalog` / `repo_path` / `repo_base` | [x] tickets_fix_dry, intake_debt. [-] el glob del catálogo se ordena por bytes |
| _hf_wt_create / _hf_wt_prepare_env / _hf_wt_destroy / _hf_sync_branch | `tickets::wt_create` / `wt_prepare_env` / `wt_destroy` / `sync_branch` | [x] tickets_fix_full, tickets_fix_full_notest (worktree real sobre el origin local), tickets_sync |
| _hf_has_test_change / _hf_diff_guard | `tickets::has_test_change` / `diff_guard` | [x] tickets_fix_full (sin test → `needs-test`), tickets_fix_full_notest. Ramas de bloqueo (sensibles, diff enorme, vacío) [~] |
| hf_tickets_sync | `tickets::tickets_sync` / `sync` | [x] tickets_sync |
| hf_tickets_setup | `tickets::tickets_setup` | [x] shell-repl-tickets-setup (`shell.sh`, por stdin). [-] con la respuesta real `{success,data:[…]}` bash no lista los tableros (jq falla en `.instances` sobre un array); Rust sí |
| _hf_cards_flat / _hf_colmap | `tickets::cards_flat` / `colmap` / `map_col` | [x] unitaria; tickets_list |
| hf_tickets_list | `tickets::tickets_list` / `list` | [x] tickets_list, tickets_list_es, tickets_list_down |
| _hf_find_card | `tickets::find_card` | [x] unitaria; tickets_fix_notfound |
| _hf_conversation_context | `tickets::conversation_context` | [x] tickets_fix_dry |
| hf_tickets_watch / _hf_tickets_watch_inner | `tickets::tickets_watch` / `watch` / `watch_inner` | [x] tickets_watch_dry, tickets_watch_flood, tickets_watch_unconfigured |
| hf_tickets_gc | `tickets::tickets_gc` | [~] borra worktrees; solo se llama al final de un watch real |
| _hf_notify_ticket | `tickets::notify_ticket` / `notify_on` | [x] tickets_watch_dry, tickets_fix_full, stats_reconcile, deploy_watch |
| hf_tickets_cron | `tickets::tickets_cron` / `cron` | [x] tickets_cron_*, devops_core::tickets_cron_keeps_foreign_lines |
| hf_ticket_move | `tickets::ticket_move` / `ticket_move_on` | [x] worker_run_claude, intake_alert |
| hf_fix | `tickets::fix` | [x] dry-run, usage y notfound; pipeline completo con claude/gh falsos: tickets_fix_full (triage → loop → PR → needs-test → CI → automerge), tickets_fix_full_notest (aviso + mover con `prUrls`). [~] triage needs_info/duplicate/too_large/not_a_bug y CI rojo/pendiente |

### workers.sh → workers.rs
| Bash | Rust | Estado |
|---|---|---|
| _hf_lock_acquire / _hf_lock_release | `tickets::lock_acquire` / `lock_release` | [x] indirecta (worker_run_*) |
| hf_workers_names / _hf_worker_get / _hf_worker_exists / _hf_worker_col | `workers::worker_names` / `worker_get` / `worker_exists` / `worker_col` | [x] worker_list, worker_show_* |
| _hf_worker_has_new_fields / _hf_worker_engine / _hf_worker_cwd / _hf_worker_dl / _hf_worker_norm_cwd | idem | [x] worker_show_*, worker_set_* |
| _hf_worker_card_dir / _hf_file_size / _hf_mb / _hf_mime_of | `workers::card_dir` / `mb` / `mime_of` | [x] unitaria; worker_run_claude |
| _hf_http_download / _hf_files_refresh_url / _hf_worker_download_files | `workers::http_download` / `files_refresh_url` / `download_files` | [x] worker_run_claude; devops_workers::full_pass_with_attachments. [-] usa reqwest y no curl: conexión con tope de 30 s, sin tope total y 2 reintentos en errores transitorios, como `curl --retry 2` |
| _hf_parse_attach | `workers::parse_attach` | [x] unitaria |
| hf_files_upload_multipart / _hf_files_multipart_abort | `workers::upload_multipart` / `multipart_abort` | [x] devops_workers (partes, ETags en orden, abort); worker_run_claude, worker_run_claude_abort |
| _hf_card_update / _hf_comment_extra | `workers::card_update` / `comment_obj` / `push_comment` | [x] worker_run_claude |
| _hf_worker_attach_outputs | `workers::attach_outputs` | [x] worker_run_claude: sube lo de out/, ignora lo que está fuera y avisa de archivos inexistentes |
| hf_worker_add | `workers::worker_add` | [x] worker_add (por stdin; sin TTY `hf_pick` toma la primera opción). [~] el selector con flechas en TTY |
| hf_worker_list / hf_worker_show / hf_worker_set / hf_worker_rm | idem | [x] worker_list*, worker_show_*, worker_set_*, worker_rm* |
| _hf_card_comments_ctx | `workers::card_comments_ctx` | [x] unitaria; worker_run_claude (va dentro del prompt) |
| _hf_worker_agent_card | `workers::agent_card` | [x] motor claude: worker_run_claude. [-] el motor nativo corre como proceso hijo `hiveflow agent --yes`; no tiene caso de paridad porque el agente nativo es de otro grupo |
| hf_worker_run / _hf_worker_run_inner | `workers::worker_run` / `run_inner` | [x] worker_run_* (vacío, rechazado, pausado, avalancha, claude). [-] las cards en paralelo corren en hilos; los resultados se aplican en orden, como en bash |
| hf_worker_cron | `workers::worker_cron` | [x] worker_cron_*, devops_workers |
| hf_worker_import | `workers::worker_import` | [x] devops_workers. [-] la primera pasada en segundo plano es el proceso `hiveflow worker run`, no un subshell. No tiene caso de paridad porque esa pasada corre en segundo plano y no es determinista |
| hf_worker_flows / hf_worker_flow | `workers::worker_flows` / `worker_flow` | [x] worker_flows*, worker_flow_* |
| hf_worker_cmd | `workers::cmd` | [x] worker_bad_sub y el resto |
| — | `workers::worker_daemon` | **NUEVO**, ver más abajo. [x] devops_workers::daemon_runs_passes_at_cadence_without_cron |

### metrics.sh → metrics.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_metrics_file / hf_metric / hf_timer_start / hf_timer_end | `metrics::metrics_file` / `metric` / `timer_start` / `timer_end` | [x] unitaria (kv numéricos); deploy_check, review_one_pr |
| hf_metrics_report | `metrics::metrics_report` / `report` | [x] stats_report, stats_report_es, stats_report_none, stats_no_metrics |
| _hf_outcome_seen / hf_metrics_reconcile | `metrics::outcome_seen` / `metrics_reconcile` / `reconcile` | [x] stats_reconcile |
| hf_best_tool_for_repo / hf_adaptive_report | `metrics::best_tool_for_repo` / `adaptive_report` | [x] stats_report (adaptive va al final del reporte) |
| _hf_change_class / _hf_class_acceptance / hf_automerge_eligible / hf_ci_gate | `metrics::change_class` / `class_acceptance` / `automerge_eligible` / `ci_gate` | [x] tickets_fix_full (clase docs, aceptación 100 %, `pr checks` → pass, `pr merge`), tickets_fix_full_notest (automerge desactivado). [~] CI rojo, pendiente y sin checks (sondeo de 30 s) |

### intake.sh → intake.rs
| Bash | Rust | Estado |
|---|---|---|
| _hf_repos_unique | `tickets::repos_unique` | [x] intake_debt |
| hf_intake_push | `intake::intake_push` + `md5_hex`, que reemplaza a `md5sum` | [x] intake_alert*, devops_core (cuerpo de varios MB, id estable) |
| hf_intake_alert / hf_intake_debt / hf_intake_audit / hf_intake_cmd | idem | [x] intake_* |

### loop.sh → loops.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_loop_max_iter / hf_loop_max_secs / hf_trace_dir / hf_trace | idem | [x] loop_help_es (max_iter); hf_trace [~], ver la fila de hf_loop_implement |
| hf_loop_trace_show / hf_loop_cmd | `loops::trace_show` / `cmd` | [x] loop_trace*, loop_stats*, loop_help* |
| _hf_test_cmd / _hf_failing_signature | `loops::test_cmd` / `failing_signature` | [x] unitaria |
| _hf_run_tests / _hf_test_weakening / hf_loop_implement / hf_loop_refine_plan | idem | [x] tickets_fix_full (camino feliz: 1 iteración en verde, plan sin puntuación). [~] reintentos, no-progreso, debilitar tests y tope de tiempo |

### deploy.sh → deploy.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_deploy_targets / hf_deploy_setup | idem | [x] deploy_setup (stdin) |
| _hf_health_probe / hf_deploy_check / hf_deploy_watch / hf_deploy_cmd | idem | [x] deploy_check (2xx, 3xx sin seguir la redirección, 503, sin respuesta), deploy_watch, devops_core. El rc es el número de servicios degradados, como en bash |

### review.sh → review.rs
| Bash | Rust | Estado |
|---|---|---|
| _hf_human_prs / _hf_already_reviewed / hf_review_pr / hf_review_cmd | idem | [x] review_none, review_one_pr (gh y claude falsos), review_repo_filter |

### eval.sh → eval.rs
| Bash | Rust | Estado |
|---|---|---|
| hf_eval_dir / hf_eval_cases / hf_eval_runs / hf_eval_add / hf_eval_list / hf_eval_compare / hf_eval_cmd | idem | [x] eval_*, devops_core::eval_add_list_compare |
| hf_eval_run | `eval::eval_run` | [x] eval_run_empty. [~] la corrida con casos necesita un agente real. [-] Bash calcula `n_touched` como `"0\n0"` cuando no hay cambios (bug de `grep -c … \|\| echo 0`) y la comparación aritmética falla; Rust cuenta bien |

## Diferencias intencionales `[-]`, en resumen
1. **Timeout nativo** para agentes, tests, `npm audit` y CI. Bash depende de `timeout(1)`, que no viene en macOS; allí sus llamadas al agente terminan con 127.
2. **El motor nativo corre como proceso hijo** (`hiveflow agent --yes <prompt>`, con `CODER_YES=1`). Así se aíslan cwd y timeout y se pueden correr cards en paralelo. En bash era `hf_agent_run` dentro del mismo proceso.
3. **Sincronización de prompts en un hilo.** Escribe a un temporal y luego renombra para no dejar `prompts.json` a medias si el proceso termina.
4. **`eval run`:** se corrige el bug del `n_touched` `"0\n0"`.
5. **Catálogo de repos:** el orden del glob es por bytes.
6. **Descargas y subidas con reqwest** en vez de curl. Los códigos y los mensajes son los mismos.
7. **`worker import`:** la primera pasada en segundo plano es un proceso `hiveflow worker run`.

## Nuevo: `hiveflow worker daemon <name>`
Hace la misma pasada que `worker run`, con el mismo lock, pero en bucle y sin cron:
- espera `.every` minutos entre pasadas y relee el valor en cada vuelta;
- se detiene si el worker se borra;
- se puede correr bajo launchd o systemd en lugar del crontab.

Variables para pruebas:
- `HIVEFLOW_WORKER_DAEMON_PASSES=N` limita el número de pasadas;
- `HIVEFLOW_WORKER_DAEMON_SLEEP=S` fija los segundos de espera.

Bash no tiene equivalente.

## Mapeo de pruebas de bash a Rust
| Suite de bash | Rust |
|---|---|
| `tests/test_workers_attachments.sh` (48 checks) | `rust/tests/devops_workers.rs`:<br>· `full_pass_with_attachments`: descarga, 403 → refresh, escape de ruta, 403 sin key, sin `.part`, mismo tamaño se salta, cwd y args de claude, prompt con raw/out y HF_ATTACH, `.gitignore`, multipart (partes y ETags), updateCard + comentario, fuera de out/ ignorado, card en QA<br>· `upload_failure_aborts_and_comments`<br>· `set_import_show_and_cron`<br>· `classic_worker_without_new_fields_skips_download`<br>· parseo de HF_ATTACH en `workers::tests::attach_parse` |
| `tests/test_api_large_body.sh` | `devops_core::large_board_body_arrives_complete`: PATCH de más de 3 MB contra el backend falso por HTTP |
| `tests/test_literal_replace.sh` (partes de tools y prompts) | `tools::tests` (reemplazo literal, prompt intacto en claude, codex, gemini y cursor, OPTIONS) |
| crontab de tickets | `devops_core::tickets_cron_keeps_foreign_lines` + parity tickets_cron_* |

## API interna para el grupo shell (REPL)
- `tickets::{watch, list, fix, sync, cron}(&[String]) -> i32`, `tickets::tickets_setup() -> i32`.
- `metrics::{report, reconcile}(&[String]) -> i32`, `metrics::metric(event, ticket, &[(k, v)])`, `metrics::adaptive_report() -> i32`.
- `workers::cmd`, `intake::cmd`, `loops::cmd`, `deploy::cmd`, `review::cmd` y `eval::cmd`, todas `(&[String]) -> i32`.
- `tools::{tools_list(), tool_install(&str) -> i32, tools_health(), tool_cmd(tool, prompt, mode) -> Option<String>, tool_installed(&str) -> bool, run_tool(tool, prompt, mode, cwd, timeout, capture) -> (i32, String)}`.
- `router::{route(task) -> Option<String>, infer_task_type(text) -> &str}`.
- `loops::loop_max_iter() -> i64` y `tickets::col_trigger() -> String`.
- `prompts::prompt(key, &[(k, v)]) -> Option<String>`.
