# Endpoint map / Mapa de endpoints (bash CLI → Rust)

Every network call made by the bash CLI (`hiveflow.sh` + every file under `lib/`, including
the builtin skills under `lib/skills/builtin/`). Backend routes are checked against
`hiveflow-backend/src` at **origin/develop `19533fe0` (2026-12-03)**. The main backend
checkout (`~/Code/hiveflow/hiveflow-backend`) is on `feat/onprem-install` at `d2057286`
(2026-11-02). That checkout is stale: it has no `/api/hiveflow-mode`, for example. Verify against develop, not against that folder.

## How to read this / Cómo leer las tablas

| Column | Meaning |
|---|---|
| St | `[ ]` until a parity case (`rust/tests/parity/run_case.sh` + `mock_backend.py`) or a Rust unit test exercises this exact method + path + body. The integrator ticks it to `[x]`, or uses `[~]` / `[-]` as in `README.md`, and names the case in Notes. |
| Method | HTTP verb. For calls made through another program, `gh` / `git` / `npm` / `ssh` stands in for the verb. |
| Path (query) | Path as the CLI builds it. `{api}` = `HIVEFLOW_API_URL`: from env, else `.api.url`, else `https://api.hiveflow.ai`. `{tk}` = the `hf_api` base (see below). |
| Bash | `file:function (file:line)` for each call site. |
| Rust owner | Module that must reproduce the call, plus its group from `README.md`. |
| Request body | JSON shape sent. `—` means no body. |
| Response consumed | Fields the CLI actually reads with jq (or HTTP status only). |
| Auth/headers | See the abbreviations below. |
| Backend | `M:` mount in `src/index.js`, `R:` route `src/routes/…:line`, `C:` controller or service, then the middleware chain. External services say `external` with the host. |
| Notes | Mismatches (**MISMATCH**) and parity traps. |

**Header abbreviations (CLI side)**
- `Bearer` = `Authorization: Bearer $(hf_auth_token)`. The token lives at `.auth.tokens[<host of HIVEFLOW_API_URL>]` and is either an `hf_…` API key or a JWT.
- `+Org/Ws(tickets)` = `X-Organization-Id: .tickets.org_id` and `X-Workspace-Id: .tickets.workspace_id`, each only when set (hf_api only).
- `+Org(env)` = `X-Organization-Id: $HIVEFLOW_ORG_ID`, only when set (`_hf_mem_req`, used by memory, tabs and mail).
- `CT:json` = `Content-Type: application/json`.

**The `hf_api` wrapper (core → `rust/src/core/api.rs`)** is defined at `lib/core/tickets.sh:hf_api (tickets.sh:36)`.
- URL: `{tk}/api<path>`, where `{tk}` = `.tickets.api_url`, else `$HIVEFLOW_API_URL`, else `http://localhost:3001`.
- Call: `curl -s -m 30 -X <M>` with `Bearer`, `CT:json` and `+Org/Ws(tickets)`. The body goes through stdin (`--data-binary @-`).
- Errors: it never looks at the HTTP status.
- Response: it unwraps `{success, data}` to `data` only when `.success != null and .data != null`. Otherwise the raw JSON comes back.
- Tests: `HF_API_STUB=<exe>` replaces the whole call.

Rows whose Bash column says `hf_api` go through this wrapper.

**Middleware abbreviations (backend side)**
- `auth` = `src/middleware/auth.js`. It accepts a JWT or an `hf_` key with Bearer and also enforces API-key scopes (`auth.js:220` → `apiKeyScopes.js`):
  - `GET` needs `read`; other verbs need `write`.
  - `/chat`, `/process` and `/api/cli/llm` need `execute`.
  - `POST /api/files/refresh-url` only needs `read`.
  - The resource comes from the path: `agents`, `apps`, `flows`, `data` or `compute`. `/api/rc`, `/api/hiveflow-mode` and `/api/cli/*` fall under `compute`.
- `optOrg` = `optionalOrgContext` (`src/middleware/orgContext.js`). It reads `X-Organization-Id` / `X-Workspace-Id`, and falls back to the user's active org.
- `perm(x)` = `requireOrgPermission('<x>_resources')`, or `execute_flows` for `perm(exec)`.
- `credit(x)` = `creditCheckFor('x')`.

---

## 1. Core (`hiveflow.sh`, `config.sh`, `i18n.sh`, `ui.sh`, `auth.sh`, `hf_api`)

`hiveflow.sh`: no direct calls. It only checks that `jq` and `curl` exist (`hiveflow.sh:28`) and starts `hf_update_bg_check` (`hiveflow.sh:235`, see update.sh). `config.sh`, `i18n.sh` and `ui.sh` make no calls. `auth.sh:hf_env_cmd (auth.sh:37)` only rewrites `HIVEFLOW_API_URL`.

### lib/core/auth.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{api}/api/auth/cli/verify` | auth.sh:hf_auth_fetch_identity (auth.sh:71); auth.sh:hf_auth_validate (auth.sh:89), called by hf_login (auth.sh:100) | rust/src/core/auth.rs (core) | — | fetch_identity: `.email`, `.name` (stored in `.auth.email/.name`). validate: status only (200 ok, 401/403 reject, anything else = "offline mode" accept) | `Authorization: Bearer <token>`; the token is passed in explicitly, not via hf_auth_token | M: index.js:489 `/api/auth/cli` · R: cliAuthRoutes.js:315 · `auth` (scope check skipped for this path, apiKeyScopes.js) | OK. The backend also returns `ok`, `organization_id` and `scopes`, which the CLI ignores. Timeout is 6 s. **Evidencia:** `core.sh`: core-login-token-ok, core-login-token-bad, core-login-device-ok (Bearer del token tecleado/recién aprobado); `shell.sh`: shell-repl-* (validación al abrir el REPL). |
| [x] | POST | `{api}/api/auth/cli/device/start` | auth.sh:hf_auth_device_flow (auth.sh:152) | rust/src/core/auth.rs (core) | `{"device_name": "<hostname>"}`, built by string interpolation | `.device_code`, `.user_code`, `.verification_url`, `.interval` (default 3), `.expires_in` (default 600); HTTP code (404 = "deploy pending", 000 = no response) | `CT:json`, no auth | M: index.js:489 · R: cliAuthRoutes.js:75 · public | OK; the fields match the handler (cliAuthRoutes.js:110). **Trap:** the JSON is not escaped, so a `"` or `\` in the hostname gives invalid JSON and a 400. Rust should escape properly but keep the same string. The backend keeps device codes in an in-process Map, so a multi-instance deploy can return `expired`. **Evidencia:** `core.sh`: core-login-device-ok, core-login-device-denied, core-login-device-404 (body `{"device_name":"testhost"}`). |
| [x] | POST | `{api}/api/auth/cli/device/poll` | auth.sh:hf_auth_device_flow (auth.sh:196), loops every `interval` s | rust/src/core/auth.rs (core) | `{"device_code": "<code>"}` | `.status` ∈ approved/denied/expired/pending; `.token` when approved | `CT:json`, no auth | M: index.js:489 · R: cliAuthRoutes.js:265 · public | OK. On approval the CLI saves the token, sets `.auth.method=subscription` and calls verify. The browser opens `verification_url` (`open`/`xdg-open`); that is not an HTTP call. **Evidencia:** `core.sh`: core-login-device-ok, core-login-device-denied (body `{"device_code":"dc1"}`). |

---

## 2. devops (`tickets`, `workers`, `metrics`, `intake`, `loop`, `deploy`, `review`, `eval`, `prompts`, `tools`, `router`)

`loop.sh`, `eval.sh` and `router.sh` make no network calls; they only call other modules.

### lib/core/tickets.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{tk}/api/app-instances?appType=kanban` | tickets.sh:hf_tickets_setup (tickets.sh:231) via hf_api | rust/src/core/tickets.rs (devops) + core/api.rs | — | `(.instances // .)[]` → `._id // .id`, `.name` | Bearer, +Org/Ws(tickets) | M: index.js:685 · R: appInstancesRoutes.js:30 · `auth, optOrg, perm(view)` · C: appInstancesController.js:34 (`{success, data:[…]}`) | OK: after unwrapping, the response is an array, so the `.instances` branch is dead. **Trap:** setup saves `.tickets.api_url` with the default `http://localhost:3001` (tickets.sh:223) before this call. **Evidencia:** `shell.sh`: shell-repl-tickets-setup (nuevo; `/tickets setup` por stdin, Bearer + `X-Organization-Id: org1` + `X-Workspace-Id: ws1`). **Hallazgo:** con la forma real `{success,data:[…]}` bash no lista nada (`(.instances // .)` sobre un array falla en jq y el error se descarta); Rust sí lista: diferencia intencional, el caso usa `{instances:[…]}`. |
| [x] | GET | `{tk}/api/app-instances?appType=chat` | tickets.sh:hf_tickets_setup (tickets.sh:238) via hf_api | rust/src/core/tickets.rs (devops) | — | `(.instances // .)[]` → `._id // .id`, `.name` | Bearer, +Org/Ws(tickets) | same route as the row above | OK **Evidencia:** `shell.sh`: shell-repl-tickets-setup (nuevo); misma nota de listado que la fila anterior. |
| [x] | GET | `{tk}/api/app-instances/:id` | tickets.sh:hf_tickets_list (273), _hf_conversation_context (298, chat instance), _hf_tickets_watch_inner (333), _hf_notify_ticket (415), hf_ticket_move (470), hf_fix (502), all via hf_api. `:id` = `HF_KANBAN_ID` or `.tickets.kanban_id` (or `.tickets.chat_id`) | rust/src/core/tickets.rs (devops) | — | `.data.cards` (array, or an object keyed by column), `.data.columns[]` (string or `{title}`), card `.id/.ticketId/.column/.conversationId/.autoAttempts…`; chat: `.data.conversations[] \| select(.id) .messages[-15:] .sender .text` | Bearer, +Org/Ws(tickets) | M: index.js:685 · R: appInstancesRoutes.js:39 · `auth, optOrg, perm(view)` · C: appInstancesController.js:162 (`{success, data: instance}`) | OK. `HF_KANBAN_ID=… hf_api` is only read by callers; hf_api itself ignores it. **Evidencia:** `devops.sh`: tickets_list, tickets_list_down, tickets_fix_dry (k1 + chat ch1), tickets_watch_dry, tickets_fix_full, stats_reconcile. |
| [x] | PATCH | `{tk}/api/app-instances/:id/data` | tickets.sh:hf_ticket_move (tickets.sh:479) via hf_api | rust/src/core/tickets.rs (devops) | `{op:"set", payload:{fields:{cards:[…all flat cards…], columns:[titles…]}}}` | none (output discarded) | Bearer, +Org/Ws(tickets) | M: index.js:685 · R: appInstancesRoutes.js:59 · `auth, optOrg, perm(edit)` · C: appInstancesController.js:319 → `set` at :612, then kanban publish rules (kanbanPublishService) | **Read-modify-write of the whole board**, which loses concurrent web edits (last write wins). Publish-column rules can reject with 403 `{success:false…}`, and hf_api ignores that. Bodies can be several MB (stdin). **Evidencia:** `devops.sh`: tickets_watch_dry, stats_reconcile, tickets_fix_full_notest (nuevo; con `.prUrls`). |
| [x] | POST | `{tk}/api/app-instances/:chatId/conversations/:convId/messages` | tickets.sh:_hf_notify_ticket (418); hf_fix (849); via hf_api | rust/src/core/tickets.rs (devops) | `{text}` | none | Bearer, +Org/Ws(tickets) | M: index.js:685 · R: appInstancesRoutes.js:74 · `auth, optOrg, perm(edit)` · C: appInstancesController.js:953 (needs a `chat` instance and an existing conv; also accepts `files[]`) | OK **Evidencia:** `devops.sh`: tickets_watch_dry y tickets_fix_full (vía _hf_notify_ticket), tickets_fix_full_notest (nuevo; POST directo de hf_fix), stats_reconcile. |
| [x] | gh | `gh pr list --state open --json headRefName` (GitHub API) | tickets.sh:hf_tickets_sync (tickets.sh:200) | rust/src/core/tickets.rs (devops) | — | `.[].headRefName` | `gh` auth (GH_TOKEN or keyring) | external: api.github.com via `gh` | Subprocess; the Rust port should keep shelling out to `gh` for parity. Skipped when `gh` is missing (197). **Evidencia:** `devops.sh`: tickets_sync (`home/gh.log` comparado). |
| [x] | gh | `gh pr list --state open --head <branch> --json url` / `gh pr view --json url` | tickets.sh:hf_fix (758, 777) | rust/src/core/tickets.rs (devops) | — | `.[0].url` / `.url` | gh | external (GitHub) | — **Evidencia:** `devops.sh`: tickets_fix_full (nuevo; gh falso, `home/gh.log` comparado: `pr list --head` vacío → `pr create` → `pr view --json url`). |
| [x] | gh | `gh pr create --base <base> --head <branch> --title … --body …` | tickets.sh:hf_fix (762) | rust/src/core/tickets.rs (devops) | title/body flags | stdout URL | gh | external (GitHub) | The DRY run prints a fake `https://github.com/johnolven/<repo>/pull/DRY` (713). **Evidencia:** `devops.sh`: tickets_fix_full (nuevo; título y body idénticos en `home/gh.log`). |
| [x] | gh | `gh pr edit <branch> --add-label needs-test` | tickets.sh:hf_fix (782) | rust/src/core/tickets.rs (devops) | — | — | gh | external (GitHub) | — **Evidencia:** `devops.sh`: tickets_fix_full (nuevo; el repo tiene suite y el fix no trae test → `needs-test`). |
| [x] | gh | `gh pr merge <branch> --squash --delete-branch` | tickets.sh:hf_fix (800) | rust/src/core/tickets.rs (devops) | — | exit code | gh | external (GitHub) | Automerge path (metrics.sh hf_automerge_eligible). **Evidencia:** `devops.sh`: tickets_fix_full (nuevo; clase docs con `.tickets.automerge.docs=true` y 5 merges previos en las métricas). |
| [x] | git | `git fetch origin <base> [<branch>]`, `git push [--force-with-lease] origin <branch>` | tickets.sh:_hf_wt_create (103), _hf_sync_branch (178, 183), hf_fix (751) | rust/src/core/tickets.rs (devops) | — | exit code | git credentials | external (git remote, normally GitHub) | Subprocess. **Evidencia:** `devops.sh`: tickets_sync (fetch + rebase + `push --force-with-lease` contra el origin local), tickets_fix_full (fetch + worktree + `push -u`; la rama llega al origin local). |

### lib/core/workers.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{tk}/api/app-instances?appType=kanban` | workers.sh:hf_worker_add (306) via hf_api | rust/src/core/workers.rs (devops) | — | `(if array then . else (.instances // .data // []))[] → ._id // .id, .name` | Bearer, +Org/Ws(tickets) | R: appInstancesRoutes.js:30 (see tickets) | OK **Evidencia:** `devops.sh`: worker_add (nuevo; `/worker add` por stdin). |
| [x] | GET | `{tk}/api/app-instances/:board` | workers.sh:_hf_card_update (243), hf_worker_add (324, 409), _hf_worker_run_inner (680), hf_worker_import (902), hf_worker_flow create (965); plus hf_ticket_move and _hf_notify_ticket from tickets.sh with `HF_KANBAN_ID=<board>` | rust/src/core/workers.rs (devops) | — | `.data.columns[]`, `.data.cards`, `.data.workerHeartbeats[name].{paused,…}`, `.name`; `if .success==false → .error // .message` (680) | Bearer, +Org/Ws(tickets) | R: appInstancesRoutes.js:39 · C: appInstancesController.js:162 | OK. This is the only caller that treats an un-unwrapped `{success:false}` as a rejection. **Evidencia:** `devops.sh`: worker_run_*, worker_add (nuevo), worker_flow_create; `devops_workers.rs`. |
| [x] | PATCH | `{tk}/api/app-instances/:board/data` (updateCard) | workers.sh:_hf_card_update (251) via hf_api | rust/src/core/workers.rs (devops) | `{op:"updateCard", payload:{cardId, updates:{files, comments}, existingCards:[…flat board…], source:"worker"}}` | none | Bearer, +Org/Ws(tickets) | R: appInstancesRoutes.js:59 · C: appInstancesController.js:522 (`updateCard`); `existing()` at :509 **prefers `payload.existingCards` over the stored cards**; `source` goes to the activity log (:382) | **MISMATCH (semantic):** the client-sent `existingCards` overwrites the server state, the same lost-update race as `set`. **Evidencia:** `devops.sh`: worker_run_claude (3 PATCH `updateCard` con `existingCards` comparados); `devops_workers.rs::full_pass_with_attachments`. |
| [x] | PATCH | `{tk}/api/app-instances/:board/data` (heartbeat) | workers.sh:hf_worker_add (412), _hf_worker_run_inner (697), hf_worker_import (905) via hf_api | rust/src/core/workers.rs (devops) | `{op:"set", payload:{fields:{workerHeartbeats:{<name>:{host, every, at, …prev}}}}}` | none | Bearer, +Org/Ws(tickets) | C: appInstancesController.js:612 (`set` = shallow merge of `fields` into data) | OK. Heartbeats are merged per worker on the client from a fresh GET. **Evidencia:** `devops.sh`: worker_run_empty, worker_run_paused, worker_run_flood, worker_run_claude, worker_add (nuevo); import: `devops_workers.rs::set_import_show_and_cron`. |
| [x] | POST | `{tk}/api/app-instances/:board/generate-worker-playbook` | workers.sh:hf_worker_add (359) via hf_api | rust/src/core/workers.rs (devops) | `{goal, executor:"cli"}` | `.playbook` | Bearer, +Org/Ws(tickets) | R: appInstancesRoutes.js:67 · `auth, optOrg, perm(view)` · C: appInstancesController.js:1305 → `{success, playbook}` (no `data`, so hf_api returns it as is) | OK. It spends LLM credits but has no `creditCheckFor` (backend note). **Evidencia:** `devops.sh`: worker_add (nuevo; body `{goal, executor:"cli"}`). |
| [x] | POST | `{tk}/api/files/refresh-url` | workers.sh:_hf_files_refresh_url (130) via hf_api | rust/src/core/workers.rs (devops) | `{key}` | `.url // .signedUrl // .data.url` | Bearer, +Org/Ws(tickets) | M: index.js:678 · R: fileUploadRoutes.js:398 · `auth` only; read-only POST for scopes · returns `{success, data:{url,key,expiresIn}, url, key, expiresIn}` | OK **Evidencia:** `devops.sh`: worker_run_claude (`{"key":"u/viejo.mov"}` tras el 403); `devops_workers.rs::full_pass_with_attachments`. |
| [x] | POST | `{tk}/api/files/multipart/init` | workers.sh:hf_files_upload_multipart (186) via hf_api | rust/src/core/workers.rs (devops) | `{fileName, mimeType, size, folder}` (folder defaults to `kanban`) | `.uploadId`, `.key`, `.partSize`, `.parts[] {partNumber,url}`; on error `.message // .error // .messageKey` | Bearer, +Org/Ws(tickets) | R: fileUploadRoutes.js:240 · `auth, optOrg, perm(edit)` · returns `{success, data, ...data}` | OK (s3Service `getMultipartPartUrls` → `{partNumber,url}`) **Evidencia:** `devops.sh`: worker_run_claude (`{fileName,mimeType,size,folder}`); `devops_workers.rs::full_pass_with_attachments`. |
| [x] | PUT | `<parts[i].url>` (presigned S3 UploadPart) | workers.sh:hf_files_upload_multipart (211) | rust/src/core/workers.rs (devops) | raw bytes of part i (`curl -T`, no timeout cap, 3 tries) | status 2xx, `ETag` response header | none (presigned) | external: S3 (bucket host in the URL) | Store the ETag exactly as returned, quotes included. **Evidencia:** `devops_workers.rs::full_pass_with_attachments` (los cuerpos de PUT /p1..p3 reconstruyen el archivo); `devops.sh`: worker_run_claude (el `complete` lleva los ETag que solo da el S3 falso al PUT), worker_run_claude_abort (nuevo; PUT 500). |
| [x] | POST | `{tk}/api/files/multipart/complete` | workers.sh:hf_files_upload_multipart (226) via hf_api | rust/src/core/workers.rs (devops) | `{key, uploadId, parts:[{PartNumber, ETag}]}` | `.key and .url` (success check), `.id`, `.name`, `.mimeType`, `.size` | Bearer, +Org/Ws(tickets) | R: fileUploadRoutes.js:303 · `auth, optOrg, perm(edit)` · returns `{success, data:file, ...file}` with file = `{id,name,key,url,mimeType,size}` | OK **Evidencia:** `devops.sh`: worker_run_claude (partes ordenadas por número con su ETag). |
| [x] | POST | `{tk}/api/files/multipart/abort` | workers.sh:_hf_files_multipart_abort (236) via hf_api | rust/src/core/workers.rs (devops) | `{key, uploadId}` | none | Bearer, +Org/Ws(tickets) | R: fileUploadRoutes.js:367 · `auth, optOrg, perm(edit)` | OK **Evidencia:** `devops.sh`: worker_run_claude_abort (nuevo; `{key, uploadId}`); `devops_workers.rs::upload_failure_aborts_and_comments`. |
| [x] | GET | `<card.files[].url>` (signed S3 URL) | workers.sh:_hf_http_download (121), called by _hf_worker_download_files (137) | rust/src/core/workers.rs (devops) | — | status; body saved to `raw/<name>.part` and renamed on 2xx | none | external: S3 / CDN | `-L --retry 2 --connect-timeout 30`, no overall timeout. On 403/404 it refreshes the URL (row above) and retries. **Evidencia:** `devops.sh`: worker_run_claude (archivos bajados `home/.hiveflow/cards/c1/raw/*` comparados; 403 → refresh-url); `devops_workers.rs::full_pass_with_attachments` (registra el GET). |
| [x] | GET | `{tk}/api/flows/by-app-instance/:board` | workers.sh:hf_worker_flows (929) via hf_api | rust/src/core/workers.rs (devops) | — | `length`, `.[] .executionState .name ._id` | Bearer, +Org/Ws(tickets) | M: index.js:504 · R: flows.js:61 · `auth, optOrg, perm(view)` · C: flow/flowCrudController.js:1770 (`{success, data:[{name,status,executionState,updatedAt,_id}]}`) | OK **Evidencia:** `devops.sh`: worker_flows, worker_flows_all. |
| [x] | PATCH | `{tk}/api/flows/:id/execution-state` | workers.sh:hf_worker_flow pause/resume (947) via hf_api | rust/src/core/workers.rs (devops) | `{executionState:"paused"\|"active"}` | `.executionState // .success`; `.message` on error | Bearer, +Org/Ws(tickets) | R: flows.js:83 · `authOrShareToken, optOrg, perm(exec)`, body validator `isIn(active,paused,stopped)` · C: flowCrudController.js:1350 → `{success, data: flow}` | OK **Evidencia:** `devops.sh`: worker_flow_pause, worker_flow_pause_bad. |
| [x] | DELETE | `{tk}/api/flows/:id` | workers.sh:hf_worker_flow rm (956) via hf_api | rust/src/core/workers.rs (devops) | — | `.success // (.message == null)`; `.message` | Bearer, +Org/Ws(tickets) | R: flows.js:68 · `auth, optOrg, perm(delete)` · C: flowCrudController.js:1035 → `{success, messageKey, message}` | OK. Note that `message` is always present, so the success test depends on `.success`. **Evidencia:** `devops.sh`: worker_flow_rm. |
| [x] | POST | `{tk}/api/flows` | workers.sh:hf_worker_flow create (973) via hf_api | rust/src/core/workers.rs (devops) | `{name:"Worker · <board>", nodes:[trigger(schedule 5 min, inactive), llm(openai gpt-4o-mini, prompt), hiveapp(kanban, instanceId)], edges:[…]}` | `._id` | Bearer, +Org/Ws(tickets) | R: flows.js:28 · `auth, optOrg, perm(create), planLimitCheck('flow'), flowValidation, validate` · C: flowCrudController.js:86 → 201 `{success, data: flow}` | OK. The prompt comes from `hf_prompt worker_flow_template` (prompts.sh) with a hardcoded fallback. **Evidencia:** `devops.sh`: worker_flow_create. |

### lib/core/intake.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{tk}/api/app-instances/:kanban_id` | intake.sh:hf_intake_push (34) via hf_api | rust/src/core/intake.rs (devops) | — | `.data.cards` (flat or by column), `.data.columns[]`, card `.ticketId` | Bearer, +Org/Ws(tickets) | R: appInstancesRoutes.js:39 | OK **Evidencia:** `devops.sh`: intake_alert, intake_alert_es, intake_alert_stdin, intake_alert_exists, intake_debt, intake_audit. |
| [x] | PATCH | `{tk}/api/app-instances/:kanban_id/data` | intake.sh:hf_intake_push (56) via hf_api | rust/src/core/intake.rs (devops) | `{op:"set", payload:{fields:{cards:[…+{id,ticketId:"HF-<src>-<md5:8>",title,description,priority,column,source,repoHint?}], columns:[…]}}}` | none (success = hf_api exit code, i.e. jq) | Bearer, +Org/Ws(tickets) | C: appInstancesController.js:612 | Same whole-board overwrite risk as hf_ticket_move. Note that `&&` tests jq's exit code, so the CLI says "created" even when the backend rejects the write. **Evidencia:** `devops.sh`: intake_alert, intake_alert_es, intake_alert_stdin, intake_debt, intake_audit. |

### lib/core/metrics.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | gh | `gh pr list --state closed --limit 50 --json …` + `gh pr view <branch> --json comments` | metrics.sh:hf_metrics_reconcile (166, 160) | rust/src/core/metrics.rs (devops) | — | PR state, comments (reason for `pr_rejected`) | gh | external (GitHub) | Skipped without `gh` (140). **Evidencia:** `devops.sh`: stats_reconcile (`home/gh.log` comparado). |
| [x] | gh | `gh pr checks <branch> --json bucket --jq '.[].bucket'` | metrics.sh:hf_ci_gate (314) | rust/src/core/metrics.rs (devops) | — | buckets (pass/fail/pending) | gh | external (GitHub) | Returns rc 3 without `gh` (310). **Evidencia:** `devops.sh`: tickets_fix_full (nuevo; `pr checks` → `pass`). |

### lib/core/review.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | gh | `gh pr list --state open --json number,title,headRefName,author` | review.sh:_hf_human_prs (15) | rust/src/core/review.rs (devops) | — | number, title, headRefName, author | gh | external (GitHub) | — **Evidencia:** `devops.sh`: review_none, review_one_pr (`home/gh.log` comparado). |
| [x] | gh | `gh pr view <n> --json comments` / `--json title` | review.sh:_hf_already_reviewed (22); hf_review_pr (32) | rust/src/core/review.rs (devops) | — | comments[].body, title | gh | external (GitHub) | — **Evidencia:** `devops.sh`: review_one_pr. |
| [x] | gh | `gh pr diff <n>` | review.sh:hf_review_pr (35) | rust/src/core/review.rs (devops) | — | diff text (first 1200 lines) | gh | external (GitHub) | — **Evidencia:** `devops.sh`: review_one_pr. |
| [x] | gh | `gh pr comment <n> --body …` | review.sh:hf_review_pr (62) | rust/src/core/review.rs (devops) | body flag | exit code | gh | external (GitHub) | — **Evidencia:** `devops.sh`: review_one_pr (body del comentario idéntico). |

### lib/core/deploy.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `<.deploy.targets[].url>` (user-configured) | deploy.sh:_hf_health_probe (37), called by hf_deploy_check / hf_deploy_watch | rust/src/core/deploy.rs (devops) | — | `%{http_code} %{time_total}`; 2xx/3xx = healthy; `000` = no answer | none | external: any host | No `-L`, so a 3xx counts as healthy. **Evidencia:** `devops.sh`: deploy_check (200, 302, 503 y sin conexión contra el servidor de archivos falso), deploy_watch. |

### lib/core/prompts.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{api}/api/cli/prompts` | prompts.sh:hf_prompts_sync (21); runs in the background from hf_prompt (30); cache `~/.config/hiveflow/prompts.json` for 60 min | rust/src/core/prompts.rs (devops) | — | `.prompts` (object), saved as is with mode 600 | Bearer | M: index.js:519 · R: cliPromptsRoutes.js:14 · `auth` | OK **Evidencia:** `core::prompts::tests::sync_request_matches_bash` (nuevo; Rust y `hf_prompts_sync --force` contra el mismo servidor local: GET + Bearer idénticos, mismo pack cacheado). No va en paridad: la sincronización corre en segundo plano y la petición llegaría o no según el tiempo. |

### lib/core/tools.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [~] | GET | `https://claude.ai/install.sh` piped to `sh` | tools.sh:hf_tool_install (129) → `bash -c "$(hf_tool_install_cmd claude)"` (56) | rust/src/core/tools.rs (devops) | — | exit code | none | external: claude.ai | Runs a remote script. **Evidencia:** No se automatiza: baja y ejecuta el instalador real de internet. Prueba manual en CHECKLIST.md. |
| [x] | npm/pip | `npm install -g @google/gemini-cli` / `@openai/codex`; `pip install --user aider-install` | tools.sh:hf_tool_install (129) → hf_tool_install_cmd (57-59) | rust/src/core/tools.rs (devops) | — | exit code | npm/pip config | external: registry.npmjs.org / pypi.org | Subprocess. **Evidencia:** `shell.sh`: shell-repl-install (nuevo; npm/python3 falsos y PATH mínimo: `npm install -g @google/gemini-cli`, `npm install -g @openai/codex`, `python3 -m pip install --user aider-install && aider-install`). |

---

## 3. account (`agents`, `memory`, `tabs`, `mail`, `blurb`, `update`, `engine`)

Status in this section (account group): `[x]` = covered by `rust/tests/parity/cases/account.sh` and/or the `rust/tests/account_*.rs` suites (see `groups/account.md`); `[-]` = the bash install step (npm / install.sh / `git pull`) is an intentional difference in the Rust binary; `[~]` = `git ls-remote` is tested (`account_update.rs`), `git pull` is not done by Rust.

Shared transports:
- `agents.sh` uses `_hf_agents_get` / `_hf_agents_post` = `curl -s -m 20|30 "{api}/api/<p>"` with `Bearer` only. There is no org header and no status check.
- `memory.sh`, `tabs.sh` and `mail.sh` use `_hf_mem_req` (memory.sh:21) = `curl -s -m 30 -X M -w '\n%{http_code}' "{api}/api/<p>"` with `Bearer`, `CT:json` and `+Org(env)`. The body goes through stdin. Any non-2xx status is an error, and `.message // .error` is the text shown.
- `tabs.sh` and `mail.sh` resolve `<agent>` through memory.sh:_hf_mem_agent, i.e. `GET /api/agents` (row in memory.sh).

### lib/core/agents.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{api}/api/agents` | agents.sh:hf_agents_list (25); _hf_agents_resolve (44) | rust/src/core/agents.rs (account) | — | `.data[] ._id .name .presence.state .computer.status .computer.host` | Bearer (no org header) | M: index.js:701 · R: agentRoutes.js:15 · `auth, optOrg, perm(view)` · C: agentController.js:54 (`{success, data:[…], governance}`) | OK. Unlike memory.sh this never sends `X-Organization-Id`, so `HIVEFLOW_ORG_ID` has no effect here. |
| [x] | GET | `{api}/api/agents/:agentId/conversation` | agents.sh:_hf_agents_count (51), _hf_agents_print (58), hf_agents_session (108, and 142 every 3 s for up to 240 s while waiting) | rust/src/core/agents.rs (account) | — | `.data.sessionId`, `.data.messages[] .role .content .files[] .name .mimeType//.type .size .url` | Bearer | R: agentRoutes.js:117 · `auth, optOrg, perm(view)` · C: agentController.js:312 (getOrCreateConversation, so `sessionId` is always set) | OK. The poll downloads the full history every 3 s; `GET /:agentId/conversation/status` (agentRoutes.js:118) is lighter (optimization, not parity). |
| [x] | POST | `{api}/api/agents/:agentId/chat` | agents.sh:hf_agents_session (136) | rust/src/core/agents.rs (account) | `{message, sessionId, files:[]}` | none (output discarded; the reply comes from polling) | Bearer, `CT:json` | R: agentRoutes.js:130 · `auth, optOrg, apiKeyChatLimiter, perm(exec), credit(llm_call)` · C: agentController.js:546 (sessionId must match `^[A-Za-z0-9_.:-]{8,128}$`) | OK. Needs API-key scope `execute` (`/chat`). Errors (402 credits, 429) are invisible to the user: it just shows "no reply yet". |

### lib/core/memory.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{api}/api/agents` | memory.sh:_hf_mem_agent (64); hf_memory_list (147) | rust/src/core/memory.rs (account) | — | `.data[] ._id .name` (match by id, name or id suffix ≥4) | Bearer, +Org(env) | R: agentRoutes.js:15 | OK |
| [x] | GET | `{api}/api/agents/identity` | memory.sh:hf_memory_list (140); hf_memory_rm (195) | rust/src/core/memory.rs (account) | — | `.data.{soul\|memory}.entries[] .id .shortId .text .source`, `.maxEntries .chars .maxChars`; `--json` prints `.data` | Bearer, +Org(env) | R: agentRoutes.js:41 · `auth, optOrg, perm(view)` · C: agentIdentityController.js:63 → `{soul, memory}` views (agentIdentityService.js:141) | OK |
| [x] | GET | `{api}/api/agents/:agentId/identity` | memory.sh:hf_memory_list (130); hf_memory_rm (195); hf_memory_mode (215) | rust/src/core/memory.rs (account) | — | `.data.modes[kind]`, `.data[kind]` (same view as above) | Bearer, +Org(env) | R: agentRoutes.js:59 · `perm(view)` · C: agentIdentityController.js:72 → `{modes, soul, memory}` | OK |
| [x] | PATCH | `{api}/api/agents/:agentId/identity` | memory.sh:hf_memory_mode (217) | rust/src/core/memory.rs (account) | `{soul?: "own"\|"shared", memory?: "own"\|"shared"}` | `.data.modes`, `.data[k].entries` | Bearer, +Org(env) | R: agentRoutes.js:60 · `perm(edit)` · C: agentIdentityController.js:82 | OK |
| [x] | POST | `{api}/api/agents/identity/:kind/entries` (kind = soul\|memory) | memory.sh:hf_memory_add (170) | rust/src/core/memory.rs (account) | `{text, agentId?}` | status 200 = duplicate, 201 = new; `.data.entries[] .text .shortId` | Bearer, +Org(env) | R: agentRoutes.js:42 · `perm(edit)` · C: agentIdentityController.js:101 | OK. The 200-vs-201 difference matters for output parity. |
| [x] | PATCH | `{api}/api/agents/identity/:kind/entries/:entryId` | memory.sh:hf_memory_edit (185) | rust/src/core/memory.rs (account) | `{text, agentId?}` | status only | Bearer, +Org(env) | R: agentRoutes.js:43 · `perm(edit)` · C: agentIdentityController.js:111 | OK (accepts a full id or a 6-char short id) |
| [x] | DELETE | `{api}/api/agents/identity/:kind/entries/:entryId[?agentId=<id>]` | memory.sh:hf_memory_rm (202) | rust/src/core/memory.rs (account) | — | status only | Bearer, +Org(env) | R: agentRoutes.js:44 · `perm(edit)` · C: agentIdentityController.js:122 (reads `req.query.agentId \|\| req.body.agentId`) | OK |

### lib/core/brain.sh. Path prefix `{api}/api/brain`

Contract v1 (Brain + voice in Genius, Dec 2026). The backend routes live on the backend's `feat/brain-voice` branch. Answers may come wrapped in `{success, data}` or bare; the CLI reads `.data` when it is an object.

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `…/notes?folder=&scope=all\|org\|private&limit=&cursor=` | brain.sh:hf_brain_ls | rust/src/core/brain.rs (account) | — | `.notes[] .slug .title .visibility .tags .updatedAt`, `.nextCursor` | Bearer, +Org(env) | contract v1 | `scope=all` and `limit=50` by default |
| [x] | GET | `…/notes/:slug(*)[?scope=]` | brain.sh:hf_brain_read | rust/src/core/brain.rs (account) | — | `.note .slug .title .body .tags .visibility .links .updatedAt`, `.backlinks[] .slug .title` | Bearer, +Org(env) | contract v1 | each slug segment `@uri`-encoded, `/` kept |
| [x] | PUT | `…/notes/:slug(*)` | brain.sh:hf_brain_write | rust/src/core/brain.rs (account) | `{title?, body, tags?, visibility: org\|private}` | `.slug` (or `.note.slug`) | Bearer, +Org(env) | contract v1 | body ≤ 200 KB, checked in the CLI too |
| [x] | DELETE | `…/notes/:slug(*)?scope=org\|private` | brain.sh:hf_brain_rm | rust/src/core/brain.rs (account) | — | status only | Bearer, +Org(env) | contract v1 | scope always sent |
| [x] | GET | `…/search?q=&limit=` | brain.sh:hf_brain_search | rust/src/core/brain.rs (account) | — | `.results[] .slug .title .snippet` | Bearer, +Org(env) | contract v1 | `limit=20` by default |
| [x] | GET | `…/graph[?scope=]` | brain.sh:hf_brain_graph | rust/src/core/brain.rs (account) | — | `.nodes[] .id .title .folder .degree`, `.edges` (count) | Bearer, +Org(env) | contract v1 | summary computed client-side |

### lib/core/tabs.sh (Feed, Ideas, Goals, Proactive). Path prefix `{api}/api/agents/:agentId`

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `…/feed?limit=<N>` | tabs.sh:hf_feed_list (123); hf_feed_action (159, `limit=100`) | rust/src/core/tabs.rs (account) | — | `.data.posts[] .id .pinned .read .title .kind .createdAt .body .links[].label/.url` | Bearer, +Org(env) | R: agentRoutes.js:67 · `perm(view)` · C: agentSpacesController.js:64 → spaces.listPosts (limit capped at 1-100) | OK |
| [x] | POST | `…/feed/read-all` | tabs.sh:hf_feed_list (151, only when unread > 0) | rust/src/core/tabs.rs (account) | `{}` | none (errors ignored) | Bearer, +Org(env) | R: agentRoutes.js:68 · `perm(view)` · C: agentSpacesController.js:65 | OK (POST under `view` permission; API-key scope `write`) |
| [x] | PATCH | `…/feed/:postId` | tabs.sh:hf_feed_action pin/unpin (166) | rust/src/core/tabs.rs (account) | `{pinned: true\|false}` | status only | Bearer, +Org(env) | R: agentRoutes.js:69 · `perm(view)` · C: agentSpacesController.js:66 | OK |
| [x] | DELETE | `…/feed/:postId` | tabs.sh:hf_feed_action rm (172) | rust/src/core/tabs.rs (account) | — | status only | Bearer, +Org(env) | R: agentRoutes.js:70 · `perm(edit)` · C: agentSpacesController.js:67 | OK |
| [x] | GET | `…/ideas?status=<new\|accepted\|dismissed\|all>` | tabs.sh:hf_ideas_list (216); _hf_ideas_resolve (252, `status=all`) | rust/src/core/tabs.rs (account) | — | `.data.ideas[] .id .title .icon .createdAt .status .decidedAt .body` | Bearer, +Org(env) | R: agentRoutes.js:71 · `perm(view)` · C: agentSpacesController.js:72 (`all` supported, agentSpacesService.js:213) | OK. Ideas have no `shortId`; the CLI uses `id[-6:]` and resolves it locally. |
| [x] | POST | `…/ideas/:ideaId/accept` | tabs.sh:hf_ideas_accept (268) | rust/src/core/tabs.rs (account) | `{note?}` | `.data.idea.title` | Bearer, +Org(env) | R: agentRoutes.js:73 · `perm(exec), credit(llm_call)` · C: agentSpacesController.js:74 → `{idea, sessionId}` | OK |
| [x] | POST | `…/ideas/:ideaId/dismiss` | tabs.sh:hf_ideas_dismiss (279) | rust/src/core/tabs.rs (account) | `{}` | `.data.title // .data.idea.title` | Bearer, +Org(env) | R: agentRoutes.js:74 · `perm(view)` · C: agentSpacesController.js:75 → ideaView (`.data.title`) | OK |
| [x] | POST | `…/ideas/generate` | tabs.sh:hf_ideas_think (285) | rust/src/core/tabs.rs (account) | `{}` | status only (202) | Bearer, +Org(env) | R: agentRoutes.js:72 · `perm(exec), credit(llm_call)` · C: agentSpacesController.js:73 → 202 `{sessionId}` | OK. The backend `lang` comes from body `lang` or Accept-Language; the CLI sends neither, so it defaults to `es`. |
| [x] | GET | `…/goals?status=<tracking\|done\|dropped\|all>` | tabs.sh:hf_goals_list (342); hf_goals_rm (434, `all`) | rust/src/core/tabs.rs (account) | — | `.data.goals[] .shortId .id .status .title .category .dueAt .completedAt .source .detail` | Bearer, +Org(env) | R: agentRoutes.js:75 · `perm(view)` · C: agentSpacesController.js:77 | OK |
| [x] | POST | `…/goals` | tabs.sh:hf_goals_add (396) | rust/src/core/tabs.rs (account) | `{title, detail?, category?, dueAt?, plan?:true}` | `.data.duplicate`, `.data.goal.shortId // .data.goal.id[-6:]`, `.data.sessionId` | Bearer, +Org(env) | R: agentRoutes.js:76 · `perm(edit)` · C: agentSpacesController.js:78 → 200/201 `{goal, duplicate, sessionId?}` | OK. `plan:true` starts an LLM turn, but the route has no credit check (backend note). |
| [x] | PATCH | `…/goals/:goalId` | tabs.sh:hf_goals_patch (414), from edit / done / drop (500-501) | rust/src/core/tabs.rs (account) | edit: `{title?, detail?, category?, dueAt?: "YYYY-MM-DD"\|null}`; done: `{status:"done"}`; drop: `{status:"dropped"}` | `.data.title // .data.goal.title` | Bearer, +Org(env) | R: agentRoutes.js:77 · `perm(edit)` · C: agentSpacesController.js:82 → goalView (`.data.title`); ownGoal accepts a full id or a unique suffix of ≥ 6 chars (agentSpacesService.js:306) | OK |
| [x] | DELETE | `…/goals/:goalId` | tabs.sh:hf_goals_rm (438) | rust/src/core/tabs.rs (account) | — | status only | Bearer, +Org(env) | R: agentRoutes.js:78 · `perm(edit)` · C: agentSpacesController.js:83 | OK |
| [x] | GET | `…/spaces` | tabs.sh:hf_proactive_cmd (567) | rust/src/core/tabs.rs (account) | — | `.data.proactive {enabled,hour,timezone,lastRunAt,nextRunAt,billing}`, `.data.feedUnread .ideasNew .goalsTracking`, `.data.mail.unread` | Bearer, +Org(env) | R: agentRoutes.js:66 · `perm(view)` · C: agentSpacesController.js:55 | OK |
| [x] | PATCH | `…/proactive` | tabs.sh:hf_proactive_cmd (582) | rust/src/core/tabs.rs (account) | `{enabled?, hour?: 0-23, timezone?: <IANA from hf_local_timezone>}` | `.data {enabled,hour,timezone,lastRunAt,nextRunAt,billing}` | Bearer, +Org(env) | R: agentRoutes.js:79 · `perm(edit)` · C: agentSpacesController.js:88 → agentProactiveService.js:217 | OK |

### lib/core/mail.sh. Path prefix `{api}/api/agents/:agentId/mail`

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `…/mail` | mail.sh:_hf_mail_locked (49); _hf_mail_settings (63) | rust/src/core/mail.rs (account) | — | `.data .address .handle .domain .enabled .wakeOn .suggestedHandle .usage.usedBytes/.quotaBytes .unread .trustedSenders[] .email .verifiedAt .source .pendingSenders[] .email .expiresAt .sending.perDay/.sentToday` | Bearer, +Org(env) | M: index.js:701 · R: agentRoutes.js:83 · `perm(view)` · C: agentMailController.js:47 → agentMailService.js:212 | OK, all fields exist. |
| [x] | PATCH | `…/mail` | mail.sh:_hf_mail_patch (247): `{enabled}` or `{wakeOn:"trusted"\|"all"}`; hf_mail_setup (286): `{handle}` | rust/src/core/mail.rs (account) | see Bash | `.data` (same as GET; `.address` after setup) | Bearer, +Org(env) | R: agentRoutes.js:84 · `perm(edit)` · C: agentMailController.js:48 → agentMailService.js:235 | OK |
| [x] | GET | `…/mail/messages?folder=<inbox\|sent>&limit=<N>[&unreadOnly=true][&before=<uri-encoded ISO>]` | mail.sh:hf_mail_list (113); _hf_mail_resolve (136, `limit=100` for inbox and sent); hf_mail_rm (238) | rust/src/core/mail.rs (account) | — | `.data.messages[] .id .shortId .read .direction .to[] .from .name/.address .subject .receivedAt .attachmentCount .trusted .snippet`, `.data.nextBefore` | Bearer, +Org(env) | R: agentRoutes.js:85 · `perm(view)` · C: agentMailController.js:50 → agentMailService.js:417 (listView :373) | OK |
| [x] | GET | `…/mail/messages/:messageId` | mail.sh:hf_mail_read (154) | rust/src/core/mail.rs (account) | — | `.data .subject .from .to .cc .receivedAt .text .html .attachments[] .index .filename .contentType .size .url .shortId .id`; `--json` drops `.html` | Bearer, +Org(env) | R: agentRoutes.js:86 · `perm(view)` · C: agentMailController.js:53 (**marks as read**) | OK. Side effect: reading marks the message as read, so parity cases must expect it. |
| [x] | PATCH | `…/mail/messages/:messageId` | mail.sh:hf_mail_unread (229) | rust/src/core/mail.rs (account) | `{"read":false}` | `.data.subject` | Bearer, +Org(env) | R: agentRoutes.js:87 · `perm(view)` · C: agentMailController.js:54 (needs a boolean `read`) | OK |
| [x] | DELETE | `…/mail/messages/:messageId` | mail.sh:hf_mail_rm (241) | rust/src/core/mail.rs (account) | — | `.data.freedBytes` | Bearer, +Org(env) | R: agentRoutes.js:88 · `perm(edit)` · C: agentMailController.js:58 → `{id, freedBytes}` | OK |
| [x] | POST | `…/mail/send` | mail.sh:hf_mail_send (207); hf_mail_reply (220) | rust/src/core/mail.rs (account) | new: `{to:[…], cc?:[…], subject, text}`; reply: `{replyToMessageId, text, replyAll?:true}` | `.data.to[].address`, `.data.cc[].address`, `.data.shortId // .data.id[-6:]` | Bearer, +Org(env) | R: agentRoutes.js:89 · `perm(exec)` · C: agentMailController.js:60 → 201 listView | OK. The CLI never sends `html`, which the backend accepts. |
| [x] | POST | `…/mail/trusted-senders` | mail.sh:hf_mail_trust_add (314) | rust/src/core/mail.rs (account) | `{email}` | status only (202) | Bearer, +Org(env) | R: agentRoutes.js:90 · `perm(edit)` · C: agentMailController.js:68 | OK |
| [x] | POST | `…/mail/trusted-senders/verify` | mail.sh:hf_mail_trust_verify (307) | rust/src/core/mail.rs (account) | `{email, code}` | status only | Bearer, +Org(env) | R: agentRoutes.js:91 · `perm(edit)` · C: agentMailController.js:69 | OK |
| [x] | DELETE | `…/mail/trusted-senders/:email` (URI-encoded) | mail.sh:hf_mail_trust_rm (331) | rust/src/core/mail.rs (account) | — | status only | Bearer, +Org(env) | R: agentRoutes.js:92 · `perm(edit)` · C: agentMailController.js:70 | OK. Rust must percent-encode `@` and `+` like `jq @uri`. |

### lib/core/blurb.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | POST | `{blurb}/send` with `{blurb}` = `$HIVEFLOW_BLURB_URL` or `http://127.0.0.1:${BLURB_BRIDGE_PORT:-4243}` | blurb.sh:hf_blurb_send (24) | rust/src/core/blurb.rs (account) | `{t:"emotion"\|"state",v,ms?}` or raw JSON | body echoed; fallback = write to the USB serial port | `CT:json` | external: local blurb bridge (`npx @hiveflow/blurb-bridge` or the desktop app) | 2 s timeout. |
| [x] | GET | `{blurb}/status` | blurb.sh:hf_blurb status (36) | rust/src/core/blurb.rs (account) | — | JSON pretty-printed | none | external: local bridge | — |

### lib/core/update.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `https://registry.npmjs.org/@hiveflow%2fcli/latest` | update.sh:hf_update_refresh (41); hf_update_bg_check (133, background) | rust/src/core/update.rs (account) | — | `.version` → `.update.latest_version` | none | external: registry.npmjs.org | npm installs only; git installs use `git ls-remote` instead. 8 s timeout. |
| [-] | GET | `https://hiveflow.ai/install.sh` piped to `bash` | update.sh:_hf_update_apply_quiet (64); hf_update_cmd (211) | rust/src/core/update.rs (account) | — | exit code | none | external: hiveflow.ai (static site, not the API) | "tarball" channel. In Rust this means self-replacing the binary, probably an intentional `[-]`. |
| [-] | npm | `npm install -g @hiveflow/cli@latest` | update.sh:_hf_update_apply_quiet (63); hf_update_cmd (203) | rust/src/core/update.rs (account) | — | exit code | npm config | external: registry.npmjs.org | Subprocess. |
| [~] | git | `git ls-remote --quiet origin HEAD`; `git pull --ff-only` | update.sh:hf_update_refresh (36); hf_update_bg_check (129); _hf_update_apply_quiet (62); hf_update_cmd (195) | rust/src/core/update.rs (account) | — | sha → `.update.remote_sha`; exit code | git credentials | external: git remote (GitHub) | Subprocess. |

### lib/core/engine.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{api}/api/cli/engine` | engine.sh:hf_engine_sync (34) | rust/src/core/engine.rs (account) | — | `.files` (object of `engine/*.sh` and `assets/*.sh` → base64), `.version` → cache `~/.config/hiveflow/engine/` | Bearer | M: index.js:520 · R: cliEngineRoutes.js:36 · `auth`, then a gate: `role==admin \|\| cliEngineAccess`, otherwise 403 `{error}` | OK. Payload `{version, updated, files}` (cliEngineRoutes.js:33). Without the Pro gate, sync fails quietly (rc 1). |

---

## 4. shell (`repl.sh`, `remote.sh`)

`repl.sh` makes no calls. `hf_env_tag` (repl.sh:627) only parses the host of `HIVEFLOW_API_URL`, and `/ask` calls `hf_ask` (llm.sh).

### lib/core/remote.sh

The relay URL comes from `hf_remote_relay` (remote.sh:192): `.remote.relay`, or, when logged in, `http:{api}/api/rc`. `{rc}` below is that URL without the `http:` prefix. Every call uses `Bearer`; POSTs also send `CT:json`. There is no org header.

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | POST | `{rc}/register` | remote.sh:_hf_relay_register (233), from hf_remote_control (675, 677), _hf_relay_heartbeat (545, re-register) and hf_rc_attach_thread (983) | rust/src/core/remote.rs (shell) | `{session_id, operator, cwd, host, permissions?, conversation_id?, thread_id?, agent_id?, request_id?, new_conversation?:true}` | `.session_id` (accepted), `.agent_name`, `.agent_error`, `.conversation_id`, `.conversation_title`, `.conversation_messages`, `.message // .error` | Bearer, CT:json | M: index.js:620 · R: remoteControlRoutes.js:156 · `auth` (router.use :30) | OK. The response is `{session_id, status, agent_id?, agent_name?, agent_error?, conversation_id, conversation_title, conversation_messages}`. |
| [x] | POST | `{rc}/start-ack` | remote.sh:_hf_relay_start_ack (267) | rust/src/core/remote.rs (shell) | `{requestId, ok, error?}` | none | Bearer, CT:json | R: remoteControlRoutes.js:298 | OK (camelCase `requestId` on both sides) |
| [x] | GET | `{rc%/rc}/agents` = `{api}/api/agents` | remote.sh:_hf_rc_resolve_agent (280) | rust/src/core/remote.rs (shell) | — | `.data[] ._id .name` | Bearer | R: agentRoutes.js:15 | OK. The path is derived by stripping `/rc` from the relay URL, so a custom relay breaks this. |
| [x] | POST | `{rc}/heartbeat` | remote.sh:_hf_relay_heartbeat (531) | rust/src/core/remote.rs (shell) | `{session_id, permissions?}` | HTTP code (401/403 count as auth rejections); `.ok` (false → re-register) | Bearer, CT:json | R: remoteControlRoutes.js:192 → rc.heartbeat `{ok}` | OK. Rust must read `.ok` literally (jq `false // empty` trap noted at 539). |
| [x] | POST | `{rc}/disconnect` | remote.sh:_hf_relay_disconnect (559), from hf_rc_stop (993) | rust/src/core/remote.rs (shell) | `{session_id}` | none | Bearer, CT:json | R: remoteControlRoutes.js:197 | OK |
| [x] | GET | `{rc}/poll?session=<sid>` | remote.sh:_hf_relay_poll (579), long-poll, `-m 35` | rust/src/core/remote.rs (shell) | — | HTTP code; `.msg_id`, `.text`, `.origin.kind` (web/agent), `.origin.name`; `{}` = nothing | Bearer | R: remoteControlRoutes.js:203 (long-poll, then `{}`) | OK |
| [x] | POST | `{rc}/respond` | remote.sh:_hf_relay_respond (616) | rust/src/core/remote.rs (shell) | `{session_id, msg_id, output, files:[{name,url,type,size}]}` | none | Bearer, CT:json | R: remoteControlRoutes.js:223 (files capped at 30: remoteControlService.js:40; markers stripped) | OK (the CLI caps at 30 too) |
| [x] | POST | `{rc}/progress` | remote.sh:_hf_relay_progress (749) | rust/src/core/remote.rs (shell) | `{msg_id, lines:[…]}` (ANSI codes and `HF_SEND:` lines removed) | none | Bearer, CT:json | R: remoteControlRoutes.js:236 | OK |
| [x] | POST | `{rc}/activity` | remote.sh:_hf_rc_activity (765) | rust/src/core/remote.rs (shell) | `{session_id, busy: bool}` | none | Bearer, CT:json | R: remoteControlRoutes.js:278 | OK |
| [x] | POST | `{rc}/upload` (multipart/form-data) | remote.sh:_hf_rc_upload_one (808) | rust/src/core/remote.rs (shell) | form `session_id=<sid>`, `file=@<path>` (≤ 25 MB, `HF_RC_UPLOAD_MAX_BYTES`) | `select(.ok==true) \| .file` → `{name,url,type,size}` | Bearer (no CT; curl sets the multipart boundary) | R: remoteControlRoutes.js:260 · multer `single('file')`, 25 MB limit (:24) | OK (same limit). `-m 180`. |
| [x] | POST | `{rc}/append` | remote.sh:_hf_rc_append (933, then 941 resends after a backfill when `.recreated`); _hf_rc_backfill (966, one call per past message) | rust/src/core/remote.rs (shell) | `{session_id, role:"user"\|"assistant", content, files?}` | `.recreated` | Bearer, CT:json | R: remoteControlRoutes.js:244 → `{ok, recreated, conversation_id}` | OK |
| [-] | GET | `{rc}/sessions` | remote.sh:hf_remote_sessions (1166), shown by hf_remote_cmd `sessions` (1174) | rust/src/core/remote.rs (shell) | — | treated as a **bare array**: `.[] .status .session_id .host .cwd` | Bearer | R: remoteControlRoutes.js:306 → **`{sessions:[…]}`** (:341) | **MISMATCH:** the backend wraps the list in `{sessions}`, so `jq '.[] \| … .status'` iterates the object and fails. `/remote sessions` prints nothing or errors over HTTP; it only works with the `local:` relay. Rust: read `.sessions // .`.  Rust (`remote::sessions_lines`) reads `{sessions:[…]}` as the list; any other non-array shape fails like jq (rc 5). See groups/shell.md. |
| [x] | ssh | `ssh <user@host> 'command -v hiveflow'` / `ssh <target> true` / `ssh <target> "cd … && hiveflow …"` | remote.sh:hf_remote_add (32); hf_remote_list (73); hf_remote_run (133) | rust/src/core/remote.rs (shell) | — | exit code, streamed output | SSH keys | external: remote nodes over SSH (Tailscale) | Not HTTP; listed so the remote node feature is not forgotten. |

---

## 5. engine (`tool_calling.sh`, `sessions.sh`, `skills.sh`, `llm_dynamic_models.sh`, `core/agent.sh`, `core/llm.sh`)

`sessions.sh` and `skills.sh` make no calls. `core/agent.sh:hf_agent_env (126)` makes no request itself, but it decides where tool_calling.sh sends requests:
- `HIVEFLOW_API_TOKEN` + `HIVEFLOW_API_BASE` are exported for the agent's own `bash_exec`.
- `provider=hiveflow` sets `ANTHROPIC_MESSAGES_URL={api}/api/cli/llm/v1/messages` and `ANTHROPIC_API_KEY=<hf token>`.
- `provider=ollama` sets `OPENAI_CHAT_COMPLETIONS_URL=<ollama>/v1/chat/completions`.

### lib/core/agent.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `{api}/llms.txt` | agent.sh:hf_docs_sync (54), background from hf_agent_project_context (81); cache `api-reference.md` for 60 min | rust/src/core/agent.rs (engine) | — | whole text; valid only if it contains `Hiveflow API` | none | index.js:436 `app.get(['/llms.txt','/api/meta/llms.txt'])`, public; the title is `# Hiveflow API — referencia para LLMs` | OK **Evidencia:** `shell.sh`: shell-repl-docs (nuevo; `/docs` y `/docs force` llaman a hf_docs_sync en primer plano). La llamada en segundo plano desde el contexto del agente usa la misma función. |

### lib/core/llm.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | POST | `{api}/api/cli/llm/v1/messages` | llm.sh:hf_ask (112), provider `hiveflow` | rust/src/core/llm.rs (engine) | `{model: hf_hiveflow_model(.llm.model), max_tokens:4096, messages:[{role:"user",content}]}` | `.content[0].text // "ERROR: " + .error.message` | `x-api-key: <hf token>`, `content-type: application/json` | M: index.js:623 · R: cliLlmRoutes.js:72 · `apiKeyShim` (x-api-key → Bearer), `auth`; scope `compute:execute`; only `claude-*` models; `max_tokens` capped at 16384; `stream` rejected; 402 `billing_error` | OK **Evidencia:** `shell.sh`: shell-repl-ask-hiveflow (nuevo; `/ask` con body `{model, max_tokens:4096, messages}`). |
| [x] | POST | `https://api.anthropic.com/v1/messages` | llm.sh:hf_ask (119), provider `claude` | rust/src/core/llm.rs (engine) | `{model, max_tokens:4096, messages:[…]}` | `.content[0].text`, `.error.message` | `x-api-key: .llm.key`, `anthropic-version: 2023-06-01` | external: api.anthropic.com | — **Evidencia:** `core::llm::tests::ask_providers` (body y headers literales). Bash no tiene override de URL; Rust acepta `HF_ASK_ANTHROPIC_URL` solo para pruebas, así que no hay comparación de la petición de bash. |
| [x] | POST | `https://api.openai.com/v1/chat/completions` | llm.sh:hf_ask (127), provider `chatgpt` | rust/src/core/llm.rs (engine) | `{model (default gpt-4o), messages:[…]}` | `.choices[0].message.content`, `.error.message` | `Authorization: Bearer .llm.key` | external: api.openai.com | — **Evidencia:** `core::llm::tests::ask_providers` (body literal; URL por `HF_ASK_OPENAI_URL`, solo pruebas). |
| [x] | POST | `<HIVEFLOW_LLM_URL \| .llm.url \| http://127.0.0.1:11434>/v1/chat/completions` | llm.sh:hf_ask (137), provider `ollama` | rust/src/core/llm.rs (engine) | `{model (default qwen3:8b), messages:[…]}` | `.choices[0].message.content`, `.error.message // .error` | `Authorization: Bearer ${key:-ollama}` | external: Ollama (local, or LAN e.g. AGX) | `-m 300` **Evidencia:** `shell.sh`: shell-repl-ask-ollama (nuevo; `.llm.url` apunta al backend falso, `Authorization: Bearer ollama`). |
| [x] | GET | `<ollama url>/api/tags` | llm.sh:hf_llm_setup (65) | rust/src/core/llm.rs (engine) | — | `.models[] .name/.model` (checks that the model was pulled) | none | external: Ollama | Only produces a warning. **Evidencia:** `shell.sh`: shell-repl-llm-ollama (nuevo; `/llm` → 5 → URL con y sin `/` final). |
| [x] | POST | `https://generativelanguage.googleapis.com/v1beta/models/<model>:generateContent?key=<key>` | llm.sh:hf_ask (144), provider `gemini` | rust/src/core/llm.rs (engine) | `{contents:[{parts:[{text}]}]}` | `.candidates[0].content.parts[0].text`, `.error.message` | API key **in the query string** | external: Google Gemini | **Inconsistent:** tool_calling and llm_dynamic_models use the `x-goog-api-key` header. The query-string key shows up in `ps` and proxy logs. Parity: `[-]` if Rust moves it to the header. **Evidencia:** `core::llm::tests::ask_providers` (ruta `/models/gemini-2.5-pro:generateContent?key=gk`; base por `HF_ASK_GEMINI_BASE`, solo pruebas). |

### lib/agent/tool_calling.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | POST | `$ANTHROPIC_MESSAGES_URL` = `{api}/api/cli/llm/v1/messages` (provider `hiveflow`) | tool_calling.sh:_anthropic_call_api (540), from agentic_loop_anthropic_continue (666) and _anthropic_summarize_text (595, compaction) | rust/src/agent/tool_calling.rs (engine) | `{model, max_tokens, tools:[{name,description,input_schema}], messages, system?}`; compaction: `{model, max_tokens:1500, messages}` | `.type=="error"` → `.error.type` (`billing_error` → "out of credits"), `.error.message`; `.content[] type text/tool_use (.id,.name,.input)`, `.stop_reason`, `.usage.input_tokens/.output_tokens` | `x-api-key: <hf token>`, `anthropic-version: 2023-06-01`, `content-type` | R: cliLlmRoutes.js:72 (passes `system`, `tools`, `tool_choice`, `temperature`, `stop_sequences`; caps `max_tokens` at 16384; returns the Anthropic message as is) | OK. The anthropic-version header is ignored by the proxy. `CODER_CLAUDE_MAX_TOKENS` > 16384 is silently capped. **Evidencia:** `engine.sh`: engine_hiveflow_json, _plain, _yes, _billing, _apierror, _plan_json. |
| [x] | POST | `https://api.anthropic.com/v1/messages` (default `ANTHROPIC_MESSAGES_URL`) | tool_calling.sh:_anthropic_call_api (540), provider `claude` | rust/src/agent/tool_calling.rs (engine) | same as above | same as above | `x-api-key: $ANTHROPIC_API_KEY \| $claude_api_key`, `anthropic-version` | external: api.anthropic.com | — **Evidencia:** `engine.sh`: engine_claude_tool_loop, engine_claude_iter_cap(3), engine_claude_max_tokens, engine_interactive_claude, engine_resume_session, engine_project_context (LLM falso vía `ANTHROPIC_MESSAGES_URL`; peticiones y headers comparados). |
| [x] | POST | `$OPENAI_CHAT_COMPLETIONS_URL` (default `https://api.openai.com/v1/chat/completions`) | tool_calling.sh:_openai_call_api (1036), from agentic_loop_openai_continue (1054) | rust/src/agent/tool_calling.rs (engine) | `{model, messages:[system?, …], tools:[{type:function,…}], tool_choice:"auto", max_tokens?}` | `.choices[0].message (.content, .tool_calls[])`, `.choices[0].finish_reason`, `.usage.prompt_tokens/.completion_tokens`, `.error` | `Authorization: Bearer $OPENAI_API_KEY` | external: api.openai.com | — **Evidencia:** `engine.sh`: engine_openai_tool_loop, engine_project_context_openai. |
| [x] | POST | `<ollama>/v1/chat/completions` (`OPENAI_CHAT_COMPLETIONS_URL` set by agent.sh:hf_agent_env for provider `ollama`) | tool_calling.sh:_openai_call_api (1036) | rust/src/agent/tool_calling.rs (engine) | same as OpenAI | same as OpenAI | `Authorization: Bearer ${key:-ollama}` | external: Ollama | — **Evidencia:** `engine.sh`: engine_ollama_json, engine_ollama_plain (nuevos; `.llm.url` = backend falso). |
| [x] | POST | `${GEMINI_BASE_URL:-https://generativelanguage.googleapis.com/v1beta}/models/<model>:generateContent` | tool_calling.sh:agentic_loop_gemini_continue (1443), URL from _gemini_build_url (1242) | rust/src/agent/tool_calling.rs (engine) | `{contents, tools:[{function_declarations}], systemInstruction?, generationConfig.maxOutputTokens?}` | `.candidates[0].content.parts[] (.text, .functionCall)`, `.candidates[0].finishReason`, `.usageMetadata.*`, `.error` | `x-goog-api-key` | external: Google Gemini | — **Evidencia:** `engine.sh`: engine_gemini_tool_loop, engine_interactive_gemini (header `x-goog-api-key`). |

### lib/agent/llm_dynamic_models.sh

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | GET | `${ANTHROPIC_MODELS_URL:-https://api.anthropic.com/v1/models}?limit=100[&after_id=<cursor>]` (≤ 5 pages) | llm_dynamic_models.sh:_dynamic_fetch_anthropic_models (79) | rust/src/agent/llm_dynamic_models.rs (engine) | — | `.data[].id`, `.has_more`, `.last_id` | `x-api-key`, `anthropic-version: 2023-06-01` | external: api.anthropic.com | **Dead in production:** sourced by agent.sh:18, but only tests/test_dynamic_models.sh calls it. **Evidencia:** `agent::llm_dynamic_models::tests::real_http_requests_match_bash` (nuevo; Rust con reqwest y las funciones de bash contra el mismo servidor local: `?limit=100`, `&after_id=`, headers `x-api-key` + `anthropic-version`). |
| [x] | GET | `${OPENAI_MODELS_URL:-https://api.openai.com/v1/models}` | llm_dynamic_models.sh:_dynamic_fetch_openai_models (185) | rust/src/agent/llm_dynamic_models.rs (engine) | — | `.data[].id`, filtered by `^(gpt-\|chatgpt-\|o[0-9])` | `Authorization: Bearer` | external: api.openai.com | Same: dead in production. **Evidencia:** `agent::llm_dynamic_models::tests::real_http_requests_match_bash` (nuevo; `Authorization: Bearer`). |
| [x] | GET | `${GEMINI_MODELS_URL:-…/v1beta/models}?pageSize=100[&pageToken=<t>]` | llm_dynamic_models.sh:_dynamic_fetch_gemini_models (280) | rust/src/agent/llm_dynamic_models.rs (engine) | — | `.models[] .name`, `.nextPageToken` | `x-goog-api-key` | external: Google Gemini | Same: dead in production. **Evidencia:** `agent::llm_dynamic_models::tests::real_http_requests_match_bash` (nuevo; `?pageSize=100`, `&pageToken=`, `x-goog-api-key`). |

### lib/skills/builtin/*.md (recipes run by the agent through `bash_exec`, not by the CLI itself)

The skill text is shipped by `rust/src/agent/skills.rs` (engine). The agent runs the requests via `rust/src/agent/tools/bash_exec.rs` (tools). Parity only needs the file content to be identical; these rows are listed for completeness. Secrets come from `~/.config/hiveflow/secrets.env`.

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [-] | GET | `http://$HUE_BRIDGE_IP/api/$HUE_USERNAME/lights` | skills/builtin/domotica.md:33 | skills.rs (engine) asset | — | `to_entries[] .key .value.name .value.state.on` | username in the path | external: Philips Hue bridge (LAN) | The template hardcodes `HUE_BRIDGE_IP=10.0.0.55` (domotica.md:17), a home-network value. **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | PUT | `http://$HUE_BRIDGE_IP/api/$HUE_USERNAME/lights/<N>/state` | domotica.md:34-35 | skills.rs (engine) asset | `{on}` / `{bri,hue,sat}` | — | path username | external: Hue | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | PUT | `http://$HUE_BRIDGE_IP/api/$HUE_USERNAME/groups/<N>/action` | domotica.md:36 | skills.rs (engine) asset | `{on,bri,hue,sat}` | — | path username | external: Hue | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | POST | `http://$HUE_BRIDGE_IP/api` | domotica.md:18, 37 | skills.rs (engine) asset | `{"devicetype":"hiveflow#cli"}` | `[0].success.username` | none (press the link button) | external: Hue | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | GET | `https://api.switch-bot.com/v1.1/devices` | domotica.md:41-44 | skills.rs (engine) asset | — | device list | `Authorization: $SWITCHBOT_TOKEN`, `sign` (HMAC-SHA256), `t`, `nonce` | external: api.switch-bot.com | `date +%s%3N` does not work with BSD `date` on macOS, so signing breaks on Mac. **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | POST | `https://api.switch-bot.com/v1.1/devices/<id>/commands` | domotica.md:46 | skills.rs (engine) asset | `{command, parameter, commandType}` | — | same signed headers | external: SwitchBot | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | GET | `$HASS_URL/api/states` | domotica.md:49 | skills.rs (engine) asset | — | `[].entity_id` | `Authorization: Bearer $HASS_TOKEN` | external: Home Assistant | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | POST | `$HASS_URL/api/services/light/turn_on` | domotica.md:50 | skills.rs (engine) asset | `{entity_id}` | — | Bearer HASS_TOKEN, CT:json | external: Home Assistant | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | PROPFIND | `$NEXTCLOUD_URL/remote.php/dav/files/$NEXTCLOUD_USER/` | domotica.md:54 | skills.rs (engine) asset | — | WebDAV XML | Basic (app password), `Depth: 1` | external: Nextcloud | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | PUT | `$NEXTCLOUD_URL/remote.php/dav/files/$NEXTCLOUD_USER/<path>` | domotica.md:55 | skills.rs (engine) asset | file bytes (`curl -T`) | — | Basic | external: Nextcloud | — **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |
| [-] | npm | `npm install playwright@1`; `npx playwright install chromium` | skills/builtin/carrusel.md:16-17 | skills.rs (engine) asset | — | — | — | external: registry.npmjs.org + Playwright CDN | Agent-run. **Evidencia:** No es código del CLI: es una receta dentro del markdown de la skill; la corre el agente con bash_exec y no cambia con el port (el asset se copia tal cual). |

---

## 6. tools (`lib/agent/tools/*`, `permissions.sh`, `hooks.sh`, `mcp_client.sh`)

`permissions.sh` and `hooks.sh` make no calls. `mcp_client.sh` only uses the stdio transport (it spawns MCP servers), so there is no HTTP. `bash_exec`, `subagent`, `read_file`, `write_file`, `edit_file`, `glob_files` and `grep_search` make no calls of their own.

| St | Method | Path (query) | Bash | Rust owner | Request body | Response consumed | Auth/headers | Backend | Notes |
|---|---|---|---|---|---|---|---|---|---|
| [x] | POST | `{api}/api/hiveflow-mode/run` | agent/tools/hiveflow_mode.sh:tool_hiveflow_mode_handler (75-78) | rust/src/agent/tools/hiveflow_mode.rs (tools) | `{code, intent (default "script"), timeoutSeconds: 10-600 (default 120)}` | HTTP code (401/403 login, 402 credits, 404 unsupported, 503 disabled); `.data.output`, `.data.ok` | Bearer passed via `curl -K -` on stdin (so it never shows in `ps`); `CT:json`; no org header | M: index.js:518 · R: hiveflowModeRoutes.js:64 · `auth` (router.use :14); org = `X-Organization-Id` header, else the user's active or personal org · 402 `insufficient_credits`, 503 `hiveflow_mode_disabled` · returns `{success: run.ok, data: {ok, intent, result, logs, calls, error, ms, output}}` | OK on develop. **Missing** in the stale main backend checkout (feat/onprem-install). Spends credits but counts as API-key `compute:write`, not `execute` (backend note). Curl timeout = timeout + 45 s. **Evidencia:** `agent::tools::tests::hiveflow_mode::runs_and_maps_errors` (POST, ruta, Bearer y body `{code,intent,timeoutSeconds}` exactos; mapeo de 401/402/404/503). |
| [x] | GET | `<any http(s) URL>` | agent/tools/web_fetch.sh:_web_fetch_curl (120), from tool_web_fetch_handler (248 → 349) | rust/src/agent/tools/web_fetch.rs (tools) | — | body, `%{http_code}`, `%{content_type}`, `%{url_effective}`, `%{size_download}` | `User-Agent: ${CODER_WEB_FETCH_USER_AGENT:-asis-coder/<VERSION>}` | external: arbitrary (169.254.169.254 hard-denied, http/https only) | `--location --max-redirs`. The default UA still carries the old `asis-coder` branding; changing it would make the output differ, so tick it as `[-]` if changed. **Evidencia:** `agent::tools::tests::web_fetch::same_output_as_bash_curl` (curl de bash y Rust contra el mismo servidor local; `/ua` devuelve el User-Agent, redirecciones, 404, 204). |

---

## 7. Summary / Resumen

**Totals.** 123 rows:

| Kind | Rows | Notes |
|---|---|---|
| Hiveflow backend | 75 | 65 distinct method+route pairs. `GET /api/agents`, `GET/PATCH /api/app-instances/:id[/data]`, `GET /api/app-instances?appType=kanban` and `POST /api/cli/llm/v1/messages` appear under several modules. |
| External HTTP (curl) | 31 | Anthropic, OpenAI, Gemini, Ollama, npm registry, hiveflow.ai/install.sh, claude.ai/install.sh, S3 presigned GET/PUT, blurb bridge, deploy health targets, web_fetch, and 10 domotica recipes run by the agent. |
| External via subprocess | 17 | 11 `gh`, 2 `git`, 3 `npm`/`pip`, 1 `ssh`. |

**Per group:**

| Group | Backend | External HTTP | Subprocess | Modules |
|---|---|---|---|---|
| core | 3 | 0 | 0 | auth.sh; hf_api is the transport for devops |
| devops | 21 | 4 | 13 | tickets 5b+6s, workers 13b+2e, intake 2b, metrics 2s, review 4s, deploy 1e, prompts 1b, tools 1e+1s |
| account | 35 | 4 | 2 | agents 3, memory 7, tabs 14, mail 10, engine 1; blurb 2e; update 2e+2s |
| shell | 12 | 0 | 1 | remote.sh |
| engine | 3 | 22 | 1 | agent.sh 1b; llm.sh 1b+5e; tool_calling 1b+4e; llm_dynamic_models 3e; builtin skills 10e+1s |
| tools | 1 | 1 | 0 | hiveflow_mode 1b; web_fetch 1e |
| **Total** | **75** | **31** | **17** | |

**Estado de verificación (cierre, 2026-12-03).** 123 filas: **107 `[x]`**, **2 `[~]`**, **14 `[-]`**, 0 `[ ]`.
- `[~]`: `claude.ai/install.sh` (instalador real de internet) y `git ls-remote` / `git pull --ff-only` del updater (canal git; necesita un clon real con remoto).
- `[-]`: 11 recetas de skills (domotica.md ×10, carrusel.md ×1) que no son código del CLI; el self-update por `hiveflow.ai/install.sh` y `npm install -g` (Rust no se reemplaza a sí mismo todavía); `GET {rc}/sessions` (Rust lee `{sessions:[…]}`, bash no).
- Casos y pruebas nuevas de este cierre: devops `tickets_fix_full`, `tickets_fix_full_notest`, `worker_add`, `worker_run_claude_abort`; shell `shell-repl-docs`, `-ask-hiveflow`, `-ask-ollama`, `-llm-ollama`, `-tickets-setup`, `-install`; engine `engine_ollama_json`, `engine_ollama_plain`; Rust `core::prompts::tests::sync_request_matches_bash`, `agent::llm_dynamic_models::tests::real_http_requests_match_bash`.

**Hallazgos del cierre:**
- **Casos de paridad que pasaban sin probar nada (arreglado).** En macOS, `/bin/bash` 3.2 expande llaves dentro de `"$(… "{\"a\":1,\"b\":2}" …)"`: varios JSON de `devops.sh` salían rotos. El `rules.json` de los workers era inválido, el backend falso no arrancaba y bash y Rust fallaban igual (worker_run_claude(_es), worker_flows(_all), worker_flow_*), y cinco configs eran inválidas (tickets_list_es, tickets_fix_dry_es, intake_alert_es, deploy_check, deploy_watch). Ahora esos JSON van en variables, `rules()`/`cfg()` validan con jq y `run_case.sh` falla si el backend falso no arranca. Todos siguen en verde con peticiones reales.
- **`/tickets setup` no lista tableros ni inboxes en bash.** Tras desenvolver `{success,data:[…]}` la respuesta es un array y `(.instances // .)[]?` falla en jq (`Cannot index array with "instances"`); el error se descarta. Rust sí los lista (diferencia intencional). `hf_worker_add` no tiene el problema (usa `if type == "array"`).
- **`false` booleano en la config no apaga nada.** `hf_config_get` es `jq -r "<path> // empty"` y `//` trata `false` como vacío: `.tickets.ci_gate = false`, `.tickets.require_test = false` o `.loop.plan_eval = false` como booleanos JSON se ignoran; solo funciona el texto `"false"` (lo que escribe `hf_config_set`). El README del CLI documenta `.tickets.ci_gate = false`. Rust lo reproduce para mantener la paridad.

**Mismatches and parity traps found:**
- **`GET /api/rc/sessions` response shape (real bug).** The backend returns `{sessions:[…]}` (remoteControlRoutes.js:341). `hf_remote_cmd sessions` (remote.sh:1174) iterates `.[]` as if it were an array, so `/remote sessions` over the HTTP relay prints nothing or a jq error. The fix is `.sessions // .`.
- **`hf_api` base vs. token host.** hf_api posts to `.tickets.api_url`, but `hf_auth_token` takes the token of the `HIVEFLOW_API_URL` host. `/tickets setup` saves `http://localhost:3001` as the default (tickets.sh:223), so tickets, workers and intake can hit the wrong environment with another environment's token. hf_api's own fallback (`http://localhost:3001`) also differs from every other module (`https://api.hiveflow.ai`).
- **Org scoping differs by module.**
  - hf_api sends `X-Organization-Id` / `X-Workspace-Id` from `.tickets.*`.
  - memory, tabs and mail send `X-Organization-Id` only from `$HIVEFLOW_ORG_ID`.
  - agents.sh, remote.sh, auth, engine, prompts, llm, hiveflow_mode and tool_calling send no org header (backend active org).
  - Result: `/agents <name>` and `/memory --agent <name>` can resolve against different organizations.
- **Kanban writes are read-modify-write of the whole board.**
  - `op:"set"` with all cards and columns: hf_ticket_move, hf_intake_push.
  - `op:"updateCard"` with `existingCards`: _hf_card_update. The backend uses the client's `existingCards` instead of the stored cards (appInstancesController.js:509).
  - Both race with concurrent web edits (lost updates).
- **hf_api never checks the HTTP status.** Rejections such as publish-rule 403 `{success:false,error}`, auth errors and 402 come back as data. Callers mostly only check for an empty result. hf_intake_push reports "created" based on jq's exit code. Only `_hf_worker_run_inner` detects `.success==false`. Rust must keep this behavior for parity or mark it `[-]`.
- **Gemini key.** `hf_ask` sends it as `?key=` (llm.sh:144). tool_calling and llm_dynamic_models use the `x-goog-api-key` header.
- **Device-flow body built by string interpolation** (auth.sh:154). A hostname with `"` or `\` produces invalid JSON. The backend also keeps device codes in an in-process Map, so multiple instances break polling (`expired`).
- **`/api/hiveflow-mode/run` exists only on develop.** It is mounted at index.js:518 and missing in the stale main backend checkout. It spends credits but API-key scopes classify it as `write`, not `execute`. The same scope gap applies to `generate-worker-playbook` and `goals {plan:true}`: they start LLM work without `creditCheckFor`.
- **`/api/cli/llm` limits.** It caps `max_tokens` at 16384 (CLI values above that are silently clamped), rejects `stream`, and only allows `claude-*` models.
- **Dead code.** `llm_dynamic_models.sh` fetchers have no callers outside `tests/test_dynamic_models.sh`.
- **Branding.** web_fetch's default User-Agent is still `asis-coder/<VERSION>`.
- **Polling cost.** agents.sh downloads the full conversation every 3 s for up to 240 s; `GET /:agentId/conversation/status` (agentRoutes.js:118) exists and is lighter. Not a parity issue.
- **Side effect.** `GET …/mail/messages/:id` marks the message as read on the backend; parity fixtures must expect it.
- **Skill recipe (domotica.md).** SwitchBot signing uses `date +%s%3N`, which fails with macOS BSD `date`. The secrets template hardcodes `HUE_BRIDGE_IP=10.0.0.55`.

Checked and consistent: the device-flow fields; `/verify` `email`/`name`; every Soul/Memory, Feed/Ideas/Goals/Proactive and Mail route and response field; all `/api/rc` routes except `/sessions`; the multipart upload and refresh-url shapes; the flows routes; the app-instances list, get, set, updateCard, messages and playbook calls; `/api/cli/engine`, `/api/cli/prompts` and `/llms.txt`.
