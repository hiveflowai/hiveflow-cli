#!/usr/bin/env bash
# ── /feed · /ideas · /goals · /proactive — an agent's Feed, Ideas and Goals ──
# The tabs next to an agent's chat in the apps. Only for the agent's owner.
#
#   hiveflow feed <agent> [--limit N] [--json]      posts (pinned first); marks them read
#   hiveflow feed <agent> --pin <id> | --unpin <id> | --rm <id> [-y]
#   hiveflow ideas <agent> [--all|--accepted|--dismissed] [--json]
#   hiveflow ideas <agent> accept <id> [note…]      the agent starts on it in its chat
#   hiveflow ideas <agent> dismiss <id>
#   hiveflow ideas <agent> think                    ask for new ideas now
#   hiveflow goals <agent> [--done|--dropped|--all] [--json]
#   hiveflow goals <agent> add "<title>" [--note …] [--category …] [--due YYYY-MM-DD] [--plan]
#   hiveflow goals <agent> done|drop|rm <id>
#   hiveflow goals <agent> edit <id> [--title …] [--note …] [--category …] [--due YYYY-MM-DD|none]
#   hiveflow proactive <agent> [on|off] [--hour H]  the daily review (ideas every morning)
#
# <agent>: name, full id or the 6-char id /agents shows (same as `hiveflow memory --agent`).
# <id>: posts and ideas take the full id or any unique start/end of it (the
# list shows the last 6 chars); goals also take the backend's short id.
# Inside a conversation (/agents <name>) /feed, /ideas, /goals and /proactive work on that agent.
# Bash 3.2 (macOS). Only curl + jq against ${HIVEFLOW_API_URL}/api (reuses memory.sh).

HF_TABS_GOAL_CATEGORIES="work money health learning relationships home other"

# How to write a command in hints: `hiveflow ideas "Abeja"` or `/ideas` inside a conversation.
_hf_tabs_hint() {
  if [ "${HF_TABS_IN_SESSION:-0}" = 1 ]; then printf '/%s' "$1"; else printf 'hiveflow %s "%s"' "$1" "$HF_TAB_NAME"; fi
}

# Agent → HF_TAB_ID, HF_TAB_NAME (not for $(…)).
_hf_tabs_agent() {
  local ref="$1" cmd="$2"
  HF_TAB_ID=""; HF_TAB_NAME=""
  if [ -z "$ref" ]; then
    hf_err "$(hf_t "Which agent? Usage: hiveflow $cmd <agent> … (hiveflow $cmd help)" "¿Qué agente? Uso: hiveflow $cmd <agente> … (hiveflow $cmd help)")"
    return 1
  fi
  _hf_mem_agent "$ref" || return 1
  HF_TAB_ID="$HF_MEM_AGENT_ID"; HF_TAB_NAME="$HF_MEM_AGENT_NAME"
}

_hf_tabs_req() { _hf_mem_req "$@"; }

# Explains a failed request (HF_MEM_CODE / HF_MEM_BODY) on stderr.
_hf_tabs_fail() {
  local msg
  msg="$(printf '%s' "$HF_MEM_BODY" | jq -r '.message // .error // empty' 2>/dev/null)"
  case "$HF_MEM_CODE" in
    402) hf_err "${msg:-$(hf_t "Not enough credits (HTTP 402) — top up in Hiveflow" "No te alcanzan los créditos (HTTP 402) — recarga en Hiveflow")}" ;;
    409) hf_err "$(hf_t "The agent is off. Turn it on first." "El agente está apagado. Enciéndelo primero.")"
         [ -n "$msg" ] && hf_dim "$msg" ;;
    404)
      if [ -z "$msg" ]; then
        hf_err "$(hf_t "This backend does not support Feed, Ideas and Goals yet (HTTP 404)" "Este backend aún no soporta Feed, Ideas y Goals (HTTP 404)")"
      elif [ "$msg" = "Agent not found" ]; then
        hf_err "$(hf_t "Agent not found (Feed, Ideas and Goals are only for the agent's owner)" "Agente no encontrado (Feed, Ideas y Goals son solo para el dueño del agente)")"
      else
        hf_err "$msg"
      fi ;;
    *) _hf_mem_fail "$@" ;;
  esac
  return 1
}

# _hf_tabs_pick <array JSON> <ref> <what> → prints the full id of the only item whose
# id is, starts with or ends with <ref>.
_hf_tabs_pick() {
  local list="$1" ref="$2" what="$3" ids n
  ids="$(printf '%s' "$list" | jq -r --arg r "$ref" '
    ($r | ascii_downcase) as $l |
    (map(select(.id == $r)) | map(.id)) as $exact |
    if ($exact | length) > 0 then $exact[0]
    else .[] | select(($l | length) >= 3 and (((.id // "") | ascii_downcase) as $i | ($i | startswith($l)) or ($i | endswith($l)))) | .id end' 2>/dev/null)"
  n="$(printf '%s' "$ids" | grep -c . 2>/dev/null)"
  if [ "${n:-0}" = 0 ]; then
    # A full id that is not in the list we read: let the backend decide.
    if printf '%s' "$ref" | grep -Eq '^[0-9a-fA-F]{24}$'; then printf '%s' "$ref"; return 0; fi
    hf_err "$(hf_t "No $what with id '$ref'" "No hay $what con id '$ref'")"; return 1
  fi
  if [ "$n" -gt 1 ]; then
    hf_err "$(hf_t "'$ref' matches $n ${what}s — use more characters" "'$ref' coincide con $n — usa más caracteres")"; return 1
  fi
  printf '%s' "$ids"
}

_hf_tabs_confirm() {
  local ans=""
  printf '  %s %s' "$1" "$(hf_t "[y/N] " "[s/N] ")" >&2
  read -r ans || ans=""
  case "$ans" in y|Y|yes|s|S|si|sí) return 0 ;; esac
  hf_dim "$(hf_t "Cancelled" "Cancelado")"
  return 1
}

# Prints the jq stream: lines starting with \x1e are item headers
# ("\x1e<sid>\t<marks>\t<title>\t<meta>\t<alert 0|1>"), \x1d are links ("<label>\t<url>"),
# the rest is body text.
_hf_tabs_render() {
  local line sid marks title meta alert rest color
  while IFS= read -r line; do
    case "$line" in
      $'\x1e'*)
        rest="${line#$'\x1e'}"
        sid="${rest%%$'\t'*}"; rest="${rest#*$'\t'}"
        marks="${rest%%$'\t'*}"; rest="${rest#*$'\t'}"
        title="${rest%%$'\t'*}"; rest="${rest#*$'\t'}"
        meta="${rest%%$'\t'*}"; alert="${rest#*$'\t'}"
        color="${HF_C_BOLD}"; [ "$alert" = 1 ] && color="${HF_C_YELLOW}${HF_C_BOLD}"
        echo ""
        echo -e "  ${HF_C_BOLD}[$sid]${HF_C_RESET} ${marks:+$marks }${color}${title}${HF_C_RESET} ${HF_C_DIM}${meta}${HF_C_RESET}" ;;
      $'\x1d'*)
        rest="${line#$'\x1d'}"
        echo -e "     ↗ $(hf_link "${rest#*$'\t'}" "${rest%%$'\t'*}")$(hf_links_supported || printf '  %s' "${rest%%$'\t'*}")" ;;
      *) echo "     $(hf_linkify "$line")" ;;
    esac
  done
}

# ── Feed ─────────────────────────────────────────────────────────────────────

hf_feed_list() {
  local limit="$1" json="$2" posts n unread
  _hf_tabs_req GET "agents/$HF_TAB_ID/feed?limit=$limit" || { _hf_tabs_fail; return 1; }
  [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data'; return 0; }
  posts="$(printf '%s' "$HF_MEM_BODY" | jq -c '(.data.posts // []) | (map(select(.pinned == true)) + map(select(.pinned != true)))')"
  n="$(printf '%s' "$posts" | jq 'length')"
  echo ""
  echo -e "  ${HF_C_BOLD}Feed · 🤖 $HF_TAB_NAME${HF_C_RESET}"
  if [ "${n:-0}" = 0 ]; then
    hf_dim "$(hf_t "$HF_TAB_NAME will post summaries and alerts here. It also leaves you a daily summary when something is pending." \
                   "Aquí $HF_TAB_NAME publicará resúmenes y avisos. También te deja un resumen diario cuando hay algo pendiente.")"
    echo ""
    return 0
  fi
  printf '%s' "$posts" | jq -r --arg digest "$(hf_t "daily summary" "resumen del día")" \
    --arg alert "$(hf_t "alert" "aviso")" --arg report "$(hf_t "report" "reporte")" \
    --arg update "$(hf_t "update" "novedad")" --arg new "$(hf_t "new" "nuevo")" '
    .[] |
    "\u001e" + ((.id // "") | .[-6:]) + "\t" +
    ([(if .pinned then "📌" else empty end), (if .read == false then "●" else empty end)] | join(" ")) + "\t" +
    ((.title // "") | gsub("[\t\n]"; " ")) + "\t" +
    ({"digest": $digest, "alert": $alert, "report": $report, "update": $update}[.kind // "update"] // (.kind // "update")) +
    " · " + ((.createdAt // "") | .[0:10]) + (if .read == false then " · " + $new else "" end) + "\t" +
    (if .kind == "alert" then "1" else "0" end) +
    (if (.body // "") != "" then "\n" + ((.body // "") | split("\n")[:12] | join("\n")) else "" end) +
    ((.links // []) | map("\n\u001d" + ((.label // .url // "") | gsub("[\t\n]"; " ")) + "\t" + (.url // "")) | join(""))' |
  _hf_tabs_render
  echo ""
  unread="$(printf '%s' "$posts" | jq '[.[] | select(.read == false)] | length')"
  if [ "${unread:-0}" -gt 0 ]; then
    _hf_tabs_req POST "agents/$HF_TAB_ID/feed/read-all" '{}' || true
  fi
  hf_dim "$(_hf_tabs_hint feed) --pin <id> · --unpin <id> · --rm <id> · --limit N"
  echo ""
}

hf_feed_action() {
  local action="$1" ref="$2" yes="$3" pid title
  _hf_tabs_req GET "agents/$HF_TAB_ID/feed?limit=100" || { _hf_tabs_fail; return 1; }
  local posts; posts="$(printf '%s' "$HF_MEM_BODY" | jq -c '.data.posts // []')"
  pid="$(_hf_tabs_pick "$posts" "$ref" "$(hf_t "post" "publicación")")" || return 1
  title="$(printf '%s' "$posts" | jq -r --arg id "$pid" '.[] | select(.id == $id) | .title // empty')"
  case "$action" in
    pin|unpin)
      local v=true; [ "$action" = unpin ] && v=false
      _hf_tabs_req PATCH "agents/$HF_TAB_ID/feed/$pid" "{\"pinned\":$v}" || { _hf_tabs_fail; return 1; }
      if [ "$v" = true ]; then hf_ok "$(hf_t "Pinned" "Fijada"): ${title:-$pid}"; else hf_ok "$(hf_t "Unpinned" "Desfijada"): ${title:-$pid}"; fi ;;
    rm)
      if [ "$yes" != 1 ]; then
        _hf_tabs_confirm "$(hf_t "Delete the post \"${title:-$pid}\"?" "¿Borrar la publicación \"${title:-$pid}\"?")" || return 1
      fi
      _hf_tabs_req DELETE "agents/$HF_TAB_ID/feed/$pid" || { _hf_tabs_fail; return 1; }
      hf_ok "$(hf_t "Post deleted" "Publicación borrada"): ${title:-$pid}" ;;
  esac
}

hf_feed_help() {
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "Feed: what your agent posts for you" "Feed: lo que tu agente publica para ti")${HF_C_RESET}"
  hf_dim "$(hf_t "Summaries, reports and alerts; a daily summary when something is pending. Only for the agent's owner." "Resúmenes, reportes y avisos; un resumen diario cuando hay algo pendiente. Solo para el dueño del agente.")"
  echo ""
  echo "  /feed <agent> [--limit N]     $(hf_t "posts, pinned first (marks them read)" "publicaciones, fijadas primero (las marca como leídas)")"
  echo "  /feed <agent> --pin <id>      $(hf_t "pin a post (--unpin to undo)" "fija una publicación (--unpin la desfija)")"
  echo "  /feed <agent> --rm <id> [-y]  $(hf_t "delete a post (asks first unless -y)" "borra una publicación (pregunta antes salvo -y)")"
  echo "  --json                        $(hf_t "raw JSON (does not mark read)" "JSON tal cual (no marca como leídas)")"
  hf_dim "$(hf_t "<id>: the 6 chars the list shows (or any unique start/end of the id). In a conversation, /feed works on that agent." "<id>: los 6 caracteres que muestra la lista (o cualquier inicio/final único del id). En una conversación, /feed usa ese agente.")"
  echo ""
}

hf_feed_cmd() {
  local agent="" limit=20 json=0 yes=0 action="" ref="" sub=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --limit|-n) limit="${2:-}"; shift ;;
      --limit=*) limit="${1#--limit=}" ;;
      --pin|--unpin|--rm) action="${1#--}"; ref="${2:-}"; shift ;;
      --json) json=1 ;;
      -y|--yes) yes=1 ;;
      -h|--help|help) sub=help ;;
      *) if [ -z "$agent" ]; then agent="$1"; else hf_err "$(hf_t "Unexpected argument '$1' — see: hiveflow feed help" "Argumento inesperado '$1' — mira: hiveflow feed help")"; return 1; fi ;;
    esac
    shift
  done
  [ "$sub" = help ] && { hf_feed_help; return 0; }
  hf_auth_ok || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  case "$limit" in ''|*[!0-9]*) hf_err "$(hf_t "--limit must be a number" "--limit debe ser un número")"; return 1 ;; esac
  [ -n "$action" ] && [ -z "$ref" ] && { hf_err "$(hf_t "--$action needs a post id" "--$action necesita el id de una publicación")"; return 1; }
  _hf_tabs_agent "$agent" feed || return 1
  if [ -n "$action" ]; then hf_feed_action "$action" "$ref" "$yes"; else hf_feed_list "$limit" "$json"; fi
}

# ── Ideas ────────────────────────────────────────────────────────────────────

hf_ideas_list() {
  local status="$1" json="$2" n label
  _hf_tabs_req GET "agents/$HF_TAB_ID/ideas?status=$status" || { _hf_tabs_fail; return 1; }
  [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data'; return 0; }
  n="$(printf '%s' "$HF_MEM_BODY" | jq '(.data.ideas // []) | length')"
  case "$status" in
    new) label="$(hf_t "new" "nuevas")" ;; accepted) label="$(hf_t "accepted" "aceptadas")" ;;
    dismissed) label="$(hf_t "dismissed" "descartadas")" ;; *) label="$(hf_t "all" "todas")" ;;
  esac
  echo ""
  echo -e "  ${HF_C_BOLD}Ideas · 🤖 $HF_TAB_NAME${HF_C_RESET} ${HF_C_DIM}· $label (${n:-0})${HF_C_RESET}"
  if [ "${n:-0}" = 0 ]; then
    if [ "$status" = new ]; then
      hf_dim "$(hf_t "No ideas yet. $HF_TAB_NAME proposes things every morning based on your Memory and your Goals." \
                     "Todavía no hay ideas. $HF_TAB_NAME propone cosas cada mañana según tu Memory y tus Goals.")"
      hf_dim "$(hf_t "Think of ideas now:" "Pensar ideas ahora:") $(_hf_tabs_hint ideas) think"
    fi
    echo ""
    return 0
  fi
  printf '%s' "$HF_MEM_BODY" | jq -r --arg acc "$(hf_t "accepted" "aceptada")" --arg dis "$(hf_t "dismissed" "descartada")" '
    (.data.ideas // [])[] |
    "\u001e" + ((.id // "") | .[-6:]) + "\t" + "💡" + "\t" + ((.title // "") | gsub("[\t\n]"; " ")) + "\t" +
    ([(.icon // empty), ((.createdAt // "") | .[0:10]),
      (if .status == "accepted" then $acc + " " + ((.decidedAt // "") | .[0:10])
       elif .status == "dismissed" then $dis + " " + ((.decidedAt // "") | .[0:10]) else empty end)]
     | map(select(. != "")) | join(" · ")) + "\t0" +
    (if (.body // "") != "" then "\n" + ((.body // "") | split("\n")[:10] | join("\n")) else "" end)' |
  _hf_tabs_render
  echo ""
  if [ "$status" = new ]; then
    hf_dim "$(hf_t "Go ahead:" "Hazlo:") $(_hf_tabs_hint ideas) accept <id> [$(hf_t "note" "nota")] · $(hf_t "dismiss:" "descartar:") $(_hf_tabs_hint ideas) dismiss <id>"
  fi
  echo ""
}

# Short id → full idea id, using the whole list (any status).
_hf_ideas_resolve() {
  _hf_tabs_req GET "agents/$HF_TAB_ID/ideas?status=all" || { _hf_tabs_fail; return 1; }
  _hf_tabs_pick "$(printf '%s' "$HF_MEM_BODY" | jq -c '.data.ideas // []')" "$1" idea
}

_hf_tabs_open_chat_hint() {
  if [ "${HF_TABS_IN_SESSION:-0}" = 1 ]; then
    hf_dim "$(hf_t "/refresh in a moment to see its reply" "/refresh en un momento para ver su respuesta")"
  else
    hf_dim "$(hf_t "Open the chat: hiveflow agents \"$HF_TAB_NAME\" (or /agents $HF_TAB_NAME in the REPL)" "Abre el chat: hiveflow agents \"$HF_TAB_NAME\" (o /agents $HF_TAB_NAME en el REPL)")"
  fi
}

hf_ideas_accept() {
  local ref="$1" note="$2" iid title
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow ideas <agent> accept <id> [note…]" "Uso: hiveflow ideas <agente> accept <id> [nota…]")"; return 1; }
  iid="$(_hf_ideas_resolve "$ref")" || return 1
  _hf_tabs_req POST "agents/$HF_TAB_ID/ideas/$iid/accept" "$(jq -cn --arg n "$note" 'if $n != "" then {note: $n} else {} end')" || { _hf_tabs_fail; return 1; }
  title="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.idea.title // empty')"
  hf_ok "$(hf_t "Accepted" "Aceptada"): ${title:-$iid}"
  hf_dim "$(hf_t "🤖 $HF_TAB_NAME is working on it in its chat." "🤖 $HF_TAB_NAME ya está trabajando en ella en su chat.")"
  _hf_tabs_open_chat_hint
}

hf_ideas_dismiss() {
  local ref="$1" iid title
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow ideas <agent> dismiss <id>" "Uso: hiveflow ideas <agente> dismiss <id>")"; return 1; }
  iid="$(_hf_ideas_resolve "$ref")" || return 1
  _hf_tabs_req POST "agents/$HF_TAB_ID/ideas/$iid/dismiss" '{}' || { _hf_tabs_fail; return 1; }
  title="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.title // .data.idea.title // empty')"
  hf_ok "$(hf_t "Dismissed" "Descartada"): ${title:-$iid}"
}

hf_ideas_think() {
  _hf_tabs_req POST "agents/$HF_TAB_ID/ideas/generate" '{}' || { _hf_tabs_fail; return 1; }
  hf_ok "$(hf_t "🤖 $HF_TAB_NAME is thinking of ideas in its chat." "🤖 $HF_TAB_NAME está pensando ideas en su chat.")"
  hf_dim "$(hf_t "They will show up in:" "Aparecerán en:") $(_hf_tabs_hint ideas)"
  _hf_tabs_open_chat_hint
}

hf_ideas_help() {
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "Ideas: what your agent proposes to do" "Ideas: lo que tu agente propone hacer")${HF_C_RESET}"
  hf_dim "$(hf_t "Every morning (see /proactive) it proposes things based on your Memory and your Goals. Only for the agent's owner." "Cada mañana (mira /proactive) propone cosas según tu Memory y tus Goals. Solo para el dueño del agente.")"
  echo ""
  echo "  /ideas <agent> [--all|--accepted|--dismissed]   $(hf_t "new ideas (or other ones)" "ideas nuevas (u otras)")"
  echo "  /ideas <agent> accept <id> [note…]              $(hf_t "go ahead: the agent starts on it in its chat" "hazlo: el agente empieza en su chat")"
  echo "  /ideas <agent> dismiss <id>                     $(hf_t "dismiss it" "descártala")"
  echo "  /ideas <agent> think                            $(hf_t "think of new ideas now" "pensar ideas nuevas ahora")"
  echo "  --json                                          $(hf_t "list: raw JSON" "list: JSON tal cual")"
  hf_dim "$(hf_t "<id>: the 6 chars the list shows. In a conversation, /ideas works on that agent." "<id>: los 6 caracteres que muestra la lista. En una conversación, /ideas usa ese agente.")"
  echo ""
}

hf_ideas_cmd() {
  local agent="" status=new json=0 sub="" pos=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --all) status=all ;;
      --accepted) status=accepted ;;
      --dismissed) status=dismissed ;;
      --new) status=new ;;
      --json) json=1 ;;
      -h|--help) sub=help ;;
      --) shift; while [ $# -gt 0 ]; do pos+=("$1"); shift; done; break ;;
      *)
        if [ -z "$agent" ] && [ -z "$sub" ] && [ "$1" = help ]; then sub=help
        elif [ -z "$agent" ]; then agent="$1"
        elif [ -z "$sub" ]; then sub="$1"
        else pos+=("$1"); fi ;;
    esac
    shift
  done
  [ "$sub" = help ] && { hf_ideas_help; return 0; }
  hf_auth_ok || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  case "$sub" in ""|list|ls|accept|yes|dismiss|no|think|generate) ;;
    *) hf_err "$(hf_t "Unknown subcommand '$sub' — see: hiveflow ideas help" "Subcomando desconocido '$sub' — mira: hiveflow ideas help")"; return 1 ;;
  esac
  _hf_tabs_agent "$agent" ideas || return 1
  case "$sub" in
    ""|list|ls)       hf_ideas_list "$status" "$json" ;;
    accept|yes)       hf_ideas_accept "${pos[0]:-}" "${pos[*]:1}" ;;
    dismiss|no)       hf_ideas_dismiss "${pos[0]:-}" ;;
    think|generate)   hf_ideas_think ;;
  esac
}

# ── Goals ────────────────────────────────────────────────────────────────────

hf_goals_list() {
  local status="$1" json="$2" n label
  _hf_tabs_req GET "agents/$HF_TAB_ID/goals?status=$status" || { _hf_tabs_fail; return 1; }
  [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data'; return 0; }
  n="$(printf '%s' "$HF_MEM_BODY" | jq '(.data.goals // []) | length')"
  case "$status" in
    tracking) label="$(hf_t "tracking" "en seguimiento")" ;; done) label="$(hf_t "done" "completadas")" ;;
    dropped) label="$(hf_t "dropped" "dejadas")" ;; *) label="$(hf_t "all" "todas")" ;;
  esac
  echo ""
  echo -e "  ${HF_C_BOLD}Goals · 🤖 $HF_TAB_NAME${HF_C_RESET} ${HF_C_DIM}· $label (${n:-0})${HF_C_RESET}"
  if [ "${n:-0}" = 0 ]; then
    [ "$status" = tracking ] && hf_dim "$(hf_t "No goals yet — add one:" "Aún no hay metas — crea una:") $(_hf_tabs_hint goals) add \"…\" [--plan]"
    echo ""
    return 0
  fi
  printf '%s' "$HF_MEM_BODY" | jq -r --arg by "$(hf_t "by" "por")" --arg name "$HF_TAB_NAME" \
    --arg due "$(hf_t "due" "vence")" --arg done "$(hf_t "done" "completada")" '
    (.data.goals // [])[] |
    "\u001e" + (.shortId // ((.id // "") | .[-6:])) + "\t" +
    (if .status == "done" then "☑" elif .status == "dropped" then "✗" else "☐" end) + "\t" +
    ((.title // "") | gsub("[\t\n]"; " ")) + "\t" +
    ([(.category // empty),
      (if (.dueAt // "") != "" then $due + " " + (.dueAt | .[0:10]) else empty end),
      (if .status == "done" and (.completedAt // "") != "" then $done + " " + (.completedAt | .[0:10]) else empty end),
      (if .source == "agent" then $by + " " + $name else empty end)] | join(" · ")) + "\t0" +
    (if (.detail // "") != "" then "\n" + ((.detail // "") | split("\n")[:4] | join("\n")) else "" end)' |
  _hf_tabs_render
  echo ""
  [ "$status" = tracking ] && hf_dim "$(_hf_tabs_hint goals) done <id> · drop <id> · edit <id> --note \"…\" · add \"…\" · --done"
  echo ""
}

_hf_goals_check_category() {
  [ -z "$1" ] && return 0
  case " $HF_TABS_GOAL_CATEGORIES " in *" $1 "*) return 0 ;; esac
  hf_err "$(hf_t "Category must be one of: $HF_TABS_GOAL_CATEGORIES (got '$1')" "La categoría debe ser una de: $HF_TABS_GOAL_CATEGORIES (llegó '$1')")"
  return 1
}

_hf_goals_check_due() {
  case "$1" in
    ""|none) return 0 ;;
    [0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]) return 0 ;;
  esac
  hf_err "$(hf_t "--due must be YYYY-MM-DD (got '$1')" "--due debe ser AAAA-MM-DD (llegó '$1')")"
  return 1
}

hf_goals_add() {
  local title="$1" note="$2" category="$3" due="$4" plan="$5" body dup sid gid
  [ -z "$title" ] && { hf_err "$(hf_t "Usage: hiveflow goals <agent> add \"<title>\" [--note …] [--category …] [--due YYYY-MM-DD] [--plan]" "Uso: hiveflow goals <agente> add \"<título>\" [--note …] [--category …] [--due AAAA-MM-DD] [--plan]")"; return 1; }
  [ "$due" = none ] && due=""
  body="$(jq -cn --arg t "$title" --arg d "$note" --arg c "$category" --arg due "$due" --argjson plan "$plan" '
    {title: $t} + (if $d != "" then {detail: $d} else {} end) + (if $c != "" then {category: $c} else {} end)
    + (if $due != "" then {dueAt: $due} else {} end) + (if $plan then {plan: true} else {} end)')"
  _hf_tabs_req POST "agents/$HF_TAB_ID/goals" "$body" || { _hf_tabs_fail; return 1; }
  dup="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.duplicate // false')"
  gid="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.goal.shortId // ((.data.goal.id // "") | .[-6:])')"
  sid="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.sessionId // empty')"
  if [ "$dup" = true ]; then
    hf_ok "$(hf_t "Already tracking" "Ya estaba en seguimiento"): $title${gid:+ [$gid]}"
  else
    hf_ok "$(hf_t "Goal added" "Meta creada"): $title${gid:+ [$gid]}"
  fi
  if [ -n "$sid" ]; then
    hf_dim "$(hf_t "🤖 $HF_TAB_NAME is planning it in its chat." "🤖 $HF_TAB_NAME la está planeando en su chat.")"
    _hf_tabs_open_chat_hint
  fi
}

# hf_goals_patch <id> <JSON> <ok message>
hf_goals_patch() {
  local ref="$1" body="$2" msg="$3" title
  _hf_tabs_req PATCH "agents/$HF_TAB_ID/goals/$ref" "$body" || { _hf_tabs_fail; return 1; }
  title="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.title // .data.goal.title // empty')"
  hf_ok "$msg: ${title:-$ref}"
}

hf_goals_edit() {
  local ref="$1" title="$2" note="$3" category="$4" due="$5" set="$6"
  [ -z "$ref" ] || [ -z "$set" ] && { hf_err "$(hf_t "Usage: hiveflow goals <agent> edit <id> [--title …] [--note …] [--category …] [--due YYYY-MM-DD|none]" "Uso: hiveflow goals <agente> edit <id> [--title …] [--note …] [--category …] [--due AAAA-MM-DD|none]")"; return 1; }
  hf_goals_patch "$ref" "$(jq -cn --arg set "$set" --arg t "$title" --arg d "$note" --arg c "$category" --arg due "$due" '
    ($set | split(",")) as $s |
    (if ($s | index("title")) then {title: $t} else {} end) + (if ($s | index("note")) then {detail: $d} else {} end)
    + (if ($s | index("category")) then {category: $c} else {} end)
    + (if ($s | index("due")) then {dueAt: (if $due == "none" or $due == "" then null else $due end)} else {} end)')" \
    "$(hf_t "Goal updated" "Meta actualizada")"
}

hf_goals_rm() {
  local ref="$1" yes="$2" title=""
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow goals <agent> rm <id> [-y]" "Uso: hiveflow goals <agente> rm <id> [-y]")"; return 1; }
  if [ "$yes" != 1 ]; then
    _hf_tabs_req GET "agents/$HF_TAB_ID/goals?status=all" && \
      title="$(printf '%s' "$HF_MEM_BODY" | jq -r --arg r "$ref" '(.data.goals // [])[] | select(.id == $r or .shortId == $r) | .title' 2>/dev/null)"
    _hf_tabs_confirm "$(hf_t "Delete the goal \"${title:-$ref}\"?" "¿Borrar la meta \"${title:-$ref}\"?")" || return 1
  fi
  _hf_tabs_req DELETE "agents/$HF_TAB_ID/goals/$ref" || { _hf_tabs_fail; return 1; }
  hf_ok "$(hf_t "Goal deleted" "Meta borrada"): ${title:-$ref}"
}

hf_goals_help() {
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "Goals: what your agent keeps track of for you" "Goals: lo que tu agente sigue por ti")${HF_C_RESET}"
  hf_dim "$(hf_t "It updates their status and proposes ideas toward them. Only for the agent's owner." "Actualiza su estado y propone ideas para lograrlas. Solo para el dueño del agente.")"
  echo ""
  echo "  /goals <agent> [--done|--dropped|--all]     $(hf_t "goals being tracked (or other ones)" "metas en seguimiento (u otras)")"
  echo "  /goals <agent> add \"<title>\" [--note …] [--category …] [--due YYYY-MM-DD] [--plan]"
  echo "                                              $(hf_t "new goal; --plan: the agent plans it in its chat" "meta nueva; --plan: el agente la planea en su chat")"
  echo "  /goals <agent> done|drop <id>               $(hf_t "mark it done · stop tracking it" "marcarla completada · dejar de seguirla")"
  echo "  /goals <agent> edit <id> [--title …] [--note …] [--category …] [--due YYYY-MM-DD|none]"
  echo "  /goals <agent> rm <id> [-y]                 $(hf_t "delete it (asks first unless -y)" "borrarla (pregunta antes salvo -y)")"
  hf_dim "$(hf_t "Categories:" "Categorías:") $HF_TABS_GOAL_CATEGORIES"
  hf_dim "$(hf_t "<id>: the short id the list shows. In a conversation, /goals works on that agent." "<id>: el id corto que muestra la lista. En una conversación, /goals usa ese agente.")"
  echo ""
}

hf_goals_cmd() {
  local agent="" status=tracking json=0 yes=0 sub="" pos=()
  local title="" note="" category="" due="" plan=false set=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --done) status=done ;;
      --dropped) status=dropped ;;
      --all) status=all ;;
      --tracking) status=tracking ;;
      --json) json=1 ;;
      -y|--yes) yes=1 ;;
      --plan) plan=true ;;
      --title) title="${2:-}"; set="$set,title"; shift ;;
      --note|--detail) note="${2:-}"; set="$set,note"; shift ;;
      --category|-c) category="${2:-}"; set="$set,category"; shift ;;
      --due) due="${2:-}"; set="$set,due"; shift ;;
      -h|--help) sub=help ;;
      --) shift; while [ $# -gt 0 ]; do pos+=("$1"); shift; done; break ;;
      *)
        if [ -z "$agent" ] && [ -z "$sub" ] && [ "$1" = help ]; then sub=help
        elif [ -z "$agent" ]; then agent="$1"
        elif [ -z "$sub" ]; then sub="$1"
        else pos+=("$1"); fi ;;
    esac
    shift
  done
  [ "$sub" = help ] && { hf_goals_help; return 0; }
  hf_auth_ok || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  case "$sub" in ""|list|ls|add|new|done|complete|drop|rm|del|delete|remove|edit) ;;
    *) hf_err "$(hf_t "Unknown subcommand '$sub' — see: hiveflow goals help" "Subcomando desconocido '$sub' — mira: hiveflow goals help")"; return 1 ;;
  esac
  _hf_goals_check_category "$category" || return 1
  _hf_goals_check_due "$due" || return 1
  local need_id=""
  case "$sub" in done|complete|drop|rm|del|delete|remove|edit) need_id=1 ;; esac
  if [ -n "$need_id" ] && [ -z "${pos[0]:-}" ]; then
    hf_err "$(hf_t "Usage: hiveflow goals <agent> $sub <id> — see: hiveflow goals help" "Uso: hiveflow goals <agente> $sub <id> — mira: hiveflow goals help")"; return 1
  fi
  _hf_tabs_agent "$agent" goals || return 1
  case "$sub" in
    ""|list|ls)    hf_goals_list "$status" "$json" ;;
    add|new)       hf_goals_add "${title:-${pos[*]:-}}" "$note" "$category" "$due" "$plan" ;;
    done|complete) hf_goals_patch "${pos[0]}" '{"status":"done"}' "$(hf_t "Done" "Completada")" ;;
    drop)          hf_goals_patch "${pos[0]}" '{"status":"dropped"}' "$(hf_t "No longer tracking" "Ya no se sigue")" ;;
    rm|del|delete|remove) hf_goals_rm "${pos[0]}" "$yes" ;;
    edit)          hf_goals_edit "${pos[0]}" "$title" "$note" "$category" "$due" "${set#,}" ;;
  esac
}

# ── Daily review (proactive) ─────────────────────────────────────────────────

# IANA zone of this machine: $TZ, /etc/localtime (macOS and most Linux), /etc/timezone.
hf_local_timezone() {
  local tz="${TZ:-}" link
  tz="${tz#:}"
  case "$tz" in */*) printf '%s' "$tz"; return 0 ;; esac
  link="$(readlink /etc/localtime 2>/dev/null)"
  case "$link" in *zoneinfo/*) printf '%s' "${link##*zoneinfo/}"; return 0 ;; esac
  [ -r /etc/timezone ] && { head -n 1 /etc/timezone; return 0; }
  command -v timedatectl >/dev/null 2>&1 && timedatectl show -p Timezone --value 2>/dev/null
}

# Prints {enabled, hour, timezone, lastRunAt, nextRunAt, billing} (JSON on stdin).
_hf_proactive_print() {
  jq -r --arg on "$(hf_t "on" "activada")" --arg off "$(hf_t "off" "apagada")" \
    --arg title "$(hf_t "Ideas every morning" "Ideas cada mañana")" \
    --arg incl "$(hf_t "included in your plan" "incluido en tu plan")" --arg cred "$(hf_t "uses credits" "usa créditos")" \
    --arg last "$(hf_t "last run" "última")" --arg next "$(hf_t "next" "siguiente")" '
    "  " + $title + ": " + (if .enabled then $on else $off end) +
    " · " + ((.hour // 8) | tostring | if length < 2 then "0" + . else . end) + ":00" +
    (if (.timezone // "") != "" then " (" + .timezone + ")" else "" end) +
    (if .billing == "included" then " · " + $incl elif .billing == "credits" then " · " + $cred else "" end),
    (if (.lastRunAt // "") != "" or (.nextRunAt // "") != "" then
      "  " + ([(if (.lastRunAt // "") != "" then $last + " " + (.lastRunAt | .[0:16] | sub("T"; " ")) else empty end),
               (if .enabled and (.nextRunAt // "") != "" then $next + " " + (.nextRunAt | .[0:16] | sub("T"; " ")) else empty end)] | join(" · "))
     else empty end)'
}

hf_proactive_cmd() {
  local agent="" enabled="" hour="" sub="" tz body
  while [ $# -gt 0 ]; do
    case "$1" in
      on|enable|true) enabled=true ;;
      off|disable|false) enabled=false ;;
      --hour) hour="${2:-}"; shift ;;
      --hour=*) hour="${1#--hour=}" ;;
      -h|--help) sub=help ;;
      *) if [ -z "$agent" ] && [ "$1" = help ]; then sub=help
         elif [ -z "$agent" ]; then agent="$1"
         else hf_err "$(hf_t "Unexpected argument '$1' — see: hiveflow proactive help" "Argumento inesperado '$1' — mira: hiveflow proactive help")"; return 1; fi ;;
    esac
    shift
  done
  if [ "$sub" = help ]; then
    echo ""
    echo -e "  ${HF_C_BOLD}$(hf_t "Daily review: ideas every morning" "Revisión diaria: ideas cada mañana")${HF_C_RESET}"
    echo "  /proactive <agent>                 $(hf_t "show it, with what is pending in Feed, Ideas and Goals" "verla, con lo pendiente en Feed, Ideas y Goals")"
    echo "  /proactive <agent> on|off [--hour H]  $(hf_t "turn it on/off, at hour H (0-23, your time zone)" "encenderla/apagarla, a la hora H (0-23, tu zona horaria)")"
    echo ""
    return 0
  fi
  hf_auth_ok || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  if [ -n "$hour" ]; then
    case "$hour" in ''|*[!0-9]*) hour=x ;; esac
    if [ "$hour" = x ] || [ "$hour" -gt 23 ]; then hf_err "$(hf_t "--hour must be 0-23" "--hour debe ser 0-23")"; return 1; fi
    hour=$((10#$hour))
  fi
  _hf_tabs_agent "$agent" proactive || return 1
  if [ -z "$enabled$hour" ]; then
    _hf_tabs_req GET "agents/$HF_TAB_ID/spaces" || { _hf_tabs_fail; return 1; }
    echo ""
    echo -e "  ${HF_C_BOLD}🤖 $HF_TAB_NAME · $(hf_t "daily review" "revisión diaria")${HF_C_RESET}"
    printf '%s' "$HF_MEM_BODY" | jq -c '.data.proactive // {}' | _hf_proactive_print
    hf_dim "$(printf '%s' "$HF_MEM_BODY" | jq -r --arg unread "$(hf_t "unread" "sin leer")" --arg new "$(hf_t "new" "nuevas")" --arg tr "$(hf_t "tracking" "en seguimiento")" '
      "Feed: \(.data.feedUnread // 0) " + $unread + " · Ideas: \(.data.ideasNew // 0) " + $new + " · Goals: \(.data.goalsTracking // 0) " + $tr
      + (if .data.mail != null then " · Mail: \(.data.mail.unread // 0) " + $unread else "" end)')"
    hf_dim "$(_hf_tabs_hint proactive) on|off --hour H"
    echo ""
    return 0
  fi
  tz="$(hf_local_timezone)"
  body="$(jq -cn --arg e "$enabled" --arg h "$hour" --arg tz "$tz" '
    (if $e != "" then {enabled: ($e == "true")} else {} end) + (if $h != "" then {hour: ($h | tonumber)} else {} end)
    + (if $tz != "" then {timezone: $tz} else {} end)')"
  _hf_tabs_req PATCH "agents/$HF_TAB_ID/proactive" "$body" || { _hf_tabs_fail; return 1; }
  hf_ok "$(hf_t "Updated" "Actualizado") 🤖 $HF_TAB_NAME"
  printf '%s' "$HF_MEM_BODY" | jq -c '.data // {}' | _hf_proactive_print
}
