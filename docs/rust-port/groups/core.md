# Grupo núcleo — `hiveflow.sh`, `config.sh`, `i18n.sh`, `ui.sh`, `auth.sh`, `hf_api`

Rust: `rust/src/main.rs`, `rust/src/core/{config,i18n,ui,auth,api}.rs`.
Paridad: `rust/tests/parity/cases/core.sh` (25 casos, compara rc, stdout, peticiones y config resultante).

## hiveflow.sh (despacho)
| Bash | Rust | Estado |
|---|---|---|
| resolución de `HIVEFLOW_ROOT` (symlinks) | `resource_root()` (env, o carpeta con `lib/skills` junto al ejecutable) | [~] sin prueba automática; se ejercita al cargar skills |
| `source lib/core/*.sh` | `mod core` / `mod agent` | [-] compilado |
| chequeo de dependencias `jq` `curl` | — | [-] el binario no depende de jq ni curl |
| `hf_config_init` | `config::init` | [x] todos los casos |
| auto-update en `""` y `remote` | `update::auto_update` | grupo account |
| `--version` / `-v` | `main` | [x] core-version, core-version-short |
| `--help` / `-h` (en/es) | `help()` | [x] core-help-en, core-help-es |
| `-p` sin prompt / sin auth | `main` | [x] core-p-noprompt(-es), core-p-noauth |
| `-p` con auth → `hf_run_request` | `repl::run_request` | grupo shell |
| `agent` flags `--yes --session --json --plan` | `agent_cmd` | grupo engine (paridad de `--json`) |
| `update swarm remote agents memory soul feed ideas goals proactive mail loop deploy review eval intake worker blurb` | despacho 1:1 | cada grupo |
| `env` | `auth::env_cmd` | [x] 8 casos |
| `tickets watch/list/fix/sync/stats/cron`, subcomando inválido | despacho | [x] core-tickets-bad; el resto grupo devops |
| `""` → welcome, notice, bg_check, `hf_auth_ensure`, `hf_repl` | `main` | grupo shell (login se prueba ahí) |
| opción desconocida (en/es) | `main` | [x] core-unknown-en/es |

## config.sh
| Bash | Rust | Estado |
|---|---|---|
| `HF_CONFIG_DIR` / `HIVEFLOW_CONFIG_DIR` / `HF_CONFIG_FILE` | `config::{dir,file}` | [x] |
| `hf_config_init` (crea `{}` con 600) | `config::init` | [x] |
| `hf_config_get <jq-path>` (`// empty`) | `config::get_str` (+ `parse_path` para `.a.b`, `["k"]`, `[n]`) | [x] unit `paths`, `set_get_del` |
| `hf_config_set` / `hf_config_del` (600, escritura atómica) | `config::{set,set_value,del}` | [x] core-env-* (diff del config) |
| `hf_default_model` / `hf_hiveflow_model` | `config::{default_model,hiveflow_model}` | [~] lo usan engine/llm |

## i18n.sh
| `hf_lang_init` (HIVEFLOW_LANG > `.lang` > en) | `i18n::init` | [x] casos *-es |
| `hf_t en es` | `i18n::t`, macro `tr!` | [x] |

## ui.sh
| `hf_banner` (truecolor / 256) | `ui::banner` | [x] core-help-* (sin colores en el diff) |
| `hf_ok/err/info/warn/dim` | `ui::{ok,err,info,warn,dim}` | [x] |
| `hf_welcome` | `ui::welcome` | grupo shell |
| `hf_pick` (flechas; sin TTY elige el primero) | `ui::pick` | [~] modo sin TTY igual; el modo TTY se prueba a mano |
| `hf_links_supported`, `hf_link`, `hf_linkify` (OSC 8) | `ui::{links_supported,link,linkify}` | [~] |

## auth.sh
| `HIVEFLOW_API_URL` env > `.api.url` > prod | `auth::api_url` | [x] |
| `hf_api_host`, `hf_auth_token` (por entorno → clásico), `hf_auth_save_token` | `auth::{api_host,token,save_token}` | [x] core-env-show-auth |
| `hf_env_tag` (vive en repl.sh) | `auth::env_tag` | [x] |
| `hf_env_cmd` (sin args, prod, local, dev, host, dominio, reset) | `auth::env_cmd` | [x] 8 casos |
| `hf_auth_fetch_identity`, `hf_auth_validate` | `auth::{fetch_identity,validate}` | [x] core-login-token-ok, core-login-token-bad, core-login-device-ok |
| `hf_login` (token / suscripción / inválido) | `auth::login` | [x] core-login-token-ok/-bad/-empty, core-login-invalid, core-login-device-* |
| `hf_auth_device_flow` (start, abrir navegador, poll approved/denied/expired, 404/000) | `auth::device_flow` | [x] core-login-device-ok, -denied, -404 (navegador falso). [~] `expired` y sin respuesta (000) |
| `hf_logout`, `hf_auth_ensure` | `auth::{logout,ensure}` | [x] `hf_auth_ensure`: core-login-* (REPL sin token). [~] `hf_logout` |

## hf_api (tickets.sh)
| base `.tickets.api_url` > `HIVEFLOW_API_URL` > localhost:3001, `/api` + path | `api::base_url`, `api::call` | [x] lo ejercitan los casos de devops/account |
| headers Bearer, X-Organization-Id, X-Workspace-Id | `api::call` | [x] ídem (el harness registra headers) |
| body por stdin (cuerpos de varios MB) | body en memoria | [x] test_api_large_body (grupo devops) |
| desenvolver `{success,data}` | `api::unwrap` | [x] |
| `HF_API_STUB` | `api::call` | [x] |
