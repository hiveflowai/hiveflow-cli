# Fake /api/brain backend (contract v1: notes, search, graph) shared by
# tests/test_brain_cli.sh and rust/tests/account_brain.rs.
# Answers wrapped in {success, data}; with X-Organization-Id: bare the graph comes bare.
# Skills (contract of hiveflow-backend feat/brain-skills): read-only notes in skills/ with
# source 'skill', skillId, skillKind, readOnly; PUT/DELETE under skills/ → 409 brain.read_only_skill.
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

def skill(slug, title, body, kind, sid, vis='org', upd='2026-11-20T09:00:00.000Z'):
    n = mk(slug, title, body, vis, ['skill', kind], upd)
    n.update({'folder': 'skills', 'source': 'skill', 'skillId': sid, 'skillKind': kind, 'readOnly': True, 'updatedBy': None})
    return n

skills = [
    skill('skills/pitch-deck', 'Pitch deck', 'How to build a pitch deck for [[clients/acme]].', 'instructions', 'sk0000000000000000000001'),
    skill('skills/brand-voice', 'Brand voice', 'Tone: warm and direct.', 'brand', 'sk0000000000000000000002', vis='private',
          upd='2026-11-15T09:00:00.000Z'),
]
SKILL_KEYS = ('source', 'skillId', 'skillKind', 'readOnly')
def extra(x): return {k: x[k] for k in SKILL_KEYS if k in x}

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
                    'folder': folder(x['slug']), 'updatedAt': x['updatedAt'], 'excerpt': x['body'][:40], **extra(x)}
                   for x in notes + skills if in_scope(x, scope) and (not fo or x['slug'].startswith(fo.strip('/') + '/'))
                   and (not q.get('tag') or q['tag'] in x['tags'])]
            lim = int(q.get('limit', '50'))
            nxt = 'c2' if len(out) > lim else None
            return self.reply(200, {'notes': out[:lim], 'nextCursor': nxt})
        if method == 'GET' and p == '/api/brain/search':
            t = q.get('q', '').lower()
            res = [{'slug': x['slug'], 'title': x['title'], 'snippet': x['body'][:60], 'score': 1.5, **extra(x)}
                   for x in notes + skills if t in (x['title'] + ' ' + x['body']).lower()]
            return self.reply(200, {'results': res[:int(q.get('limit', '20'))]})
        if method == 'GET' and p == '/api/brain/graph':
            vis = [x for x in notes + skills if in_scope(x, scope)]
            slugs = {x['slug'] for x in vis}
            edges = [{'source': x['slug'], 'target': l} for x in vis for l in x['links'] if l in slugs]
            deg = {s: 0 for s in slugs}
            for e in edges: deg[e['source']] += 1; deg[e['target']] += 1
            nodes = [{'id': x['slug'], 'title': x['title'], 'folder': folder(x['slug']), 'visibility': x['visibility'],
                      'degree': deg[x['slug']], **extra(x)} for x in vis]
            return self.reply(200, {'nodes': nodes, 'edges': edges}, wrap=(self.headers.get('X-Organization-Id') != 'bare'))
        if p.startswith('/api/brain/notes/'):
            slug = urllib.parse.unquote(p[len('/api/brain/notes/'):])
            if method in ('PUT', 'DELETE') and slug.startswith('skills/'):
                sk = next((x for x in skills if x['slug'] == slug), None)
                msg = (f'"{slug}" is the skill "{sk["title"]}": skills are read-only in the brain.' if sk
                       else 'The skills/ folder holds the organization\'s skills and is read-only.')
                return self.reply(409, {'success': False, 'code': 'brain.read_only_skill', 'message': msg,
                                        'skillId': sk['skillId'] if sk else None, 'slug': slug})
            if method == 'PUT':
                vis = (body or {}).get('visibility', 'org')
                slug = slugify(slug)
                old = [x for x in notes if x['slug'] == slug and x['visibility'] == vis]
                for x in old: notes.remove(x)
                text = (old[0]['body'] + '\n' + body['body']) if (old and body.get('append')) else body['body']
                note = mk(slug, body.get('title') or (old[0]['title'] if old else slug), text, vis, body.get('tags'), '2026-12-14T12:00:00.000Z')
                notes.append(note)
                return self.reply(201 if not old else 200, {'note': note, 'created': not old})
            hit = [x for x in notes + skills if x['slug'] == slug and in_scope(x, scope)]
            if not hit: return self.reply(404, {'success': False, 'message': 'Note not found'})
            if method == 'DELETE':
                notes.remove(hit[0]); return self.reply(200, {'deleted': True})
            back = [{'slug': x['slug'], 'title': x['title'], **({'source': 'skill', 'skillId': x['skillId']} if 'skillId' in x else {})}
                    for x in notes + skills if slug in x['links']]
            return self.reply(200, {'note': hit[0], 'backlinks': back})
        self.reply(404, {})
    def do_GET(self): self.handle_any('GET')
    def do_PUT(self): self.handle_any('PUT')
    def do_DELETE(self): self.handle_any('DELETE')
srv = http.server.HTTPServer(('127.0.0.1', 0), H)
open(sys.argv[1], 'w').write(str(srv.server_port))
srv.serve_forever()
