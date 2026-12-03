#!/bin/bash
#
# lib/core/tabs.sh (hiveflow feed / ideas / goals / proactive) contra un backend falso local.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
source "$REPO_ROOT/lib/core/i18n.sh"
source "$REPO_ROOT/lib/core/ui.sh"
source "$REPO_ROOT/lib/core/memory.sh"
source "$REPO_ROOT/lib/core/tabs.sh"
HF_LANG=en
HF_LINKS=0
HF_C_BOLD="" HF_C_RESET="" HF_C_DIM="" HF_C_GREEN="" HF_C_RED="" HF_C_CYAN="" HF_C_YELLOW=""

TMP=$(mktemp -d)
SERVER_PID=""
trap '[ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null; rm -rf "$TMP"' EXIT INT TERM
hf_auth_token() { printf '%s' "${FAKE_TOKEN-hf_test}"; }
hf_auth_ok() { [ -n "$(hf_auth_token)" ]; }

AGENT=aaaaaaaaaaaaaaaaaa0b1c2d
cat > "$TMP/server.py" <<'EOF'
import http.server, json, socketserver, sys, urllib.parse
AGENT = 'aaaaaaaaaaaaaaaaaa0b1c2d'
OFF = 'bbbbbbbbbbbbbbbbbb0b1c2e'
def oid(prefix, i): return prefix + '%019x' % i
state = {
  'posts': [
    {'id': oid('p0001', 1), 'kind': 'digest', 'title': 'Daily summary', 'body': 'Two things pending\nCall Ana', 'links': [{'label': 'Board', 'url': 'https://hf.ai/b/1'}],
     'source': 'agent', 'pinned': False, 'read': False, 'createdAt': '2026-12-03T08:00:00.000Z'},
    {'id': oid('p0002', 2), 'kind': 'alert', 'title': 'Stock low', 'body': 'Only 2 left', 'links': [], 'source': 'agent', 'pinned': True, 'read': True, 'createdAt': '2026-12-01T08:00:00.000Z'},
  ],
  'ideas': [
    {'id': oid('i0001', 0xabc123), 'title': 'Send the weekly report', 'body': 'Every Friday', 'action': 'Draft it', 'icon': 'mail', 'status': 'new', 'decidedAt': None, 'createdAt': '2026-12-03T08:00:00.000Z'},
    {'id': oid('i0002', 0xabc124), 'title': 'Plan the launch', 'body': '', 'action': 'Plan', 'icon': 'calendar', 'status': 'new', 'decidedAt': None, 'createdAt': '2026-12-03T08:00:00.000Z'},
    {'id': oid('i0003', 0x111111), 'title': 'Old idea', 'body': '', 'action': '', 'icon': 'idea', 'status': 'dismissed', 'decidedAt': '2026-12-02T08:00:00.000Z', 'createdAt': '2026-12-01T08:00:00.000Z'},
  ],
  'goals': [
    {'id': oid('g0001', 0xd00001), 'shortId': 'd00001', 'title': 'Launch the store', 'detail': 'Waiting on photos', 'category': 'work', 'status': 'tracking',
     'source': 'agent', 'dueAt': '2026-12-20T00:00:00.000Z', 'completedAt': None, 'createdAt': '2026-12-01T00:00:00.000Z', 'updatedAt': '2026-12-01T00:00:00.000Z'},
    {'id': oid('g0002', 0xd00002), 'shortId': 'd00002', 'title': 'Run 5k', 'detail': '', 'category': 'health', 'status': 'done',
     'source': 'user', 'dueAt': None, 'completedAt': '2026-12-02T00:00:00.000Z', 'createdAt': '2026-11-01T00:00:00.000Z', 'updatedAt': '2026-12-02T00:00:00.000Z'},
  ],
  'proactive': {'enabled': True, 'hour': 8, 'timezone': 'America/Mexico_City', 'lastRunAt': '2026-12-03T14:00:00.000Z', 'nextRunAt': '2026-12-04T14:00:00.000Z', 'billing': 'included'},
}
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, status, out):
        raw = json.dumps(out).encode()
        self.send_response(status); self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(raw))); self.end_headers(); self.wfile.write(raw)
    def ok(self, data, status=200): return self.reply(status, {'success': True, 'data': data})
    def handle_any(self, method):
        u = urllib.parse.urlparse(self.path); q = urllib.parse.parse_qs(u.query)
        n = int(self.headers.get('Content-Length') or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        with open(sys.argv[2], 'a') as f:
            f.write(json.dumps({'method': method, 'path': self.path, 'auth': self.headers.get('Authorization'), 'body': body}) + '\n')
        p = u.path.split('/')[1:]
        if method == 'GET' and p == ['api', 'agents']:
            return self.ok([{'_id': AGENT, 'name': 'Abeja'}, {'_id': OFF, 'name': 'Dormida'}])
        if p[:2] != ['api', 'agents'] or len(p) < 4: return self.reply(404, {})
        if p[2] not in (AGENT, OFF): return self.reply(404, {'success': False, 'message': 'Agent not found'})
        off = p[2] == OFF
        space = p[3]; rest = p[4:]
        if space == 'spaces':
            return self.ok({'feedUnread': sum(1 for x in state['posts'] if not x['read']), 'ideasNew': sum(1 for x in state['ideas'] if x['status'] == 'new'),
                            'goalsTracking': sum(1 for x in state['goals'] if x['status'] == 'tracking'), 'proactive': state['proactive']})
        if space == 'feed':
            if method == 'GET': return self.ok({'posts': state['posts'][:int((q.get('limit') or ['30'])[0])]})
            if rest == ['read-all']:
                c = 0
                for x in state['posts']:
                    if not x['read']: x['read'] = True; c += 1
                return self.ok({'updated': c})
            hit = [x for x in state['posts'] if x['id'] == rest[0]]
            if not hit: return self.reply(404, {'success': False, 'message': 'Post not found'})
            if method == 'PATCH': hit[0].update(body); return self.ok(hit[0])
            if method == 'DELETE': state['posts'].remove(hit[0]); return self.ok({'deleted': True})
        if space == 'ideas':
            if method == 'GET':
                st = (q.get('status') or ['new'])[0]
                return self.ok({'ideas': [x for x in state['ideas'] if st == 'all' or x['status'] == st]})
            if off: return self.reply(409, {'success': False, 'message': 'Agent is paused'})
            if rest == ['generate']: return self.ok({'sessionId': 'sess1'}, 202)
            hit = [x for x in state['ideas'] if x['id'] == rest[0]]
            if not hit: return self.reply(404, {'success': False, 'message': 'Idea not found'})
            if rest[1] == 'accept': hit[0]['status'] = 'accepted'; return self.ok({'idea': hit[0], 'sessionId': 'sess1'})
            if rest[1] == 'dismiss': hit[0]['status'] = 'dismissed'; return self.ok(hit[0])
        if space == 'goals':
            if method == 'GET':
                st = (q.get('status') or ['tracking'])[0]
                return self.ok({'goals': [x for x in state['goals'] if st == 'all' or x['status'] == st]})
            if method == 'POST':
                dup = [x for x in state['goals'] if x['title'] == body['title']]
                if dup: return self.ok({'goal': dup[0], 'duplicate': True, 'sessionId': None}, 201)
                g = {'id': oid('g0003', 0xd00003), 'shortId': 'd00003', 'title': body['title'], 'detail': body.get('detail', ''), 'category': body.get('category', 'other'),
                     'status': 'tracking', 'source': 'user', 'dueAt': body.get('dueAt'), 'completedAt': None, 'createdAt': '', 'updatedAt': ''}
                state['goals'].append(g)
                return self.ok({'goal': g, 'duplicate': False, 'sessionId': 'sess2' if body.get('plan') else None}, 201)
            hit = [x for x in state['goals'] if rest[0] in (x['id'], x['shortId'])]
            if not hit: return self.reply(404, {'success': False, 'message': 'Goal not found'})
            if method == 'PATCH': hit[0].update(body); return self.ok(hit[0])
            if method == 'DELETE': state['goals'].remove(hit[0]); return self.ok({'deleted': True})
        if space == 'proactive' and method == 'PATCH':
            if 'hour' in body and not 0 <= body['hour'] <= 23: return self.reply(400, {'success': False, 'message': 'hour must be 0-23'})
            state['proactive'].update(body); return self.ok(state['proactive'])
        self.reply(404, {})
    def do_GET(self): self.handle_any('GET')
    def do_POST(self): self.handle_any('POST')
    def do_PATCH(self): self.handle_any('PATCH')
    def do_DELETE(self): self.handle_any('DELETE')
class S(http.server.HTTPServer):
    # Skip HTTPServer's reverse DNS lookup (getfqdn), slow on some networks
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = '127.0.0.1', self.server_address[1]
srv = S(('127.0.0.1', 0), H)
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
hasnt() { if printf '%s' "$3" | grep -qF -- "$2"; then echo "  FAIL: $1 ('$2' should not be in: $3)"; FAIL=$((FAIL+1)); else echo "  PASS: $1"; PASS=$((PASS+1)); fi; }
run() { local f="$1"; shift; OUT=$("$f" "$@" 2>&1 </dev/null); RC=$?; }
last() { tail -n 1 "$TMP/requests.jsonl" | jq -r "$1"; }
req() { jq -r "$1" "$TMP/requests.jsonl"; }

# ── feed ──
run hf_feed_cmd Abeja
check "feed exit code" "0" "$RC"
has "feed shows the post" "Daily summary" "$OUT"
has "feed: kind and date" "daily summary · 2026-12-03 · new" "$OUT"
has "feed: body" "Call Ana" "$OUT"
has "feed: links" "↗ https://hf.ai/b/1  Board" "$OUT"
has "feed: pinned mark" "📌 Stock low" "$OUT"
check "feed: pinned first" "Stock low" "$(printf '%s' "$OUT" | grep -o 'Stock low\|Daily summary' | head -n 1)"
check "feed reads with the limit" "/api/agents/$AGENT/feed?limit=20" "$(req 'select(.path | contains("/feed?")) | .path' | tail -n 1)"
check "feed marks read after listing" "POST /api/agents/$AGENT/feed/read-all" "$(last '.method + " " + .path')"
check "sends the bearer token" "Bearer hf_test" "$(last .auth)"
run hf_feed_cmd Abeja --limit 1
check "--limit" "/api/agents/$AGENT/feed?limit=1" "$(last .path)"
run hf_feed_cmd Abeja --json
check "feed --json" "Stock low" "$(printf '%s' "$OUT" | jq -r '.posts[1].title')"
check "feed --json does not mark read" "GET" "$(last .method)"
run hf_feed_cmd Abeja --limit x
check "bad --limit" "1" "$RC"

PID1="p0001$(printf '%019x' 1)"
run hf_feed_cmd Abeja --pin "${PID1: -6}"
check "pin by the 6-char suffix" "PATCH /api/agents/$AGENT/feed/$PID1" "$(last '.method + " " + .path')"
check "pin body" '{"pinned":true}' "$(last '.body | tojson')"
has "pin message" "Pinned: Daily summary" "$OUT"
run hf_feed_cmd Abeja --unpin p0001
check "unpin by prefix" '{"pinned":false}' "$(last '.body | tojson')"
run hf_feed_cmd Abeja --pin p000
check "ambiguous id fails" "1" "$RC"
has "ambiguous id message" "matches 2" "$OUT"
run hf_feed_cmd Abeja --rm zzzzzz
check "unknown post" "1" "$RC"
has "unknown post message" "No post with id 'zzzzzz'" "$OUT"
run hf_feed_cmd Abeja --rm "${PID1: -6}"
check "rm without answer cancels" "1" "$RC"
check "cancelled rm sends no DELETE" "GET" "$(last .method)"
OUT=$(echo y | hf_feed_cmd Abeja --rm "${PID1: -6}" 2>&1); RC=$?
check "rm confirmed" "DELETE /api/agents/$AGENT/feed/$PID1" "$(last '.method + " " + .path')"
has "rm message" "Post deleted: Daily summary" "$OUT"

# ── ideas ──
run hf_ideas_cmd abeja
check "ideas exit code" "0" "$RC"
check "ideas asks for new ones" "/api/agents/$AGENT/ideas?status=new" "$(last .path)"
has "ideas: title" "Send the weekly report" "$OUT"
has "ideas: short id" "[abc123]" "$OUT"
has "ideas: icon and date" "mail · 2026-12-03" "$OUT"
hasnt "ideas: not the dismissed one" "Old idea" "$OUT"
has "ideas: how to accept" 'hiveflow ideas "Abeja" accept <id>' "$OUT"
run hf_ideas_cmd Abeja --dismissed
check "--dismissed" "/api/agents/$AGENT/ideas?status=dismissed" "$(last .path)"
has "dismissed shows when" "dismissed 2026-12-02" "$OUT"
run hf_ideas_cmd Abeja --all
check "--all" "/api/agents/$AGENT/ideas?status=all" "$(last .path)"

IID="i0001$(printf '%019x' 0xabc123)"
run hf_ideas_cmd Abeja accept abc123 do it on Monday
check "accept exit code" "0" "$RC"
check "accept resolves the short id" "POST /api/agents/$AGENT/ideas/$IID/accept" "$(last '.method + " " + .path')"
check "accept sends the note" "do it on Monday" "$(last .body.note)"
has "accept message" "Accepted: Send the weekly report" "$OUT"
has "accept: agent is working" "Abeja is working on it in its chat" "$OUT"
has "accept: how to open the chat" 'hiveflow agents "Abeja"' "$OUT"
run hf_ideas_cmd Abeja dismiss abc124
check "dismiss" "POST /api/agents/$AGENT/ideas/i0002$(printf '%019x' 0xabc124)/dismiss" "$(last '.method + " " + .path')"
has "dismiss message" "Dismissed: Plan the launch" "$OUT"
run hf_ideas_cmd Abeja accept i000
check "ambiguous idea" "1" "$RC"
has "ambiguous idea message" "matches 3" "$OUT"
run hf_ideas_cmd Abeja accept
check "accept needs an id" "1" "$RC"
run hf_ideas_cmd Abeja think
check "think" "POST /api/agents/$AGENT/ideas/generate" "$(last '.method + " " + .path')"
has "think message" "Abeja is thinking of ideas in its chat" "$OUT"
run hf_ideas_cmd Dormida think
check "agent off: 409 fails" "1" "$RC"
has "agent off message" "The agent is off. Turn it on first." "$OUT"
run hf_ideas_cmd Abeja frobnicate
check "unknown subcommand" "1" "$RC"
HF_TABS_IN_SESSION=1 run hf_ideas_cmd "$AGENT" accept 111111
has "in a conversation: /refresh hint" "/refresh in a moment" "$OUT"
run hf_ideas_cmd
check "ideas needs an agent" "1" "$RC"
has "ideas needs an agent: message" "Which agent?" "$OUT"

# ── goals ──
run hf_goals_cmd Abeja
check "goals exit code" "0" "$RC"
check "goals tracking by default" "/api/agents/$AGENT/goals?status=tracking" "$(last .path)"
has "goals: row" "[d00001] ☐ Launch the store work · due 2026-12-20 · by Abeja" "$OUT"
has "goals: detail" "Waiting on photos" "$OUT"
run hf_goals_cmd Abeja --done
check "--done" "/api/agents/$AGENT/goals?status=done" "$(last .path)"
has "done row" "☑ Run 5k health · done 2026-12-02" "$OUT"

run hf_goals_cmd Abeja add Learn French --note "B1 by summer" --category learning --due 2027-06-01 --plan
check "add exit code" "0" "$RC"
check "add posts" "POST /api/agents/$AGENT/goals" "$(last '.method + " " + .path')"
check "add body" '{"title":"Learn French","detail":"B1 by summer","category":"learning","dueAt":"2027-06-01","plan":true}' "$(last '.body | tojson')"
has "add message" "Goal added: Learn French [d00003]" "$OUT"
has "add --plan: agent plans it" "Abeja is planning it in its chat" "$OUT"
run hf_goals_cmd Abeja add "Learn French"
has "duplicate goal" "Already tracking: Learn French [d00003]" "$OUT"
check "add without --plan sends only the title" '{"title":"Learn French"}' "$(last '.body | tojson')"
run hf_goals_cmd Abeja add "X" --category money2
check "bad category" "1" "$RC"
run hf_goals_cmd Abeja add "X" --due tomorrow
check "bad due date" "1" "$RC"
run hf_goals_cmd Abeja add
check "add needs a title" "1" "$RC"

run hf_goals_cmd Abeja done d00003
check "done patches by short id" "PATCH /api/agents/$AGENT/goals/d00003" "$(last '.method + " " + .path')"
check "done body" '{"status":"done"}' "$(last '.body | tojson')"
has "done message" "Done: Learn French" "$OUT"
run hf_goals_cmd Abeja drop d00001
check "drop body" '{"status":"dropped"}' "$(last '.body | tojson')"
run hf_goals_cmd Abeja edit d00001 --title "Open the store" --note "Photos ready" --due none
check "edit body" '{"title":"Open the store","detail":"Photos ready","dueAt":null}' "$(last '.body | tojson')"
has "edit message" "Goal updated: Open the store" "$OUT"
run hf_goals_cmd Abeja edit d00001
check "edit without changes fails" "1" "$RC"
run hf_goals_cmd Abeja done
check "done needs an id" "1" "$RC"
run hf_goals_cmd Abeja rm d00002
check "goal rm without answer cancels" "1" "$RC"
has "goal rm asks with the title" 'Delete the goal "Run 5k"?' "$OUT"
run hf_goals_cmd Abeja rm d00002 -y
check "goal rm -y" "DELETE /api/agents/$AGENT/goals/d00002" "$(last '.method + " " + .path')"
run hf_goals_cmd Abeja done zzzzzz
has "unknown goal message" "Goal not found" "$OUT"

# ── proactive ──
run hf_proactive_cmd Abeja
check "proactive reads spaces" "GET /api/agents/$AGENT/spaces" "$(last '.method + " " + .path')"
has "proactive state" "Ideas every morning: on · 08:00 (America/Mexico_City) · included in your plan" "$OUT"
has "proactive counters" "Feed: 0 unread · Ideas: 0 new · Goals: 0 tracking" "$OUT"
TZ=Europe/Madrid run hf_proactive_cmd Abeja off --hour 7
check "proactive patch" "PATCH /api/agents/$AGENT/proactive" "$(last '.method + " " + .path')"
check "proactive body sends the local time zone" '{"enabled":false,"hour":7,"timezone":"Europe/Madrid"}' "$(last '.body | tojson')"
has "proactive off shown" "Ideas every morning: off · 07:00 (Europe/Madrid)" "$OUT"
TZ=Europe/Madrid run hf_proactive_cmd Abeja on
check "proactive on" '{"enabled":true,"timezone":"Europe/Madrid"}' "$(last '.body | tojson')"
run hf_proactive_cmd Abeja --hour 24
check "bad hour" "1" "$RC"
check "TZ with a leading colon" "Asia/Tokyo" "$(TZ=:Asia/Tokyo hf_local_timezone)"

# ── misc ──
run hf_feed_cmd nobody
check "unknown agent" "1" "$RC"
has "unknown agent message" "No agent named 'nobody'" "$OUT"
run hf_goals_cmd bbbbbbbbbbbbbbbbbbbbbbbb
has "agent of someone else" "only for the agent's owner" "$OUT"
run hf_goals_cmd help
has "goals help" "/goals <agent> add" "$OUT"
run hf_ideas_cmd help
has "ideas help" "/ideas <agent> accept <id>" "$OUT"
run hf_feed_cmd --help
has "feed help" "/feed <agent> --pin <id>" "$OUT"
FAKE_TOKEN="" run hf_goals_cmd Abeja
check "without session" "1" "$RC"
HIVEFLOW_API_URL="http://127.0.0.1:1" run hf_ideas_cmd Abeja
has "unreachable backend" "Could not reach" "$OUT"
if printf '%s' "$OUT" | grep -q 'jq: error'; then check "no jq errors" "" "jq error"; fi

echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
