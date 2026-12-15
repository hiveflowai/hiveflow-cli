#!/bin/bash
#
# lib/core/brain.sh (hiveflow brain) contra un backend falso local
# (rust/tests/parity/cases/account/servers/brain.py, el mismo que usa el port de Rust).
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
source "$REPO_ROOT/lib/core/i18n.sh"
source "$REPO_ROOT/lib/core/ui.sh"
source "$REPO_ROOT/lib/core/memory.sh"
source "$REPO_ROOT/lib/core/brain.sh"
HF_LANG=en
HF_C_BOLD="" HF_C_RESET="" HF_C_DIM="" HF_C_GREEN="" HF_C_RED="" HF_C_CYAN="" HF_C_YELLOW=""

TMP=$(mktemp -d)
SERVER_PID=""
trap '[ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null; rm -rf "$TMP"' EXIT INT TERM
hf_auth_token() { printf '%s' "${FAKE_TOKEN-hf_test}"; }
hf_auth_ok() { [ -n "$(hf_auth_token)" ]; }

python3 "$REPO_ROOT/rust/tests/parity/cases/account/servers/brain.py" "$TMP/port" "$TMP/requests.jsonl" &
SERVER_PID=$!
for _ in $(seq 1 50); do [ -s "$TMP/port" ] && break; sleep 0.1; done
export HIVEFLOW_API_URL="http://127.0.0.1:$(cat "$TMP/port")"

PASS=0; FAIL=0
check() { if [ "$2" = "$3" ]; then echo "  PASS: $1"; PASS=$((PASS+1)); else echo "  FAIL: $1 (expected '$2', got '$3')"; FAIL=$((FAIL+1)); fi; }
has() { if printf '%s' "$3" | grep -qF -- "$2"; then echo "  PASS: $1"; PASS=$((PASS+1)); else echo "  FAIL: $1 (no '$2' in: $3)"; FAIL=$((FAIL+1)); fi; }
hasnt() { if printf '%s' "$3" | grep -qF -- "$2"; then echo "  FAIL: $1 (unexpected '$2' in: $3)"; FAIL=$((FAIL+1)); else echo "  PASS: $1"; PASS=$((PASS+1)); fi; }
run() { OUT=$(hf_brain_cmd "$@" 2>&1 </dev/null); RC=$?; }
last() { tail -n 1 "$TMP/requests.jsonl" | jq -r "$1"; }

# ── ls ──
run ls
check "ls exit code" "0" "$RC"
check "ls asks every scope" "GET /api/brain/notes?scope=all&limit=50" "$(last '.method + " " + .path')"
check "sends the bearer token" "Bearer hf_test" "$(last .auth)"
check "no org header by default" "null" "$(last .org)"
has "ls shows slug and title" "clients/acme — Acme · 2026-12-01 · #client" "$OUT"
has "ls marks private notes" "ideas — Ideas · 2026-12-03 · private" "$OUT"
has "ls counts notes and skills apart" "4 notes · 2 skills" "$OUT"
has "ls marks a skill (no [skill, kind] tags)" "skills/pitch-deck — Pitch deck · 2026-11-20 · [skill]
" "$OUT"
has "ls marks a brand skill" "skills/brand-voice — Brand voice · 2026-11-15 · [brand skill] · private" "$OUT"
hasnt "ls hides the skill tags" "#skill" "$OUT"
run ls clients
check "ls folder" "/api/brain/notes?folder=clients&scope=all&limit=50" "$(last .path)"
has "ls folder title" "Brain · clients/" "$OUT"
hasnt "ls folder filters" "people/ana" "$OUT"
run ls --tag client
check "ls --tag" "/api/brain/notes?tag=client&scope=all&limit=50" "$(last .path)"
run ls --private --limit 1
check "ls --private --limit" "/api/brain/notes?scope=private&limit=1" "$(last .path)"
run ls --limit 2
has "ls shows the next cursor" "More: hiveflow brain ls --cursor c2" "$OUT"
run ls --cursor c2
check "ls --cursor" "/api/brain/notes?scope=all&limit=50&cursor=c2" "$(last .path)"
run ls --json
check "ls --json unwraps data" "clients/acme" "$(printf '%s' "$OUT" | jq -r '.notes[0].slug')"
check "ls --json keeps the skill fields" 'skill sk0000000000000000000001 instructions true ["skill","instructions"]' \
  "$(printf '%s' "$OUT" | jq -r '.notes[] | select(.slug == "skills/pitch-deck") | "\(.source) \(.skillId) \(.skillKind) \(.readOnly) \(.tags | tojson)"')"
run ls skills
hasnt "ls of a folder with only skills has no 0 notes line" "4 notes" "$OUT"
has "ls skills folder counts" "0 notes · 2 skills" "$OUT"
run ls --limit abc
check "ls bad limit" "1" "$RC"
run ls --scope everything
check "bad scope" "1" "$RC"
HIVEFLOW_ORG_ID=org123 run ls
check "HIVEFLOW_ORG_ID sends the org header" "org123" "$(last .org)"

# ── search ──
run search new clients
check "search exit code" "0" "$RC"
check "search encodes the query" "/api/brain/search?q=new%20clients&limit=20" "$(last .path)"
has "search result" "processes/onboarding — Onboarding" "$OUT"
has "search snippet" "     Steps for new clients." "$OUT"
has "search count" "1 results" "$OUT"
run search warm
has "search marks a skill" "skills/brand-voice — Brand voice · [brand skill]" "$OUT"
run search warm --json
check "search --json keeps the skill fields" "skill brand" "$(printf '%s' "$OUT" | jq -r '.results[0] | "\(.source) \(.skillKind)"')"
run search zzz
has "search with no hits" 'Nothing in the Brain matches "zzz"' "$OUT"
run search
check "search needs text" "1" "$RC"

# ── read ──
run read processes/onboarding
check "read exit code" "0" "$RC"
check "read keeps folders in the path" "GET /api/brain/notes/processes/onboarding" "$(last '.method + " " + .path')"
has "read title" "Onboarding" "$OUT"
has "read meta" "processes/onboarding · organization · updated 2026-12-01" "$OUT"
has "read body" "Steps for new clients. Owner: [[people/ana]]." "$OUT"
has "read links" "Links: people/ana" "$OUT"
has "read backlinks" "Backlinks: clients/acme (Acme)" "$OUT"
run read clients/acme
has "read marks backlinks from skills" "Backlinks: skills/pitch-deck (Pitch deck) [skill]" "$OUT"
hasnt "read of a note has no skill line" "Skills app" "$OUT"
run read skills/pitch-deck
check "read skill exit code" "0" "$RC"
has "read skill header says read-only" "skills/pitch-deck · skill, read-only · organization · updated 2026-11-20" "$OUT"
has "read skill says where to edit it" "Edit it in the Skills app: https://app.hiveflow.ai/dashboard/skills?edit=sk0000000000000000000001" "$OUT"
has "read skill body" "How to build a pitch deck" "$OUT"
HIVEFLOW_APP_URL=http://localhost:3000/ run read skills/brand-voice
has "read brand skill + HIVEFLOW_APP_URL" "skills/brand-voice · brand skill, read-only · private" "$OUT"
has "HIVEFLOW_APP_URL" "http://localhost:3000/dashboard/skills?edit=sk0000000000000000000002" "$OUT"
HF_LANG=es run read skills/pitch-deck
has "read skill in Spanish" "skill, solo lectura" "$OUT"
has "read skill edit in Spanish" "Edítala en la app Skills" "$OUT"
run read skills/pitch-deck --json
check "read --json keeps readOnly" "true" "$(printf '%s' "$OUT" | jq -r '.note.readOnly')"
run read processes/onboarding --raw
check "read --raw prints only the body" "Steps for new clients. Owner: [[people/ana]]." "$OUT"
run read ideas --private
check "read --private" "/api/brain/notes/ideas?scope=private" "$(last .path)"
run read "/clients/acme/" --json
check "read trims slashes, --json" "Acme" "$(printf '%s' "$OUT" | jq -r '.note.title')"
run read "Mi nota"
check "read encodes segments" "/api/brain/notes/Mi%20nota" "$(last .path)"
check "read missing note" "1" "$RC"
has "read 404 message" "Note not found" "$OUT"
run read
check "read needs a slug" "1" "$RC"

# ── write ──
printf '# Pricing\nSee [[clients/acme]].\n' > "$TMP/note.md"
run write sales/pricing --file "$TMP/note.md" --title Pricing --tags "sales, money"
check "write exit code" "0" "$RC"
check "write PUTs the note" "PUT /api/brain/notes/sales/pricing" "$(last '.method + " " + .path')"
check "write body (no visibility: the backend picks the note)" '{"title":"Pricing","body":"# Pricing\nSee [[clients/acme]].\n","tags":["sales","money"]}' "$(last '.body | tojson')"
has "write confirms" "Saved sales/pricing" "$OUT"
OUT=$(printf 'from stdin' | hf_brain_cmd write "Diario Personal" --private 2>&1); RC=$?
check "write from stdin" "0" "$RC"
check "write stdin body" '{"body":"from stdin","visibility":"private"}' "$(last '.body | tojson')"
has "write uses the slug the backend returns" "Saved diario-personal (private)" "$OUT"
run write sales/x --file "$TMP/nope.md"
check "write missing file" "1" "$RC"
has "write missing file message" "File not found" "$OUT"
: > "$TMP/empty.md"
run write sales/x --file "$TMP/empty.md"
check "write empty note" "1" "$RC"
head -c 204801 /dev/zero | tr '\0' a > "$TMP/big.md"
run write sales/x --file "$TMP/big.md"
check "write over 200 KB" "1" "$RC"
has "write size message" "over 200 KB" "$OUT"
run write
check "write needs a slug" "1" "$RC"
OUT=$(printf 'x' | hf_brain_cmd write skills/pitch-deck 2>&1); RC=$?
check "write on a skill fails" "1" "$RC"
check "write on a skill sent the PUT" "PUT /api/brain/notes/skills/pitch-deck" "$(last '.method + " " + .path')"
has "write on a skill: clear message" "skills/pitch-deck is a skill: skills are read-only in the Brain" "$OUT"
has "write on a skill: where to edit it" "Edit it in the Skills app: https://app.hiveflow.ai/dashboard/skills?edit=sk0000000000000000000001" "$OUT"
hasnt "write on a skill: no raw backend message" "update_skill" "$OUT"
OUT=$(printf 'x' | hf_brain_cmd write skills/new-one 2>&1); RC=$?
check "write under skills/ fails" "1" "$RC"
has "write under skills/: folder message" "The skills/ folder is read-only" "$OUT"
has "write under skills/: hint" "Create the skill in the Skills app (https://app.hiveflow.ai/dashboard/skills)" "$OUT"
OUT=$(printf 'x' | HF_LANG=es hf_brain_cmd write skills/pitch-deck 2>&1); RC=$?
has "write on a skill in Spanish" "skills/pitch-deck es una skill: las skills son de solo lectura en el Cerebro" "$OUT"

# ── rm ──
run rm sales/pricing
check "rm without -y and no answer cancels" "1" "$RC"
check "rm cancelled sends nothing" "PUT" "$(last .method)"
OUT=$(echo y | hf_brain_cmd rm sales/pricing 2>&1); RC=$?
check "rm confirmed" "0" "$RC"
check "rm without scope lets the backend pick" "DELETE /api/brain/notes/sales/pricing" "$(last '.method + " " + .path')"
has "rm confirms" "Note sales/pricing deleted" "$OUT"
run rm diario-personal --private -y
check "rm --private -y" "DELETE /api/brain/notes/diario-personal?scope=private" "$(last '.method + " " + .path')"
run rm sales/pricing -y
check "rm missing note" "1" "$RC"
run rm skills/brand-voice -y
check "rm on a skill fails" "1" "$RC"
has "rm on a skill: clear message" "skills/brand-voice is a skill: skills are read-only in the Brain" "$OUT"
has "rm on a skill: where to edit it" "dashboard/skills?edit=sk0000000000000000000002" "$OUT"
OUT=$(printf 'more' | hf_brain_cmd write people/ana --append 2>&1); RC=$?
check "write --append" "true" "$(last .body.append)"
has "write --append message" "Appended to people/ana" "$OUT"
run write sales/team --org --file "$TMP/note.md"
check "write --org" "org" "$(last .body.visibility)"
run rm sales/team --org -y
check "rm --org" "/api/brain/notes/sales/team?scope=org" "$(last .path)"

# ── graph ──
run graph
check "graph exit code" "0" "$RC"
check "graph path" "/api/brain/graph" "$(last .path)"
has "graph header counts skills apart" "Brain graph · 4 notes · 2 skills · 3 links · 4 folders" "$OUT"
has "graph hub" "    processes/onboarding — Onboarding (2)" "$OUT"
has "graph marks a skill hub" "    skills/pitch-deck — Pitch deck (1) · [skill]" "$OUT"
has "graph orphans" "Orphans (no links in or out): 2" "$OUT"
has "graph folders" "Folders: skills (2), (root) (1), clients (1), people (1), processes (1)" "$OUT"
run graph --org
has "graph --org: org skills only" "Brain graph · 3 notes · 1 skills · 3 links · 4 folders" "$OUT"
HIVEFLOW_ORG_ID=bare run graph
has "graph accepts an unwrapped answer" "Brain graph · 4 notes" "$OUT"
run graph --json
check "graph --json" "6" "$(printf '%s' "$OUT" | jq '.nodes | length')"
check "graph --json keeps source" "2" "$(printf '%s' "$OUT" | jq '[.nodes[] | select(.source == "skill")] | length')"

# ── misc ──
run
has "no subcommand shows help" "hiveflow brain search <text>" "$OUT"
run --help
has "--help" "hiveflow brain graph" "$OUT"
run frobnicate
check "unknown subcommand" "1" "$RC"
FAKE_TOKEN="" run ls
check "without session" "1" "$RC"
HIVEFLOW_API_URL="http://127.0.0.1:1" run ls
has "unreachable backend" "Could not reach" "$OUT"
HIVEFLOW_API_URL="$HIVEFLOW_API_URL/nothing" run ls
has "backend without the Brain" "does not have the Brain yet" "$OUT"
HF_LANG=es run read nada
has "Spanish" "Note not found" "$OUT"
HF_LANG=es run frobnicate
has "Spanish unknown" "Subcomando desconocido 'frobnicate'" "$OUT"

echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
