# Grupo engine — agente nativo (loops LLM, despacho de tools, sesiones, skills)

Módulos de bash portados:

| Bash | Rust |
|---|---|
| `lib/agent/tool_calling.sh` | `rust/src/agent/tool_calling.rs` |
| `lib/agent/sessions.sh` | `rust/src/agent/sessions.rs` |
| `lib/agent/skills.sh` | `rust/src/agent/skills.rs` |
| `lib/agent/llm_dynamic_models.sh` | `rust/src/agent/llm_dynamic_models.rs` |
| `lib/core/agent.sh` | `rust/src/core/agent.rs` |
| `lib/core/llm.sh` | `rust/src/core/llm.rs` |

Cómo verificar:

```bash
. ~/.cargo/env && cd rust && cargo build && cargo test          # 28 unitarias + 6 de caja negra
bash rust/tests/parity/cases/engine.sh                          # 19 casos de paridad bash ↔ Rust
ENGINE_PARITY_WITH_TOOLS=1 bash rust/tests/parity/cases/engine.sh  # + --plan (cuando el grupo tools esté integrado)
```

Estado: `[x]` verificado (prueba unitaria, de caja negra o paridad) · `[~]` portado sin prueba automática (dice por qué) · `[ ]` pendiente · `[-]` diferencia intencional (dice cuál y por qué).

## Checklist por función

### lib/agent/tool_calling.sh → `agent::tool_calling`

| Bash | Rust | Estado |
|---|---|---|
| `register_tool` | `agent::tools::register_named` (registro del esqueleto) | [-] el registro y las definiciones son del grupo tools; aquí solo se usan |
| `get_tool_definition` / `get_all_tool_definitions_json` / `list_registered_tools` | `tools::definition` / `tools::all_definitions` / `tools::list` | [-] ídem |
| `dispatch_tool` | `dispatch_tool` → `Dispatch{rc, stdout, diag}` | [x] `parallel_dispatch`; [-] ver diferencias (stderr del handler) |
| `_dispatch_tools_parallel` | `dispatch_tools_parallel(jobs, max_workers)` | [x] `parallel_dispatch`, `anthropic_parallel_order` |
| `_agentic_track_usage` | `track_usage` (+ `tokens()`) → env `CODER_TOKENS_IN/OUT` | [x] `usage_tracking`, `agent_json_envelope`, paridad `*_json` |
| `_anthropic_get_api_key` | `anthropic_api_key` | [x] |
| `_anthropic_extract_text` / `_extract_stop_reason` / `_extract_tool_uses` / `_is_api_error` | `anthropic_extract_text` / `…_stop_reason` / `…_tool_uses` / `anthropic_is_api_error` | [x] `anthropic_helpers` |
| `_anthropic_build_payload` / `_append_assistant` / `_append_tool_results` / `_build_tool_result` | `anthropic_build_payload` / … | [x] `anthropic_helpers` + paridad (cuerpos idénticos) |
| `_anthropic_call_api` | `anthropic_call_api` (`http_post`) | [x] paridad `engine_claude_*` (headers x-api-key/anthropic-version/content-type) |
| `_anthropic_repair_history` | `anthropic_repair_history` | [x] `anthropic_repair_and_compact`, paridad `engine_resume_session` (tool_use huérfano) |
| `_anthropic_summarize_text` / `_anthropic_compact_history` | `anthropic_summarize_text` / `anthropic_compact_history` | [x] `anthropic_repair_and_compact` |
| `_agentic_check_user_input` | `check_user_input` + `process_user_chunk` | [~] la lectura no bloqueante (termios) necesita TTY; el parseo (Esc, flechas, líneas) está en `user_input_chunks` |
| spinner "thinking… Ns" (interactivo + TTY) | `with_spinner` | [~] solo con TTY en stderr |
| trace `⏺ tool arg` (stderr TTY o `CODER_AGENT_TRACE=1`) | dentro de `anthropic_continue` | [x] `agent_json_envelope` |
| `agentic_loop_anthropic_continue` / `agentic_loop_anthropic` | `anthropic_continue(messages, out)` / `anthropic_loop` | [x] `anthropic_loop_flows` + 7 casos de paridad |
| `_openai_*` (get_api_key, transform_tools, extract_text/finish_reason/tool_calls, is_api_error, build_payload, append_assistant, append_tool_result, call_api) | `openai_*` | [x] `openai_helpers_and_loop` |
| `agentic_loop_openai_continue` / `agentic_loop_openai` | `openai_continue` / `openai_loop` | [x] `openai_helpers_and_loop`, paridad `engine_openai_tool_loop`, `engine_project_context_openai` |
| `_gemini_*` (get_api_key, build_url, transform_tools, extract_text/finish_reason/function_calls, has_function_calls, is_api_error, build_payload, append_model, build_function_response_part, append_function_responses) | `gemini_*` | [x] `gemini_helpers_and_loop` |
| `agentic_loop_gemini_continue` / `agentic_loop_gemini` | `gemini_continue` / `gemini_loop` | [x] `gemini_helpers_and_loop`, paridad `engine_gemini_tool_loop`, `engine_interactive_gemini` |
| `_register_agentic_tools` | `register_agentic_tools(caller)` | [x] `consultar`, `turn_exchange_plan` |
| `CODER_AGENTIC_TOOLS_BANNER` | `TOOLS_BANNER` | [x] `interactive_mode` (/help) |
| `consultar_llm_agentic` | `consultar_llm_agentic(prompt, out)` | [x] `consultar` |
| `_modo_agentico_expand_slash` | `expand_slash` → `Ok(prompt)` / `Err(1|2)` | [x] `slash_expand`, paridad `engine_interactive_*` |
| `modo_agentico_interactivo` | `modo_agentico_interactivo()` | [x] `interactive_mode`, `interactive_providers_format`, paridad `engine_interactive_*`, `engine_resume_session`; [-] rustyline con TTY |
| `CODER_AGENTIC_MESSAGES` (global) | `agentic_messages()` / `set_agentic_messages()` | [x] |
| `llm_choice` (global) | `llm_choice()` / `set_llm_choice()` | [x] |
| `CODER_AGENT_INTERACTIVE` (global) | `interactive()` / `set_interactive()` | [x] |

### lib/agent/sessions.sh → `agent::sessions`

| Bash | Rust | Estado |
|---|---|---|
| `sessions_dir` | `dir()` (+ `engine_config_dir()` = CONFIG_DIR de engine.sh) | [x] `lifecycle` |
| `_sessions_valid_id` / `_sessions_gen_id` / `_sessions_now_iso` / `_sessions_atomic_write` | `valid_id` / `gen_id` / `now_iso` / `atomic_write` | [x] `ids`, `lifecycle` |
| `sessions_init` / `sessions_new` / `sessions_exists` | `init` / `new` / `exists` (+ `exists_rc` 0/1/2) | [x] `lifecycle` |
| `sessions_save` | `save` (+ `save_quiet` = `>/dev/null 2>&1`) | [x] `lifecycle`; paridad `engine_interactive_*` compara messages/meta finales |
| `sessions_load` / `sessions_meta` | `load` / `meta` → `Result<String, rc>` | [x] `lifecycle`, paridad `engine_resume_session` (Rust lee una sesión escrita en formato bash) |
| `sessions_list` | `list()` (filas) / `list_tsv()` | [x] `lifecycle` |
| `sessions_remove` | `remove` | [x] `lifecycle` |
| `_sessions_find_by_legacy_path` / `sessions_migrate_legacy` | `find_by_legacy_path` / `migrate_legacy` | [x] `migrate` |
| `_sessions_cli_usage` / `sessions_cli` | `cli(args)` | [x] `cli_codes` |

### lib/agent/skills.sh → `agent::skills`

| Bash | Rust | Estado |
|---|---|---|
| `CODER_SKILLS_USER_DIR` / `CODER_SKILLS_BUILTIN_DIR` | `user_dir()` / `builtin_dir()` (builtin = `resource_root()/lib/skills/builtin`) | [x] `frontmatter_and_render`, `builtins_parse` |
| `skills_init` / `_skills_iter_files` | `init` / `iter_files` | [x] |
| `_skills_parse_frontmatter` / `_skills_extract_body` / `_skills_resolve_name` | `parse_frontmatter` / `extract_body` / `path` | [x] `frontmatter_and_render` |
| `skills_path` / `skills_exists` / `skills_describe` / `skills_body` / `skills_list` / `skills_render` | `path` / `exists` / `describe` / `body` / `list` / `render` | [x] `frontmatter_and_render`, `builtins_parse` |
| `_skills_origin_for_path` / `_skills_cli_usage` / `skills_cli` | `origin_for_path` / `cli` | [x] `cli_codes` |

### lib/agent/llm_dynamic_models.sh → `agent::llm_dynamic_models`

| Bash | Rust | Estado |
|---|---|---|
| `_dynamic_fetch_anthropic_models` | `fetch_anthropic_models` | [x] `anthropic` (mismo curl falso vía `CODER_DYNAMIC_MODELS_CURL_BIN`) |
| `_dynamic_fetch_openai_models` | `fetch_openai_models` | [x] `openai` |
| `_dynamic_fetch_gemini_models` | `fetch_gemini_models` | [x] `gemini` |

### lib/core/agent.sh → `core::agent`

| Bash | Rust | Estado |
|---|---|---|
| defaults al cargar (`CODER_SUBAGENT_BIN`, `TOOL_LOOP_MAX_ITERATIONS`, `CODER_CLAUDE_MAX_TOKENS`) | `ensure_defaults()` | [x] paridad (`max_tokens: 16384`, cap 25); [-] `CODER_SUBAGENT_BIN` |
| `hf_docs_sync [--force]` | `docs_sync(force)` | [~] necesita el backend real `/llms.txt`; `auth::api_url()` se cachea por proceso y no se puede redirigir en unitarias |
| `hf_skills_prompt_block` | `skills_prompt_block()` | [x] paridad `engine_project_context*` |
| `hf_agent_project_context` | `project_context()` | [x] `project_context_shim`, paridad `engine_project_context*` (system prompt idéntico) |
| `hf_agent_env` | `agent_env()` (+ `exported_env()` = `HF_AGENT_ENV_EXPORTED`) | [x] `agent_env_providers`, paridad `engine_hiveflow_*`, `agent_ollama_and_hiveflow_proxy` |
| `hf_agent_apply_mode` | `apply_mode()` | [x] `apply_mode_cases` |
| `HF_REPL_SESSION` / `hf_repl_session_ensure` | `repl_session()` / `set_repl_session()` / `repl_session_ensure(label)` | [x] `turn_exchange_plan` |
| `hf_agent_turn` | `agent_turn(sid, prompt)` / `agent_turn_to(sid, prompt, out)` | [x] `turn_exchange_plan` |
| `hf_session_append_exchange` | `session_append_exchange(sid, user, output, tool)` | [x] `turn_exchange_plan` |
| `hf_agent_run` | `run(args)` / `run_to(prompt, out)` / `run_capture(prompt)` | [x] `agent_oneshot_and_errors`, paridad `engine_hiveflow_*` |
| `hf_agent_plan` | `plan(args)` / `plan_to` / `plan_capture` | [x] `turn_exchange_plan`, `agent_plan_mode`; paridad `engine_hiveflow_plan_json` tras integrar tools |
| `hf_agent_cost` | `cost()` | [~] solo imprime los contadores (cubiertos por `usage_tracking`) |
| `hf_agent_repl` | `repl(args)` | [x] `interactive_mode` (`hiveflow agent` / `--session`) |
| `hf_agent_available` | `available()` | [x] `agent_env_providers` |

### lib/core/llm.sh → `core::llm`

| Bash | Rust | Estado |
|---|---|---|
| `hf_llm_provider` | `provider()` | [~] lectura directa de `.llm.provider` |
| `hf_llm_setup` (/llm) | `setup()` | [~] interactivo (prompts a stderr solo con TTY, como `read -p`) |
| `hf_ask` (/ask) | `ask(q)` | [x] `ask_providers` (claude, chatgpt, gemini, sin configurar, desconocido); [~] ramas hiveflow/ollama (mismo código de petición) |

## Diferencias intencionales `[-]`

1. **Contenido de `tool_result`**: en bash el loop captura `dispatch_tool … 2>&1`, así que el stderr del handler entra en el resultado que ve el modelo. En Rust los handlers (grupo tools) devuelven `ToolOutput{stdout, rc}` y escriben su stderr directo a la terminal: el modelo ve el stdout. Los diagnósticos del propio despacho (`dispatch_tool: tool not registered: X`, `invalid JSON input`) sí se incluyen, igual que en bash (verificado por paridad).
2. **`dispatch_tool` mira el registro**, no si “la función del handler existe”: tras el reset de plan mode, bash aún podría despachar una tool cargada antes; Rust responde `tool not registered`.
3. **`CODER_SUBAGENT_BIN`** por defecto apunta al binario actual (`current_exe`) en lugar de `hiveflow.sh`: los subagentes usan el mismo motor Rust.
4. **`TOOL_LOOP_MAX_ITERATIONS` por defecto = 25.** Es el valor efectivo en bash: `tool_calling.sh` lo fija a 25 al cargarse, antes del `:-40` de `agent.sh` (que nunca aplica). Verificado por paridad (`engine_claude_iter_cap`: 25 peticiones en ambos).
5. **Fallo de red**: el mensaje es `…: curl failed: curl: <error de reqwest>` (bash muestra el texto de curl). Solo stderr; mismo rc 1.
6. **`hf_docs_sync` en segundo plano** corre en un hilo, no en un subshell: en un one-shot muy corto el proceso puede salir antes de terminar la descarga (se reintenta en la siguiente invocación; la caché dura 1 h).
7. **Entrada del modo interactivo**: con stdin y stdout TTY se usa rustyline (edición de línea + historial); sin TTY se lee como `read -r` (la última línea sin `\n` se descarta igual que en bash). Ctrl-C en el prompt se ignora en vez de matar el proceso.
8. **`/ask`**: bash no tenía override de URL para claude/chatgpt/gemini; Rust acepta `HF_ASK_ANTHROPIC_URL`, `HF_ASK_OPENAI_URL`, `HF_ASK_GEMINI_BASE` (solo para pruebas). Errores de jq con tipos raros (p. ej. `.error.message` objeto) se imprimen como JSON en lugar de abortar.
9. **`_gemini_transform_tools`** preserva el orden de claves (como `walk` de jq ≥ 1.7).
10. **`llm_dynamic_models`**: si `CODER_DYNAMIC_MODELS_CURL_BIN` está definido se invoca ese binario con los mismos argumentos que bash (así funcionan los curl falsos de las pruebas); si no, la petición la hace reqwest (sin depender de `curl`).

## Mapeo de pruebas (bash → Rust)

Unitarias en `rust/src/**` (`cargo test --bin hiveflow`), caja negra en `rust/tests/engine_agent_cli.rs`, paridad en `rust/tests/parity/cases/engine.sh`.

| Suite bash (baseline) | Rust |
|---|---|
| `test_agentic_loop_anthropic.sh` (42 ✓) | `tool_calling::tests::anthropic_helpers`, `anthropic_loop_flows`; paridad `engine_claude_tool_loop`, `engine_claude_iter_cap(3)`, `engine_claude_max_tokens`, `engine_hiveflow_billing`, `engine_hiveflow_apierror` |
| `test_agentic_loop_openai.sh` (45 ✓) | `openai_helpers_and_loop`; paridad `engine_openai_tool_loop` |
| `test_agentic_loop_gemini.sh` (37 ✓) | `gemini_helpers_and_loop`; paridad `engine_gemini_tool_loop` |
| `test_agentic_continue.sh` (116 ✓) | `anthropic_loop_flows` (validación, key faltante, threading), `anthropic_parallel_order`, `openai_helpers_and_loop` y `gemini_helpers_and_loop` (orden + éxito/fallo mixto, secuencial y paralelo) |
| `test_parallel_dispatch.sh` (90 ✓) | `parallel_dispatch` (max_workers inválido, sin jobs, orden, rc, multilínea, input vacío/inválido, concurrencia real y por lotes) |
| `test_consultar_llm_agentic.sh` (31 ✓) | `consultar` (prompt vacío, sin llm_choice, provider no soportado, set canónico de 8 tools, fallo de registro, un one-shot por proveedor) |
| `test_modo_agentico_interactivo.sh` (147 ✓) | `engine_agent_cli::interactive_mode`, `interactive_providers_format`; paridad `engine_interactive_claude`, `engine_interactive_gemini` |
| `test_slash_expand.sh` (55 ✓) | `slash_expand` |
| `test_sessions.sh` (96 ✓) | `sessions::tests::ids`, `lifecycle` |
| `test_sessions_cli.sh` (62 ✓) | `sessions::tests::cli_codes` |
| `test_sessions_integration.sh` (47 ✓) | `engine_agent_cli::interactive_mode` (sesión nueva, persistencia por turno, `--session`, sesión inexistente); paridad `engine_resume_session` |
| `test_sessions_migrate.sh` (81 ✓) | `sessions::tests::migrate` |
| `test_skills.sh` (53 ✓) | `skills::tests::frontmatter_and_render` |
| `test_skills_builtin.sh` (88 ✓, **2 ✗ en el baseline**: espera 13 builtins y hay 14 desde que se añadió `domotica`) | `skills::tests::builtins_parse` (≥ 13 builtins, cada uno con descripción y cuerpo) |
| `test_skills_cli.sh` (77 ✓) | `skills::tests::cli_codes` |
| `test_dynamic_models.sh` (113 ✓) | `llm_dynamic_models::tests::{anthropic, openai, gemini}` |
| `test_hiveflow_agent.sh` (60 ✓) | `usage_tracking`, `anthropic_helpers`/`openai_*`/`gemini_*` (system prompt), `consultar` (CODER_AGENT_TOOLS), `core::agent::tests::{agent_env_providers, project_context_shim, apply_mode_cases}`; device flow y router pertenecen a otros grupos |

Baseline bash: las 17 suites anteriores corren en verde salvo los 2 fallos preexistentes de `test_skills_builtin.sh`.

## Endpoints externos

| Método | URL | Payload / headers | Dónde |
|---|---|---|---|
| POST | `$ANTHROPIC_MESSAGES_URL` (def. `https://api.anthropic.com/v1/messages`) | headers `x-api-key`, `anthropic-version: 2023-06-01`, `content-type: application/json`; cuerpo `{model, max_tokens, tools:[{name,description,input_schema}], messages, system?}` | `tool_calling::anthropic_call_api` (loop) |
| POST | ídem | `{model, max_tokens:1500, messages:[{role:user, content:"Resume…"}]}` | `anthropic_summarize_text` (compactación) |
| POST | `${HIVEFLOW_API_URL}/api/cli/llm/v1/messages` (proxy Hiveflow, formato Anthropic) | igual que arriba, `x-api-key` = token de la cuenta (`hf_…`) | proveedor `hiveflow` → `core::agent::agent_env` + loop Anthropic |
| POST | `${HIVEFLOW_API_URL}/api/cli/llm/v1/messages` | `{model, max_tokens:4096, messages:[{role:user, content}]}`, `x-api-key`, `content-type` | `core::llm::ask` (/ask, proveedor hiveflow) |
| POST | `https://api.anthropic.com/v1/messages` | `{model, max_tokens:4096, messages}` + `x-api-key`, `anthropic-version` | `core::llm::ask` (claude) |
| POST | `$OPENAI_CHAT_COMPLETIONS_URL` (def. `https://api.openai.com/v1/chat/completions`; ollama: `<url>/v1/chat/completions`) | `Authorization: Bearer <key>` (ollama: `ollama`), `Content-Type`; `{model, messages:[system?]+messages, tools:[{type:function,function:{name,description,parameters}}], tool_choice:"auto", max_tokens?}` | `tool_calling::openai_call_api` |
| POST | `https://api.openai.com/v1/chat/completions` / ollama | `{model, messages}` | `core::llm::ask` (chatgpt, ollama) |
| POST | `$GEMINI_BASE_URL/models/<model>:generateContent` (def. base `https://generativelanguage.googleapis.com/v1beta`) | `x-goog-api-key`, `Content-Type`; `{contents, tools:[{function_declarations:[…tipos en MAYÚSCULA]}], generationConfig:{maxOutputTokens}?, systemInstruction:{parts:[{text}]}?}` | `tool_calling::gemini_continue` |
| POST | `…/v1beta/models/<model>:generateContent?key=<key>` | `{contents:[{parts:[{text}]}]}` | `core::llm::ask` (gemini) |
| GET | `${HIVEFLOW_API_URL}/llms.txt` | timeout 10 s; válido si contiene "Hiveflow API" → `<config>/api-reference.md` | `core::agent::docs_sync` |
| GET | `<ollama>/api/tags` | timeout 5 s | `core::llm::setup` (comprobación del modelo) |
| GET | `$ANTHROPIC_MODELS_URL?limit=100[&after_id=…]` (def. `https://api.anthropic.com/v1/models`) | `x-api-key`, `anthropic-version` | `llm_dynamic_models::fetch_anthropic_models` |
| GET | `$OPENAI_MODELS_URL` (def. `https://api.openai.com/v1/models`) | `Authorization: Bearer` | `fetch_openai_models` |
| GET | `$GEMINI_MODELS_URL?pageSize=100[&pageToken=…]` | `x-goog-api-key` | `fetch_gemini_models` |

## API pública para el grupo shell (REPL)

- Conversación del REPL: `core::agent::{repl_session, set_repl_session, repl_session_ensure(label), agent_turn(sid, prompt), agent_turn_to(sid, prompt, out), session_append_exchange(sid, user, output, tool)}`.
- One-shot y modos: `core::agent::{run, run_to, run_capture, plan, plan_to, plan_capture, repl, cost, available, agent_env, apply_mode, exported_env, docs_sync(force), skills_prompt_block, project_context, ensure_defaults}`.
- `/llm`, `/ask`: `core::llm::{setup, ask, provider}`.
- `/sessions`, `/skills`: `agent::sessions::cli`, `agent::skills::cli`; datos: `sessions::{dir, exists, exists_rc, new, save, save_quiet, load, meta, list, list_tsv, remove, load_messages_or_empty, engine_config_dir}`, `skills::{list, path, body, render, describe}`.
- Motor: `agent::tool_calling::{consultar_llm_agentic, modo_agentico_interactivo, anthropic_continue, openai_continue, gemini_continue, continue_for, append_user_turn, dispatch_tool, dispatch_tools_parallel, register_agentic_tools, expand_slash, agentic_messages, llm_choice, tokens, track_usage}`.
