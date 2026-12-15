# Fake /api/brain backend (contract v1: notes, search, graph) shared by
# tests/test_brain_cli.sh and rust/tests/account_brain.rs.
# Answers wrapped in {success, data}; with X-Organization-Id: bare the graph comes bare.
import http.server, json, re, sys, urllib.parse

def slugify(s):
    s = s.lower().strip()
    s = re.sub(r'[^a-z0-9/_-]+', '-', s)
    return re.sub(r'-+', '-', s).strip('-/')

def mk(slug, title, body, vis='org', tags=None, upd='2026-12-01T10:00:00.000Z'):
    return {'slug': slug, 'title': title, 'body': body, 'visibility': vis, 'tags': tags or [],
            'links': re.findall(r'\[\[([^\]|#]+)', body), 'updatedAt': upd, 'updatedBy': 'u1'}

notes = [
    mk('clients/acme', 'Acme', 'Big client. See [[processes/onboarding]].', tags=['client']),
    mk('processes/onboarding', 'Onboarding', 'Steps for new clients. Owner: [[people/ana]].'),
    mk('people/ana', 'Ana', 'Sales lead.'),
    mk('ideas', 'Ideas', 'Private scratchpad', vis='private', upd='2026-12-03T08:00:00.000Z'),
]

def folder(slug): return slug.rsplit('/', 1)[0] if '/' in slug else ''

def in_scope(n, scope):
    return scope in ('', 'all') or n['visibility'] == ('private' if scope == 'private' else 'org')

class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, status, out, wrap=True):
        raw = json.dumps({'success': status < 400, 'data': out} if wrap and status < 400 else out).encode()
        self.send_response(status); self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(raw))); self.end_headers(); self.wfile.write(raw)
    def handle_any(self, method):
        u = urllib.parse.urlparse(self.path); q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
        n = int(self.headers.get('Content-Length') or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        with open(sys.argv[2], 'a') as f:
            f.write(json.dumps({'method': method, 'path': self.path, 'auth': self.headers.get('Authorization'),
                                'org': self.headers.get('X-Organization-Id'), 'body': body}) + '\n')
        p = u.path
        scope = q.get('scope', '')
        if method == 'GET' and p == '/api/brain/notes':
            fo = q.get('folder', '')
            out = [{'slug': x['slug'], 'title': x['title'], 'visibility': x['visibility'], 'tags': x['tags'],
                    'folder': folder(x['slug']), 'updatedAt': x['updatedAt'], 'excerpt': x['body'][:40]}
                   for x in notes if in_scope(x, scope) and (not fo or x['slug'].startswith(fo.strip('/') + '/'))
                   and (not q.get('tag') or q['tag'] in x['tags'])]
            lim = int(q.get('limit', '50'))
            nxt = 'c2' if len(out) > lim else None
            return self.reply(200, {'notes': out[:lim], 'nextCursor': nxt})
        if method == 'GET' and p == '/api/brain/search':
            t = q.get('q', '').lower()
            res = [{'slug': x['slug'], 'title': x['title'], 'snippet': x['body'][:60], 'score': 1.5}
                   for x in notes if t in (x['title'] + ' ' + x['body']).lower()]
            return self.reply(200, {'results': res[:int(q.get('limit', '20'))]})
        if method == 'GET' and p == '/api/brain/graph':
            vis = [x for x in notes if in_scope(x, scope)]
            slugs = {x['slug'] for x in vis}
            edges = [{'source': x['slug'], 'target': l} for x in vis for l in x['links'] if l in slugs]
            deg = {s: 0 for s in slugs}
            for e in edges: deg[e['source']] += 1; deg[e['target']] += 1
            nodes = [{'id': x['slug'], 'title': x['title'], 'folder': folder(x['slug']), 'visibility': x['visibility'],
                      'degree': deg[x['slug']]} for x in vis]
            return self.reply(200, {'nodes': nodes, 'edges': edges}, wrap=(self.headers.get('X-Organization-Id') != 'bare'))
        if p.startswith('/api/brain/notes/'):
            slug = urllib.parse.unquote(p[len('/api/brain/notes/'):])
            if method == 'PUT':
                vis = (body or {}).get('visibility', 'org')
                slug = slugify(slug)
                old = [x for x in notes if x['slug'] == slug and x['visibility'] == vis]
                for x in old: notes.remove(x)
                text = (old[0]['body'] + '\n' + body['body']) if (old and body.get('append')) else body['body']
                note = mk(slug, body.get('title') or (old[0]['title'] if old else slug), text, vis, body.get('tags'), '2026-12-14T12:00:00.000Z')
                notes.append(note)
                return self.reply(201 if not old else 200, {'note': note, 'created': not old})
            hit = [x for x in notes if x['slug'] == slug and in_scope(x, scope)]
            if not hit: return self.reply(404, {'success': False, 'message': 'Note not found'})
            if method == 'DELETE':
                notes.remove(hit[0]); return self.reply(200, {'deleted': True})
            back = [{'slug': x['slug'], 'title': x['title']} for x in notes if slug in x['links']]
            return self.reply(200, {'note': hit[0], 'backlinks': back})
        self.reply(404, {})
    def do_GET(self): self.handle_any('GET')
    def do_PUT(self): self.handle_any('PUT')
    def do_DELETE(self): self.handle_any('DELETE')
srv = http.server.HTTPServer(('127.0.0.1', 0), H)
open(sys.argv[1], 'w').write(str(srv.server_port))
srv.serve_forever()
