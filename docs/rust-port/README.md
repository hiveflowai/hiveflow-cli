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

Distribución del binario (releases, instaladores, auto-actualización, npm): [DISTRIBUTION.md](DISTRIBUTION.md).
