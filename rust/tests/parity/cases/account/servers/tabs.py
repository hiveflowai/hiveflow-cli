# Copied verbatim from tests/test_agent_tabs_cli.sh (same fake backend for the Rust port).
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
