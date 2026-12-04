# Copied verbatim from tests/test_memory_cli.sh (same fake backend for the Rust port).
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
