# Copied verbatim from tests/test_agent_mail_cli.sh (same fake backend for the Rust port).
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
