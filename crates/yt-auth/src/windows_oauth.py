"""Windows desktop OAuth helper. Only encrypted session data crosses the disk boundary."""
import base64
import ctypes as c
import hashlib
import json
import os
import secrets
import sys
import time
import urllib.parse as url
import urllib.request as http
import webbrowser
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

SCOPE = "https://www.googleapis.com/auth/youtube"


class Blob(c.Structure):
    _fields_ = [("size", c.c_uint32), ("data", c.c_void_p)]


def protect(data, decrypt=False):
    buf = c.create_string_buffer(data)
    src = Blob(len(data), c.addressof(buf))
    dst = Blob()
    dll = c.windll.crypt32
    fn = dll.CryptUnprotectData if decrypt else dll.CryptProtectData
    if not fn(c.byref(src), None, None, None, None, 1, c.byref(dst)):
        raise c.WinError()
    try:
        return c.string_at(dst.data, dst.size)
    finally:
        c.windll.kernel32.LocalFree(c.c_void_p(dst.data))


def authorize(client_id, launch=webbrowser.open, timeout=300):
    verifier = secrets.token_urlsafe(64)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
    state = secrets.token_urlsafe(32)
    result = {}

    class Callback(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            parsed = url.urlsplit(self.path)
            query = url.parse_qs(parsed.query)
            if parsed.path != "/" or query.get("state") != [state] or self.headers.get("Host") != host:
                self.send_error(400)
                return
            result.update(query)
            self.send_response(200)
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Type", "text/plain")
            self.end_headers()
            self.wfile.write(b"Return to Materialfy to check sign-in. You can close this tab.")

    with HTTPServer(("127.0.0.1", 0), Callback) as server:
        host = f"127.0.0.1:{server.server_port}"
        redirect = f"http://{host}/"
        params = dict(client_id=client_id, redirect_uri=redirect, response_type="code",
                      scope=SCOPE, state=state, code_challenge=challenge,
                      code_challenge_method="S256", access_type="offline", prompt="consent")
        server.timeout = 1
        if not launch("https://accounts.google.com/o/oauth2/v2/auth?" + url.urlencode(params)):
            raise RuntimeError("Browser unavailable")
        deadline = time.monotonic() + timeout
        while not result and time.monotonic() < deadline:
            server.handle_request()
    if "error" in result or len(result.get("code", [])) != 1:
        raise InterruptedError()
    return dict(grant_type="authorization_code", code=result["code"][0],
                code_verifier=verifier, redirect_uri=redirect)


def exchange(client, grant):
    body = url.urlencode({**client, **grant}).encode()
    with http.urlopen("https://oauth2.googleapis.com/token", body, timeout=25) as response:
        token = json.load(response)
    if token["token_type"].lower() != "bearer" or not token["access_token"]:
        raise ValueError("Invalid token")
    return token


def run(client, saved, login=authorize, request=exchange):
    if saved:
        session = json.loads(protect(base64.b64decode(saved, validate=True), True))
        if session["client"] != client["client_id"]:
            raise ValueError("Client changed")
        if session["expires"] <= time.time() + 60:
            token = request(client, dict(grant_type="refresh_token", refresh_token=session["refresh"]))
            return dict(access=token["access_token"], expires=int(time.time()) + token["expires_in"])
        return dict(access=session["access"], expires=session["expires"])
    token = request(client, login(client["client_id"]))
    session = dict(client=client["client_id"], refresh=token["refresh_token"],
                   access=token["access_token"], expires=int(time.time()) + token["expires_in"])
    return dict(saved=base64.b64encode(protect(json.dumps(session).encode())).decode())


if __name__ == "__main__":
    try:
        path = Path(os.getenv("MATERIALFY_GOOGLE_OAUTH_FILE") or
                    Path(os.environ["LOCALAPPDATA"]) / "Materialfy" / "google-oauth.json")
        if not path.exists() and not os.getenv("MATERIALFY_GOOGLE_OAUTH_FILE"):
            path = Path(r"D:\tools\materialfy-oauth.json")
        config = json.loads(path.read_text(encoding="utf-8-sig"))["installed"]
        client = {k: config[k] for k in ("client_id", "client_secret")}
        if not client["client_id"].endswith(".apps.googleusercontent.com"):
            raise ValueError()
    except Exception:
        sys.exit(3)
    try:
        print(json.dumps(run(client, sys.stdin.read().strip())))
    except InterruptedError:
        sys.exit(2)
    except Exception:
        sys.exit(4)
