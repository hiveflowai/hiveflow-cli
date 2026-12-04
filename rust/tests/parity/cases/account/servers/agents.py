# Fake backend for `hiveflow agents` (list + conversation + chat). The agent "answers"
# every chat message right away, so the session sees a new message on the next poll.
import http.server, json, socketserver, sys, urllib.parse
AGENT = 'aaaaaaaaaaaaaaaaaa0b1c2d'
state = {'messages': [
    {'role': 'user', 'content': 'Hola'},
    {'role': 'assistant', 'content': 'Here is the report\n\nsee https://hf.ai/r/1',
     'files': [{'name': 'report.pdf', 'mimeType': 'application/pdf', 'size': 1200, 'url': 'https://files.example.com/report.pdf'}]},
]}
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, status, out):
        raw = json.dumps(out).encode()
        self.send_response(status); self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(raw))); self.end_headers(); self.wfile.write(raw)
    def handle_any(self, method):
        u = urllib.parse.urlparse(self.path)
        n = int(self.headers.get('Content-Length') or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        with open(sys.argv[2], 'a') as f:
            f.write(json.dumps({'method': method, 'path': self.path, 'auth': self.headers.get('Authorization'), 'body': body}) + '\n')
        p = u.path.split('/')[1:]
        if p == ['api', 'agents']:
            return self.reply(200, {'success': True, 'data': [
                {'_id': AGENT, 'name': 'Abeja', 'presence': {'state': 'working'}, 'computer': {'status': 'connected', 'host': 'mac-mini'}},
                {'_id': 'bbbbbbbbbbbbbbbbbb0b1c2e', 'name': 'Dormida'}]})
        if p == ['api', 'agents', AGENT, 'conversation']:
            return self.reply(200, {'success': True, 'data': {'sessionId': 'sess1', 'messages': state['messages']}})
        if p == ['api', 'agents', AGENT, 'chat'] and method == 'POST':
            state['messages'].append({'role': 'user', 'content': body['message']})
            state['messages'].append({'role': 'assistant', 'content': 'Got it: ' + body['message']})
            return self.reply(200, {'success': True, 'data': {}})
        self.reply(404, {})
    def do_GET(self): self.handle_any('GET')
    def do_POST(self): self.handle_any('POST')
class S(http.server.HTTPServer):
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = '127.0.0.1', self.server_address[1]
srv = S(('127.0.0.1', 0), H)
open(sys.argv[1], 'w').write(str(srv.server_port))
srv.serve_forever()
