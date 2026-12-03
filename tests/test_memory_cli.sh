#!/bin/bash
#
# lib/core/memory.sh (hiveflow memory / soul) contra un backend falso local.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
source "$REPO_ROOT/lib/core/i18n.sh"
source "$REPO_ROOT/lib/core/ui.sh"
source "$REPO_ROOT/lib/core/memory.sh"
HF_LANG=en
HF_C_BOLD="" HF_C_RESET="" HF_C_DIM="" HF_C_GREEN="" HF_C_RED="" HF_C_CYAN="" HF_C_YELLOW=""

TMP=$(mktemp -d)
SERVER_PID=""
trap '[ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null; rm -rf "$TMP"' EXIT INT TERM
hf_auth_token() { printf '%s' "${FAKE_TOKEN-hf_test}"; }
hf_auth_ok() { [ -n "$(hf_auth_token)" ]; }

AGENT=aaaaaaaaaaaaaaaaaa0b1c2d
cat > "$TMP/server.py" <<'EOF'
import http.server, json, sys, urllib.parse
AGENT = 'aaaaaaaaaaaaaaaaaa0b1c2d'
def entry(i, text, source='user', agent=None, upd=None):
    eid = '%018x' % i + 'f%05x' % i
    return {'id': eid, 'shortId': eid[-6:], 'text': text, 'source': source, 'agentId': agent,
            'createdAt': '2026-12-01T10:00:00.000Z', 'updatedAt': upd or '2026-12-01T10:00:00.000Z'}
state = {
  'shared': {'memory': [entry(1, 'Prefers Spanish'), entry(2, 'Lives in CDMX', 'agent', AGENT, '2026-12-02T09:00:00.000Z')],
             'soul': [entry(3, 'Warm and brief')]},
  'own': {'memory': [], 'soul': []},
  'modes': {'soul': 'shared', 'memory': 'own'},
  'n': 10,
}
def view(kind, scope):
    es = state[scope][kind]
    return {'id': 'doc' if es else None, 'kind': kind, 'scope': 'agent' if scope == 'own' else 'shared',
            'agentId': AGENT if scope == 'own' else None, 'entries': es,
            'chars': sum(len(e['text']) for e in es), 'maxChars': 16000, 'maxEntries': 200, 'updatedAt': None}
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, status, out):
        raw = json.dumps(out).encode()
        self.send_response(status); self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(raw))); self.end_headers(); self.wfile.write(raw)
    def handle_any(self, method):
        u = urllib.parse.urlparse(self.path); q = urllib.parse.parse_qs(u.query)
        n = int(self.headers.get('Content-Length') or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        with open(sys.argv[2], 'a') as f:
            f.write(json.dumps({'method': method, 'path': self.path, 'auth': self.headers.get('Authorization'),
                                'org': self.headers.get('X-Organization-Id'), 'body': body}) + '\n')
        p = u.path.split('/')[1:]  # ['api', 'agents', ...]
        if method == 'GET' and p == ['api', 'agents']:
            return self.reply(200, {'success': True, 'data': [{'_id': AGENT, 'name': 'Abeja'}]})
        if method == 'GET' and p == ['api', 'agents', 'identity']:
            return self.reply(200, {'success': True, 'data': {k: view(k, 'shared') for k in ('soul', 'memory')}})
        if p[:2] == ['api', 'agents'] and len(p) == 4 and p[3] == 'identity':
            if p[2] != AGENT: return self.reply(404, {'success': False, 'message': 'Agent not found'})
            if method == 'PATCH':
                for k in ('soul', 'memory'):
                    if k in body: state['modes'][k] = body[k]
            data = {'modes': state['modes']}
            for k in ('soul', 'memory'):
                data[k] = view(k, 'own' if state['modes'][k] == 'own' else 'shared')
            return self.reply(200, {'success': True, 'data': data})
        if p[:3] == ['api', 'agents', 'identity'] and p[4] == 'entries':
            kind = p[3]
            agent = (body or {}).get('agentId') or (q.get('agentId') or [None])[0]
            if agent and state['modes'][kind] != 'own':
                return self.reply(400, {'success': False, 'message': 'This agent uses the shared %s. Turn on its own %s first.' % (kind, kind)})
            scope = 'own' if agent else 'shared'
            es = state[scope][kind]
            if method == 'POST':
                if any(e['text'] == body['text'] for e in es): return self.reply(200, {'success': True, 'data': view(kind, scope)})
                state['n'] += 1; es.append(entry(state['n'], body['text']))
                return self.reply(201, {'success': True, 'data': view(kind, scope)})
            hit = [e for e in es if p[5] in (e['id'], e['shortId'])]
            if not hit: return self.reply(404, {'success': False, 'message': 'Note not found'})
            if method == 'PATCH': hit[0]['text'] = body['text']
            if method == 'DELETE': es.remove(hit[0])
            return self.reply(200, {'success': True, 'data': view(kind, scope)})
        self.reply(404, {})
    def do_GET(self): self.handle_any('GET')
    def do_POST(self): self.handle_any('POST')
    def do_PATCH(self): self.handle_any('PATCH')
    def do_DELETE(self): self.handle_any('DELETE')
srv = http.server.HTTPServer(('127.0.0.1', 0), H)
open(sys.argv[1], 'w').write(str(srv.server_port))
srv.serve_forever()
EOF
python3 "$TMP/server.py" "$TMP/port" "$TMP/requests.jsonl" &
SERVER_PID=$!
for _ in $(seq 1 50); do [ -s "$TMP/port" ] && break; sleep 0.1; done
export HIVEFLOW_API_URL="http://127.0.0.1:$(cat "$TMP/port")"

PASS=0; FAIL=0
check() { if [ "$2" = "$3" ]; then echo "  PASS: $1"; PASS=$((PASS+1)); else echo "  FAIL: $1 (expected '$2', got '$3')"; FAIL=$((FAIL+1)); fi; }
has() { if printf '%s' "$3" | grep -qF -- "$2"; then echo "  PASS: $1"; PASS=$((PASS+1)); else echo "  FAIL: $1 (no '$2' in: $3)"; FAIL=$((FAIL+1)); fi; }
run() { OUT=$(hf_memory_cmd "$@" 2>&1 </dev/null); RC=$?; }
last() { tail -n 1 "$TMP/requests.jsonl" | jq -r "$1"; }

# ── list (shared) ──
run
check "list exit code" "0" "$RC"
has "list shows short id" "[f00001]" "$OUT"
has "list shows the text" "Prefers Spanish" "$OUT"
has "list: user-written note" "you · 2026-12-01" "$OUT"
has "list: agent-written note uses the agent's name" "agent Abeja · 2026-12-01 · edited 2026-12-02" "$OUT"
has "list shows usage" "2/200 notes · 28/16000 chars (0%)" "$OUT"
check "sends the bearer token" "Bearer hf_test" "$(head -n 1 "$TMP/requests.jsonl" | jq -r .auth)"
check "no org header by default" "null" "$(last .org)"

run --soul
has "--soul lists the soul" "Warm and brief" "$OUT"
run list --json
check "--json prints the views" "Prefers Spanish" "$(printf '%s' "$OUT" | jq -r '.memory.entries[0].text')"

HIVEFLOW_ORG_ID=org123 run
check "HIVEFLOW_ORG_ID sends the org header" "org123" "$(last .org)"

# ── add / edit / rm (shared) ──
run add Likes green tea
check "add exit code" "0" "$RC"
check "add posts to the memory entries" "POST /api/agents/identity/memory/entries" "$(last '.method + " " + .path')"
check "add joins the words" "Likes green tea" "$(last .body.text)"
check "add without --agent sends no agentId" "null" "$(last .body.agentId)"
has "add reports the short id" "Saved to your Memory [f0000b]" "$OUT"
run add "Likes green tea"
has "duplicate add" "Already in your Memory" "$OUT"

run edit f0000b "Likes matcha"
check "edit exit code" "0" "$RC"
check "edit patches by short id" "PATCH /api/agents/identity/memory/entries/f0000b" "$(last '.method + " " + .path')"
check "edit sends the text" "Likes matcha" "$(last .body.text)"
run edit zzzzzz "x"
check "edit unknown note fails" "1" "$RC"
has "edit unknown note message" "Note not found" "$OUT"

run rm f0000b
check "rm without -y and no answer cancels" "1" "$RC"
has "rm shows the note before asking" "Likes matcha" "$OUT"
check "rm cancelled sends no DELETE" "GET" "$(last .method)"
OUT=$(echo y | hf_memory_cmd rm f0000b 2>&1); RC=$?
check "rm confirmed" "0" "$RC"
check "rm deletes" "DELETE /api/agents/identity/memory/entries/f0000b" "$(last '.method + " " + .path')"
run rm f00003 --soul -y
check "rm -y on the soul" "DELETE /api/agents/identity/soul/entries/f00003" "$(last '.method + " " + .path')"

# ── per agent ──
run --agent Abeja
has "agent list title" "Memory · 🤖 Abeja (its own)" "$OUT"
check "agent list reads the agent identity" "/api/agents/$AGENT/identity" "$(last .path)"
run --soul --agent Abeja
check "agent on the shared soul lists cleanly" "0" "$RC"
has "agent on the shared soul: title" "Soul · 🤖 Abeja (uses the shared one)" "$OUT"
has "agent on the shared soul: how to switch" 'memory mode "Abeja" --soul own' "$OUT"
if printf '%s' "$OUT" | grep -q 'jq: error'; then check "no jq errors" "" "jq error"; fi
run add "Owns a bakery" --agent abeja
check "add to the agent's own memory" "$AGENT" "$(last .body.agentId)"
run add "Be formal" --soul --agent 0b1c2d
check "agent using the shared soul: 400" "1" "$RC"
has "400 message from the backend" "uses the shared soul" "$OUT"
has "400 hint" "memory mode <agent> --soul own" "$OUT"
run rm f0000c --agent Abeja -y
check "rm with --agent sends agentId in the query" "/api/agents/identity/memory/entries/f0000c?agentId=$AGENT" "$(last .path)"
run --agent nobody
check "unknown agent" "1" "$RC"
has "unknown agent message" "No agent named 'nobody'" "$OUT"

# ── mode ──
run mode Abeja
check "mode without flags only reads" "GET" "$(last .method)"
has "mode shows soul" "shared" "$OUT"
run mode Abeja --soul own --memory shared
check "mode exit code" "0" "$RC"
check "mode patches" "PATCH /api/agents/$AGENT/identity" "$(last '.method + " " + .path')"
check "mode body" '{"soul":"own","memory":"shared"}' "$(last '.body | tojson')"
run mode --agent Abeja --memory own
check "mode with --agent" '{"memory":"own"}' "$(last '.body | tojson')"
run mode Abeja --soul mine
check "invalid mode" "1" "$RC"
run mode
check "mode needs an agent" "1" "$RC"

# ── misc ──
run frobnicate
check "unknown subcommand" "1" "$RC"
run help
has "help lists mode" "/memory mode <agent>" "$OUT"
FAKE_TOKEN="" run
check "without session" "1" "$RC"
HIVEFLOW_API_URL="http://127.0.0.1:1" run
has "unreachable backend" "Could not reach" "$OUT"

echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
