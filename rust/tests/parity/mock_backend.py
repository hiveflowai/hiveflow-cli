#!/usr/bin/env python3
"""Backend falso de Hiveflow para pruebas de paridad bash ↔ Rust.

Registra cada petición en JSONL y responde según reglas.

  python3 mock_backend.py --port 0 --log req.jsonl --rules rules.json --port-file port.txt

rules.json: lista de {"method": "GET", "path": "^/api/app-instances/b1$",
                      "status": 200, "body": {...}}   (path = regex sobre path+query)
Sin regla que coincida: 200 {"success": true, "data": {}}.
Cada línea del log: {"method","path","query","headers":{authorization,x-organization-id,
x-workspace-id,content-type},"body": <json o texto>}
"""
import argparse, json, re, sys, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ap = argparse.ArgumentParser()
ap.add_argument("--port", type=int, default=0)
ap.add_argument("--log", required=True)
ap.add_argument("--rules", default="")
ap.add_argument("--port-file", default="")
a = ap.parse_args()
rules = json.load(open(a.rules)) if a.rules else []
lock = threading.Lock()
KEEP = ("authorization", "x-organization-id", "x-workspace-id", "content-type")

class H(BaseHTTPRequestHandler):
    def log_message(self, *x): pass
    def _do(self):
        n = int(self.headers.get("content-length") or 0)
        raw = self.rfile.read(n) if n else b""
        try: body = json.loads(raw) if raw else None
        except Exception: body = raw.decode("utf-8", "replace")
        path, _, query = self.path.partition("?")
        rec = {"method": self.command, "path": path, "query": query,
               "headers": {k: self.headers.get(k) for k in KEEP if self.headers.get(k)},
               "body": body}
        with lock, open(a.log, "a") as f: f.write(json.dumps(rec, sort_keys=True) + "\n")
        status, resp = 200, {"success": True, "data": {}}
        for r in rules:
            if r.get("method", self.command) == self.command and re.search(r["path"], self.path):
                status, resp = r.get("status", 200), r.get("body", {}); break
        out = resp if isinstance(resp, str) else json.dumps(resp)
        out = out.encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers(); self.wfile.write(out)
    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = _do

srv = ThreadingHTTPServer(("127.0.0.1", a.port), H)
if a.port_file: open(a.port_file, "w").write(str(srv.server_address[1]))
print(srv.server_address[1], flush=True)
srv.serve_forever()
