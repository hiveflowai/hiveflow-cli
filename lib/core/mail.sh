#!/usr/bin/env bash
# ── /mail — an agent's own email address ─────────────────────────────────────
# Each agent can have an address (<handle>@in.hiveflow.ai): it receives mail,
# sends it, and can take orders by email from trusted senders. Owner only.
#
#   hiveflow mail <agent> [--sent] [--unread] [--limit N] [--before <cursor>] [--json]
#   hiveflow mail <agent> read <id>                 text only (HTML is never rendered); marks it read
#   hiveflow mail <agent> send --to a@b [--to …] [--cc …] --subject "…" [--body "…" | stdin]
#   hiveflow mail <agent> reply <id> [--all] ["text…" | stdin]
#   hiveflow mail <agent> unread <id>               mark it unread again
#   hiveflow mail <agent> rm <id> [-y]
#   hiveflow mail <agent> setup [handle] [-y]       claim the address (permanent: it can never be changed)
#   hiveflow mail <agent> on|off
#   hiveflow mail <agent> wake trusted|all          who can give it orders by email
#   hiveflow mail <agent> trust [add|rm|verify] …   trusted senders (add asks for the 6-digit code)
#
# <id>: the short id the list shows (or the full id / any unique start or end of it).
# Inside a conversation (/agents <name>) /mail works on that agent.
# Bash 3.2 (macOS). Only curl + jq; reuses memory.sh and tabs.sh.

# Explains a failed mail request on stderr.
_hf_mail_fail() {
  local msg
  msg="$(printf '%s' "$HF_MEM_BODY" | jq -r '.message // .error // empty' 2>/dev/null)"
  if [ "$HF_MEM_CODE" = 409 ] && [ "$(printf '%s' "$HF_MEM_BODY" | jq -r '.code // empty' 2>/dev/null)" = handle_locked ]; then
    _hf_mail_locked
    return 1
  fi
  case "$HF_MEM_CODE" in
    409) hf_err "$(hf_t "That address is already taken" "Esa dirección ya está ocupada")"; [ -n "$msg" ] && hf_dim "$msg" ;;
    429) hf_err "$(hf_t "Daily sending limit reached — try again tomorrow" "Límite diario de envíos alcanzado — intenta mañana")"; [ -n "$msg" ] && hf_dim "$msg" ;;
    503) hf_err "$(hf_t "Sending is not available yet" "El envío todavía no está disponible")" ;;
    502) hf_err "$(hf_t "Could not send the email" "No se pudo enviar el correo")"; [ -n "$msg" ] && hf_dim "$msg" ;;
    404)
      if [ -z "$msg" ]; then
        hf_err "$(hf_t "This backend does not support agent mail yet (HTTP 404)" "Este backend aún no soporta el correo de agentes (HTTP 404)")"
      else
        _hf_tabs_fail
      fi ;;
    *) _hf_tabs_fail ;;
  esac
  return 1
}

# The address is permanent: "The address of <agent> is permanent: <address>."
# Takes it from HF_MAIL or, if unknown (e.g. claimed meanwhile), reads the settings again.
_hf_mail_locked() {
  local addr; addr="$(printf '%s' "${HF_MAIL:-}" | jq -r '.address // empty' 2>/dev/null)"
  if [ -z "$addr" ] && _hf_tabs_req GET "agents/$HF_TAB_ID/mail"; then
    addr="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.address // empty' 2>/dev/null)"
  fi
  hf_err "$(hf_t "The address of $HF_TAB_NAME is permanent: ${addr:-?}." "La dirección de $HF_TAB_NAME es permanente: ${addr:-?}.")"
}

# Is there someone to answer a confirmation? (a function so the tests can stub it)
_hf_mail_tty() { [ -t 0 ]; }

_hf_mail_mb() { awk -v b="${1:-0}" 'BEGIN { m = b / 1048576; if (m < 10) printf "%.1f", m; else printf "%d", m }'; }
_hf_mail_size() { awk -v b="${1:-0}" 'BEGIN { if (b >= 1048576) printf "%.1f MB", b/1048576; else if (b >= 1024) printf "%d KB", b/1024; else printf "%d B", b }'; }

# Reads the settings into HF_MAIL (JSON of .data).
_hf_mail_settings() {
  _hf_tabs_req GET "agents/$HF_TAB_ID/mail" || { _hf_mail_fail; return 1; }
  HF_MAIL="$(printf '%s' "$HF_MEM_BODY" | jq -c '.data // {}')"
}

# Header: address · usage · sent today (settings JSON in HF_MAIL).
_hf_mail_header() {
  local addr; addr="$(printf '%s' "$HF_MAIL" | jq -r '.address // empty')"
  echo ""
  if [ -z "$addr" ]; then
    echo -e "  ${HF_C_BOLD}Mail · 🤖 $HF_TAB_NAME${HF_C_RESET}"
    local sug; sug="$(printf '%s' "$HF_MAIL" | jq -r '(.suggestedHandle // "") + "@" + (.domain // "in.hiveflow.ai")')"
    hf_dim "$(hf_t "$HF_TAB_NAME has no email address yet. Suggested: $sug" "$HF_TAB_NAME aún no tiene correo. Sugerida: $sug")"
    hf_dim "$(hf_t "Create it:" "Créala:") $(_hf_tabs_hint mail) setup [handle] $(hf_t "(permanent: it can't be changed later)" "(permanente: no se podrá cambiar después)")"
    echo ""
    return 1
  fi
  local used quota mb qgb
  used="$(printf '%s' "$HF_MAIL" | jq -r '.usage.usedBytes // 0')"
  quota="$(printf '%s' "$HF_MAIL" | jq -r '.usage.quotaBytes // 0')"
  mb="$(_hf_mail_mb "$used")"
  qgb="$(awk -v b="$quota" 'BEGIN { g = b / 1073741824; if (g == int(g)) printf "%d", g; else printf "%.1f", g }')"
  echo -e "  ${HF_C_BOLD}✉ $addr${HF_C_RESET} ${HF_C_DIM}· 🤖 $HF_TAB_NAME$(printf '%s' "$HF_MAIL" | jq -r --arg off " · $(hf_t "off" "apagado")" 'if .enabled == false then $off else "" end')${HF_C_RESET}"
  hf_dim "$(printf '%s' "$HF_MAIL" | jq -r --arg mb "$mb" --arg gb "$qgb" --arg of "$(hf_t "of" "de")" \
    --arg sent "$(hf_t "sent today" "enviados hoy")" --arg unread "$(hf_t "unread" "sin leer")" '
    "\($mb) MB \($of) \($gb) GB · \($sent) \(.sending.sentToday // 0)/\(.sending.perDay // "?") · \(.unread // 0) \($unread)"')"
}

# Message list (JSON array on stdin) → rows.
_hf_mail_rows() {
  jq -r --arg unv "$(hf_t "unverified" "no verificado")" '
    def who: if (.name // "") != "" then .name else (.address // "?") end;
    .[] |
    "\u001e" + (.shortId // ((.id // "") | .[-6:])) + "\t" +
    (if .read == false then "●" else "" end) + "\t" +
    ((if .direction == "out" then "↗ " + ((.to // []) | map(who) | join(", "))
      else (.from // {} | who) end) + " — " + ((.subject // "") | if . == "" then "(no subject)" else . end) | gsub("[\t\n]"; " ")) + "\t" +
    ([((.receivedAt // "") | .[0:16] | sub("T"; " ")),
      (if (.attachmentCount // 0) > 0 then "📎\(.attachmentCount)" else empty end),
      (if .direction != "out" and .trusted == false then $unv else empty end)] | map(select(. != "")) | join(" · ")) + "\t0" +
    (if (.snippet // "") != "" then "\n" + ((.snippet // "") | gsub("\n"; " ") | .[0:140]) else "" end)' |
  _hf_tabs_render
}

hf_mail_list() {
  local folder="$1" unread="$2" limit="$3" before="$4" json="$5" q n next
  _hf_mail_settings || return 1
  if [ "$json" != 1 ]; then _hf_mail_header || return 0; fi
  q="folder=$folder&limit=$limit"
  [ "$unread" = 1 ] && q="$q&unreadOnly=true"
  [ -n "$before" ] && q="$q&before=$(jq -rn --arg b "$before" '$b | @uri')"
  _hf_tabs_req GET "agents/$HF_TAB_ID/mail/messages?$q" || { _hf_mail_fail; return 1; }
  [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data'; return 0; }
  n="$(printf '%s' "$HF_MEM_BODY" | jq '(.data.messages // []) | length')"
  echo ""
  if [ "$folder" = sent ]; then echo -e "  ${HF_C_BOLD}$(hf_t "Sent" "Enviados")${HF_C_RESET} ${HF_C_DIM}(${n:-0})${HF_C_RESET}"
  else echo -e "  ${HF_C_BOLD}$(hf_t "Inbox" "Bandeja")${HF_C_RESET} ${HF_C_DIM}(${n:-0})${HF_C_RESET}"; fi
  if [ "${n:-0}" = 0 ]; then
    hf_dim "$(hf_t "Nothing here." "No hay nada aquí.")"
  else
    printf '%s' "$HF_MEM_BODY" | jq -c '.data.messages // []' | _hf_mail_rows
  fi
  echo ""
  next="$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.nextBefore // empty')"
  [ -n "$next" ] && hf_dim "$(hf_t "More:" "Más:") $(_hf_tabs_hint mail)$([ "$folder" = sent ] && printf ' --sent') --before $next"
  hf_dim "$(_hf_tabs_hint mail) read <id> · reply <id> \"…\" · send --to … --subject \"…\" · --sent · settings: $(_hf_tabs_hint mail) trust | wake | on | off"
  echo ""
}

# Short id / prefix / suffix → full message id (looks in the inbox and in sent).
_hf_mail_resolve() {
  local ref="$1" all="[]" f ids n
  if printf '%s' "$ref" | grep -Eq '^[0-9a-fA-F]{24}$'; then printf '%s' "$ref"; return 0; fi
  for f in inbox sent; do
    _hf_tabs_req GET "agents/$HF_TAB_ID/mail/messages?folder=$f&limit=100" || { _hf_mail_fail; return 1; }
    all="$(jq -cn --argjson a "$all" --argjson b "$(printf '%s' "$HF_MEM_BODY" | jq -c '.data.messages // []')" '$a + $b')"
  done
  ids="$(printf '%s' "$all" | jq -r --arg r "$ref" '
    ($r | ascii_downcase) as $l |
    (map(select(.id == $r or .shortId == $r)) | map(.id)) as $exact |
    if ($exact | length) > 0 then $exact[0]
    else .[] | select(($l | length) >= 3 and (((.id // "") | ascii_downcase) as $i | ($i | startswith($l)) or ($i | endswith($l)))) | .id end' | sort -u)"
  n="$(printf '%s' "$ids" | grep -c .)"
  [ "${n:-0}" = 0 ] && { hf_err "$(hf_t "No email with id '$ref'" "No hay un correo con id '$ref'")"; return 1; }
  [ "$n" -gt 1 ] && { hf_err "$(hf_t "'$ref' matches $n emails — use more characters" "'$ref' coincide con $n correos — usa más caracteres")"; return 1; }
  printf '%s' "$ids"
}

hf_mail_read() {
  local ref="$1" json="$2" mid m text
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> read <id>" "Uso: hiveflow mail <agente> read <id>")"; return 1; }
  mid="$(_hf_mail_resolve "$ref")" || return 1
  _hf_tabs_req GET "agents/$HF_TAB_ID/mail/messages/$mid" || { _hf_mail_fail; return 1; }
  [ "$json" = 1 ] && { printf '%s\n' "$HF_MEM_BODY" | jq '.data | del(.html)'; return 0; }
  m="$(printf '%s' "$HF_MEM_BODY" | jq -c '.data')"
  echo ""
  echo -e "  ${HF_C_BOLD}$(printf '%s' "$m" | jq -r '(.subject // "") | if . == "" then "(no subject)" else . end')${HF_C_RESET}"
  printf '%s' "$m" | jq -r --arg from "$(hf_t "From" "De")" --arg to "$(hf_t "To" "Para")" --arg date "$(hf_t "Date" "Fecha")" \
    --arg unv "$(hf_t "unverified sender" "remitente no verificado")" --arg by "$(hf_t "sent by" "enviado por")" '
    def who: if (.name // "") != "" then "\(.name) <\(.address)>" else (.address // "?") end;
    "  \($from): \(.from | who)" + (if .direction != "out" and .trusted == false then "  (" + $unv + ")" else "" end),
    "  \($to): \((.to // []) | map(who) | join(", "))",
    (if ((.cc // []) | length) > 0 then "  Cc: \(.cc | map(who) | join(", "))" else empty end),
    "  \($date): \((.receivedAt // "") | .[0:16] | sub("T"; " "))" + (if (.sentBy // null) != null then " · " + $by + " " + .sentBy else "" end)' |
  while IFS= read -r line; do echo -e "${HF_C_DIM}${line}${HF_C_RESET}"; done
  echo ""
  text="$(printf '%s' "$m" | jq -r '.text // ""')"
  if [ -z "$text" ] && [ -n "$(printf '%s' "$m" | jq -r '.html // ""')" ]; then
    # HTML-only email: never rendered, only its text (tags removed).
    hf_dim "$(hf_t "(HTML-only email: showing its text)" "(correo solo en HTML: se muestra su texto)")"
    text="$(printf '%s' "$m" | jq -r '.html | gsub("<(script|style)[^>]*>[\\s\\S]*?</(script|style)>"; ""; "i")
      | gsub("<(br|/p|/div|/li|/tr|/h[1-6])[^>]*>"; "\n"; "i") | gsub("<[^>]*>"; "")
      | gsub("&nbsp;"; " ") | gsub("&lt;"; "<") | gsub("&gt;"; ">") | gsub("&quot;"; "\"") | gsub("&#39;"; "\u0027") | gsub("&amp;"; "&")
      | gsub("\n[ \t]*(\n[ \t]*)+"; "\n\n") | ltrimstr("\n")')"
  fi
  printf '%s\n' "$text" | while IFS= read -r line; do echo "     $(hf_linkify "$line")"; done
  local na; na="$(printf '%s' "$m" | jq '(.attachments // []) | length')"
  if [ "${na:-0}" -gt 0 ]; then
    echo ""
    echo -e "  ${HF_C_BOLD}$(hf_t "Attachments" "Adjuntos")${HF_C_RESET} ${HF_C_DIM}($(hf_t "links valid for 15 min" "enlaces válidos 15 min"))${HF_C_RESET}"
    printf '%s' "$m" | jq -r '(.attachments // [])[] | "\(.index // 0)\t\(.filename // "file")\t\(.contentType // "")\t\(.size // 0)\t\(.url // "")"' |
    while IFS=$'\t' read -r idx fname ctype size url; do
      echo -e "     📎 [$idx] ${HF_C_BOLD}$fname${HF_C_RESET} ${HF_C_DIM}$ctype · $(_hf_mail_size "$size")${HF_C_RESET}"
      echo "         $(hf_link "$url" "$url")"
    done
  fi
  echo ""
  hf_dim "$(_hf_tabs_hint mail) reply $(printf '%s' "$m" | jq -r '.shortId // (.id | .[-6:])') [--all] \"…\" · unread · rm"
  echo ""
}

# Text from the argument, or from stdin when it is not a terminal.
_hf_mail_text() {
  if [ -n "$1" ]; then printf '%s' "$1"; return 0; fi
  [ -t 0 ] && return 0
  cat
}

hf_mail_send() {
  local to="$1" cc="$2" subject="$3" body="$4" text sent
  if [ -z "$to" ] || [ -z "$subject" ]; then
    hf_err "$(hf_t "Usage: hiveflow mail <agent> send --to a@b [--to …] [--cc …] --subject \"…\" [--body \"…\" | stdin]" "Uso: hiveflow mail <agente> send --to a@b [--to …] [--cc …] --subject \"…\" [--body \"…\" | stdin]")"; return 1
  fi
  text="$(_hf_mail_text "$body")"
  [ -z "$text" ] && { hf_err "$(hf_t "The email has no text: --body \"…\" or pipe it in" "El correo no tiene texto: --body \"…\" o pásalo por stdin")"; return 1; }
  _hf_tabs_req POST "agents/$HF_TAB_ID/mail/send" "$(jq -cn --arg to "$to" --arg cc "$cc" --arg s "$subject" --arg t "$text" '
    {to: ($to | split("\n") | map(select(. != "")))} + (if $cc != "" then {cc: ($cc | split("\n") | map(select(. != "")))} else {} end)
    + {subject: $s, text: $t}')" || { _hf_mail_fail; return 1; }
  sent="$(printf '%s' "$HF_MEM_BODY" | jq -r '"\((.data.to // []) | map(.address) | join(", ")) [\(.data.shortId // ((.data.id // "") | .[-6:]))]"')"
  hf_ok "$(hf_t "Sent to" "Enviado a") $sent"
}

hf_mail_reply() {
  local ref="$1" all="$2" body="$3" mid text
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> reply <id> [--all] \"text…\"" "Uso: hiveflow mail <agente> reply <id> [--all] \"texto…\"")"; return 1; }
  text="$(_hf_mail_text "$body")"
  [ -z "$text" ] && { hf_err "$(hf_t "The reply has no text" "La respuesta no tiene texto")"; return 1; }
  mid="$(_hf_mail_resolve "$ref")" || return 1
  _hf_tabs_req POST "agents/$HF_TAB_ID/mail/send" "$(jq -cn --arg m "$mid" --arg t "$text" --argjson all "$all" \
    '{replyToMessageId: $m, text: $t} + (if $all then {replyAll: true} else {} end)')" || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "Reply sent to" "Respuesta enviada a") $(printf '%s' "$HF_MEM_BODY" | jq -r '((.data.to // []) + (.data.cc // [])) | map(.address) | join(", ")')"
}

hf_mail_unread() {
  local ref="$1" mid
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> unread <id>" "Uso: hiveflow mail <agente> unread <id>")"; return 1; }
  mid="$(_hf_mail_resolve "$ref")" || return 1
  _hf_tabs_req PATCH "agents/$HF_TAB_ID/mail/messages/$mid" '{"read":false}' || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "Marked unread" "Marcado como no leído"): $(printf '%s' "$HF_MEM_BODY" | jq -r '.data.subject // ""')"
}

hf_mail_rm() {
  local ref="$1" yes="$2" mid subject=""
  [ -z "$ref" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> rm <id> [-y]" "Uso: hiveflow mail <agente> rm <id> [-y]")"; return 1; }
  mid="$(_hf_mail_resolve "$ref")" || return 1
  if [ "$yes" != 1 ]; then
    _hf_tabs_req GET "agents/$HF_TAB_ID/mail/messages?folder=inbox&limit=100" && subject="$(printf '%s' "$HF_MEM_BODY" | jq -r --arg m "$mid" '(.data.messages // [])[] | select(.id == $m) | .subject')"
    _hf_tabs_confirm "$(hf_t "Delete the email \"${subject:-$ref}\"?" "¿Borrar el correo \"${subject:-$ref}\"?")" || return 1
  fi
  _hf_tabs_req DELETE "agents/$HF_TAB_ID/mail/messages/$mid" || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "Email deleted" "Correo borrado") ($(_hf_mail_size "$(printf '%s' "$HF_MEM_BODY" | jq -r '.data.freedBytes // 0')") $(hf_t "freed" "liberados"))"
}

# PATCH the settings and print the header again. $1 JSON, $2 ok message.
_hf_mail_patch() {
  _hf_tabs_req PATCH "agents/$HF_TAB_ID/mail" "$1" || { _hf_mail_fail; return 1; }
  HF_MAIL="$(printf '%s' "$HF_MEM_BODY" | jq -c '.data // {}')"
  hf_ok "$2"
}

# Claims the address. It is permanent: once created it can't be changed or reused,
# so it asks first (s/N on a terminal; without one, --yes is required).
hf_mail_setup() {
  local handle="$1" yes="$2" addr sug cur warn
  _hf_mail_settings || return 1
  addr="$(printf '%s' "$HF_MAIL" | jq -r '.address // empty')"
  cur="$(printf '%s' "$HF_MAIL" | jq -r '.handle // empty')"
  sug="$(printf '%s' "$HF_MAIL" | jq -r '.suggestedHandle // empty')"
  handle="${handle%%@*}"
  if [ -n "$addr" ]; then
    [ -z "$cur" ] && cur="${addr%%@*}"
    if [ -n "$handle" ] && [ "$handle" != "$cur" ]; then
      _hf_mail_locked
      return 1
    fi
    _hf_mail_header
    hf_dim "$(hf_t "This address is permanent: it can't be changed later." "La dirección es permanente: no se podrá cambiar después.")"
    echo ""
    return 0
  fi
  if [ -z "$handle" ]; then
    handle="$sug"
    [ -z "$handle" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> setup <handle>" "Uso: hiveflow mail <agente> setup <nombre>")"; return 1; }
  fi
  warn="$(hf_t "This address is permanent: it can't be changed later." "La dirección es permanente: no se podrá cambiar después.")"
  if [ "$yes" != 1 ]; then
    if ! _hf_mail_tty; then
      hf_err "$warn"
      hf_dim "$(hf_t "To confirm without a terminal: $(_hf_tabs_hint mail) setup $handle --yes" "Para confirmar sin terminal: $(_hf_tabs_hint mail) setup $handle --yes")"
      return 1
    fi
    hf_warn "$warn"
    _hf_tabs_confirm "$(hf_t "Create $handle@$(printf '%s' "$HF_MAIL" | jq -r '.domain // "in.hiveflow.ai"') for $HF_TAB_NAME?" "¿Crear $handle@$(printf '%s' "$HF_MAIL" | jq -r '.domain // "in.hiveflow.ai"') para $HF_TAB_NAME?")" || return 1
  fi
  _hf_tabs_req PATCH "agents/$HF_TAB_ID/mail" "$(jq -cn --arg h "$handle" '{handle: $h}')" || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "Address ready" "Dirección lista"): $(printf '%s' "$HF_MEM_BODY" | jq -r '.data.address // empty')"
  hf_dim "$(hf_t "Only your verified emails can give it orders by email (see: $(_hf_tabs_hint mail) trust)." "Solo tus correos verificados pueden darle órdenes por correo (mira: $(_hf_tabs_hint mail) trust).")"
}

hf_mail_trust_list() {
  _hf_mail_settings || return 1
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "Trusted senders" "Remitentes de confianza")${HF_C_RESET} ${HF_C_DIM}· 🤖 $HF_TAB_NAME · $(printf '%s' "$HF_MAIL" | jq -r --arg t "$(hf_t "orders by email: only trusted senders" "órdenes por correo: solo remitentes de confianza")" --arg a "$(hf_t "orders by email: anyone" "órdenes por correo: cualquiera")" 'if .wakeOn == "all" then $a else $t end')${HF_C_RESET}"
  printf '%s' "$HF_MAIL" | jq -r --arg acc "$(hf_t "your account · can't be removed" "tu cuenta · no se puede quitar")" \
    --arg ver "$(hf_t "verified" "verificado")" --arg pend "$(hf_t "waiting for the code until" "esperando el código hasta")" '
    ((.trustedSenders // [])[] | "  ✓ \(.email)  (" + (if .source == "account" then $acc else $ver + " " + ((.verifiedAt // "") | .[0:10]) end) + ")"),
    ((.pendingSenders // [])[] | "  … \(.email)  (" + $pend + " " + ((.expiresAt // "") | .[0:16] | sub("T"; " ")) + ")")'
  echo ""
  hf_dim "$(_hf_tabs_hint mail) trust add <email> · trust rm <email> · wake trusted|all"
  echo ""
}

hf_mail_trust_verify() {
  local email="$1" code="$2"
  case "$code" in [0-9][0-9][0-9][0-9][0-9][0-9]) ;; *) hf_err "$(hf_t "The code has 6 digits" "El código tiene 6 dígitos")"; return 1 ;; esac
  _hf_tabs_req POST "agents/$HF_TAB_ID/mail/trusted-senders/verify" "$(jq -cn --arg e "$email" --arg c "$code" '{email: $e, code: $c}')" || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "$email is now a trusted sender" "$email ya es remitente de confianza")"
}

hf_mail_trust_add() {
  local email="$1" code="$2"
  case "$email" in *@*.*) ;; *) hf_err "$(hf_t "Usage: hiveflow mail <agent> trust add <email> [--code 123456]" "Uso: hiveflow mail <agente> trust add <email> [--code 123456]")"; return 1 ;; esac
  _hf_tabs_req POST "agents/$HF_TAB_ID/mail/trusted-senders" "$(jq -cn --arg e "$email" '{email: $e}')" || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "We sent a 6-digit code to $email" "Enviamos un código de 6 dígitos a $email")"
  if [ -z "$code" ]; then
    printf '  %s' "$(hf_t "Code: " "Código: ")" >&2
    read -r code || code=""
    code="${code// /}"
  fi
  if [ -z "$code" ]; then
    hf_dim "$(hf_t "When you have it:" "Cuando lo tengas:") $(_hf_tabs_hint mail) trust verify $email <code>"
    return 0
  fi
  hf_mail_trust_verify "$email" "$code"
}

hf_mail_trust_rm() {
  local email="$1"
  [ -z "$email" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> trust rm <email>" "Uso: hiveflow mail <agente> trust rm <email>")"; return 1; }
  _hf_tabs_req DELETE "agents/$HF_TAB_ID/mail/trusted-senders/$(jq -rn --arg e "$email" '$e | @uri')" || { _hf_mail_fail; return 1; }
  hf_ok "$(hf_t "$email removed from trusted senders" "$email quitado de los remitentes de confianza")"
}

hf_mail_help() {
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "Mail: your agent's own email address" "Mail: el correo propio de tu agente")${HF_C_RESET}"
  hf_dim "$(hf_t "It receives and sends email, and takes orders by email from your trusted senders. Only for the agent's owner." "Recibe y envía correos, y acepta órdenes por correo de tus remitentes de confianza. Solo para el dueño del agente.")"
  echo ""
  echo "  /mail <agent> [--sent] [--unread] [--limit N]   $(hf_t "inbox (or sent), with address, storage used and sends today" "bandeja (o enviados), con dirección, espacio usado y envíos de hoy")"
  echo "  /mail <agent> read <id>                         $(hf_t "read it (text only) and its attachments' links" "leerlo (solo texto) y los enlaces de sus adjuntos")"
  echo "  /mail <agent> send --to a@b [--to …] [--cc …] --subject \"…\" [--body \"…\" | stdin]"
  echo "  /mail <agent> reply <id> [--all] \"…\"           $(hf_t "reply (--all: to everyone)" "responder (--all: a todos)")"
  echo "  /mail <agent> unread <id> · rm <id> [-y]        $(hf_t "mark unread · delete" "marcar no leído · borrar")"
  echo "  /mail <agent> setup [handle] [--yes]            $(hf_t "create its address (permanent: it can't be changed later)" "crear su dirección (permanente: no se podrá cambiar después)")"
  echo "  /mail <agent> on|off                            $(hf_t "turn its mail on or off" "encender o apagar su correo")"
  echo "  /mail <agent> wake trusted|all                  $(hf_t "who can give it orders by email (trusted is recommended)" "quién puede darle órdenes por correo (trusted es lo recomendado)")"
  echo "  /mail <agent> trust [add|rm|verify] <email>     $(hf_t "trusted senders; add sends a 6-digit code to that email" "remitentes de confianza; add manda un código de 6 dígitos a ese correo")"
  hf_dim "$(hf_t "<id>: the short id the list shows. In a conversation, /mail works on that agent." "<id>: el id corto que muestra la lista. En una conversación, /mail usa ese agente.")"
  echo ""
}

hf_mail_cmd() {
  local agent="" sub="" folder=inbox unread=0 limit=20 before="" json=0 yes=0 all=false
  local to="" cc="" subject="" body="" code="" pos=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --sent) folder=sent ;;
      --inbox) folder=inbox ;;
      --unread) unread=1 ;;
      --limit|-n) limit="${2:-}"; shift ;;
      --before) before="${2:-}"; shift ;;
      --json) json=1 ;;
      -y|--yes) yes=1 ;;
      --all) all=true ;;
      --to) to="$to${2:-}"$'\n'; shift ;;
      --cc) cc="$cc${2:-}"$'\n'; shift ;;
      --subject|-s) subject="${2:-}"; shift ;;
      --body|-b) body="${2:-}"; shift ;;
      --code) code="${2:-}"; shift ;;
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
  [ "$sub" = help ] && { hf_mail_help; return 0; }
  hf_auth_ok || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  case "$limit" in ''|*[!0-9]*) hf_err "$(hf_t "--limit must be a number" "--limit debe ser un número")"; return 1 ;; esac
  case "$sub" in
    ""|list|ls|inbox|read|show|open|send|new|reply|unread|rm|del|delete|remove|setup|address|on|off|wake|trust) ;;
    *) hf_err "$(hf_t "Unknown subcommand '$sub' — see: hiveflow mail help" "Subcomando desconocido '$sub' — mira: hiveflow mail help")"; return 1 ;;
  esac
  _hf_tabs_agent "$agent" mail || return 1
  case "$sub" in
    ""|list|ls|inbox) hf_mail_list "$folder" "$unread" "$limit" "$before" "$json" ;;
    read|show|open)   hf_mail_read "${pos[0]:-}" "$json" ;;
    send|new)         hf_mail_send "$to" "$cc" "$subject" "${body:-${pos[*]:-}}" ;;
    reply)            hf_mail_reply "${pos[0]:-}" "$all" "${body:-${pos[*]:1}}" ;;
    unread)           hf_mail_unread "${pos[0]:-}" ;;
    rm|del|delete|remove) hf_mail_rm "${pos[0]:-}" "$yes" ;;
    setup|address)    hf_mail_setup "${pos[0]:-}" "$yes" ;;
    on|off)
      local v=true; [ "$sub" = off ] && v=false
      _hf_mail_patch "{\"enabled\":$v}" "$(if [ "$v" = true ]; then hf_t "Mail on for 🤖 $HF_TAB_NAME" "Correo encendido para 🤖 $HF_TAB_NAME"; else hf_t "Mail off for 🤖 $HF_TAB_NAME (it stops receiving)" "Correo apagado para 🤖 $HF_TAB_NAME (deja de recibir)"; fi)" ;;
    wake)
      case "${pos[0]:-}" in
        trusted) _hf_mail_patch '{"wakeOn":"trusted"}' "$(hf_t "Only your trusted senders can give it orders by email" "Solo tus remitentes de confianza pueden darle órdenes por correo")" ;;
        all)     _hf_mail_patch '{"wakeOn":"all"}' "$(hf_t "Anyone can give it orders by email" "Cualquiera puede darle órdenes por correo")" && \
                 hf_warn "$(hf_t "Careful: any email that reaches it can make it act. 'trusted' is safer." "Cuidado: cualquier correo que le llegue puede hacerlo actuar. 'trusted' es más seguro.")" ;;
        *) hf_err "$(hf_t "Usage: hiveflow mail <agent> wake trusted|all" "Uso: hiveflow mail <agente> wake trusted|all")"; return 1 ;;
      esac ;;
    trust)
      case "${pos[0]:-}" in
        ""|list|ls) hf_mail_trust_list ;;
        add)        hf_mail_trust_add "${pos[1]:-}" "$code" ;;
        verify)     [ -z "${pos[1]:-}" ] && { hf_err "$(hf_t "Usage: hiveflow mail <agent> trust verify <email> <code>" "Uso: hiveflow mail <agente> trust verify <email> <código>")"; return 1; }
                    hf_mail_trust_verify "${pos[1]}" "${pos[2]:-$code}" ;;
        rm|del|remove) hf_mail_trust_rm "${pos[1]:-}" ;;
        *) hf_err "$(hf_t "Usage: hiveflow mail <agent> trust [add|rm|verify] <email>" "Uso: hiveflow mail <agente> trust [add|rm|verify] <email>")"; return 1 ;;
      esac ;;
  esac
}
