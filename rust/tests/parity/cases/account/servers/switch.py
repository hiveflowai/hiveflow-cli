# Fake /api/master-switch backend (contract of hiveflow-backend feat/master-switch) used by
# rust/tests/account_switch.rs.
#   GET  /api/master-switch           state of every layer (always open)
#   POST /api/master-switch/engage    turn a layer off (always open)
#   POST /api/master-switch/release   turn it on: 403 master_switch_release_requires_session
#                                     (423 while this access is blocked)
# Any other /api call answers 423 master_switch_engaged while a layer blocks this access.
# PUT /mode {"mode": "free|user|organization|device|platform"} picks the layer that blocks.
import http.server, json, sys

state = {'mode': 'free'}
MESSAGES = {
    'platform': 'Hiveflow is paused by its master switch. Nothing runs until Hiveflow turns it back on.',
    'organization': 'The master switch of this organization is off. An owner or admin must turn it back on in Hiveflow.',
    'user': 'Your personal master switch is off. Turn it back on in Hiveflow (Settings \u2192 Security) to continue.',
    'device': 'This device or connection is switched off. Turn it back on in Hiveflow (Settings \u2192 Security) to continue.',
}
OFF = {'engaged': True, 'engagedAt': '2026-12-21T10:05:00.000Z', 'engagedBy': 'u1', 'engagedVia': 'web', 'reason': 'lost laptop'}
ON = {'engaged': False, 'engagedAt': None, 'engagedBy': None, 'engagedVia': None, 'reason': None}

def layer(on): return dict(OFF if on else ON)

def status(org):
    m = state['mode']
    orgs = [{'organizationId': 'org1', 'name': 'Acme', 'role': 'owner', **layer(m == 'organization')},
            {'organizationId': 'org2', 'name': 'Beta', 'role': 'admin', **layer(False)}]
    blocking = {'free': [], 'user': ['personal'], 'organization': ['organization'], 'device': ['device'], 'platform': ['platform']}[m]
    return {
        'platform': {**layer(m == 'platform'), 'canManage': False},
        'personal': layer(m == 'user'),
        'organization': {**orgs[0], 'canManage': True, 'agentsHalted': False, 'haltedAgents': []} if org or m == 'organization' else None,
        'organizations': orgs,
        'devices': [
            {'kind': 'key', 'id': 'key00001', 'type': 'cli', 'label': 'CLI: laptop', 'lastSeenAt': '2026-12-21T09:00:00.000Z',
             'controllable': True, 'current': True, 'engaged': m == 'device', 'engagedAt': OFF['engagedAt'] if m == 'device' else None},
            {'kind': 'mcp', 'id': 'mcp00002', 'type': 'connector', 'label': 'Claude', 'lastSeenAt': None,
             'controllable': True, 'current': False, 'engaged': False, 'engagedAt': None},
            {'kind': 'app', 'id': None, 'type': 'ios', 'label': 'iPhone', 'lastSeenAt': '2026-12-19T12:00:00.000Z',
             'controllable': False, 'current': False, 'engaged': False, 'engagedAt': None},
        ],
        'blocking': blocking,
        'canRelease': False,
    }

class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, code, out):
        raw = json.dumps(out).encode()
        self.send_response(code); self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(raw))); self.end_headers(); self.wfile.write(raw)
    def blocked(self):
        m = state['mode']
        self.reply(423, {'success': False, 'code': 'master_switch_engaged', 'scope': m, 'message': MESSAGES[m],
                         'masterSwitch': {'scope': m, 'engagedAt': OFF['engagedAt']}})
    def handle_any(self, method):
        n = int(self.headers.get('Content-Length') or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        p = self.path.split('?')[0]
        if method == 'PUT' and p == '/mode':
            state['mode'] = body['mode']; return self.reply(200, {'ok': True})
        org = self.headers.get('X-Organization-Id')
        with open(sys.argv[2], 'a') as f:
            f.write(json.dumps({'method': method, 'path': self.path, 'auth': self.headers.get('Authorization'), 'org': org, 'body': body}) + '\n')
        if method == 'GET' and p == '/api/master-switch':
            return self.reply(200, {'success': True, 'data': status(org)})
        if method == 'POST' and p == '/api/master-switch/engage':
            b = body or {}; scope = b.get('scope')
            if scope == 'organization' and not (b.get('organization_id') or org):
                return self.reply(400, {'success': False, 'message': 'organization_id is required for this scope'})
            if scope == 'agent' and b.get('agent_id') != 'aaaaaaaaaaaaaaaaaa0b1c2d':
                return self.reply(404, {'success': False, 'message': 'Agent not found'})
            out = {'scope': scope, **layer(True), 'engagedVia': 'cli', 'reason': b.get('reason')}
            if scope == 'organization': out['organizationId'] = b.get('organization_id') or org
            if scope == 'organizations': out = {'scope': scope, 'engaged': True, 'count': 2, 'organizations': []}
            if scope == 'device': out['device'] = {**b.get('device', {}), 'label': 'CLI: laptop'}
            if scope == 'agent': out = {'scope': scope, 'agentId': b['agent_id'], 'name': 'Ventas', 'engaged': True}
            return self.reply(200, {'success': True, 'data': out})
        if state['mode'] != 'free': return self.blocked()
        if method == 'POST' and p == '/api/master-switch/release':
            return self.reply(403, {'success': False, 'code': 'master_switch_release_requires_session',
                                    'message': 'Turning a master switch back on requires a signed-in person in Hiveflow (web, mobile or desktop app).'})
        if method == 'GET' and p == '/api/brain/notes':
            return self.reply(200, {'success': True, 'data': {'notes': [], 'nextCursor': None}})
        self.reply(404, {'success': False, 'message': 'Not found'})
    def do_GET(self): self.handle_any('GET')
    def do_POST(self): self.handle_any('POST')
    def do_PUT(self): self.handle_any('PUT')
    def do_DELETE(self): self.handle_any('DELETE')

srv = http.server.HTTPServer(('127.0.0.1', 0), H)
with open(sys.argv[1], 'w') as f: f.write(str(srv.server_address[1]))
srv.serve_forever()
