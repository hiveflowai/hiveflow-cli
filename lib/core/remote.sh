#!/usr/bin/env bash
# ── /remote — despacho de runs a nodos ────────────────────────
# Nuestra versión del patrón de ejecución remota de Anthropic. Ver la
# investigación en hiveflow-docs/cli/REMOTE.md. Los 5 componentes del patrón:
#
#   CLIENTE → BRIDGE → RUNNER → STORE → NOTIFICADOR
#   (disparo) (este)   (worktree) (runs) (PR + chat)
#
# Un NODO es una máquina que puede correr el pipeline de tickets:
#   · local  → esta máquina (el run corre en segundo plano, aislado)
#   · ssh    → otra PC/servidor con hiveflow instalado, vía SSH saliente
#
# Igual que Anthropic: conexión SÓLO saliente (SSH), el trabajo corre en
# un entorno efímero (worktree), nunca se toca la rama base, el input del
# ticket entra como dato no-confiable, y cada run lleva un id trazable que
# acaba en el commit y el PR.

hf_remote_nodes()  { jq -c '.remote.nodes // []' "$HF_CONFIG_FILE" 2>/dev/null; }
hf_runs_dir()      { echo "${HF_RUNS_DIR:-$HF_CONFIG_DIR/runs}"; }

# ── Registro de nodos ─────────────────────────────────────────
hf_remote_add() {
  local name="$1" target="${2:-local}" repo_root="${3:-}"
  [ -z "$name" ] && { hf_err "$(hf_t "Usage: /remote add <name> [local|user@host] [repo-root]" "Uso: /remote add <nombre> [local|user@host] [repo-root]")"; return 1; }

  local type="local"
  case "$target" in
    local) type="local"; repo_root="${repo_root:-$(hf_config_get '.tickets.repo_root')}" ;;
    *@*)   type="ssh"
           # Verificar alcance del nodo SSH (outbound-only, como Anthropic)
           hf_info "$(hf_t "Testing SSH to $target ..." "Probando SSH a $target ...")"
           if ! ssh -o ConnectTimeout=8 -o BatchMode=yes "$target" 'command -v hiveflow >/dev/null' 2>/dev/null; then
             hf_warn "$(hf_t "Could not confirm 'hiveflow' on $target (installed? SSH key?). Registering anyway." "No se pudo confirmar 'hiveflow' en $target (¿instalado? ¿clave SSH?). Se registra igual.")"
           else
             hf_ok "$(hf_t "$target responds and has hiveflow" "$target responde y tiene hiveflow")"
           fi ;;
    *) hf_err "$(hf_t "Invalid target: use 'local' or 'user@host'" "Target inválido: usa 'local' o 'usuario@host'")"; return 1 ;;
  esac

  local tmp; tmp="$(mktemp)"
  jq --arg n "$name" --arg t "$target" --arg ty "$type" --arg r "$repo_root" \
    '.remote.nodes = ((.remote.nodes // []) | map(select(.name != $n)) + [{name:$n, target:$t, type:$ty, repo_root:$r}])' \
    "$HF_CONFIG_FILE" > "$tmp" && mv "$tmp" "$HF_CONFIG_FILE"
  chmod 600 "$HF_CONFIG_FILE"
  hf_ok "$(hf_t "Node '$name' registered ($type${repo_root:+, repos: $repo_root})" "Nodo '$name' registrado ($type${repo_root:+, repos: $repo_root})")"
}

hf_remote_remove() {
  local name="$1"
  [ -z "$name" ] && { hf_err "$(hf_t "Usage: /remote remove <name>" "Uso: /remote remove <nombre>")"; return 1; }
  local tmp; tmp="$(mktemp)"
  jq --arg n "$name" '.remote.nodes = ((.remote.nodes // []) | map(select(.name != $n)))' \
    "$HF_CONFIG_FILE" > "$tmp" && mv "$tmp" "$HF_CONFIG_FILE"
  hf_ok "$(hf_t "Node '$name' removed" "Nodo '$name' eliminado")"
}

hf_remote_list() {
  local nodes
  nodes="$(hf_remote_nodes)"
  if [ "$nodes" = "[]" ] || [ -z "$nodes" ]; then
    hf_warn "$(hf_t "No nodes. Register one: /remote add <name> [local|user@host]" "Sin nodos. Registra uno: /remote add <nombre> [local|user@host]")"
    hf_dim "$(hf_t "The 'local' node runs tickets on this very machine." "El nodo 'local' corre los tickets en esta misma máquina.")"
    return 0
  fi
  echo ""
  printf "  %-14s %-8s %-24s %s\n" "$(hf_t "NODE" "NODO")" "$(hf_t "TYPE" "TIPO")" "$(hf_t "TARGET" "DESTINO")" "$(hf_t "STATUS" "ESTADO")"
  local name type target
  while IFS=$'\t' read -r name type target; do
    [ -z "$name" ] && continue
    local st="—"
    if [ "$type" = "local" ]; then
      st="$(hf_t "ready" "listo")"
    elif ssh -o ConnectTimeout=5 -o BatchMode=yes "$target" true 2>/dev/null; then
      st="$(hf_t "reachable" "alcanzable")"
    else
      st="$(hf_t "unreachable" "sin conexión")"
    fi
    printf "  %-14s %-8s %-24s %s\n" "$name" "$type" "$target" "$st"
  done < <(echo "$nodes" | jq -r '.[] | "\(.name)\t\(.type)\t\(.target)"')
  echo ""
}

_hf_node_field() {
  hf_remote_nodes | jq -r --arg n "$1" --arg f "$2" '.[] | select(.name==$n) | .[$f] // empty'
}

# ── Store de runs ─────────────────────────────────────────────
# Cada run lleva un id que se inyecta al entorno (como CLAUDE_CODE_REMOTE_
# SESSION_ID) y acaba en el trailer del commit y el body del PR.
_hf_run_id() {
  # Determinista sin depender de Date/random (bloqueados en algunos entornos)
  local seed="$1$2"
  echo "run-$(printf '%s' "$seed" | md5sum | cut -c1-10)"
}

hf_remote_run() {
  local ticket="$1" node="${2:-}"
  [ -z "$ticket" ] && { hf_err "$(hf_t "Usage: /remote run <ticket-id> [node]" "Uso: /remote run <ticket-id> [nodo]")"; return 1; }

  local nodes; nodes="$(hf_remote_nodes)"
  # Sin nodo especificado: el primero, o 'local' implícito
  if [ -z "$node" ]; then
    node="$(echo "$nodes" | jq -r '.[0].name // empty')"
    [ -z "$node" ] && { hf_remote_add local local >/dev/null; node="local"; }
  fi
  local type target repo_root
  type="$(_hf_node_field "$node" type)"
  target="$(_hf_node_field "$node" target)"
  repo_root="$(_hf_node_field "$node" repo_root)"
  [ -z "$type" ] && { hf_err "$(hf_t "Node '$node' does not exist (/remote list)" "Nodo '$node' no existe (/remote list)")"; return 1; }

  local run_id; run_id="$(_hf_run_id "$ticket" "$node")"
  mkdir -p "$(hf_runs_dir)"
  local log="$(hf_runs_dir)/${run_id}.log"
  local meta="$(hf_runs_dir)/${run_id}.json"

  jq -nc --arg id "$run_id" --arg t "$ticket" --arg n "$node" --arg ty "$type" \
    '{run_id:$id, ticket:$t, node:$n, type:$ty, status:"running"}' > "$meta"
  hf_metric remote_run_started "$ticket" run_id="$run_id" node="$node"

  hf_ok "$(hf_t "Run $run_id → ticket $ticket on node '$node' ($type)" "Run $run_id → ticket $ticket en nodo '$node' ($type)")"

  if [ "$type" = "local" ]; then
    # RUNNER local en segundo plano: el pipeline ya aísla en worktree.
    # HF_RUN_ID viaja al entorno → trazabilidad ticket↔run↔PR.
    ( HF_RUN_ID="$run_id" HIVEFLOW_ROOT="$HIVEFLOW_ROOT" \
        "$HIVEFLOW_ROOT/hiveflow.sh" tickets fix "$ticket" > "$log" 2>&1
      _hf_run_finish "$meta" $? ) &
    hf_dim "$(hf_t "running in the background · /remote logs $run_id · /remote status" "corriendo en segundo plano · /remote logs $run_id · /remote status")"
  else
    # BRIDGE saliente: SSH al nodo, que corre su propio hiveflow.
    # Nunca abrimos puertos entrantes (patrón outbound-only de Anthropic).
    ( ssh -o ConnectTimeout=10 "$target" \
        "HF_RUN_ID='$run_id' hiveflow tickets fix '$ticket'" > "$log" 2>&1
      _hf_run_finish "$meta" $? ) &
    hf_dim "$(hf_t "dispatched via SSH to $target · /remote logs $run_id" "despachado por SSH a $target · /remote logs $run_id")"
  fi
}

_hf_run_finish() {
  local meta="$1" rc="$2"
  local status="done"; [ "$rc" -ne 0 ] && status="failed"
  local tmp; tmp="$(mktemp)"
  jq --arg s "$status" --argjson rc "$rc" '.status=$s | .exit=$rc' "$meta" > "$tmp" && mv "$tmp" "$meta"
  local tid; tid="$(jq -r '.ticket' "$meta")"
  hf_metric remote_run_finished "$tid" run_id="$(jq -r '.run_id' "$meta")" status="$status"
}

hf_remote_status() {
  local d; d="$(hf_runs_dir)"
  [ ! -d "$d" ] && { hf_warn "$(hf_t "No runs yet" "Sin runs todavía")"; return 0; }
  echo ""
  printf "  %-18s %-24s %-10s %s\n" "RUN" "TICKET" "$(hf_t "NODE" "NODO")" "$(hf_t "STATUS" "ESTADO")"
  local f
  for f in "$d"/*.json; do
    [ -f "$f" ] || continue
    jq -r '"  \(.run_id)\t\(.ticket)\t\(.node)\t\(.status)\(if .exit and .exit!=0 then " (exit \(.exit))" else "" end)"' "$f"
  done | sort | while IFS=$'\t' read -r r t n s; do
    printf "  %-18s %-24s %-10s %s\n" "$r" "$t" "$n" "$s"
  done
  echo ""
  hf_dim "$(hf_t "logs for a run: /remote logs <run-id>" "logs de un run: /remote logs <run-id>")"
}

hf_remote_logs() {
  local run="$1"
  [ -z "$run" ] && { hf_err "$(hf_t "Usage: /remote logs <run-id>" "Uso: /remote logs <run-id>")"; return 1; }
  local log="$(hf_runs_dir)/${run}.log"
  [ ! -f "$log" ] && { hf_err "$(hf_t "No log for $run" "No hay log para $run")"; return 1; }
  tail -40 "$log"
}

# ══ Remote Control ════════════════════════════════════════════
# Refleja ESTA sesión del CLI en tu web/app. Patrón de Anthropic:
#   · el CLI registra y hace LONG-POLL saliente a un relay (sin puertos entrantes)
#   · la web/app, autenticada como TÚ, empuja prompts al relay
#   · el CLI los ejecuta LOCAL y devuelve la respuesta
#   · solo cruzan mensajes y resultados; tu código/FS/env nunca salen
#
# El relay es pluggable (.remote.relay):
#   local:<dir>   cola de ficheros — para el desktop (también local) y para probar
#   http:<url>    endpoint HTTP — el que implementará el backend para la web
#
# Contrato del relay (para que backend/frontend implementen su lado):
#   REGISTER  → anuncia la sesión: {session_id, operator, cwd, started}
#   POLL      → devuelve el siguiente prompt pendiente, o vacío (long-poll)
#              {msg_id, text}
#   RESPOND   → publica la respuesta: {msg_id, output, status}

# Relay configurado, o — con cuenta conectada — el backend de Hiveflow por
# defecto: /remote control funciona sin configurar nada.
hf_remote_relay() {
  local r
  r="$(hf_config_get '.remote.relay')"
  if [ -z "$r" ] && hf_auth_ok 2>/dev/null; then
    r="http:${HIVEFLOW_API_URL%/}/api/rc"
  fi
  printf '%s' "$r"
}
# Cada arranque de hiveflow = una sesión NUEVA (estándar Claude Code):
# varias terminales — incluso en la misma carpeta — son sesiones
# independientes y la web puede escribirle a cada una por separado.
# Retomar un hilo pasado es siempre explícito: /remote control <id>.
# La semilla se fija UNA vez por proceso al cargar este archivo (la función
# corre dentro de $(...) — un subshell — así que cachear ahí no persiste:
# cada llamada generaría un id distinto y /remote control duplicaría sesiones).
HF_RC_SESSION_SEED="${HF_RC_SESSION_SEED:-$$-$(date +%s 2>/dev/null || echo 0)}"
export HF_RC_SESSION_SEED
hf_remote_session() {
  echo "sess-$(printf '%s' "$1$USER$HOSTNAME$HF_RC_SESSION_SEED" | md5sum | cut -c1-10)"
}

# ── Adaptador de relay LOCAL (cola de ficheros) ───────────────
# <dir>/inbox/  prompts entrantes (los deja la web/app)
# <dir>/outbox/ respuestas salientes (las deja el CLI)
_hf_relay_local_dir() { local r; r="$(hf_remote_relay)"; echo "${r#local:}"; }

# Varias CLIs pueden estar conectadas → una sesión por fichero (el contador de
# la web = nº de sesiones online del operador). El estado connected/disconnected
# lo decide el heartbeat: si last_seen es viejo, el CLI se cayó.
_hf_relay_register() {
  local sid="$1" dir
  case "$(hf_remote_relay)" in
    local:*) dir="$(_hf_relay_local_dir)"; mkdir -p "$dir/sessions" "$dir/inbox" "$dir/outbox"
             jq -nc --arg s "$sid" --arg o "$USER" --arg c "$PWD" --arg h "$HOSTNAME" --argjson t "$(date +%s)" \
               '{session_id:$s, operator:$o, cwd:$c, host:$h, status:"connected", last_seen:$t}' \
               > "$dir/sessions/$sid.json" ;;
    http:*)  local url resp; url="$(hf_remote_relay)"; url="${url#http:}"
             # $2 = conversation_id a reanudar · $3 = "new" fuerza hilo nuevo.
             # La respuesta trae la conversación de Genius que respalda el hilo.
             # agent_id / request_id: la sesión nace vinculada a un agente (HF_RC_AGENT_ID
             # lo fija /remote control --agent o el desktop al arrancar por RC_START_REQUEST).
             resp="$(curl -s -m 10 -X POST "${url}/register" \
               -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
               -d "$(jq -nc --arg s "$sid" --arg o "$USER" --arg c "$PWD" --arg h "$HOSTNAME" \
                     --arg conv "${2:-}" --arg th "${HF_REPL_SESSION:-}" \
                     --arg ag "${HF_RC_AGENT_ID:-}" --arg rq "${HF_RC_REQUEST_ID:-}" \
                     --argjson new "$([ "${3:-}" = "new" ] && echo true || echo false)" \
                     --argjson perms "$(_hf_rc_permissions_arg)" \
                     '{session_id:$s, operator:$o, cwd:$c, host:$h}
                      + (if $perms != null then {permissions:$perms} else {} end)
                      + (if $conv != "" then {conversation_id:$conv} else {} end)
                      + (if $th != "" then {thread_id:$th} else {} end)
                      + (if $ag != "" then {agent_id:$ag} else {} end)
                      + (if $rq != "" then {request_id:$rq} else {} end)
                      + (if $new then {new_conversation:true} else {} end)')" 2>/dev/null)"
             HF_RC_AGENT_NAME="$(printf '%s' "$resp" | jq -r '.agent_name // empty' 2>/dev/null)"
             HF_RC_AGENT_ERR="$(printf '%s' "$resp" | jq -r '.agent_error // empty' 2>/dev/null)"
             HF_RC_CONVERSATION_ID="$(printf '%s' "$resp" | jq -r '.conversation_id // empty' 2>/dev/null)"
             HF_RC_CONVERSATION_TITLE="$(printf '%s' "$resp" | jq -r '.conversation_title // empty' 2>/dev/null)"
             HF_RC_CONVERSATION_MSGS="$(printf '%s' "$resp" | jq -r '.conversation_messages // 0' 2>/dev/null)"
             # ¿El relay ACEPTÓ el registro? (auth inválida → success:false /
             # sin session_id). Sin esto la conexión fallaba en silencio.
             HF_RC_REGISTERED="$(printf '%s' "$resp" | jq -r 'if (.session_id // empty) != "" then "1" else "" end' 2>/dev/null)"
             HF_RC_REGISTER_ERR="$(printf '%s' "$resp" | jq -r '.message // .error // empty' 2>/dev/null)"
             [ -z "$resp" ] && HF_RC_REGISTER_ERR="$(hf_t "no response from the relay" "el relay no respondió")" ;;
  esac
}

# Desktop/CLI → nube: cierra la espera de un RC_START_REQUEST que no pudo
# arrancar (token inválido, backend caído…) para que el cliente deje de esperar.
_hf_relay_start_ack() {
  local rid="$1" ok="${2:-false}" err="${3:-}" url
  [ -z "$rid" ] && return 0
  case "$(hf_remote_relay)" in
    http:*) url="$(hf_remote_relay)"; url="${url#http:}"
            curl -s -m 8 -X POST "${url}/start-ack" -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
              -d "$(jq -nc --arg r "$rid" --arg e "$err" --argjson ok "$([ "$ok" = "true" ] && echo true || echo false)" \
                    '{requestId:$r, ok:$ok} + (if $e != "" then {error:$e} else {} end)')" >/dev/null 2>&1 ;;
  esac
}

# /remote control --agent <nombre|id>: resuelve el agente con GET /api/agents
# (por id o por nombre sin distinguir mayúsculas) y deja HF_RC_AGENT_ID/_NAME.
_hf_rc_resolve_agent() {
  local ref="$1" url api resp hit
  [ -z "$ref" ] && return 1
  case "$(hf_remote_relay)" in http:*) url="$(hf_remote_relay)"; url="${url#http:}" ;; *) return 1 ;; esac
  api="${url%/rc}/agents"
  resp="$(curl -s -m 15 "$api" -H "Authorization: Bearer $(hf_auth_token)" 2>/dev/null)"
  hit="$(printf '%s' "$resp" | jq -r --arg ref "$ref" '
    (.data // []) | map(select((._id == $ref) or (((.name // "") | ascii_downcase) == ($ref | ascii_downcase))))
    | .[0] // empty | [._id, (.name // "")] | @tsv' 2>/dev/null)"
  [ -z "$hit" ] && return 1
  HF_RC_AGENT_ID="${hit%%$'\t'*}"; HF_RC_AGENT_NAME="${hit#*$'\t'}"
  export HF_RC_AGENT_ID HF_RC_AGENT_NAME
  return 0
}

# ── Rechazo de credenciales ───────────────────────────────────
# El relay puede rechazar a esta terminal de forma permanente: API key revocada o
# caducada (401), o fuera de sus permisos / de la lista de IPs de la organización
# (403). Antes el espejo ignoraba ese rechazo y seguía preguntando cada 2 s para
# siempre: una key revocada generaba ~30 errores por minuto en el backend.
# Ahora cada llamada anota su código HTTP y el daemon se detiene solo tras
# HF_RC_AUTH_FAIL_MAX rechazos seguidos, pidiendo iniciar sesión de nuevo.

# Separa "cuerpo\n<código>" (curl -w '\n%{http_code}'). Sin un código al final
# deja el cuerpo intacto. Deja el resultado en _HF_RC_BODY / _HF_RC_CODE.
_hf_rc_split_status() {
  local raw="$1" last="${1##*$'\n'}"
  if [[ "$last" =~ ^[0-9][0-9][0-9]$ ]] && [ "$last" != "$raw" ]; then
    _HF_RC_CODE="$last"; _HF_RC_BODY="${raw%$'\n'*}"
  elif [[ "$raw" =~ ^[0-9][0-9][0-9]$ ]]; then
    _HF_RC_CODE="$raw"; _HF_RC_BODY=""
  else
    _HF_RC_CODE=""; _HF_RC_BODY="$raw"
  fi
}

# El sondeo corre en un subshell ($(...)): el código viaja por archivo.
_hf_rc_note_status() {
  local d; d="$(_hf_rc_state_dir)"
  [ -d "$d" ] || return 0
  printf '%s' "$1" > "$d/last_status" 2>/dev/null || true
}
_hf_rc_last_status() { cat "$(_hf_rc_state_dir)/last_status" 2>/dev/null; }

# 401/403 = el backend no acepta estas credenciales. Reintentar no lo arregla.
_hf_rc_is_auth_rejection() { [ "$1" = "401" ] || [ "$1" = "403" ]; }

# Detiene el espejo de esta terminal y explica cómo volver a conectarla.
_hf_rc_auth_stop() {
  local sid="$1" code="$2" d
  d="$(_hf_rc_state_dir)"
  printf '%s' "auth_rejected:$code" > "$d/stopped" 2>/dev/null || true
  rm -f "$d/daemon.pid" 2>/dev/null
  echo "[rc $(date '+%F %T')] $(hf_t "stopped: the backend rejected this terminal's credentials (HTTP $code)" "detenido: el backend rechazó las credenciales de esta terminal (HTTP $code)")"
  {
    printf '\n  \033[31m✗\033[0m %s\n' "$(hf_t "Remote Control stopped: the backend rejected this terminal's credentials (HTTP $code)." "Remote Control se detuvo: el backend rechazó las credenciales de esta terminal (HTTP $code).")"
    printf '  \033[2m%s\033[0m\n\n%s' "$(hf_t "Your API key was revoked or expired. Run /login and then /remote control to reconnect." "Tu API key fue revocada o caducó. Ejecuta /login y después /remote control para volver a conectar.")" "$(hf_prompt_label 2>/dev/null)"
  } > /dev/tty 2>/dev/null || true
  hf_metric rc_auth_stop "" session="$sid" code="$code" 2>/dev/null || true
}

# Un espejo que vive días (un servicio: launchd, systemd) corre el código que
# cargó al arrancar. Con HF_RC_RESTART_ON_UPDATE=1, cuando está libre comprueba
# cada HF_RC_UPDATE_CHECK_SECS (30 min) si hay versión nueva y, si la hay, se
# detiene: quien lo supervisa lo vuelve a levantar y `hiveflow remote control`
# se actualiza al arrancar. Solo con esa variable: en una terminal con persona,
# el espejo no se apaga solo. Devuelve 0 si toca reiniciar.
_HF_RC_UPDATE_LAST=0
_hf_rc_update_due() {
  [ "${HF_RC_RESTART_ON_UPDATE:-0}" = "1" ] || return 1
  declare -f hf_update_refresh >/dev/null 2>&1 || return 1
  local now; now="$(date +%s)"
  [ "$_HF_RC_UPDATE_LAST" -eq 0 ] && { _HF_RC_UPDATE_LAST="$now"; return 1; }   # recién arrancado: ya se actualizó
  [ $((now - _HF_RC_UPDATE_LAST)) -lt "${HF_RC_UPDATE_CHECK_SECS:-1800}" ] && return 1
  _HF_RC_UPDATE_LAST="$now"
  hf_auto_update_enabled && hf_update_refresh && hf_update_available >/dev/null
}

_hf_rc_update_stop() {
  local d; d="$(_hf_rc_state_dir)"
  printf '%s' "update" > "$d/stopped" 2>/dev/null || true
  rm -f "$d/daemon.pid" 2>/dev/null
  echo "[rc $(date '+%F %T')] $(hf_t "stopped to load a new version of the CLI" "detenido para cargar una versión nueva del CLI")"
}

# ── Carpetas que macOS protege (TCC: Escritorio, Documentos, Descargas) ──
# Sin permiso, `ls ~/Desktop` se queda esperando un aviso de macOS que nadie
# puede aceptar desde el teléfono: la web solo veía "pensando" hasta el tope.
# Se prueba al conectar (y se reporta en register/latido para que la web avise),
# y durante una tarea un vigilante corta el comando atorado y explica qué hacer.
# HF_RC_TCC_FORCE=1 / HF_RC_TCC_HOME: solo para pruebas fuera de macOS.
HF_RC_TCC_FOLDERS="desktop documents downloads"
_hf_rc_tcc_enabled() { [ "${HF_RC_TCC_FORCE:-}" = "1" ] || [ "$(uname -s 2>/dev/null)" = "Darwin" ]; }
_hf_rc_tcc_dir() {
  local h="${HF_RC_TCC_HOME:-$HOME}"
  case "$1" in desktop) echo "$h/Desktop" ;; documents) echo "$h/Documents" ;; downloads) echo "$h/Downloads" ;; esac
}
_hf_rc_tcc_label() {
  case "$1" in
    desktop)   hf_t "Desktop" "Escritorio" ;;
    documents) hf_t "Documents" "Documentos" ;;
    downloads) hf_t "Downloads" "Descargas" ;;
  esac
}

# ok | blocked (se queda esperando el aviso) | denied (Operation not permitted)
_hf_rc_probe_folder() {
  local dir="$1" secs="${HF_RC_TCC_PROBE_SECS:-3}" f pid i=0 rc
  [ -d "$dir" ] || { echo ok; return 0; }
  f="$(mktemp)"
  ( ls "$dir" >/dev/null 2>&1; echo $? > "$f" ) &
  pid=$!
  while kill -0 "$pid" 2>/dev/null && [ "$i" -lt $((secs * 10)) ]; do sleep 0.1; i=$((i + 1)); done
  if kill -0 "$pid" 2>/dev/null; then
    pkill -P "$pid" 2>/dev/null; kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null   # sin esto bash pinta "Terminated" en la terminal
    rm -f "$f"; echo blocked; return 0
  fi
  wait "$pid" 2>/dev/null
  rc="$(cat "$f" 2>/dev/null)"; rm -f "$f"
  [ "$rc" = "0" ] && echo ok || echo denied
}

# Prueba las tres en paralelo (tope ~3 s en total) y deja el JSON en el estado
# de la sesión: {"desktop":"ok","documents":"blocked",...}. Fuera de macOS, nada.
_hf_rc_probe_permissions() {
  _hf_rc_tcc_enabled || return 0
  local sdir tmp k; sdir="$(_hf_rc_state_dir)"; mkdir -p "$sdir"; tmp="$(mktemp -d)"
  for k in $HF_RC_TCC_FOLDERS; do
    ( _hf_rc_probe_folder "$(_hf_rc_tcc_dir "$k")" > "$tmp/$k" ) &
  done
  wait
  jq -nc --arg d "$(cat "$tmp/desktop")" --arg c "$(cat "$tmp/documents")" --arg w "$(cat "$tmp/downloads")" \
    '{desktop:$d, documents:$c, downloads:$w}' > "$sdir/permissions.json" 2>/dev/null
  rm -rf "$tmp"
}
_hf_rc_permissions_json() { cat "$(_hf_rc_state_dir)/permissions.json" 2>/dev/null; }
# Para jq --argjson: el JSON válido o null (CLI fuera de macOS / sin probar)
_hf_rc_permissions_arg() { local j; j="$(_hf_rc_permissions_json)"; printf '%s' "$j" | jq -e 'type == "object"' >/dev/null 2>&1 && printf '%s' "$j" || echo null; }
# Claves sin acceso, separadas por espacio ("desktop documents")
_hf_rc_permissions_missing() {
  _hf_rc_permissions_json | jq -r 'to_entries | map(select(.value != "ok") | .key) | join(" ")' 2>/dev/null
}
# Marca una carpeta sin acceso (lo detectó el vigilante a media tarea)
_hf_rc_permissions_mark() {
  local k="$1" f; f="$(_hf_rc_state_dir)/permissions.json"
  [ -f "$f" ] || echo '{}' > "$f"
  jq -c --arg k "$k" '.[$k]="blocked"' "$f" > "$f.tmp" 2>/dev/null && mv "$f.tmp" "$f"
}

# A quién darle el permiso: la terminal desde la que corre, o /bin/bash si lo
# arranca launchd (servicio sin terminal).
_hf_rc_tcc_app() {
  case "${TERM_PROGRAM:-}" in
    Apple_Terminal) echo "Terminal" ;;
    iTerm.app)      echo "iTerm" ;;
    vscode)         echo "Visual Studio Code" ;;
    "")             echo "/bin/bash" ;;
    *)              echo "$TERM_PROGRAM" ;;
  esac
}

# "Escritorio, Documentos" a partir de "desktop documents"
_hf_rc_tcc_labels() {
  local k out=""
  for k in $1; do out="${out:+$out, }$(_hf_rc_tcc_label "$k")"; done
  printf '%s' "$out"
}

# Texto para quien lee en la web/app (y para el agente que delegó la tarea)
_hf_rc_tcc_hint() {
  local labels host app; labels="$(_hf_rc_tcc_labels "$1")"; host="${HOSTNAME%%.*}"; app="$(_hf_rc_tcc_app)"
  hf_t "⚠️ macOS blocked access to $labels on $host: the command was waiting for a permission prompt that can't be accepted remotely. To allow it, on that Mac: System Settings → Privacy & Security → Full Disk Access, add $app, and restart the Remote Control." \
       "⚠️ macOS bloqueó el acceso a $labels en $host: el comando se quedó esperando un permiso que no se puede aceptar a distancia. Para darlo, en esa Mac: Configuración del Sistema → Privacidad y seguridad → Acceso total al disco, agrega $app y reinicia el Remote Control."
}

# Carpetas sin acceso que la tarea menciona (en lo que pidieron o en la respuesta).
# Cubre el caso en que macOS niega de inmediato ("Operation not permitted"): no
# hay comando colgado que cortar, pero quien lee igual debe saber qué permiso dar.
_hf_rc_tcc_mentioned() {
  local text missing k re hit=""
  text="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
  missing="$(_hf_rc_permissions_missing)"
  for k in $missing; do
    case "$k" in
      desktop)   re='desktop|escritorio' ;;
      documents) re='documents|documentos' ;;
      downloads) re='downloads|descargas' ;;
      *) continue ;;
    esac
    printf '%s' "$text" | grep -Eq "$re" && hit="${hit:+$hit }$k"
  done
  printf '%s' "$hit"
}

# Aviso en la terminal al conectar (también lo ve quien instala)
_hf_rc_tcc_warn() {
  local missing; missing="$(_hf_rc_permissions_missing)"
  [ -z "$missing" ] && return 0
  hf_warn "$(hf_t "macOS is not letting HiveFlow read: $(_hf_rc_tcc_labels "$missing"). Requests that touch those folders will fail." "macOS no deja que HiveFlow lea: $(_hf_rc_tcc_labels "$missing"). Lo que pidan sobre esas carpetas va a fallar.")"
  hf_dim "$(hf_t "Allow it: System Settings → Privacy & Security → Full Disk Access → add $(_hf_rc_tcc_app)" "Para darlo: Configuración del Sistema → Privacidad y seguridad → Acceso total al disco → agrega $(_hf_rc_tcc_app)")"
  hf_dim "$(hf_t "open it: open \"x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles\"" "ábrelo: open \"x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles\"")"
}

# Procesos descendientes de $1: "pid<TAB>segundos<TAB>tiene_hijos<TAB>comando"
_hf_rc_descendants() {
  ps -A -o pid=,ppid=,etime=,command= 2>/dev/null | awk -v root="$1" '
    function secs(t,   d, n, a, s) {
      d = 0; if (index(t, "-")) { split(t, a, "-"); d = a[1]; t = a[2] }
      n = split(t, a, ":"); s = 0
      if (n == 3) s = a[1]*3600 + a[2]*60 + a[3]; else if (n == 2) s = a[1]*60 + a[2]; else s = a[1]
      return d*86400 + s
    }
    { pid=$1; pp=$2; et=$3; $1=$2=$3=""; sub(/^ +/, ""); parent[pid]=pp; cmd[pid]=$0; el[pid]=secs(et); kids[pp]++ }
    END {
      for (p in parent) {
        q = parent[p]; hops = 0
        while (q != "" && q != root && q > 1 && hops < 50) { q = parent[q]; hops++ }
        if (q == root) printf "%s\t%d\t%d\t%s\n", p, el[p], (kids[p] > 0), cmd[p]
      }
    }'
}

# Vigilante de una tarea: un comando hoja (no el agente ni un shell) que lleva
# más de HF_RC_TCC_WAIT s tocando una carpeta protegida, y esa carpeta en efecto
# no responde → se corta y se anota. Imprime las claves cortadas (o nada).
_hf_rc_tcc_watch() {
  _hf_rc_tcc_enabled || return 0
  local root="$1" wait="${HF_RC_TCC_WAIT:-15}" line pid el kids cmd base k dir hit=""
  while IFS=$'\t' read -r pid el kids cmd; do
    [ -n "$pid" ] || continue
    [ "$el" -ge "$wait" ] && [ "$kids" = "0" ] || continue
    base="${cmd%% *}"; base="${base##*/}"
    case "$base" in claude|node|bash|zsh|sh|hiveflow|python*|ruby|perl) continue ;; esac
    for k in $HF_RC_TCC_FOLDERS; do
      dir="$(_hf_rc_tcc_dir "$k")"
      case "$cmd" in *"$dir"*|*"~/${dir##*/}"*) ;; *) continue ;; esac
      [ "$(_hf_rc_probe_folder "$dir")" = "ok" ] && continue
      kill "$pid" 2>/dev/null
      _hf_rc_permissions_mark "$k"
      case " $hit " in *" $k "*) ;; *) hit="${hit:+$hit }$k" ;; esac
    done
  done <<EOF_DESC
$(_hf_rc_descendants "$root")
EOF_DESC
  printf '%s' "$hit"
}

# Latido: renueva last_seen. La web marca "desconectada" si no hay latido reciente.
_hf_relay_heartbeat() {
  local sid="$1"
  case "$(hf_remote_relay)" in
    local:*) local dir f tmp; dir="$(_hf_relay_local_dir)"; f="$dir/sessions/$sid.json"
             [ -f "$f" ] || return 0; tmp="$(mktemp)"
             jq --argjson t "$(date +%s)" '.last_seen=$t | .status="connected"' "$f" > "$tmp" && mv "$tmp" "$f" ;;
    http:*)  local url r ok; url="$(hf_remote_relay)"; url="${url#http:}"
             r="$(curl -s -m 8 -w '\n%{http_code}' -X POST "${url}/heartbeat" -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
               -d "$(jq -nc --arg s "$sid" --argjson perms "$(_hf_rc_permissions_arg)" \
                     '{session_id:$s} + (if $perms != null then {permissions:$perms} else {} end)')" 2>/dev/null)"
             _hf_rc_split_status "$r"; r="$_HF_RC_BODY"
             [ -n "$_HF_RC_CODE" ] && _hf_rc_note_status "$_HF_RC_CODE"
             # Credenciales rechazadas: re-registrarse no sirve; el daemon decide parar.
             _hf_rc_is_auth_rejection "$_HF_RC_CODE" && return 0
             # OJO jq: 'false // empty' da vacío ('//' trata false como
             # ausente) — hay que leer .ok tal cual
             ok="$(printf '%s' "$r" | jq -r '.ok' 2>/dev/null)"
             # ok:false = el relay ya no conoce esta sesión (redeploy/reinicio
             # del backend purga la memoria): re-registrarse con el MISMO hilo
             # para que la web vuelva a vernos sin duplicar conversación.
             if [ "$ok" = "false" ]; then
               _hf_relay_register "$sid"
               { printf '  \033[2m%s\033[0m\n' "$(hf_t "relay restarted — session re-registered" "el relay se reinició — sesión re-registrada")"; } > /dev/tty 2>/dev/null || true
             fi ;;
  esac
}

# Desconexión limpia (Ctrl+C / cierre del CLI) → marca la sesión desconectada.
_hf_relay_disconnect() {
  local sid="$1"
  case "$(hf_remote_relay)" in
    local:*) local dir f tmp; dir="$(_hf_relay_local_dir)"; f="$dir/sessions/$sid.json"
             [ -f "$f" ] || return 0; tmp="$(mktemp)"
             jq '.status="disconnected"' "$f" > "$tmp" && mv "$tmp" "$f" ;;
    http:*)  local url; url="$(hf_remote_relay)"; url="${url#http:}"
             curl -s -m 8 -X POST "${url}/disconnect" -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
               -d "$(jq -nc --arg s "$sid" '{session_id:$s}')" >/dev/null 2>&1 ;;
  esac
}

# Imprime el siguiente prompt pendiente como
#   msg_id<TAB>origen<TAB>nombre<TAB>texto   (o nada)
# origen = web | agent (un agente de HiveFlow pidiéndole algo a esta computadora)
_hf_relay_poll() {
  local sid="$1"
  case "$(hf_remote_relay)" in
    local:*)
      local dir f; dir="$(_hf_relay_local_dir)"
      f="$(ls -1 "$dir/inbox/" 2>/dev/null | head -1)"
      [ -z "$f" ] && return 0
      local mid="${f%.json}"
      printf '%s\tweb\t\t%s' "$mid" "$(jq -r '.text // empty' "$dir/inbox/$f")"
      rm -f "$dir/inbox/$f" ;;
    http:*)
      local url; url="$(hf_remote_relay)"; url="${url#http:}"
      local r; r="$(curl -s -m 35 -w '\n%{http_code}' "${url}/poll?session=$sid" -H "Authorization: Bearer $(hf_auth_token)" 2>/dev/null)"
      _hf_rc_split_status "$r"; r="$_HF_RC_BODY"
      [ -n "$_HF_RC_CODE" ] && _hf_rc_note_status "$_HF_RC_CODE"
      [ -z "$r" ] || [ "$r" = "{}" ] && return 0
      # Cualquier respuesta que NO sea un mensaje (error de auth, proxy,
      # sesión purgada tras un redeploy…) carece de msg_id/text: sin este
      # guard, jq imprimía el string "null" y el daemon lo EJECUTABA en
      # bucle ("🌐 web ❯ null" infinito quemando llamadas al agente).
      local _mid _text _okind _oname
      _mid="$(printf '%s' "$r" | jq -r '.msg_id // empty' 2>/dev/null)"
      _text="$(printf '%s' "$r" | jq -r '.text // empty' 2>/dev/null)"
      { [ -z "$_mid" ] || [ -z "$_text" ]; } && return 0
      _okind="$(printf '%s' "$r" | jq -r '.origin.kind // "web"' 2>/dev/null)"
      _oname="$(printf '%s' "$r" | jq -r '.origin.name // empty' 2>/dev/null | tr -d '\t\n')"
      [ "$_okind" = "agent" ] || _okind="web"
      printf '%s\t%s\t%s\t%s' "$_mid" "$_okind" "$_oname" "$_text" ;;
  esac
}

# El marcador HF_SEND: /ruta es plomería del puente (dice qué archivo subir):
# nunca viaja al backend en ningún texto, ni con la ruta local adentro.
_hf_rc_strip_send() {
  printf '%s\n' "$1" | grep -v '^[[:space:]]*HF_SEND:'
  return 0
}

_hf_relay_respond() {
  local sid="$1" mid="$2" output="$3" files="${4:-[]}"
  output="$(_hf_rc_strip_send "$output")"
  printf '%s' "$files" | jq -e . >/dev/null 2>&1 || files="[]"
  case "$(hf_remote_relay)" in
    local:*)
      local dir; dir="$(_hf_relay_local_dir)"
      jq -nc --arg m "$mid" --arg o "$output" --argjson f "$files" \
        '{msg_id:$m, output:$o, files:$f, status:"done"}' > "$dir/outbox/$mid.json" ;;
    http:*)
      local url; url="$(hf_remote_relay)"; url="${url#http:}"
      curl -s -m 30 -X POST "${url}/respond" -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
        -d "$(jq -nc --arg s "$sid" --arg m "$mid" --arg o "$output" --argjson f "$files" \
              '{session_id:$s, msg_id:$m, output:$o, files:$f}')" >/dev/null 2>&1 ;;
  esac
}

# El bucle: registra, hace polling y ejecuta cada prompt en ESTA sesión.
hf_remote_control() {
  local relay; relay="$(hf_remote_relay)"
  if [ -z "$relay" ]; then
    hf_err "$(hf_t "No relay available. Log in first (/login) or set one manually:" "Sin relay disponible. Haz login primero (/login) o configura uno a mano:")"
    hf_dim "$(hf_t "Local (desktop/testing):  /remote relay local:~/.config/hiveflow/relay" "Local (desktop/pruebas):  /remote relay local:~/.config/hiveflow/relay")"
    hf_dim "$(hf_t "Web:  /remote relay http:https://api.hiveflow.ai/api/rc" "Web:  /remote relay http:https://api.hiveflow.ai/api/rc")"
    return 1
  fi
  local sid; sid="$(hf_remote_session "$PWD")"
  HF_RC_SID="$sid"; export HF_RC_SID
  local sdir pidfile
  sdir="$(_hf_rc_state_dir)"; pidfile="$sdir/daemon.pid"
  # ¿Ya conectada ESTA terminal? No registrar de nuevo: solo avisar.
  if [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile" 2>/dev/null)" 2>/dev/null; then
    local conv; conv="$(cat "$sdir/conversation" 2>/dev/null)"
    hf_ok "$(hf_t "This terminal is already connected — thread ${HF_C_BOLD}🧵 ${HF_REPL_SESSION##*-}${HF_C_RESET}" "Esta terminal ya está conectada — hilo ${HF_C_BOLD}🧵 ${HF_REPL_SESSION##*-}${HF_C_RESET}")"
    [ -n "$conv" ] && hf_dim "$(hf_t "conversation: $conv — follow it in Genius" "conversación: $conv — síguela en Genius")"
    hf_dim "$(hf_t "/new starts a new conversation (also in the web) · /remote stop disconnects" "/new abre otra conversación (también en la web) · /remote stop desconecta")"
    return 0
  fi
  mkdir -p "$sdir"
  # macOS: ¿puede este proceso leer Escritorio/Documentos/Descargas? Viaja en el registro.
  _hf_rc_probe_permissions
  # Conectar = subir la conversación ACTUAL del REPL: asegúrala primero
  # para que la nube se ate a este hilo (1:1) y no a la terminal.
  declare -f hf_repl_session_ensure >/dev/null 2>&1 && hf_repl_session_ensure >/dev/null 2>&1
  # Args: [<conversation_id>|new] [--agent <nombre|id>]
  #   --agent: esta computadora queda vinculada a ese agente (sin pasar por la UI)
  local conv_arg="" agent_ref=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --agent)   shift; agent_ref="${1:-}" ;;
      --agent=*) agent_ref="${1#--agent=}" ;;
      *)         [ -z "$conv_arg" ] && conv_arg="$1" ;;
    esac
    [ $# -gt 0 ] && shift
  done
  # Servicio (launchd/systemd con HF_RC_RESTART_ON_UPDATE=1 y semilla fija): al
  # reiniciarse —versión nueva del CLI, reboot— retoma SU conversación. Sin esto
  # cada arranque abría una vacía y la del teléfono "desaparecía". En el REPL no
  # aplica: ahí la conversación sigue al hilo (/new abre otra).
  if [ -z "$conv_arg" ] && [ "${HF_RC_RESTART_ON_UPDATE:-0}" = "1" ] && [ -s "$sdir/conversation" ]; then
    conv_arg="$(cat "$sdir/conversation" 2>/dev/null)"
  fi
  if [ -n "$agent_ref" ]; then
    if ! _hf_rc_resolve_agent "$agent_ref"; then
      hf_err "$(hf_t "Agent not found: $agent_ref (check the name in the Agents tab)" "No encontré el agente: $agent_ref (revisa el nombre en la pestaña Agentes)")"
      return 1
    fi
  fi
  HF_RC_CONVERSATION_ID=""; HF_RC_CONVERSATION_TITLE=""; HF_RC_REGISTERED=""; HF_RC_AGENT_NAME="${HF_RC_AGENT_NAME:-}"; HF_RC_AGENT_ERR=""
  if [ "$conv_arg" = "new" ]; then
    _hf_relay_register "$sid" "" "new"
  else
    _hf_relay_register "$sid" "$conv_arg"
  fi
  # Registro rechazado (token inválido para ESTE ambiente, backend caído…):
  # avisar fuerte y no fingir que estamos conectados. Si el desktop nos arrancó
  # para un agente (HF_RC_REQUEST_ID), cerrar su espera con start-ack ok:false.
  case "$relay" in http:*)
    if [ -z "${HF_RC_REGISTERED:-}" ]; then
      [ -n "${HF_RC_REQUEST_ID:-}" ] && _hf_relay_start_ack "$HF_RC_REQUEST_ID" false "${HF_RC_REGISTER_ERR:-register_failed}"
      hf_err "$(hf_t "Could not connect to the relay ($(hf_env_tag 2>/dev/null || echo api)): ${HF_RC_REGISTER_ERR:-unknown error}" "No se pudo conectar al relay ($(hf_env_tag 2>/dev/null || echo api)): ${HF_RC_REGISTER_ERR:-error desconocido}")"
      hf_dim "$(hf_t "Your token may belong to ANOTHER environment. Check the statusline tag and run /login against this one." "Tu token puede ser de OTRO ambiente. Mira la etiqueta de la statusline y haz /login contra este.")"
      return 1
    fi ;;
  esac
  # Espejo EN SEGUNDO PLANO: el prompt local sigue vivo; web y CLI conviven.
  printf '%s' "$sid" > "$sdir/session"
  printf '%s' "${HF_RC_CONVERSATION_ID:-}" > "$sdir/conversation"

  echo ""
  hf_ok "$(hf_t "Remote Control active — thread ${HF_C_BOLD}🧵 ${HF_REPL_SESSION##*-}${HF_C_RESET}" "Remote Control activo — hilo ${HF_C_BOLD}🧵 ${HF_REPL_SESSION##*-}${HF_C_RESET}")"
  # Vinculada a un agente: él puede pedirle tareas a esta computadora
  if [ -n "${HF_RC_AGENT_NAME:-}" ] && [ -z "${HF_RC_AGENT_ERR:-}" ]; then
    hf_ok "$(hf_t "Connected to agent ${HF_C_BOLD}🤖 ${HF_RC_AGENT_NAME}${HF_C_RESET} — it can now delegate tasks to this computer" "Conectada al agente ${HF_C_BOLD}🤖 ${HF_RC_AGENT_NAME}${HF_C_RESET} — ya puede delegarle tareas a esta computadora")"
  elif [ -n "${HF_RC_AGENT_ID:-}" ]; then
    hf_warn "$(hf_t "Could not link this session to the agent (${HF_RC_AGENT_ERR:-unknown})" "No se pudo vincular esta sesión al agente (${HF_RC_AGENT_ERR:-desconocido})")"
  fi
  case "$relay" in
    local:*) hf_dim "$(hf_t "local relay: $(_hf_relay_local_dir) — the desktop and the (local) web can now send it requests" "relay local: $(_hf_relay_local_dir) — el desktop y la web (local) ya pueden pedirle cosas")" ;;
    http:*)
      if [ -n "${HF_RC_CONVERSATION_ID:-}" ]; then
        hf_dim "$(hf_t "conversation: ${HF_RC_CONVERSATION_TITLE:-CLI} (${HF_RC_CONVERSATION_ID})" "conversación: ${HF_RC_CONVERSATION_TITLE:-CLI} (${HF_RC_CONVERSATION_ID})")"
        # Nube vacía + hilo local con historia → subirla para que la web la vea
        if [ "${HF_RC_CONVERSATION_MSGS:-0}" = "0" ] && [ -n "${HF_REPL_SESSION:-}" ]; then
          hf_dim "$(hf_t "syncing this terminal's conversation history to the web…" "sincronizando el historial de esta terminal a la web…")"
          ( _hf_rc_backfill "$sid" ) >/dev/null 2>&1 &
        fi
        hf_dim "$(hf_t "follow it in Genius, or resume later: /remote control ${HF_RC_CONVERSATION_ID} · new thread: /remote control new" "síguela en Genius, o retómala luego: /remote control ${HF_RC_CONVERSATION_ID} · hilo nuevo: /remote control new")"
      else
        hf_dim "$(hf_t "open it in the web/app; you'll see this session mirrored and can ask it anything" "ábrela en la web/app; verás esta sesión reflejada y podrás pedirle cualquier cosa")"
      fi ;;
  esac
  _hf_rc_tcc_warn
  hf_dim "$(hf_t "keep using the CLI normally — web prompts will show up here · /remote stop to stop mirroring" "sigue usando el CLI normal — lo que pidan desde la web aparecerá aquí · /remote stop para detener")"
  echo ""

  hf_metric rc_session_start "" session="$sid"
  ( _hf_rc_daemon "$sid" ) </dev/null >> "$sdir/daemon.log" 2>&1 &
  printf '%s' "$!" > "$pidfile"
  disown 2>/dev/null || true
  return 0
}

# ── Espejo en segundo plano ───────────────────────────────────
# Estado POR SESIÓN (HF_RC_SID la fija el proceso que arranca el espejo):
# cada terminal tiene su propio daemon/pid/log y no pisa a las demás.
_hf_rc_state_dir() { echo "$HF_CONFIG_DIR/rc/${HF_RC_SID:-default}"; }

hf_rc_mirror_active() {
  local p="$(_hf_rc_state_dir)/daemon.pid"
  [ -f "$p" ] && kill -0 "$(cat "$p" 2>/dev/null)" 2>/dev/null
}

# Progreso intermedio de un prompt web en curso (streaming de pasos)
_hf_relay_progress() {
  local mid="$1" chunk="$2" url
  case "$(hf_remote_relay)" in
    http:*)
      url="$(hf_remote_relay)"; url="${url#http:}"
      chunk="$(printf '%s' "$chunk" | sed -e $'s/\x1b\\[[0-9;?]*[a-zA-Z]//g' -e $'s/\r//g')"
      # El marcador HF_SEND: es plomería del puente: tampoco va en el avance en vivo
      # (la respuesta final ya lo quitaba, pero el chat lo veía mientras corría).
      chunk="$(_hf_rc_strip_send "$chunk")"
      [ -z "$chunk" ] && return 0
      curl -s -m 8 -X POST "${url}/progress" \
        -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
        -d "$(jq -nc --arg m "$mid" --arg c "$chunk" '{msg_id:$m, lines: ($c | split("\n"))}')" >/dev/null 2>&1 ;;
  esac
}

# La terminal está trabajando un turno local (busy=1) o terminó (busy=0):
# los visores de la conversación en web/iOS pintan "pensando" con esto.
_hf_rc_activity() {
  local b="$1" sid url
  hf_rc_mirror_active || return 0
  sid="$(cat "$(_hf_rc_state_dir)/session" 2>/dev/null)"
  [ -z "$sid" ] && return 0
  case "$(hf_remote_relay)" in
    http:*)
      url="$(hf_remote_relay)"; url="${url#http:}"
      curl -s -m 6 -X POST "${url}/activity" \
        -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
        -d "$(jq -nc --arg s "$sid" --argjson b "$b" '{session_id:$s, busy:($b==1)}')" >/dev/null 2>&1 ;;
  esac
}

# ─── Adjuntos del espejo ───────────────────────────────────────
# Lo que la terminal ve, la web lo VE. Sin esto el puente solo mueve texto:
# la terminal abre/produce una imagen, un PDF o un video y en Genius aparece
# una descripción, no el archivo. Aquí se sube y viaja con la respuesta.
HF_RC_MEDIA_EXT='png|jpe?g|gif|webp|avif|svg|heic|pdf|mp4|mov|webm|m4v|mp3|wav|csv|xlsx?|docx?|pptx?|zip|json|md|txt|log'
HF_RC_UPLOAD_MAX_BYTES="${HF_RC_UPLOAD_MAX_BYTES:-26214400}"   # 25 MB (tope del backend)
HF_RC_MAX_FILES="${HF_RC_MAX_FILES:-3}"
# Con marcadores HF_SEND el agente eligió los archivos a propósito (p. ej. los
# 10 slides + PDF de un carrusel): el tope sube. Debe caber en el del backend (30).
HF_RC_MAX_FILES_MARKED="${HF_RC_MAX_FILES_MARKED:-30}"

# Resuelve lo que el CLI mencionó a una ruta real: absoluta, ~, o un nombre
# suelto ("INE.png") buscado en los sitios obvios.
_hf_rc_resolve_path() {
  local p="$1" d
  p="${p%[,.;:]}"; p="${p%\)}"; p="${p%\"}"; p="${p%\'}"
  case "$p" in "~"/*) p="$HOME/${p#\~/}" ;; esac
  case "$p" in
    /*) [ -f "$p" ] && { printf '%s' "$p"; return 0; }; return 1 ;;
  esac
  for d in "$PWD" "$HOME/Desktop" "$HOME/Escritorio" "$HOME/Downloads" "$HOME/Documents" "$HOME"; do
    [ -f "$d/$p" ] && { printf '%s' "$d/$p"; return 0; }
  done
  return 1
}

# Sube UN archivo y devuelve su objeto JSON ({name,url,type,size}) o nada.
_hf_rc_upload_one() {
  local f="$1" sid url size resp
  [ -f "$f" ] || return 1
  case "$(hf_remote_relay)" in http:*) url="$(hf_remote_relay)"; url="${url#http:}" ;; *) return 1 ;; esac
  size="$(wc -c < "$f" 2>/dev/null | tr -d ' ')"
  if [ "${size:-0}" -gt "$HF_RC_UPLOAD_MAX_BYTES" ]; then
    hf_warn "$(hf_t "Too big to send ($(( size / 1048576 )) MB): $f" "Muy grande para enviar ($(( size / 1048576 )) MB): $f")" >/dev/tty 2>/dev/null || true
    return 1
  fi
  sid="$(cat "$(_hf_rc_state_dir)/session" 2>/dev/null)"
  resp="$(curl -s -m 180 -X POST "${url}/upload" \
    -H "Authorization: Bearer $(hf_auth_token)" \
    -F "session_id=${sid}" -F "file=@${f}" 2>/dev/null)"
  printf '%s' "$resp" | jq -c 'select(.ok == true) | .file' 2>/dev/null
}

# Segundos desde epoch de la última modificación (BSD/macOS y GNU).
_hf_rc_mtime() {
  stat -c %Y "$1" 2>/dev/null || stat -f %m "$1" 2>/dev/null
}

# Junta los archivos de un turno y los sube. Fuentes, en orden:
#   1. marcador explícito  HF_SEND: /ruta/absoluta   (lo imprime el CLI)
#   2. sin marcadores: rutas o nombres de archivo de medios que aparecen en la
#      salida, PERO solo si el archivo se creó o cambió durante el turno
#      ($2 = epoch de inicio). Lo que solo se mencionó (las .md de las skills,
#      un /skills, un archivo que el CLI leyó) no se sube: nadie lo pidió.
#      Sin $2 solo valen los marcadores.
# Devuelve un array JSON (vacío si no hay nada que mandar).
_hf_rc_collect_files() {
  local out="$1" since="${2:-}" cand resolved n=0 json="[]" item max="$HF_RC_MAX_FILES"
  local seen=" " marked_mode=0 mt
  printf '%s\n' "$out" | grep -q '^[[:space:]]*HF_SEND:' && marked_mode=1
  # Sin marcadores ni inicio de turno no hay forma de saber qué se generó.
  [ "$marked_mode" = 0 ] && [ -z "$since" ] && { printf '[]'; return 0; }
  [ "$marked_mode" = 1 ] && max="$HF_RC_MAX_FILES_MARKED"
  while IFS= read -r cand; do
    [ -z "$cand" ] && continue
    [ "$n" -ge "$max" ] && break
    resolved="$(_hf_rc_resolve_path "$cand")" || continue
    case "$seen" in *" $resolved "*) continue ;; esac
    if [ "$marked_mode" = 0 ]; then
      # 1 s de margen: la marca de tiempo es de segundos
      mt="$(_hf_rc_mtime "$resolved")"
      if [ -z "$mt" ] || [ "$mt" -lt $((since - 1)) ]; then continue; fi
    fi
    seen="$seen$resolved "
    item="$(_hf_rc_upload_one "$resolved")" || continue
    [ -z "$item" ] && continue
    json="$(printf '%s' "$json" | jq -c --argjson f "$item" '. + [$f]' 2>/dev/null || printf '%s' "$json")"
    n=$((n + 1))
  done < <(
    # 1. marcador explícito: la línea entera es la ruta (admite espacios).
    #    Si hay marcadores, mandan solo ellos: la salida también trae el eco
    #    del prompt (rutas de skills, etc.) y no debe colarse como adjunto.
    local marked
    marked="$(printf '%s\n' "$out" | sed -n 's/^[[:space:]]*HF_SEND:[[:space:]]*//p')"
    if [ -n "$marked" ]; then
      printf '%s\n' "$marked"
    else
      # 2. rutas entrecomilladas (así viajan los nombres con espacios)
      printf '%s\n' "$out" | grep -oE "[\"'\`][^\"'\`]+\.($HF_RC_MEDIA_EXT)[\"'\`]" 2>/dev/null | sed -e 's/^.//' -e 's/.$//'
      # 3. rutas o nombres sueltos SIN espacios
      printf '%s\n' "$out" | grep -oE "[~/]?[A-Za-z0-9._/-]+\.($HF_RC_MEDIA_EXT)" 2>/dev/null
    fi
  )
  printf '%s' "$json"
}

# Con el espejo activo, el CLI que atiende a la web necesita saber que PUEDE
# mandar archivos: se le pide que imprima el marcador en vez de describirlos.
# $1 = origen (web|agent), $2 = nombre del agente: cuando quien pregunta es un
# agente autónomo, la instrucción pide resultados y archivos, no conversación.
# Solo las INSTRUCCIONES (skills + nota): la tarea de la persona va aparte.
_hf_rc_instructions() {
  # Las skills de esta máquina viajan en el prompt: el router puede mandar la
  # tarea a cualquier motor (claude, nativo…) y todos deben poder seguirlas.
  local skills_block
  skills_block="$(hf_skills_prompt_block 2>/dev/null)"
  [ -n "$skills_block" ] && printf '%s\n\n' "$skills_block"
  if [ "${1:-web}" = "agent" ]; then
    local who="${2:-agent}"
    printf '%s' "$(hf_t \
"[Hiveflow Remote Control] You are answering the HiveFlow agent \"$who\", an autonomous agent — NOT a person. It delegated this task to this computer and will read your output as a tool result. Do the task, then return RESULTS: what you did, findings, paths, errors — concise and factual, no greetings or questions. If a file is part of the result (image, video, PDF, document, report), print at the end one line per file, exactly: HF_SEND: /absolute/path. The bridge uploads it and hands it to the agent. Never claim a file was delivered without that line." \
"[Hiveflow Remote Control] Le respondes al agente de HiveFlow \"$who\", un agente autónomo — NO una persona. Te delegó esta tarea y leerá tu salida como el resultado de una herramienta. Haz la tarea y devuelve RESULTADOS: qué hiciste, hallazgos, rutas, errores — conciso y factual, sin saludos ni preguntas. Si un archivo forma parte del resultado (imagen, video, PDF, documento, reporte), imprime al final una línea por archivo, exactamente así: HF_SEND: /ruta/absoluta. El puente lo sube y se lo entrega al agente. Nunca digas que entregaste un archivo sin esa línea.")"
    return 0
  fi
  printf '%s' "$(hf_t \
"[Hiveflow Remote Control] You are answering someone who is NOT at this terminal: they read you in a web chat and cannot see this screen. If the answer involves a file (image, video, PDF, document) — because they asked to see it, or you produced it — print at the end one line per file, exactly: HF_SEND: /absolute/path. The bridge uploads it and shows it in the chat. Never claim a file was shown without that line." \
"[Hiveflow Remote Control] Le respondes a alguien que NO está en esta terminal: te lee en un chat web y no ve esta pantalla. Si la respuesta involucra un archivo (imagen, video, PDF, documento) — porque pidió verlo, o porque lo generaste — imprime al final una línea por archivo, exactamente así: HF_SEND: /ruta/absoluta. El puente lo sube y lo muestra en el chat. Nunca digas que mostraste un archivo sin esa línea.")"
}

# Tarea + instrucciones en un solo texto (lo que acaba recibiendo el motor).
_hf_rc_prompt_with_files() {
  printf '%s\n\n%s' "$1" "$(_hf_rc_instructions "${2:-web}" "${3:-agent}")"
}

# /send <ruta> — mandar un archivo a la conversación de Genius a mano.
hf_rc_send() {
  local arg="$1" f item
  if [ -z "$arg" ]; then
    hf_err "$(hf_t "Usage: /send <path>  (image, video, PDF, document)" "Uso: /send <ruta>  (imagen, video, PDF, documento)")"; return 1
  fi
  if ! hf_rc_mirror_active 2>/dev/null; then
    hf_err "$(hf_t "Remote Control is not mirroring. Connect it with /remote control" "Remote Control no está reflejando. Conéctalo con /remote control")"; return 1
  fi
  f="$(_hf_rc_resolve_path "$arg")" || { hf_err "$(hf_t "File not found: $arg" "Archivo no encontrado: $arg")"; return 1; }
  hf_info "$(hf_t "Sending $(basename "$f") ..." "Enviando $(basename "$f") ...")"
  item="$(_hf_rc_upload_one "$f")"
  [ -z "$item" ] && { hf_err "$(hf_t "Could not upload the file" "No se pudo subir el archivo")"; return 1; }
  _hf_rc_append assistant "$(basename "$f")" "[$item]"
  hf_ok "$(hf_t "Sent — it now shows in the Genius conversation" "Enviado — ya se ve en la conversación de Genius")"
}

# Añade un mensaje a la conversación de Genius del espejo (best-effort).
# Si la web la borró, el backend la recrea vacía y responde recreated=true:
# resubimos TODO el historial local — la terminal es la fuente de verdad.
_hf_rc_append() {
  local role="$1" content="$2" files="${3:-[]}" sid url resp
  hf_rc_mirror_active || return 0
  printf '%s' "$files" | jq -e . >/dev/null 2>&1 || files="[]"
  # Turno que pidió la web (lo corre el daemon): la respuesta ya la guarda
  # /respond; un append de texto aquí la duplicaría en el chat. Solo pasan
  # los adjuntos explícitos (/send desde la web).
  if [ -n "${HF_RUN_FROM_RC:-}" ] && [ "$files" = "[]" ]; then
    return 0
  fi
  content="$(_hf_rc_strip_send "$content")"
  [ -z "$content" ] && [ "$files" = "[]" ] && return 0
  sid="$(cat "$(_hf_rc_state_dir)/session" 2>/dev/null)"
  [ -z "$sid" ] && return 0
  case "$(hf_remote_relay)" in
    http:*)
      url="$(hf_remote_relay)"; url="${url#http:}"
      content="$(printf '%s' "$content" | sed -e $'s/\x1b\\[[0-9;?]*[a-zA-Z]//g' -e $'s/\r//g')"
      resp="$(curl -s -m 30 -X POST "${url}/append" \
        -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
        -d "$(jq -nc --arg s "$sid" --arg r "$role" --arg c "$content" --argjson f "$files" \
              '{session_id:$s, role:$r, content:$c, files:$f}')" 2>/dev/null)"
      if [ "$(printf '%s' "$resp" | jq -r '.recreated // false' 2>/dev/null)" = "true" ]; then
        # Primero la historia completa, luego el mensaje que disparó el
        # renacer (el backend no lo añadió para preservar el orden).
        _hf_rc_backfill "$sid"
        curl -s -m 30 -X POST "${url}/append" \
          -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
          -d "$(jq -nc --arg s "$sid" --arg r "$role" --arg c "$content" --argjson f "$files" \
                '{session_id:$s, role:$r, content:$c, files:$f}')" >/dev/null 2>&1
      fi ;;
  esac
}

# Al conectar el espejo, vuelca el historial LOCAL del hilo del REPL a la
# conversación de Genius, para que la web muestre toda la conversación y no
# solo lo posterior a la conexión. Solo se llama con la conversación vacía.
_hf_rc_backfill() {
  local sid="$1" url msgs
  [ -n "${HF_REPL_SESSION:-}" ] || return 0
  declare -f sessions_load >/dev/null 2>&1 || return 0
  msgs="$(sessions_load "$HF_REPL_SESSION" 2>/dev/null)"
  [ -z "$msgs" ] || [ "$msgs" = "[]" ] && return 0
  url="$(hf_remote_relay)"; case "$url" in http:*) url="${url#http:}" ;; *) return 0 ;; esac
  printf '%s' "$msgs" | jq -c '
    .[] | select(.role=="user" or .role=="assistant")
    | .content = (if (.content|type)=="string" then .content
        else ([.content[]? | select(.type=="text") | .text] | join("\n")) end)
    | .content = ((.content // "") | split("\n") | map(select(test("^\\s*HF_SEND:") | not)) | join("\n"))
    | select(.content != null and .content != "")
    | {role, content}' 2>/dev/null | while IFS= read -r m; do
      curl -s -m 10 -X POST "${url}/append" \
        -H "Authorization: Bearer $(hf_auth_token)" -H "Content-Type: application/json" \
        -d "$(printf '%s' "$m" | jq -c --arg s "$sid" '{session_id:$s} + .')" >/dev/null 2>&1
    done
}

# /new o /resume con el espejo activo: re-adjunta la nube al hilo local
# ACTUAL (HF_REPL_SESSION). El backend busca la conversación 1:1 de ese
# hilo — la crea si no existe — y appends/responds posteriores caen ahí.
# Si la conversación está vacía y el hilo tiene historia, se sube.
hf_rc_attach_thread() {
  local sdir sid
  hf_rc_mirror_active 2>/dev/null || return 0
  sdir="$(_hf_rc_state_dir)"
  sid="$(cat "$sdir/session" 2>/dev/null)"
  [ -z "$sid" ] && return 0
  HF_RC_CONVERSATION_ID=""; HF_RC_CONVERSATION_TITLE=""; HF_RC_CONVERSATION_MSGS=""
  _hf_relay_register "$sid"
  if [ -n "${HF_RC_CONVERSATION_ID:-}" ]; then
    printf '%s' "$HF_RC_CONVERSATION_ID" > "$sdir/conversation"
    hf_dim "$(hf_t "cloud: Genius conversation ${HF_RC_CONVERSATION_TITLE:-CLI} (${HF_RC_CONVERSATION_ID})" "nube: conversación de Genius ${HF_RC_CONVERSATION_TITLE:-CLI} (${HF_RC_CONVERSATION_ID})")"
    if [ "${HF_RC_CONVERSATION_MSGS:-0}" = "0" ] && [ -n "${HF_REPL_SESSION:-}" ]; then
      ( _hf_rc_backfill "$sid" ) >/dev/null 2>&1 &
    fi
  fi
}

hf_rc_stop() {
  local sdir p sid
  sdir="$(_hf_rc_state_dir)"; p="$sdir/daemon.pid"
  if [ -f "$p" ]; then
    kill "$(cat "$p" 2>/dev/null)" 2>/dev/null
    sid="$(cat "$sdir/session" 2>/dev/null)"
    [ -n "$sid" ] && { _hf_relay_disconnect "$sid"; hf_metric rc_session_end "" session="$sid"; }
    rm -f "$p"
    unset HF_RC_SID
    hf_ok "$(hf_t "Mirroring stopped — the web now sees this terminal as disconnected." "Espejo detenido — la web ya ve esta terminal como desconectada.")"
  else
    hf_dim "$(hf_t "Remote Control is not mirroring." "Remote Control no está reflejando.")"
  fi
}

# El bucle del daemon: latido + poll + ejecutar + responder. Lo que pide la
# web se muestra también en la terminal del usuario (via /dev/tty).
_hf_rc_daemon() {
  local sid="$1" mid text beats=0 auth_fails=0 net_fails=0 code
  local auth_max="${HF_RC_AUTH_FAIL_MAX:-3}"
  rm -f "$(_hf_rc_state_dir)/stopped" "$(_hf_rc_state_dir)/last_status" 2>/dev/null
  trap '_hf_relay_disconnect "$sid"; exit 0' INT TERM
  while true; do
    beats=$((beats + 1))
    [ $((beats % 5)) -eq 1 ] && _hf_relay_heartbeat "$sid"
    local pending; pending="$(_hf_relay_poll "$sid")"
    # Credenciales rechazadas varias veces seguidas: parar en vez de insistir.
    code="$(_hf_rc_last_status)"
    if _hf_rc_is_auth_rejection "$code"; then
      auth_fails=$((auth_fails + 1))
      if [ "$auth_fails" -ge "$auth_max" ]; then
        _hf_rc_auth_stop "$sid" "$code"
        exit 0
      fi
    else
      auth_fails=0
      # Backend caído o sin red (000, 5xx): esperar cada vez más, hasta 30 s.
      case "$code" in
        000|5[0-9][0-9]) net_fails=$((net_fails + 1)) ;;
        *)               net_fails=0 ;;
      esac
    fi
    if [ -n "$pending" ]; then
      # msg_id<TAB>origen<TAB>nombre<TAB>texto
      local okind oname rest
      mid="${pending%%$'\t'*}"; rest="${pending#*$'\t'}"
      okind="${rest%%$'\t'*}"; rest="${rest#*$'\t'}"
      oname="${rest%%$'\t'*}"; text="${rest#*$'\t'}"
      if [ "$okind" = "agent" ]; then
        { printf '\n  \033[38;5;213m🤖 %s ❯\033[0m %s\n' "${oname:-agent}" "$(hf_linkify "$text")"; } > /dev/tty 2>/dev/null || true
      else
        { printf '\n  \033[38;5;51m🌐 web ❯\033[0m %s\n' "$(hf_linkify "$text")"; } > /dev/tty 2>/dev/null || true
      fi
      # MISMA ejecución que el REPL, pero con salida PROGRESIVA: cada línea
      # nueva se manda a la web (/progress) y se pinta en la terminal en vivo.
      local outf runpid sent total new out turn_start
      outf=$(mktemp)
      turn_start=$(date +%s)
      if [[ "$text" == /* ]]; then
        # HF_RUN_FROM_RC=1 también aquí: la respuesta la manda /respond; sin
        # la marca, un slash que corre el agente (p. ej. /agent) la añadía
        # además por /append y la web la veía dos veces.
        ( HIVEFLOW_NO_SPINNER=1 HF_RUN_FROM_RC=1 hf_handle_slash "$text" ) > "$outf" 2>&1 &
      else
        # El prompt lleva la instrucción del marcador: quien pregunta está en
        # la web y necesita el ARCHIVO, no su descripción.
        # Las instrucciones viajan APARTE (HF_RUN_INSTRUCTIONS): el router, el
        # eco del comando y el historial del hilo solo ven lo que escribió la
        # persona. HF_RUN_FROM_RC=1: lo que es adorno de terminal (router, eco)
        # se pinta en la terminal y no se manda a la web.
        ( HIVEFLOW_NO_SPINNER=1 HF_RUN_FROM_RC=1 HF_RUN_INSTRUCTIONS="$(_hf_rc_instructions "$okind" "$oname")" hf_run_request "$text" ) > "$outf" 2>&1 &
      fi
      runpid=$!
      sent=0
      # Mientras la tarea corre este bucle no hace poll: sin latido propio la
      # web daría la sesión por desconectada a los 30 s (y una tarea larga —
      # armar una página, un video — dura minutos). Un latido cada ~10 s.
      local ticks=0 tcc_hit="" tcc_new k
      while kill -0 "$runpid" 2>/dev/null; do
        ticks=$((ticks + 1))
        [ $((ticks % 10)) -eq 0 ] && _hf_relay_heartbeat "$sid"
        # macOS: ¿un comando atorado esperando el permiso de una carpeta protegida?
        if [ $((ticks % 5)) -eq 0 ]; then
          tcc_new="$(_hf_rc_tcc_watch "$runpid")"
          if [ -n "$tcc_new" ]; then
            for k in $tcc_new; do
              case " $tcc_hit " in *" $k "*) ;; *) tcc_hit="${tcc_hit:+$tcc_hit }$k" ;; esac
            done
            # Aviso inmediato en la web y en la terminal; el latido lleva el permiso faltante
            _hf_relay_progress "$mid" "$(_hf_rc_tcc_hint "$tcc_new")"
            printf '  %s\n' "$(_hf_rc_tcc_hint "$tcc_new")" > /dev/tty 2>/dev/null || true
            _hf_relay_heartbeat "$sid"
          fi
        fi
        total=$(wc -l < "$outf" 2>/dev/null | tr -d ' ')
        if [ "${total:-0}" -gt "$sent" ]; then
          new="$(sed -n "$((sent + 1)),${total}p" "$outf")"
          printf '%s\n' "$new" > /dev/tty 2>/dev/null || true
          _hf_relay_progress "$mid" "$new"
          sent=$total
        fi
        sleep 1
      done
      wait "$runpid" 2>/dev/null
      total=$(wc -l < "$outf" 2>/dev/null | tr -d ' ')
      if [ "${total:-0}" -gt "$sent" ]; then
        new="$(sed -n "$((sent + 1)),${total}p" "$outf")"
        printf '%s\n' "$new" > /dev/tty 2>/dev/null || true
        _hf_relay_progress "$mid" "$new"
      fi
      # La web guarda texto plano: fuera códigos ANSI y retornos de carro
      out="$(sed -e $'s/\x1b\\[[0-9;?]*[a-zA-Z]//g' -e $'s/\r//g' "$outf")"
      rm -f "$outf"
      # Adjuntos del turno: se suben y viajan con la respuesta; el marcador
      # HF_SEND: es plomería, no se le muestra a quien lee en la web.
      local rc_files
      rc_files="$(_hf_rc_collect_files "$out" "$turn_start")"
      # Sin archivo subido (ruta inexistente, fallo de subida) también se quita:
      # antes la línea viajaba con la ruta absoluta de esta computadora.
      out="$(_hf_rc_strip_send "$out")"
      # Sin corte, pero la tarea tocaba una carpeta que macOS no deja leer
      [ -z "$tcc_hit" ] && _hf_rc_tcc_enabled && tcc_hit="$(_hf_rc_tcc_mentioned "$text
$out")"
      # El agente pudo seguir tras el corte, pero quien lee debe saber qué permiso dar
      [ -n "$tcc_hit" ] && out="${out:+$out
}
$(_hf_rc_tcc_hint "$tcc_hit")"
      if [ "$rc_files" != "[]" ]; then
        { printf '  \033[38;5;51m📎\033[0m %s\n' "$(hf_t "sent $(printf '%s' "$rc_files" | jq -r 'length') file(s) to the web" "enviado(s) $(printf '%s' "$rc_files" | jq -r 'length') archivo(s) a la web")"; } > /dev/tty 2>/dev/null || true
      fi
      _hf_relay_respond "$sid" "$mid" "$out" "$rc_files"
      # Confirmar y devolver el prompt para que el usuario sepa que puede escribir
      { printf '  \033[32m✓\033[0m %s\n\n%s' "$(hf_t "answered to the web" "respondido a la web")" "$(hf_prompt_label)"; } > /dev/tty 2>/dev/null || true
      hf_metric rc_message "" session="$sid"
    else
      # Libre y con versión nueva (solo servicios): salir para que el supervisor relance.
      if _hf_rc_update_due; then
        _hf_rc_update_stop
        exit 0
      fi
      # ¿Ya dieron el permiso? Se vuelve a probar cada ~5 min mientras falte algo.
      if [ $((beats % ${HF_RC_TCC_REPROBE_BEATS:-150})) -eq 0 ] && [ -n "$(_hf_rc_permissions_missing)" ]; then
        _hf_rc_probe_permissions
      fi
      local wait="${HF_RC_POLL:-2}"
      if [ "$net_fails" -gt 0 ]; then
        wait=$((wait * (net_fails + 1))); [ "$wait" -gt 30 ] && wait=30
      fi
      sleep "$wait"
    fi
  done
}

# Lista de sesiones del operador con su estado (lo que la web pinta en el modal
# y cuenta en el badge). "desconectada" si el último latido pasa de STALE_SECS.
hf_remote_sessions() {
  local stale="${HF_RC_STALE_SECS:-30}"
  case "$(hf_remote_relay)" in
    local:*)
      local dir; dir="$(_hf_relay_local_dir)"
      [ -d "$dir/sessions" ] || { echo "[]"; return; }
      local now; now="$(date +%s)"
      # Recalcula el estado por antigüedad del latido
      for f in "$dir/sessions"/*.json; do
        [ -f "$f" ] || continue
        jq -c --argjson now "$now" --argjson stale "$stale" '
          (.last_seen // 0) as $ls
          | if .status == "disconnected" then .status = "disconnected"
            elif ($now - $ls) > $stale then .status = "disconnected"
            else .status = "connected" end' "$f"
      done | jq -s '.' ;;
    http:*)
      local url; url="$(hf_remote_relay)"; url="${url#http:}"
      curl -s -m 10 "${url}/sessions" -H "Authorization: Bearer $(hf_auth_token)" 2>/dev/null || echo "[]" ;;
    *) echo "[]" ;;
  esac
}

hf_remote_cmd() {
  case "${1:-help}" in
    add)    shift; hf_remote_add "$@" ;;
    sessions) hf_remote_sessions | jq -r --arg c "$(hf_t "connected" "conectada")" --arg d "$(hf_t "disconnected" "desconectada")" \
                '.[] | "  " + (if .status=="connected" then "\u25cf" else "\u25cb" end) + " " + .session_id + "  " + (.host // "?") + ":" + (.cwd // "?") + "  " + (if .status=="connected" then $c else $d end)' ;;
    remove|rm) shift; hf_remote_remove "$@" ;;
    list|ls) hf_remote_list ;;
    relay)  shift
            if [ -z "$1" ]; then hf_dim "$(hf_t "current relay: $(hf_remote_relay || hf_t 'none' 'ninguno')" "relay actual: $(hf_remote_relay || echo 'ninguno')")"
            else
              local tmp; tmp="$(mktemp)"
              jq --arg r "$1" '.remote.relay=$r' "$HF_CONFIG_FILE" > "$tmp" && mv "$tmp" "$HF_CONFIG_FILE"
              hf_ok "Relay: $1"
            fi ;;
    control|serve) shift; hf_remote_control "$@" ;;
    stop)   hf_rc_stop ;;
    run)    shift; hf_remote_run "$@" ;;
    status) hf_remote_status ;;
    logs)   shift; hf_remote_logs "$@" ;;
    *)
      echo ""
      if [ "$HF_LANG" = "es" ]; then
        echo "  🖥️  /remote — reflejar el CLI en web/app y correr tickets en nodos"
        echo ""
        echo -e "  ${HF_C_BOLD}Remote Control${HF_C_RESET} (pedirle cualquier cosa al CLI desde web/app):"
        echo "    /remote relay <local:dir|http:url>  Dónde se refleja la sesión"
        echo "    /remote control                     Reflejar ESTA sesión y escuchar"
        echo "    /remote control --agent <nombre|id> Además, vincularla a un agente (usa esta computadora)"
        echo ""
        echo -e "  ${HF_C_BOLD}Nodos${HF_C_RESET} (correr tickets en otra máquina):"
        echo "    /remote add <nombre> [local|user@host]  Registrar un nodo"
        echo "    /remote list                     Nodos y su estado"
        echo "    /remote run <ticket> [nodo]      Despachar un ticket a un nodo"
        echo "    /remote status · logs <run-id>   Runs en curso y sus logs"
        echo ""
        hf_dim "Remote Control refleja tu sesión (solo saliente, autenticado como tú)."
        
      else
        echo "  🖥️  /remote — mirror the CLI in web/app and run tickets on nodes"
        echo ""
        echo -e "  ${HF_C_BOLD}Remote Control${HF_C_RESET} (ask the CLI anything from web/app):"
        echo "    /remote relay <local:dir|http:url>  Where the session is mirrored"
        echo "    /remote control                     Mirror THIS session and listen"
        echo "    /remote control --agent <name|id>   Also link it to an agent (it can use this computer)"
        echo ""
        echo -e "  ${HF_C_BOLD}Nodes${HF_C_RESET} (run tickets on another machine):"
        echo "    /remote add <name> [local|user@host]  Register a node"
        echo "    /remote list                     Nodes and their status"
        echo "    /remote run <ticket> [node]      Dispatch a ticket to a node"
        echo "    /remote status · logs <run-id>   Running runs and their logs"
        echo ""
        hf_dim "Remote Control mirrors your session (outbound-only, authenticated as you)."
        hf_dim "See REMOTE.md for the relay contract the web implements."
      fi
      echo ""
      ;;
  esac
}
