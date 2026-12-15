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

_hf_brain_fail() {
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
  printf '%s' "$data" | jq -r --arg priv "$(hf_t "private" "privada")" '
    (.notes // [])[] |
    "  " + (.slug // "?") + (if (.title // "") != "" and .title != .slug then " — " + .title else "" end) +
    " · " + ((.updatedAt // "") | .[0:10]) +
    (if .visibility == "private" then " · " + $priv else "" end) +
    (if ((.tags // []) | length) > 0 then " · #" + ((.tags // []) | join(" #")) else "" end)'
  echo ""
  hf_dim "$n $(hf_t "notes" "notas")"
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
  printf '%s' "$data" | jq -r '
    (.results // [])[] |
    "  " + (.slug // "?") + (if (.title // "") != "" and .title != .slug then " — " + .title else "" end) +
    (if (.snippet // "") != "" then "\n     " + (.snippet | gsub("[\t\n\r]+"; " ")) else "" end)'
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
  hf_dim "$(printf '%s' "$data" | jq -r --arg priv "$(hf_t "private" "privada")" --arg org "$(hf_t "organization" "organización")" \
    --arg upd "$(hf_t "updated" "actualizada")" '
    .note | (.slug // "?") + " · " + (if .visibility == "private" then $priv else $org end) +
    (if (.updatedAt // "") != "" then " · " + $upd + " " + (.updatedAt | .[0:10]) else "" end) +
    (if ((.tags // []) | length) > 0 then " · #" + ((.tags // []) | join(" #")) else "" end)')"
  echo ""
  printf '%s\n' "$data" | jq -r '.note.body // ""'
  echo ""
  local links back
  links="$(printf '%s' "$data" | jq -r '(.note.links // []) | join(", ")')"
  back="$(printf '%s' "$data" | jq -r '(.backlinks // []) | map(.slug + (if (.title // "") != "" and .title != .slug then " (" + .title + ")" else "" end)) | join(", ")')"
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
  head="$(printf '%s' "$data" | jq -r --arg title "$(hf_t "Brain graph" "Grafo del cerebro")" --arg notes "$(hf_t "notes" "notas")" \
    --arg links "$(hf_t "links" "enlaces")" --arg folders "$(hf_t "folders" "carpetas")" '
    (.nodes // []) as $n |
    $title + " · \($n | length) " + $notes + " · \((.edges // []) | length) " + $links +
    " · \($n | map(.folder // "") | map(select(. != "")) | unique | length) " + $folders')"
  echo ""
  echo -e "  ${HF_C_BOLD}${head}${HF_C_RESET}"
  echo ""
  printf '%s' "$data" | jq -r \
    --arg most "$(hf_t "Most connected" "Más conectadas")" --arg orph "$(hf_t "Orphans (no links in or out)" "Huérfanas (sin enlaces)")" \
    --arg fl "$(hf_t "Folders" "Carpetas")" --arg root "$(hf_t "(root)" "(raíz)")" --arg empty "$(hf_t "The Brain is empty" "El cerebro está vacío")" '
    (.nodes // []) as $n |
    ($n | map(.folder // "") | group_by(.) | map({f: .[0], c: length}) | sort_by(-.c, .f)) as $fs |
    if ($n | length) == 0 then "  " + $empty else
      ("  " + $most),
      ($n | map(select((.degree // 0) > 0)) | sort_by(-(.degree // 0), .id) | .[0:10][] |
        "    " + .id + (if (.title // "") != "" and .title != .id then " — " + .title else "" end) + " (\(.degree))"),
      "",
      ("  " + $orph + ": \($n | map(select((.degree // 0) == 0)) | length)"),
      ("  " + $fl + ": " + ($fs | map((if .f == "" then $root else .f end) + " (\(.c))") | join(", ")))
    end'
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
  echo ""
}

# hf_brain_cmd <sub> [args…]
hf_brain_cmd() {
  local sub="" scope="" yes=0 json=0 raw=0 append=0 limit="" cursor="" file="" title="" tags="" tag="" pos=()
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
