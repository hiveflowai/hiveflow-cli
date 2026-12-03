#!/usr/bin/env bash
# ── /memory · /soul — the Soul and Memory of your agents ─────────────────────
# Soul = who the agents are; Memory = what they know about you. Both are lists
# of notes. Each user has a general (shared) Soul and Memory per organization,
# used by all their agents; an agent can switch to its own.
#
#   hiveflow memory [list] [--soul] [--agent <name|id>] [--json]
#   hiveflow memory add "<text>"        [--soul] [--agent <name|id>]
#   hiveflow memory edit <id> "<text>"  [--soul] [--agent <name|id>]
#   hiveflow memory rm <id>             [--soul] [--agent <name|id>] [-y]
#   hiveflow memory mode <agent> [--soul own|shared] [--memory own|shared]
#   hiveflow soul …                     same as `hiveflow memory … --soul`
#
# <id> is the full note id or its 6-character short id (the backend takes both).
# --agent only reads/writes the agent's OWN notes when it uses its own
# Soul/Memory (see `mode`); otherwise edit the shared ones (no --agent).
# Org: the active organization of your account; HIVEFLOW_ORG_ID=<id> picks another.
# Bash 3.2 (macOS). Only curl + jq against ${HIVEFLOW_API_URL}/api.

# _hf_mem_req METHOD PATH [JSON] → HF_MEM_CODE (HTTP status) and HF_MEM_BODY
_hf_mem_req() {
  local method="$1" path="$2" body="${3:-}" out
  local args=(-s -m 30 -X "$method" -w '\n%{http_code}' "${HIVEFLOW_API_URL%/}/api/$path"
    -H "Authorization: Bearer $(hf_auth_token)" -H 'Content-Type: application/json')
  [ -n "${HIVEFLOW_ORG_ID:-}" ] && args+=(-H "X-Organization-Id: $HIVEFLOW_ORG_ID")
  if [ -n "$body" ]; then
    out="$(printf '%s' "$body" | curl "${args[@]}" --data-binary @- 2>/dev/null)"
  else
    out="$(curl "${args[@]}" 2>/dev/null)"
  fi
  HF_MEM_CODE="${out##*$'\n'}"
  HF_MEM_BODY="${out%$'\n'*}"
  [ "$HF_MEM_BODY" = "$out" ] && HF_MEM_BODY=""
  case "$HF_MEM_CODE" in 2??) return 0 ;; esac
  return 1
}

# Explains a failed request on stderr. $1: hint appended to 400s (optional).
_hf_mem_fail() {
  local msg
  msg="$(printf '%s' "$HF_MEM_BODY" | jq -r '.message // .error // empty' 2>/dev/null)"
  case "$HF_MEM_CODE" in
    000|"") hf_err "$(hf_t "Could not reach $HIVEFLOW_API_URL" "No se pudo contactar $HIVEFLOW_API_URL")" ;;
    401|403) hf_err "${msg:-$(hf_t "Not authorized (HTTP $HF_MEM_CODE) — run /login" "No autorizado (HTTP $HF_MEM_CODE) — haz /login")}" ;;
    404)
      if [ -z "$msg" ]; then
        hf_err "$(hf_t "This backend does not support Soul/Memory yet (HTTP 404)" "Este backend aún no soporta Soul/Memory (HTTP 404)")"
      elif [ "$msg" = "Agent not found" ]; then
        hf_err "$(hf_t "Agent not found (or it is not yours)" "Agente no encontrado (o no es tuyo)")"
      else
        hf_err "$msg"
      fi ;;
    *) hf_err "${msg:-HTTP $HF_MEM_CODE}"; [ "$HF_MEM_CODE" = "400" ] && [ -n "${1:-}" ] && hf_dim "$1" ;;
  esac
  return 1
}

# Agent by full id, name (case-insensitive) or id suffix (the 6 chars /agents shows).
# Sets HF_MEM_AGENT_ID, HF_MEM_AGENT_NAME and HF_MEM_AGENTS (the agent list JSON).
# Not meant for $(…): the globals would be lost in the subshell.
_hf_mem_agent() {
  local ref="$1"
  HF_MEM_AGENT_ID=""; HF_MEM_AGENT_NAME=""; HF_MEM_AGENTS="[]"
  _hf_mem_req GET agents || { _hf_mem_fail; return 1; }
  local hit
  hit="$(printf '%s' "$HF_MEM_BODY" | jq -r --arg ref "$ref" '
    ($ref | ascii_downcase) as $r |
    (.data // []) | (map(select(._id == $ref)) + map(select(((.name // "") | ascii_downcase) == $r))
      + map(select(($r | length) >= 4 and (._id | endswith($r))))) | .[0] |
    if . == null then empty else "\(._id)\t\(.name // "")" end' 2>/dev/null)"
  if [ -z "$hit" ]; then
    # A full id we can't see in the list (e.g. another org): let the backend decide.
    if printf '%s' "$ref" | grep -Eq '^[0-9a-fA-F]{24}$'; then HF_MEM_AGENT_ID="$ref"; HF_MEM_AGENT_NAME="$ref"; return 0; fi
    hf_err "$(hf_t "No agent named '$ref'" "No hay un agente llamado '$ref'")"
    return 1
  fi
  HF_MEM_AGENT_ID="${hit%%$'\t'*}"; HF_MEM_AGENT_NAME="${hit#*$'\t'}"
  HF_MEM_AGENTS="$(printf '%s' "$HF_MEM_BODY" | jq -c '.data // []' 2>/dev/null)"
}

_hf_mem_label() {
  if [ "$1" = "soul" ]; then printf 'Soul'; else printf '%s' "$(hf_t "Memory" "Memoria")"; fi
}

# Prints a View (JSON on stdin). $1 kind, $2 title, $3 agents list JSON (for names).
_hf_mem_render() {
  local view; view="$(cat)"
  local kind="$1" title="$2" agents="${3:-[]}" agent="${4:-}" flags=""
  [ "$kind" = soul ] && flags=" --soul"
  [ -n "$agent" ] && flags="$flags --agent \"$agent\""
  echo ""
  echo -e "  ${HF_C_BOLD}$title${HF_C_RESET}"
  local n; n="$(printf '%s' "$view" | jq -r '(.entries // []) | length')"
  if [ "${n:-0}" = "0" ]; then
    hf_dim "$(hf_t "No notes yet — add one: hiveflow memory add \"…\"$flags" "Aún no hay notas — agrega una: hiveflow memory add \"…\"$flags")"
    echo ""
    return 0
  fi
  echo ""
  printf '%s' "$view" | jq -r --argjson agents "$agents" --arg you "$(hf_t "you" "tú")" \
    --arg agent "$(hf_t "agent" "agente")" --arg edited "$(hf_t "edited" "editada")" '
    ($agents | map({key: ._id, value: (.name // "")}) | from_entries) as $names |
    (.entries // [])[] |
    "\u001e" + (.shortId // (.id | .[-6:])) + "\t" +
    (if .source == "agent" then $agent + " " + ($names[.agentId // ""] // ((.agentId // "?") | .[-6:])) else $you end) + "\t" +
    ((.createdAt // "") | .[0:10]) +
    (if ((.updatedAt // "") | .[0:10]) != ((.createdAt // "") | .[0:10]) and (.updatedAt // "") != "" then " · " + $edited + " " + (.updatedAt | .[0:10]) else "" end) +
    "\n" + (.text // "")' |
  while IFS= read -r line; do
    case "$line" in
      $'\x1e'*)
        line="${line#$'\x1e'}"
        local sid="${line%%$'\t'*}" rest="${line#*$'\t'}"
        echo -e "  ${HF_C_BOLD}[$sid]${HF_C_RESET} ${HF_C_DIM}${rest%%$'\t'*} · ${rest#*$'\t'}${HF_C_RESET}" ;;
      *) echo "     $line" ;;
    esac
  done
  echo ""
  hf_dim "$(printf '%s' "$view" | jq -r --arg notes "$(hf_t "notes" "notas")" --arg chars "$(hf_t "chars" "caracteres")" '
    "\((.entries // []) | length)/\(.maxEntries // "?") \($notes) · \(.chars // 0)/\(.maxChars // "?") \($chars)" +
    (if (.maxChars // 0) > 0 then " (\(((.chars // 0) * 100 / .maxChars) | floor)%)" else "" end)')"
  echo ""
}

hf_memory_list() {
  local kind="$1" agent="$2" json="$3" hit id name view title agents="[]" mode=""
  if [ -n "$agent" ]; then
    _hf_mem_agent "$agent" || return 1
    id="$HF_MEM_AGENT_ID"; name="$HF_MEM_AGENT_NAME"; agents="$HF_MEM_AGENTS"
    _hf_mem_req GET "agents/$id/identity" || { _hf_mem_fail; return 1; }
    [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data'; return 0; }
    local mode; mode="$(printf '%s' "$HF_MEM_BODY" | jq -r --arg k "$kind" '.data.modes[$k] // "shared"')"
    view="$(printf '%s' "$HF_MEM_BODY" | jq -c --arg k "$kind" '.data[$k]')"
    if [ "$mode" = "own" ]; then
      title="$(_hf_mem_label "$kind") · 🤖 $name ($(hf_t "its own" "propia"))"
    else
      title="$(_hf_mem_label "$kind") · 🤖 $name ($(hf_t "uses the shared one" "usa la general"))"
    fi
  else
    _hf_mem_req GET agents/identity || { _hf_mem_fail; return 1; }
    [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data'; return 0; }
    view="$(printf '%s' "$HF_MEM_BODY" | jq -c --arg k "$kind" '.data[$k]')"
    title="$(_hf_mem_label "$kind") · $(hf_t "shared by all your agents" "general, la usan todos tus agentes")"
    # Names for notes the agents wrote themselves
    if printf '%s' "$view" | jq -e '(.entries // []) | any(.source == "agent")' >/dev/null 2>&1; then
      local saved_code="$HF_MEM_CODE" saved_body="$HF_MEM_BODY"
      _hf_mem_req GET agents && agents="$(printf '%s' "$HF_MEM_BODY" | jq -c '.data // []' 2>/dev/null)"
      HF_MEM_CODE="$saved_code"; HF_MEM_BODY="$saved_body"
    fi
  fi
  local own_agent=""; [ "$mode" = own ] && own_agent="$name"
  printf '%s' "$view" | _hf_mem_render "$kind" "$title" "${agents:-[]}" "$own_agent"
  if [ -n "$agent" ] && [ "$mode" != "own" ]; then
    hf_dim "$(hf_t "To give it its own: hiveflow memory mode \"$name\" --$kind own" "Para darle una propia: hiveflow memory mode \"$name\" --$kind own")"
  fi
}

# Body {text, agentId?} for add/edit
_hf_mem_body() { jq -cn --arg text "$1" --arg agentId "$2" '{text: $text} + (if $agentId != "" then {agentId: $agentId} else {} end)'; }

_hf_mem_own_hint() {
  hf_t "Turn on its own first: hiveflow memory mode <agent> --$1 own (or drop --agent to edit the shared one)" \
       "Primero actívale la propia: hiveflow memory mode <agente> --$1 own (o quita --agent para editar la general)"
}

hf_memory_add() {
  local kind="$1" agent="$2" text="$3" id="" hit
  [ -z "$text" ] && { hf_err "$(hf_t "Usage: hiveflow memory add \"<text>\" [--soul] [--agent <name|id>]" "Uso: hiveflow memory add \"<texto>\" [--soul] [--agent <nombre|id>]")"; return 1; }
  if [ -n "$agent" ]; then _hf_mem_agent "$agent" || return 1; id="$HF_MEM_AGENT_ID"; fi
  _hf_mem_req POST "agents/identity/$kind/entries" "$(_hf_mem_body "$text" "$id")" || { _hf_mem_fail "${id:+$(_hf_mem_own_hint "$kind")}"; return 1; }
  local sid; sid="$(printf '%s' "$HF_MEM_BODY" | jq -r --arg t "$text" '[(.data.entries // [])[] | select(.text == $t)] | last | .shortId // empty' 2>/dev/null)"
  if [ "$HF_MEM_CODE" = "200" ]; then
    hf_ok "$(hf_t "Already in your $(_hf_mem_label "$kind")" "Ya estaba en tu $(_hf_mem_label "$kind")")${sid:+ [$sid]}"
  else
    hf_ok "$(hf_t "Saved to your $(_hf_mem_label "$kind")" "Guardada en tu $(_hf_mem_label "$kind")")${sid:+ [$sid]}"
  fi
}

hf_memory_edit() {
  local kind="$1" agent="$2" entry="$3" text="$4" id="" hit
  if [ -z "$entry" ] || [ -z "$text" ]; then
    hf_err "$(hf_t "Usage: hiveflow memory edit <id> \"<text>\" [--soul] [--agent <name|id>]" "Uso: hiveflow memory edit <id> \"<texto>\" [--soul] [--agent <nombre|id>]")"; return 1
  fi
  if [ -n "$agent" ]; then _hf_mem_agent "$agent" || return 1; id="$HF_MEM_AGENT_ID"; fi
  _hf_mem_req PATCH "agents/identity/$kind/entries/$entry" "$(_hf_mem_body "$text" "$id")" || { _hf_mem_fail "${id:+$(_hf_mem_own_hint "$kind")}"; return 1; }
  hf_ok "$(hf_t "Note [$entry] updated" "Nota [$entry] actualizada")"
}

hf_memory_rm() {
  local kind="$1" agent="$2" entry="$3" yes="$4" id="" hit q="" text=""
  [ -z "$entry" ] && { hf_err "$(hf_t "Usage: hiveflow memory rm <id> [--soul] [--agent <name|id>] [-y]" "Uso: hiveflow memory rm <id> [--soul] [--agent <nombre|id>] [-y]")"; return 1; }
  if [ -n "$agent" ]; then _hf_mem_agent "$agent" || return 1; id="$HF_MEM_AGENT_ID"; q="?agentId=$id"; fi
  if [ "$yes" != 1 ]; then
    # Show what is about to go
    if [ -n "$id" ]; then _hf_mem_req GET "agents/$id/identity"; else _hf_mem_req GET agents/identity; fi && \
      text="$(printf '%s' "$HF_MEM_BODY" | jq -r --arg k "$kind" --arg e "$entry" '(.data[$k].entries // [])[] | select(.id == $e or .shortId == $e) | .text' 2>/dev/null)"
    [ -n "$text" ] && echo "     $text"
    local ans=""
    read -r -p "  $(hf_t "Delete note [$entry]? [y/N] " "¿Borrar la nota [$entry]? [s/N] ")" ans || ans=""
    case "$ans" in y|Y|yes|s|S|si|sí) ;; *) hf_dim "$(hf_t "Cancelled" "Cancelado")"; return 1 ;; esac
  fi
  _hf_mem_req DELETE "agents/identity/$kind/entries/$entry$q" || { _hf_mem_fail "${id:+$(_hf_mem_own_hint "$kind")}"; return 1; }
  hf_ok "$(hf_t "Note [$entry] deleted" "Nota [$entry] borrada")"
}

hf_memory_mode() {
  local agent="$1" soul="$2" memory="$3" hit id name v
  [ -z "$agent" ] && { hf_err "$(hf_t "Usage: hiveflow memory mode <agent> [--soul own|shared] [--memory own|shared]" "Uso: hiveflow memory mode <agente> [--soul own|shared] [--memory own|shared]")"; return 1; }
  for v in "$soul" "$memory"; do
    case "$v" in ""|own|shared) ;; *) hf_err "$(hf_t "Mode must be 'own' or 'shared' (got '$v')" "El modo debe ser 'own' o 'shared' (llegó '$v')")"; return 1 ;; esac
  done
  _hf_mem_agent "$agent" || return 1
  id="$HF_MEM_AGENT_ID"; name="$HF_MEM_AGENT_NAME"
  if [ -z "$soul$memory" ]; then
    _hf_mem_req GET "agents/$id/identity" || { _hf_mem_fail; return 1; }
  else
    _hf_mem_req PATCH "agents/$id/identity" "$(jq -cn --arg s "$soul" --arg m "$memory" \
      '(if $s != "" then {soul: $s} else {} end) + (if $m != "" then {memory: $m} else {} end)')" || { _hf_mem_fail; return 1; }
    hf_ok "$(hf_t "Updated" "Actualizado") 🤖 $name"
  fi
  local own shared
  own="$(hf_t "its own" "propia")"; shared="$(hf_t "shared" "general")"
  printf '%s' "$HF_MEM_BODY" | jq -r --arg own "$own" --arg shared "$shared" --arg mem "$(hf_t "Memory" "Memoria")" \
    --arg notes "$(hf_t "notes" "notas")" '
    .data as $d | ["soul", "memory"][] as $k |
    "  " + (if $k == "soul" then "Soul" else $mem end) + "\t" + (if $d.modes[$k] == "own" then $own else $shared end) +
    " · \(($d[$k].entries // []) | length) " + $notes'
  hf_dim "$(hf_t "Change it: hiveflow memory mode \"$name\" --soul own|shared --memory own|shared" "Cámbialo: hiveflow memory mode \"$name\" --soul own|shared --memory own|shared")"
}

hf_memory_help() {
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "Soul and Memory of your agents" "Soul y Memoria de tus agentes")${HF_C_RESET}"
  hf_dim "$(hf_t "Soul: who they are · Memory: what they know about you. Shared by all your agents unless one has its own." "Soul: quiénes son · Memoria: lo que saben de ti. La comparten todos tus agentes salvo que uno tenga la suya.")"
  echo ""
  echo "  /memory [list]                $(hf_t "notes with short id, who wrote them, dates, usage" "notas con id corto, quién las escribió, fechas, uso")"
  echo "  /memory add \"<text>\"          $(hf_t "add a note" "agrega una nota")"
  echo "  /memory edit <id> \"<text>\"    $(hf_t "rewrite a note (full id or 6-char short id)" "reescribe una nota (id completo o corto de 6)")"
  echo "  /memory rm <id> [-y]          $(hf_t "delete a note (asks first unless -y)" "borra una nota (pregunta antes salvo -y)")"
  echo "  /memory mode <agent> [--soul own|shared] [--memory own|shared]"
  echo "                                $(hf_t "show or switch whether an agent uses its own or the shared ones" "ver o cambiar si un agente usa los suyos o los generales")"
  echo ""
  echo "  --soul            $(hf_t "work on the Soul instead of the Memory (/soul is a shortcut)" "trabaja sobre el Soul en vez de la Memoria (/soul es un atajo)")"
  echo "  --agent <name|id> $(hf_t "an agent's own notes (only when its mode is 'own')" "las notas propias de un agente (solo si su modo es 'own')")"
  echo "  --json            $(hf_t "list: raw JSON" "list: JSON tal cual")"
  hf_dim "$(hf_t "Organization: your active one; HIVEFLOW_ORG_ID=<id> picks another." "Organización: la activa; HIVEFLOW_ORG_ID=<id> elige otra.")"
  echo ""
}

# hf_memory_cmd [--soul] <sub> [args…]
hf_memory_cmd() {
  local kind=memory agent="" yes=0 json=0 m_soul="" m_memory="" sub="" pos=() a
  # `mode` takes values for --soul/--memory; elsewhere --soul is a switch.
  local is_mode=0 skip=0
  for a in "$@"; do
    [ "$skip" = 1 ] && { skip=0; continue; }
    case "$a" in --agent|-a) skip=1 ;; -*) ;; mode) is_mode=1; break ;; *) break ;; esac
  done
  while [ $# -gt 0 ]; do
    case "$1" in
      --soul)
        if [ "$is_mode" = 1 ]; then m_soul="${2:-}"; shift; else kind=soul; fi ;;
      --memory)
        if [ "$is_mode" = 1 ]; then m_memory="${2:-}"; shift; else kind=memory; fi ;;
      --agent|-a) agent="${2:-}"; shift ;;
      --agent=*) agent="${1#--agent=}" ;;
      -y|--yes) yes=1 ;;
      --json) json=1 ;;
      -h|--help) sub=help ;;
      --) shift; while [ $# -gt 0 ]; do pos+=("$1"); shift; done; break ;;
      *) if [ -z "$sub" ]; then sub="$1"; else pos+=("$1"); fi ;;
    esac
    shift
  done
  hf_auth_ok || [ "$sub" = help ] || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  case "$sub" in
    ""|list|ls|show) hf_memory_list "$kind" "$agent" "$json" ;;
    add)             hf_memory_add "$kind" "$agent" "${pos[*]:-}" ;;
    edit)            hf_memory_edit "$kind" "$agent" "${pos[0]:-}" "${pos[*]:1}" ;;
    rm|del|delete|remove) hf_memory_rm "$kind" "$agent" "${pos[0]:-}" "$yes" ;;
    mode)            hf_memory_mode "${pos[0]:-$agent}" "$m_soul" "$m_memory" ;;
    help)            hf_memory_help ;;
    *) hf_err "$(hf_t "Unknown subcommand '$sub' — see: hiveflow memory help" "Subcomando desconocido '$sub' — mira: hiveflow memory help")"; return 1 ;;
  esac
}
