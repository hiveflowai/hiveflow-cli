#!/usr/bin/env python3
"""LLM falso para la paridad del grupo engine: responde EN ORDEN los cuerpos de
--script (lista JSON; tras el último repite el último) y registra cada petición
(método, ruta, headers de auth/modelo, cuerpo JSON) en --log (JSONL).

  python3 mock_llm.py --script resp.json --log req.jsonl --port-file port
"""
import argparse, json, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ap = argparse.ArgumentParser()
ap.add_argument("--script", required=True)
ap.add_argument("--log", required=True)
ap.add_argument("--port-file", default="")
a = ap.parse_args()
script = json.load(open(a.script))
lock = threading.Lock()
state = {"i": 0}
KEEP = ("x-api-key", "authorization", "anthropic-version", "x-goog-api-key", "content-type")

class H(BaseHTTPRequestHandler):
    def log_message(self, *x): pass
    def do_POST(self):
        n = int(self.headers.get("content-length") or 0)
        raw = self.rfile.read(n) if n else b""
        try: body = json.loads(raw) if raw else None
        except Exception: body = raw.decode("utf-8", "replace")
        with lock:
            rec = {"method": self.command, "path": self.path,
                   "headers": {k: self.headers.get(k) for k in KEEP if self.headers.get(k)}, "body": body}
            with open(a.log, "a") as f: f.write(json.dumps(rec, sort_keys=True) + "\n")
            resp = script[min(state["i"], len(script) - 1)]; state["i"] += 1
        out = (resp if isinstance(resp, str) else json.dumps(resp)).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers(); self.wfile.write(out)
    do_GET = do_POST

srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
if a.port_file: open(a.port_file, "w").write(str(srv.server_address[1]))
srv.serve_forever()
