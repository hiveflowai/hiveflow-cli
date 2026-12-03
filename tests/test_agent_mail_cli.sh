#!/bin/bash
#
# lib/core/mail.sh (hiveflow mail) contra un backend falso local.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
source "$REPO_ROOT/lib/core/i18n.sh"
source "$REPO_ROOT/lib/core/ui.sh"
source "$REPO_ROOT/lib/core/memory.sh"
source "$REPO_ROOT/lib/core/tabs.sh"
source "$REPO_ROOT/lib/core/mail.sh"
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
NEW = 'cccccccccccccccccc0b1c2f'
RACE = 'dddddddddddddddddd0b1c2a'
def oid(i): return '%018x' % 0 + '%06x' % i
def msg(i, direction, frm, to, subject, read=True, trusted=True, att=0, cc=None):
    return {'id': oid(i), 'shortId': oid(i)[-6:], 'direction': direction, 'from': frm, 'to': to, 'cc': cc or [], 'subject': subject,
            'snippet': subject + ' snippet', 'read': read, 'trusted': trusted, 'attachmentCount': att, 'sizeBytes': 1000,
            'threadId': 't%d' % i, 'receivedAt': '2026-12-03T10:0%d:00.000Z' % (i % 10)}
ANA = {'name': 'Ana', 'address': 'ana@example.com'}
ME = {'name': 'Abeja', 'address': 'abeja@in.hiveflow.ai'}
state = {
  'settings': {
    AGENT: {'address': 'abeja@in.hiveflow.ai', 'handle': 'abeja', 'domain': 'in.hiveflow.ai', 'enabled': True, 'wakeOn': 'trusted',
            'suggestedHandle': 'abeja', 'usage': {'usedBytes': 5767168, 'quotaBytes': 2147483648}, 'unread': 1,
            'trustedSenders': [{'email': 'jo@example.com', 'verifiedAt': '2026-12-01T00:00:00.000Z', 'source': 'account'}],
            'pendingSenders': [], 'sending': {'configured': True, 'perDay': 50, 'sentToday': 3}},
    NEW: {'address': None, 'handle': None, 'domain': 'in.hiveflow.ai', 'enabled': True, 'wakeOn': 'trusted', 'suggestedHandle': 'nueva',
          'usage': {'usedBytes': 0, 'quotaBytes': 2147483648}, 'unread': 0, 'trustedSenders': [], 'pendingSenders': [],
          'sending': {'configured': True, 'perDay': 50, 'sentToday': 0}},
    RACE: {'address': None, 'handle': None, 'domain': 'in.hiveflow.ai', 'enabled': True, 'wakeOn': 'trusted', 'suggestedHandle': 'tercera',
           'usage': {'usedBytes': 0, 'quotaBytes': 2147483648}, 'unread': 0, 'trustedSenders': [], 'pendingSenders': [],
           'sending': {'configured': True, 'perDay': 50, 'sentToday': 0}},
  },
  'messages': [
    msg(0xa00001, 'in', ANA, [ME], 'Invoice for November', read=False, att=1, cc=[{'name': '', 'address': 'bo@example.com'}]),
    msg(0xa00002, 'in', {'name': '', 'address': 'spam@x.io'}, [ME], 'You won', trusted=False),
    msg(0xb00001, 'out', ME, [ANA], 'Re: hello'),
  ],
  'mode': 'ok',
}
DETAIL = {'replyTo': None, 'text': 'Hi,\nattached is the invoice.\nhttps://ana.example.com', 'html': '<p>Hi</p><script>alert(1)</script>',
          'attachments': [{'index': 0, 'filename': 'invoice.pdf', 'contentType': 'application/pdf', 'size': 20480, 'url': 'https://s3.example.com/inv?sig=1'}],
          'messageId': '<m1@x>', 'inReplyTo': None, 'references': [], 'authenticated': True, 'sentBy': None}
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
            f.write(json.dumps({'method': method, 'path': self.path, 'body': body}) + '\n')
        p = u.path.split('/')[1:]
        if method == 'GET' and p == ['api', 'agents']:
            return self.ok([{'_id': AGENT, 'name': 'Abeja'}, {'_id': NEW, 'name': 'Nueva'}, {'_id': RACE, 'name': 'Tercera'}])
        if p[:2] != ['api', 'agents'] or len(p) < 4 or p[3] != 'mail': return self.reply(404, {})
        if p[2] not in state['settings']: return self.reply(404, {'success': False, 'message': 'Agent not found'})
        st = state['settings'][p[2]]; rest = p[4:]
        if rest == []:
            if method == 'PATCH':
                if 'handle' in body:
                    locked = {'success': False, 'code': 'handle_locked', 'message': 'The address is permanent'}
                    if state['mode'] == 'locked':
                        # Another session claimed it meanwhile
                        st['handle'] = 'race'; st['address'] = 'race@in.hiveflow.ai'
                        return self.reply(409, locked)
                    if st['handle'] and body['handle'] != st['handle']: return self.reply(409, locked)
                    if body['handle'] == 'taken': return self.reply(409, {'success': False, 'message': 'Address taken'})
                    if not body['handle'].isalnum(): return self.reply(400, {'success': False, 'message': 'Use letters and numbers only'})
                    st['handle'] = body['handle']; st['address'] = body['handle'] + '@in.hiveflow.ai'
                for k in ('enabled', 'wakeOn'):
                    if k in body: st[k] = body[k]
            return self.ok(st)
        if rest == ['messages'] and method == 'GET':
            folder = (q.get('folder') or ['inbox'])[0]
            ms = [m for m in state['messages'] if (m['direction'] == 'in') == (folder == 'inbox')]
            if (q.get('unreadOnly') or [''])[0] == 'true': ms = [m for m in ms if not m['read']]
            return self.ok({'messages': ms, 'nextBefore': 'cur1' if folder == 'inbox' and 'before' not in q else None})
        if rest[0] == 'messages':
            hit = [m for m in state['messages'] if m['id'] == rest[1]]
            if not hit: return self.reply(404, {'success': False, 'message': 'Message not found'})
            if method == 'GET': hit[0]['read'] = True; d = dict(hit[0]); d.update(DETAIL); return self.ok(d)
            if method == 'PATCH': hit[0].update(body); return self.ok(hit[0])
            if method == 'DELETE': state['messages'].remove(hit[0]); return self.ok({'id': hit[0]['id'], 'freedBytes': 2048})
        if rest == ['send']:
            if state['mode'] == '429': return self.reply(429, {'success': False, 'message': 'Daily limit of 50'})
            if state['mode'] == '503': return self.reply(503, {'success': False, 'message': 'SES not configured'})
            if state['mode'] == '502': return self.reply(502, {'success': False, 'message': 'SES error'})
            if 'replyToMessageId' in body:
                orig = [m for m in state['messages'] if m['id'] == body['replyToMessageId']][0]
                out = msg(0xb00002, 'out', ME, [orig['from']], 'Re: ' + orig['subject'], cc=orig['cc'] if body.get('replyAll') else [])
            else:
                out = msg(0xb00003, 'out', ME, [{'name': '', 'address': a} for a in body['to']], body['subject'])
            return self.ok(out, 201)
        if rest == ['trusted-senders'] and method == 'POST':
            st['pendingSenders'].append({'email': body['email'], 'expiresAt': '2026-12-03T11:00:00.000Z'})
            return self.ok({'email': body['email'], 'expiresAt': '2026-12-03T11:00:00.000Z'}, 202)
        if rest == ['trusted-senders', 'verify']:
            if body['code'] != '123456': return self.reply(400, {'success': False, 'message': 'Wrong code'})
            st['pendingSenders'] = [x for x in st['pendingSenders'] if x['email'] != body['email']]
            st['trustedSenders'].append({'email': body['email'], 'verifiedAt': '2026-12-03T10:30:00.000Z', 'source': 'verified'})
            return self.ok(st)
        if rest[0] == 'trusted-senders' and method == 'DELETE':
            email = urllib.parse.unquote(rest[1])
            if email == 'jo@example.com': return self.reply(400, {'success': False, 'message': "Your account's email can't be removed"})
            st['trustedSenders'] = [x for x in st['trustedSenders'] if x['email'] != email]
            return self.ok(st)
        self.reply(404, {})
    def do_GET(self): self.handle_any('GET')
    def do_POST(self): self.handle_any('POST')
    def do_PATCH(self): self.handle_any('PATCH')
    def do_DELETE(self): self.handle_any('DELETE')
    def do_PUT(self):
        n = int(self.headers.get('Content-Length') or 0); state['mode'] = json.loads(self.rfile.read(n))['mode']; self.ok({})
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
mode() { curl -s -X PUT "$HIVEFLOW_API_URL/mode" --data "{\"mode\":\"$1\"}" >/dev/null; }

PASS=0; FAIL=0
check() { if [ "$2" = "$3" ]; then echo "  PASS: $1"; PASS=$((PASS+1)); else echo "  FAIL: $1 (expected '$2', got '$3')"; FAIL=$((FAIL+1)); fi; }
has() { if printf '%s' "$3" | grep -qF -- "$2"; then echo "  PASS: $1"; PASS=$((PASS+1)); else echo "  FAIL: $1 (no '$2' in: $3)"; FAIL=$((FAIL+1)); fi; }
hasnt() { if printf '%s' "$3" | grep -qF -- "$2"; then echo "  FAIL: $1 ('$2' should not be in: $3)"; FAIL=$((FAIL+1)); else echo "  PASS: $1"; PASS=$((PASS+1)); fi; }
run() { OUT=$(hf_mail_cmd "$@" 2>&1 </dev/null); RC=$?; }
last() { tail -n 1 "$TMP/requests.jsonl" | jq -r "$1"; }

# ── inbox ──
run Abeja
check "inbox exit code" "0" "$RC"
has "header: address" "✉ abeja@in.hiveflow.ai · 🤖 Abeja" "$OUT"
has "header: usage, sends, unread" "5.5 MB of 2 GB · sent today 3/50 · 1 unread" "$OUT"
has "inbox row" "[a00001] ● Ana — Invoice for November 2026-12-03 10:01 · 📎1" "$OUT"
has "inbox snippet" "Invoice for November snippet" "$OUT"
has "unverified sender" "spam@x.io — You won 2026-12-03 10:02 · unverified" "$OUT"
hasnt "inbox has no sent mail" "Re: hello" "$OUT"
has "next page hint" "--before cur1" "$OUT"
check "inbox query" "/api/agents/$AGENT/mail/messages?folder=inbox&limit=20" "$(last .path)"
run Abeja --sent --limit 5
check "--sent --limit" "/api/agents/$AGENT/mail/messages?folder=sent&limit=5" "$(last .path)"
has "sent row shows recipients" "↗ Ana — Re: hello" "$OUT"
run Abeja --unread --before "a b"
check "--unread --before" "/api/agents/$AGENT/mail/messages?folder=inbox&limit=20&unreadOnly=true&before=a%20b" "$(last .path)"
run Abeja --json
check "--json" "Invoice for November" "$(printf '%s' "$OUT" | jq -r '.messages[0].subject')"
run Nueva
check "no address yet: exit 0" "0" "$RC"
has "no address yet: suggested handle" "Suggested: nueva@in.hiveflow.ai" "$OUT"
has "no address yet: how to create it" 'hiveflow mail "Nueva" setup [handle]' "$OUT"
check "no address: no message list request" "GET /api/agents/cccccccccccccccccc0b1c2f/mail" "$(last '.method + " " + .path')"

# ── read ──
run Abeja read a00001
check "read exit code" "0" "$RC"
check "read by short id" "GET /api/agents/$AGENT/mail/messages/000000000000000000a00001" "$(last '.method + " " + .path')"
has "read: from" "From: Ana <ana@example.com>" "$OUT"
has "read: cc" "Cc: bo@example.com" "$OUT"
has "read: text" "attached is the invoice." "$OUT"
hasnt "read never shows html" "<script>" "$OUT"
has "read: attachment" "📎 [0] invoice.pdf application/pdf · 20 KB" "$OUT"
has "read: attachment url" "https://s3.example.com/inv?sig=1" "$OUT"
run Abeja read 0000
check "ambiguous id" "1" "$RC"
has "ambiguous message" "matches 3 emails" "$OUT"
run Abeja read zzzzzz
has "unknown email" "No email with id 'zzzzzz'" "$OUT"
run Abeja read --json a00002
check "read --json drops html" "null" "$(printf '%s' "$OUT" | jq -r '.html')"

# ── send / reply ──
run Abeja send --to a@b.co --to c@d.co --cc e@f.co --subject "Hello" --body "Hi there"
check "send exit code" "0" "$RC"
check "send body" '{"to":["a@b.co","c@d.co"],"cc":["e@f.co"],"subject":"Hello","text":"Hi there"}' "$(last '.body | tojson')"
has "send message" "Sent to a@b.co, c@d.co [b00003]" "$OUT"
OUT=$(printf 'Line one\nLine two\n' | hf_mail_cmd Abeja send --to a@b.co --subject S 2>&1); RC=$?
check "send body from stdin" $'Line one\nLine two' "$(last .body.text)"
run Abeja send --to a@b.co --subject S
check "send without text fails" "1" "$RC"
run Abeja send --subject S --body x
check "send without --to fails" "1" "$RC"
run Abeja reply a00001 --all "Thanks, paid"
check "reply body" '{"replyToMessageId":"000000000000000000a00001","text":"Thanks, paid","replyAll":true}' "$(last '.body | tojson')"
has "reply-all message" "Reply sent to ana@example.com, bo@example.com" "$OUT"
run Abeja reply a00002 OK
check "reply without --all" "null" "$(last .body.replyAll)"
mode 429; run Abeja send --to a@b.co --subject S --body x
check "429 fails" "1" "$RC"; has "429 message" "Daily sending limit reached" "$OUT"
mode 503; run Abeja send --to a@b.co --subject S --body x
has "503 message" "Sending is not available yet" "$OUT"
mode 502; run Abeja reply a00001 x
has "502 message" "Could not send the email" "$OUT"
mode ok

# ── unread / rm ──
run Abeja unread a00001
check "unread patch" '{"read":false}' "$(last '.body | tojson')"
run Abeja rm a00002
check "rm without answer cancels" "1" "$RC"
has "rm asks with the subject" 'Delete the email "You won"?' "$OUT"
run Abeja rm a00002 -y
check "rm -y deletes" "DELETE /api/agents/$AGENT/mail/messages/000000000000000000a00002" "$(last '.method + " " + .path')"
has "rm shows freed space" "Email deleted (2 KB freed)" "$OUT"

# ── setup / on / off / wake ──
run Nueva setup
check "claim without a terminal and without --yes fails" "1" "$RC"
has "claim warns the address is permanent" "This address is permanent: it can't be changed later." "$OUT"
has "claim hints --yes" 'setup nueva --yes' "$OUT"
check "claim without confirmation sends nothing" "GET" "$(last .method)"
_hf_mail_tty() { return 0; }
OUT=$(echo n | hf_mail_cmd Nueva setup 2>&1); RC=$?
check "claim on a terminal answered no cancels" "1" "$RC"
has "claim on a terminal warns first" "! This address is permanent: it can't be changed later." "$OUT"
has "claim on a terminal asks" "Create nueva@in.hiveflow.ai for Nueva? [y/N]" "$OUT"
check "claim answered no sends nothing" "GET" "$(last .method)"
unset -f _hf_mail_tty; _hf_mail_tty() { [ -t 0 ]; }
run Nueva setup taken -y
check "taken address fails" "1" "$RC"
has "409 message" "That address is already taken" "$OUT"
run Nueva setup "bad handle" -y
has "400 message from the backend" "Use letters and numbers only" "$OUT"
_hf_mail_tty() { return 0; }
OUT=$(echo s | hf_mail_cmd Nueva setup 2>&1); RC=$?
unset -f _hf_mail_tty; _hf_mail_tty() { [ -t 0 ]; }
check "claim on a terminal answered yes" "0" "$RC"
check "setup uses the suggested handle" '{"handle":"nueva"}' "$(last '.body | tojson')"
has "setup message" "Address ready: nueva@in.hiveflow.ai" "$OUT"
run Nueva setup other -y
check "changing the address is refused" "1" "$RC"
has "changing says it is permanent" "The address of Nueva is permanent: nueva@in.hiveflow.ai." "$OUT"
check "changing sends no PATCH" "GET" "$(last .method)"
run Nueva setup nueva@in.hiveflow.ai
check "setup with the same address (domain stripped) only shows it" "0" "$RC"
check "same address sends no PATCH" "GET" "$(last .method)"
has "same address: permanent note" "This address is permanent" "$OUT"
mode locked; run Tercera setup tercera -y; mode ok
check "backend 409 handle_locked fails" "1" "$RC"
check "handle_locked came from the PATCH" '{"handle":"tercera"}' "$(grep PATCH "$TMP/requests.jsonl" | tail -n 1 | jq -c .body)"
has "handle_locked message" "The address of Tercera is permanent: race@in.hiveflow.ai." "$OUT"
hasnt "handle_locked is not 'taken'" "already taken" "$OUT"
HF_LANG=es; run Nueva setup otra -y; HF_LANG=en
has "permanent message in Spanish" "La dirección de Nueva es permanente: nueva@in.hiveflow.ai." "$OUT"
HF_LANG=es; _hf_mail_tty() { return 1; }; OUT=$(hf_mail_cmd Nueva setup 2>&1 </dev/null); unset -f _hf_mail_tty; _hf_mail_tty() { [ -t 0 ]; }; HF_LANG=en
has "Spanish: existing address shows it is permanent" "La dirección es permanente: no se podrá cambiar después." "$OUT"
run Abeja setup
check "setup without handle on an address only shows it" "GET" "$(last .method)"
run Abeja off
check "off" '{"enabled":false}' "$(last '.body | tojson')"
has "off message" "Mail off for 🤖 Abeja" "$OUT"
run Abeja on
check "on" '{"enabled":true}' "$(last '.body | tojson')"
run Abeja wake all
check "wake all" '{"wakeOn":"all"}' "$(last '.body | tojson')"
has "wake all warns" "Careful" "$OUT"
run Abeja wake trusted
check "wake trusted" '{"wakeOn":"trusted"}' "$(last '.body | tojson')"
run Abeja wake maybe
check "wake needs trusted|all" "1" "$RC"

# ── trusted senders ──
run Abeja trust
has "trust list: account sender" "✓ jo@example.com  (your account · can't be removed)" "$OUT"
OUT=$(echo 123456 | hf_mail_cmd Abeja trust add pa@example.com 2>&1); RC=$?
check "trust add exit code" "0" "$RC"
check "trust add verifies with the typed code" '{"email":"pa@example.com","code":"123456"}' "$(last '.body | tojson')"
has "trust add: code sent" "We sent a 6-digit code to pa@example.com" "$OUT"
has "trust add: verified" "pa@example.com is now a trusted sender" "$OUT"
run Abeja trust add qa@example.com
check "trust add without a code leaves it pending" "0" "$RC"
has "pending hint" "trust verify qa@example.com <code>" "$OUT"
run Abeja trust
has "trust list: pending" "… qa@example.com  (waiting for the code until 2026-12-03 11:00)" "$OUT"
run Abeja trust verify qa@example.com 000000
check "wrong code fails" "1" "$RC"; has "wrong code message" "Wrong code" "$OUT"
run Abeja trust verify qa@example.com 12
has "code must have 6 digits" "The code has 6 digits" "$OUT"
run Abeja trust add qa@example.com --code 123456
check "trust add --code" "POST /api/agents/$AGENT/mail/trusted-senders/verify" "$(last '.method + " " + .path')"
run Abeja trust rm pa+x@example.com
check "trust rm url-encodes" "/api/agents/$AGENT/mail/trusted-senders/pa%2Bx%40example.com" "$(last .path)"
run Abeja trust rm jo@example.com
has "account email can't be removed" "can't be removed" "$OUT"
run Abeja trust add notanemail
check "trust add needs an email" "1" "$RC"

# ── misc ──
run Abeja frobnicate
check "unknown subcommand" "1" "$RC"
run help
has "help" "/mail <agent> trust [add|rm|verify]" "$OUT"
has "help: address is permanent" "create its address (permanent" "$OUT"
hasnt "help: no 'change' address" "change its address" "$OUT"
run
has "needs an agent" "Which agent?" "$OUT"
run bbbbbbbbbbbbbbbbbbbbbbbb
has "not the owner" "only for the agent's owner" "$OUT"
FAKE_TOKEN="" run Abeja
check "without session" "1" "$RC"
HF_TABS_IN_SESSION=1 run "$AGENT"
has "in a conversation the hints use /mail" "/mail read <id>" "$OUT"
if printf '%s' "$OUT" | grep -q 'jq: error'; then check "no jq errors" "" "jq error"; fi

echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
