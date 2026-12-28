#!/usr/bin/env python3
"""Local stand-in for Silicon Organizations and Silicon Apps, for development only.

It answers the four calls Silicon Payments makes: which org an account works for, an org's members,
an app's authors, and the apps an account is an author of. It reads .dev/directory.json on every request, so tests edit that file freely:

  {"orgs": {"org_acme": {"name": "Acme", "members": [{"uuid": "...", "id": "c:asha", "kind": "carbon", "role": "owner"}]}},
   "authors": {"demo-write": [{"uuid": "...", "id": "c:dev"}]}}
"""
import json
import pathlib
import sys
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = pathlib.Path(__file__).resolve().parents[1]
ACCOUNTS = "http://localhost:8849"


def directory():
    path = ROOT / ".dev/directory.json"
    return json.loads(path.read_text()) if path.exists() else {}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, body):
        raw = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def caller(self):
        request = urllib.request.Request(f"{ACCOUNTS}/v1/userinfo", headers={"authorization": self.headers.get("authorization", "")})
        try:
            with urllib.request.urlopen(request, timeout=5) as response:
                return json.load(response).get("uuid")
        except OSError:
            return None

    def do_GET(self):
        parts = self.path.split("?")[0].strip("/").split("/")
        data = directory()
        if parts[:2] == ["v1", "apps"] and parts[3:] == ["authors"]:
            return self.reply(200, {"items": data.get("authors", {}).get(parts[2], [])})
        if parts[:2] == ["v1", "authors"] and len(parts) == 3:
            mine = [app for app, people in data.get("authors", {}).items() if any(p["uuid"] == parts[2] for p in people)]
            return self.reply(200, {"items": [{"app_id": app, "name": app.replace("-", " ").title(), "logo": ""} for app in mine]})
        if parts[:3] == ["v1", "integrations", "silicon-payments"]:
            uuid = self.caller()
            if not uuid:
                return self.reply(401, {"error": {"code": "authentication_required", "message": "Sign in."}})
            mine = [(org, o, m) for org, o in data.get("orgs", {}).items() for m in o["members"] if m["uuid"] == uuid]
            if parts[3:] == ["me"]:
                return self.reply(200, {"organizations": [
                    {"org_id": org, "name": o["name"], "capabilities": {"admin": m.get("role") in ("owner", "admin")}} for org, o, m in mine]})
            if parts[3:4] == ["orgs"] and any(org == parts[4] for org, _, _ in mine):
                return self.reply(200, {"org_id": parts[4], "members": data["orgs"][parts[4]]["members"]})
        self.reply(404, {"error": {"code": "not_found", "message": "Not found."}})


if __name__ == "__main__":
    ThreadingHTTPServer.request_queue_size = 128  # The default queue of 5 drops connections when many requests come at once.
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 8857), Handler).serve_forever()
