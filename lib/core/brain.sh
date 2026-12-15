#!/usr/bin/env bash
# ── hiveflow brain — the organization's Brain ────────────────────────────────
# Markdown notes with [[wikilinks]], backlinks, search and a graph. Notes are
# shared with the organization unless they are private (only you see them).
# Slugs use "/" for folders: clients/acme, processes/onboarding…
#
#   hiveflow brain ls [folder] [--tag t] [--private|--org] [--limit N] [--cursor C] [--json]
#   hiveflow brain search <text> [--limit N] [--json]
#   hiveflow brain read <slug> [--private|--org] [--raw] [--json]
#   hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private|--org] [--append]
#   hiveflow brain rm <slug> [--private|--org] [-y]
#   hiveflow brain graph [--private|--org] [--json]
#
# read/write/rm without --private/--org: the backend uses the note that slug
# names (your private one first, then the organization's); write creates an
# organization note when there is none.
#
# Skills: the backend shows every skill you see in Skills as a read-only note in
# skills/ ({source: "skill", skillId, skillKind, readOnly: true}, tags [skill,
# kind]). ls/search/graph mark them, read says how to edit them (the Skills app,
# ${HIVEFLOW_APP_URL:-https://app.hiveflow.ai}/dashboard/skills?edit=<id>), and
# write/rm on one answer 409 brain.read_only_skill, shown as a plain error.
#
# API: ${HIVEFLOW_API_URL}/api/brain/… (notes, search, graph). Answers may come
# wrapped in {success, data} or bare; both work. Org: the active one of your
# account; HIVEFLOW_ORG_ID=<id> picks another. Requests go through _hf_mem_req
# (memory.sh). Bash 3.2 (macOS), curl + jq.

# {success, data} → data; a bare answer stays as is.
_HF_BRAIN_UNWRAP='if type == "object" and has("data") and (.data | type) == "object" then .data else . end'

# A slug for the URL: no leading/trailing "/", each folder segment @uri-encoded.
_hf_brain_path() {
  jq -rn --arg s "$1" '$s | sub("^/+"; "") | sub("/+$"; "") | split("/") | map(@uri) | join("/")'
}

# jq helpers for skills (needs --arg sk / --arg sbrand, see _hf_brain_jq):
# isskill, the [skill] label and the tags without the [skill, kind] the backend adds.
_HF_BRAIN_DEFS='def isskill: (.source // "") == "skill";
  def skilllabel: if .skillKind == "brand" then $sbrand else $sk end;
  def ntags: if isskill then ((.tags // []) - ["skill", (.skillKind // "")]) else (.tags // []) end;
  def nt: if (ntags | length) > 0 then " · #" + (ntags | join(" #")) else "" end;'

# _hf_brain_jq <filter> [jq options…]: jq with the skill helpers and labels.
_hf_brain_jq() {
  local f="$1"; shift
  jq "$@" --arg sk "[skill]" --arg sbrand "$(hf_t "[brand skill]" "[skill de marca]")" "$_HF_BRAIN_DEFS $f"
}

# Where a skill is edited: the Skills app of the web app.
_hf_brain_skills_url() {
  local u="${HIVEFLOW_APP_URL:-https://app.hiveflow.ai}"
  printf '%s/dashboard/skills%s' "${u%/}" "${1:+?edit=$1}"
}

_hf_brain_fail() {
  # 409 brain.read_only_skill: write/rm on a skill (or under skills/)
  if [ "$HF_MEM_CODE" = "409" ] && [ "$(printf '%s' "$HF_MEM_BODY" | jq -r '.code // empty' 2>/dev/null)" = "brain.read_only_skill" ]; then
    local sid sslug
    sid="$(printf '%s' "$HF_MEM_BODY" | jq -r '.skillId // empty' 2>/dev/null)"
    sslug="$(printf '%s' "$HF_MEM_BODY" | jq -r '.slug // empty' 2>/dev/null)"
    [ -z "$sslug" ] && sslug="${HF_BRAIN_SLUG:-}"
    if [ -n "$sid" ]; then
      hf_err "$(hf_t "$sslug is a skill: skills are read-only in the Brain" "$sslug es una skill: las skills son de solo lectura en el Cerebro")"
      hf_dim "$(hf_t "Edit it in the Skills app: $(_hf_brain_skills_url "$sid")" "Edítala en la app Skills: $(_hf_brain_skills_url "$sid")")"
    else
      hf_err "$(hf_t "The skills/ folder is read-only: it holds the organization's skills" "La carpeta skills/ es de solo lectura: ahí están las skills de la organización")"
      hf_dim "$(hf_t "Create the skill in the Skills app ($(_hf_brain_skills_url)) or save the note in another folder" "Crea la skill en la app Skills ($(_hf_brain_skills_url)) o guarda la nota en otra carpeta")"
    fi
    return 1
  fi
  if [ "$HF_MEM_CODE" = "404" ] && [ -z "$(printf '%s' "$HF_MEM_BODY" | jq -r '.message // .error // empty' 2>/dev/null)" ]; then
    hf_err "$(hf_t "This backend does not have the Brain yet (HTTP 404)" "Este backend aún no tiene el Cerebro (HTTP 404)")"
    return 1
  fi
  _hf_mem_fail "$@"
}

hf_brain_ls() {
  local folder="$1" scope="$2" limit="$3" cursor="$4" json="$5" tag="${6:-}" q data
  q="$(jq -rn --arg f "$folder" --arg s "$scope" --arg l "$limit" --arg c "$cursor" --arg t "$tag" '
    [ (if $f != "" then "folder=" + ($f | @uri) else empty end),
      (if $t != "" then "tag=" + ($t | @uri) else empty end),
      "scope=" + (if $s != "" then $s else "all" end),
      "limit=" + (if $l != "" then $l else "50" end),
      (if $c != "" then "cursor=" + ($c | @uri) else empty end) ] | join("&")')"
  _hf_mem_req GET "brain/notes?$q" || { _hf_brain_fail; return 1; }
  data="$(printf '%s' "$HF_MEM_BODY" | jq -c "$_HF_BRAIN_UNWRAP" 2>/dev/null)"
  [ "$json" = 1 ] && { printf '%s\n' "$data" | jq '.'; return 0; }
  echo ""
  if [ -n "$folder" ]; then
    echo -e "  ${HF_C_BOLD}$(hf_t "Brain" "Cerebro") · $folder/${HF_C_RESET}"
  else
    echo -e "  ${HF_C_BOLD}$(hf_t "Brain" "Cerebro")${HF_C_RESET}"
  fi
  echo ""
  local n; n="$(printf '%s' "$data" | jq -r '(.notes // []) | length')"
  if [ "${n:-0}" = "0" ]; then
    hf_dim "$(hf_t "No notes yet — write one: hiveflow brain write <slug> --file note.md" "Aún no hay notas — escribe una: hiveflow brain write <slug> --file nota.md")"
    echo ""
    return 0
  fi
  printf '%s' "$data" | _hf_brain_jq '
    (.notes // [])[] |
    "  " + (.slug // "?") + (if (.title // "") != "" and .title != .slug then " — " + .title else "" end) +
    " · " + ((.updatedAt // "") | .[0:10]) +
    (if isskill then " · " + skilllabel else "" end) +
    (if .visibility == "private" then " · " + $priv else "" end) + nt' -r --arg priv "$(hf_t "private" "privada")"
  echo ""
  local k; k="$(printf '%s' "$data" | _hf_brain_jq '(.notes // []) | map(select(isskill)) | length' -r)"
  if [ "${k:-0}" != "0" ]; then
    hf_dim "$((n - k)) $(hf_t "notes" "notas") · $k skills"
  else
    hf_dim "$n $(hf_t "notes" "notas")"
  fi
  local next; next="$(printf '%s' "$data" | jq -r '.nextCursor // empty')"
  if [ -n "$next" ]; then
    hf_dim "$(hf_t "More: hiveflow brain ls${folder:+ $folder} --cursor $next" "Más: hiveflow brain ls${folder:+ $folder} --cursor $next")"
  fi
  echo ""
}

hf_brain_search() {
  local text="$1" limit="$2" json="$3" data
  [ -z "$text" ] && { hf_err "$(hf_t "Usage: hiveflow brain search <text>" "Uso: hiveflow brain search <texto>")"; return 1; }
  _hf_mem_req GET "brain/search?$(jq -rn --arg q "$text" --arg l "$limit" '"q=" + ($q | @uri) + "&limit=" + (if $l != "" then $l else "20" end)')" \
    || { _hf_brain_fail; return 1; }
  data="$(printf '%s' "$HF_MEM_BODY" | jq -c "$_HF_BRAIN_UNWRAP" 2>/dev/null)"
  [ "$json" = 1 ] && { printf '%s\n' "$data" | jq '.'; return 0; }
  local n; n="$(printf '%s' "$data" | jq -r '(.results // []) | length')"
  echo ""
  if [ "${n:-0}" = "0" ]; then
    hf_dim "$(hf_t "Nothing in the Brain matches \"$text\"" "Nada en el Cerebro coincide con \"$text\"")"
    echo ""
    return 0
  fi
  printf '%s' "$data" | _hf_brain_jq '
    (.results // [])[] |
    "  " + (.slug // "?") + (if (.title // "") != "" and .title != .slug then " — " + .title else "" end) +
    (if isskill then " · " + skilllabel else "" end) +
    (if (.snippet // "") != "" then "\n     " + (.snippet | gsub("[\t\n\r]+"; " ")) else "" end)' -r
  echo ""
  hf_dim "$n $(hf_t "results" "resultados")"
  echo ""
}

hf_brain_read() {
  local slug="$1" scope="$2" raw="$3" json="$4" data q=""
  [ -z "$slug" ] && { hf_err "$(hf_t "Usage: hiveflow brain read <slug> [--private]" "Uso: hiveflow brain read <slug> [--private]")"; return 1; }
  [ -n "$scope" ] && q="?scope=$scope"
  _hf_mem_req GET "brain/notes/$(_hf_brain_path "$slug")$q" || { _hf_brain_fail; return 1; }
  data="$(printf '%s' "$HF_MEM_BODY" | jq -c "$_HF_BRAIN_UNWRAP" 2>/dev/null)"
  [ "$json" = 1 ] && { printf '%s\n' "$data" | jq '.'; return 0; }
  if [ "$raw" = 1 ]; then printf '%s\n' "$data" | jq -r '.note.body // ""'; return 0; fi
  echo ""
  echo -e "  ${HF_C_BOLD}$(printf '%s' "$data" | jq -r '.note.title // .note.slug // "?"')${HF_C_RESET}"
  hf_dim "$(printf '%s' "$data" | _hf_brain_jq '
    .note | (.slug // "?") + (if isskill then " · " + (if .skillKind == "brand" then $robrand else $ro end) else "" end) +
    " · " + (if .visibility == "private" then $priv else $org end) +
    (if (.updatedAt // "") != "" then " · " + $upd + " " + (.updatedAt | .[0:10]) else "" end) + nt' -r \
    --arg priv "$(hf_t "private" "privada")" --arg org "$(hf_t "organization" "organización")" --arg upd "$(hf_t "updated" "actualizada")" \
    --arg ro "$(hf_t "skill, read-only" "skill, solo lectura")" --arg robrand "$(hf_t "brand skill, read-only" "skill de marca, solo lectura")")"
  if printf '%s' "$data" | jq -e '(.note.source // "") == "skill"' >/dev/null 2>&1; then
    local sid; sid="$(printf '%s' "$data" | jq -r '.note.skillId // empty')"
    hf_dim "$(hf_t "Edit it in the Skills app: $(_hf_brain_skills_url "$sid")" "Edítala en la app Skills: $(_hf_brain_skills_url "$sid")")"
  fi
  echo ""
  printf '%s\n' "$data" | jq -r '.note.body // ""'
  echo ""
  local links back
  links="$(printf '%s' "$data" | jq -r '(.note.links // []) | join(", ")')"
  back="$(printf '%s' "$data" | _hf_brain_jq '(.backlinks // []) | map(.slug + (if (.title // "") != "" and .title != .slug then " (" + .title + ")" else "" end) +
    (if isskill then " " + $sk else "" end)) | join(", ")' -r)"
  [ -n "$links" ] && hf_dim "$(hf_t "Links" "Enlaces"): $links"
  [ -n "$back" ] && hf_dim "$(hf_t "Backlinks" "Enlazada desde"): $back"
  [ -n "$links$back" ] && echo ""
  return 0
}

hf_brain_write() {
  local slug="$1" file="$2" title="$3" tags="$4" scope="$5" append="${6:-0}" tmp body vis=""
  [ -z "$slug" ] && { hf_err "$(hf_t "Usage: hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private]" "Uso: hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private]")"; return 1; }
  # Without --private/--org the backend picks the existing note (private first), else a new org note.
  case "$scope" in private|org) vis="$scope" ;; esac
  tmp="$(mktemp)"
  if [ -n "$file" ] && [ "$file" != "-" ]; then
    [ -f "$file" ] || { rm -f "$tmp"; hf_err "$(hf_t "File not found: $file" "No existe el archivo: $file")"; return 1; }
    cat "$file" > "$tmp"
  elif [ "$file" = "-" ] || [ ! -t 0 ]; then
    cat > "$tmp"
  else
    rm -f "$tmp"
    hf_err "$(hf_t "Give the note with --file <path> or on stdin (e.g. echo \"…\" | hiveflow brain write $slug)" "Pasa la nota con --file <ruta> o por stdin (p. ej. echo \"…\" | hiveflow brain write $slug)")"
    return 1
  fi
  if [ ! -s "$tmp" ]; then
    rm -f "$tmp"; hf_err "$(hf_t "The note is empty" "La nota está vacía")"; return 1
  fi
  if [ "$(wc -c < "$tmp" | tr -d ' ')" -gt 204800 ]; then
    rm -f "$tmp"; hf_err "$(hf_t "The note is over 200 KB" "La nota pasa de 200 KB")"; return 1
  fi
  body="$(jq -cn --rawfile b "$tmp" --arg t "$title" --arg tags "$tags" --arg v "$vis" --arg a "$append" '
    (if $t != "" then {title: $t} else {} end) + {body: $b} +
    (if $tags != "" then {tags: ($tags | split(",") | map(gsub("^\\s+|\\s+$"; "")) | map(select(. != "")))} else {} end) +
    (if $v != "" then {visibility: $v} else {} end) + (if $a == "1" then {append: true} else {} end)')"
  rm -f "$tmp"
  HF_BRAIN_SLUG="$slug"
  _hf_mem_req PUT "brain/notes/$(_hf_brain_path "$slug")" "$body" || { _hf_brain_fail; return 1; }
  local saved saved_vis
  saved="$(printf '%s' "$HF_MEM_BODY" | jq -r "$_HF_BRAIN_UNWRAP | (.note // .) | .slug // empty" 2>/dev/null)"
  saved_vis="$(printf '%s' "$HF_MEM_BODY" | jq -r "$_HF_BRAIN_UNWRAP | (.note // .) | .visibility // empty" 2>/dev/null)"
  if [ "$append" = 1 ]; then
    hf_ok "$(hf_t "Appended to ${saved:-$slug}" "Agregado a ${saved:-$slug}")$([ "${saved_vis:-$vis}" = private ] && hf_t " (private)" " (privada)")"
  elif [ "${saved_vis:-$vis}" = private ]; then
    hf_ok "$(hf_t "Saved ${saved:-$slug} (private)" "Guardada ${saved:-$slug} (privada)")"
  else
    hf_ok "$(hf_t "Saved ${saved:-$slug}" "Guardada ${saved:-$slug}")"
  fi
}

hf_brain_rm() {
  local slug="$1" scope="$2" yes="$3" q=""
  [ -z "$slug" ] && { hf_err "$(hf_t "Usage: hiveflow brain rm <slug> [--private|--org] [-y]" "Uso: hiveflow brain rm <slug> [--private|--org] [-y]")"; return 1; }
  # Without --private/--org the backend deletes the note that slug names (private first).
  case "$scope" in private|org) q="?scope=$scope" ;; esac
  if [ "$yes" != 1 ]; then
    local ans=""
    read -r -p "  $(hf_t "Delete note $slug? [y/N] " "¿Borrar la nota $slug? [s/N] ")" ans || ans=""
    case "$ans" in y|Y|yes|s|S|si|sí) ;; *) hf_dim "$(hf_t "Cancelled" "Cancelado")"; return 1 ;; esac
  fi
  HF_BRAIN_SLUG="$slug"
  _hf_mem_req DELETE "brain/notes/$(_hf_brain_path "$slug")$q" || { _hf_brain_fail; return 1; }
  hf_ok "$(hf_t "Note $slug deleted" "Nota $slug borrada")"
}

hf_brain_graph() {
  local scope="$1" json="$2" data q=""
  [ -n "$scope" ] && q="?scope=$scope"
  _hf_mem_req GET "brain/graph$q" || { _hf_brain_fail; return 1; }
  data="$(printf '%s' "$HF_MEM_BODY" | jq -c "$_HF_BRAIN_UNWRAP" 2>/dev/null)"
  [ "$json" = 1 ] && { printf '%s\n' "$data" | jq '.'; return 0; }
  local head
  head="$(printf '%s' "$data" | _hf_brain_jq '
    (.nodes // []) as $n | ($n | map(select(isskill)) | length) as $k |
    $title + " · \(($n | length) - $k) " + $notes + (if $k > 0 then " · \($k) skills" else "" end) +
    " · \((.edges // []) | length) " + $links +
    " · \($n | map(.folder // "") | map(select(. != "")) | unique | length) " + $folders' -r \
    --arg title "$(hf_t "Brain graph" "Grafo del cerebro")" --arg notes "$(hf_t "notes" "notas")" \
    --arg links "$(hf_t "links" "enlaces")" --arg folders "$(hf_t "folders" "carpetas")")"
  echo ""
  echo -e "  ${HF_C_BOLD}${head}${HF_C_RESET}"
  echo ""
  printf '%s' "$data" | _hf_brain_jq '
    (.nodes // []) as $n |
    ($n | map(.folder // "") | group_by(.) | map({f: .[0], c: length}) | sort_by(-.c, .f)) as $fs |
    if ($n | length) == 0 then "  " + $empty else
      ("  " + $most),
      ($n | map(select((.degree // 0) > 0)) | sort_by(-(.degree // 0), .id) | .[0:10][] |
        "    " + .id + (if (.title // "") != "" and .title != .id then " — " + .title else "" end) + " (\(.degree))" +
        (if isskill then " · " + skilllabel else "" end)),
      "",
      ("  " + $orph + ": \($n | map(select((.degree // 0) == 0)) | length)"),
      ("  " + $fl + ": " + ($fs | map((if .f == "" then $root else .f end) + " (\(.c))") | join(", ")))
    end' -r \
    --arg most "$(hf_t "Most connected" "Más conectadas")" --arg orph "$(hf_t "Orphans (no links in or out)" "Huérfanas (sin enlaces)")" \
    --arg fl "$(hf_t "Folders" "Carpetas")" --arg root "$(hf_t "(root)" "(raíz)")" --arg empty "$(hf_t "The Brain is empty" "El cerebro está vacío")"
  if printf '%s' "$data" | jq -e '.truncated == true' >/dev/null 2>&1; then
    echo ""
    hf_dim "$(hf_t "The graph is truncated (only the most recent notes)" "El grafo viene recortado (solo las notas más recientes)")"
  fi
  echo ""
}

hf_brain_help() {
  echo ""
  echo -e "  ${HF_C_BOLD}$(hf_t "The organization's Brain" "El cerebro de la organización")${HF_C_RESET}"
  hf_dim "$(hf_t "Markdown notes with [[links]], shared with your organization (or private with --private). \"/\" in a slug is a folder." "Notas markdown con [[enlaces]], compartidas con tu organización (o privadas con --private). \"/\" en un slug es una carpeta.")"
  echo ""
  echo "  hiveflow brain ls [folder] [--tag t]  $(hf_t "list notes (all, one folder or one tag)" "lista las notas (todas, de una carpeta o de un tag)")"
  echo "  hiveflow brain search <text>          $(hf_t "full-text search with snippets" "búsqueda de texto con fragmentos")"
  echo "  hiveflow brain read <slug>            $(hf_t "a note with its links and backlinks (--raw: body only)" "una nota con sus enlaces y backlinks (--raw: solo el cuerpo)")"
  echo "  hiveflow brain write <slug> [--file f | stdin] [--title t] [--tags a,b] [--private] [--append]"
  echo "                                        $(hf_t "create or replace a note (--append: add to its end)" "crea o reemplaza una nota (--append: agrega al final)")"
  echo "  hiveflow brain rm <slug> [--private] [-y]   $(hf_t "delete a note (asks first unless -y)" "borra una nota (pregunta antes salvo -y)")"
  echo "  hiveflow brain graph                  $(hf_t "graph summary: notes, links, hubs, orphans, folders" "resumen del grafo: notas, enlaces, centrales, huérfanas, carpetas")"
  echo ""
  echo "  --private / --org   $(hf_t "only your private notes / only the organization's (read, write, rm: which note)" "solo tus notas privadas / solo las de la organización (read, write, rm: cuál nota)")"
  echo "  --limit N           $(hf_t "ls and search: how many" "ls y search: cuántas")"
  echo "  --json              $(hf_t "raw JSON" "JSON tal cual")"
  hf_dim "$(hf_t "Organization: your active one; HIVEFLOW_ORG_ID=<id> picks another." "Organización: la activa; HIVEFLOW_ORG_ID=<id> elige otra.")"
  hf_dim "$(hf_t "skills/ holds your skills [skill], read-only: edit them in the Skills app." "skills/ tiene tus skills [skill], de solo lectura: edítalas en la app Skills.")"
  echo ""
}

# hf_brain_cmd <sub> [args…]
hf_brain_cmd() {
  local sub="" scope="" yes=0 json=0 raw=0 append=0 limit="" cursor="" file="" title="" tags="" tag="" pos=()
  HF_BRAIN_SLUG=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --private) scope=private ;;
      --org) scope=org ;;
      --scope) scope="${2:-}"; shift ;;
      --scope=*) scope="${1#--scope=}" ;;
      --limit|-n) limit="${2:-}"; shift ;;
      --limit=*) limit="${1#--limit=}" ;;
      --cursor) cursor="${2:-}"; shift ;;
      --file|-f) file="${2:-}"; shift ;;
      --file=*) file="${1#--file=}" ;;
      --title|-t) title="${2:-}"; shift ;;
      --title=*) title="${1#--title=}" ;;
      --tags) tags="${2:-}"; shift ;;
      --tag) tag="${2:-}"; shift ;;
      --tag=*) tag="${1#--tag=}" ;;
      --append|-a) append=1 ;;
      --tags=*) tags="${1#--tags=}" ;;
      -y|--yes) yes=1 ;;
      --json) json=1 ;;
      --raw) raw=1 ;;
      -h|--help) sub=help ;;
      --) shift; while [ $# -gt 0 ]; do pos+=("$1"); shift; done; break ;;
      *) if [ -z "$sub" ]; then sub="$1"; else pos+=("$1"); fi ;;
    esac
    shift
  done
  case "$scope" in ""|all|org|private) ;; *) hf_err "$(hf_t "Scope must be all, org or private (got '$scope')" "El alcance debe ser all, org o private (llegó '$scope')")"; return 1 ;; esac
  if [ -n "$limit" ] && ! printf '%s' "$limit" | grep -Eq '^[0-9]+$'; then
    hf_err "$(hf_t "--limit must be a number" "--limit debe ser un número")"; return 1
  fi
  [ -z "$sub" ] && sub=help
  hf_auth_ok || [ "$sub" = help ] || { hf_err "$(hf_t "Not authenticated: run 'hiveflow' and log in." "No autenticado: ejecuta 'hiveflow' y haz login.")"; return 1; }
  case "$sub" in
    ls|list)       hf_brain_ls "${pos[0]:-}" "$scope" "$limit" "$cursor" "$json" "$tag" ;;
    search|find)   hf_brain_search "${pos[*]:-}" "$limit" "$json" ;;
    read|show|cat) hf_brain_read "${pos[0]:-}" "$scope" "$raw" "$json" ;;
    write|put)     hf_brain_write "${pos[0]:-}" "$file" "$title" "$tags" "$scope" "$append" ;;
    rm|del|delete|remove) hf_brain_rm "${pos[0]:-}" "$scope" "$yes" ;;
    graph)         hf_brain_graph "$scope" "$json" ;;
    help)          hf_brain_help ;;
    *) hf_err "$(hf_t "Unknown subcommand '$sub' — see: hiveflow brain help" "Subcomando desconocido '$sub' — mira: hiveflow brain help")"; return 1 ;;
  esac
}
