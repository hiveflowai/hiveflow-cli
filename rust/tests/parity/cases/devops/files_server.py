#!/usr/bin/env python3
"""Servidor de archivos falso (S3/CDN/health) para los casos de paridad devops."""
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def _send(self, code, body=b"", hdr=None):
        self.send_response(code)
        for k, v in (hdr or {}).items(): self.send_header(k, v)
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        p = self.path
        if p.startswith("/ok/"): self._send(200, ("VIDEO-" + p.rsplit("/", 1)[-1]).encode())
        elif p.startswith("/expired/"): self._send(403, b"expired")
        elif p == "/health": self._send(200, b"ok")
        elif p == "/redirect": self._send(302, b"", {"Location": "/health"})
        elif p == "/down": self._send(503, b"down")
        else: self._send(404, b"nope")
    def do_PUT(self):
        n = int(self.headers.get("content-length") or 0); self.rfile.read(n)
        p = self.path
        if p.startswith("/s3/p"): self._send(200, b"", {"ETag": '"etag-%s"' % p[5:]})
        else: self._send(500, b"fail")
srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
open(sys.argv[1], "w").write(str(srv.server_address[1]))
srv.serve_forever()
