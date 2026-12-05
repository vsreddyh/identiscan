#!/usr/bin/env python3
"""Tiny backend-stub for small-box validation (no mongo, no node).

Mimics the two kiosk contract endpoints the Rust apps hit:
  GET  /admin/checkRoll?roll=TEST01  -> {"exists": true}
  POST /admin/compare (multipart roll+jpeg) -> {"match": true}
Used only to prove backend+stub survives under a 1g-capped container.
"""
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse, parse_qs

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass
    def _json(self, obj, code=200):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        u = urlparse(self.path)
        if u.path == "/admin/checkRoll":
            q = parse_qs(u.query)
            roll = (q.get("roll", [""])[0] or "").upper()
            self._json({"exists": True, "roll": roll})
        elif u.path == "/health":
            self._json({"ok": True})
        else:
            self._json({"error": "not found"}, 404)
    def do_POST(self):
        u = urlparse(self.path)
        if u.path == "/admin/compare":
            ln = int(self.headers.get("Content-Length", "0"))
            self.rfile.read(ln)
            self._json({"match": True, "message": "stub verdict"})
        else:
            self._json({"error": "not found"}, 404)

if __name__ == "__main__":
    HTTPServer(("0.0.0.0", 5003), H).serve_forever()
