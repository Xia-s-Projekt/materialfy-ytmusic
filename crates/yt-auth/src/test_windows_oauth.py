import threading
import subprocess
import sys
import tempfile
from pathlib import Path
import unittest
import urllib.error
import windows_oauth as app


class Login(unittest.TestCase):
    @unittest.skipUnless(app.os.name == "nt", "Windows DPAPI")
    def test_restore_in_new_process(self):
        client = {"client_id": "mock.apps.googleusercontent.com", "client_secret": "fixture"}
        token = dict(access_token="test-only", refresh_token="fake-refresh", expires_in=3600)
        with tempfile.TemporaryDirectory() as folder:
            config = Path(folder) / "client.json"
            config.write_text(app.json.dumps({"installed": client}))
            session = Path(folder) / "session.json"
            saved = app.run(client, "", lambda _: {}, lambda *_: token)
            session.write_text(app.json.dumps(saved))
            proc = subprocess.run([sys.executable, "-I", "-c", Path(app.__file__).read_text()],
                                  env=dict(app.os.environ, MATERIALFY_GOOGLE_OAUTH_FILE=str(config)),
                                  input=app.json.loads(session.read_text())["saved"], text=True,
                                  capture_output=True, check=True)
            self.assertEqual(app.json.loads(proc.stdout)["access"], "test-only")

    def test_browser_pkce_and_state(self):
        seen = []
        params = {}
        def launch(uri):
            params.update(app.url.parse_qs(app.url.urlsplit(uri).query))
            def callback():
                for state in ("wrong", params["state"][0]):
                    try:
                        with app.http.urlopen(params["redirect_uri"][0] + "?code=test&state=" + state) as response:
                            seen.append(response.status)
                    except urllib.error.HTTPError as error:
                        seen.append(error.code)
            self.worker = threading.Thread(target=callback)
            self.worker.start()
            return True
        grant = app.authorize("mock", launch, 5)
        self.worker.join()
        self.assertEqual(seen, [400, 200])
        self.assertEqual(grant["code"], "test")
        digest = app.hashlib.sha256(grant["code_verifier"].encode()).digest()
        self.assertEqual(app.base64.urlsafe_b64encode(digest).decode().rstrip("="), params["code_challenge"][0])

    @unittest.skipUnless(app.os.name == "nt", "Windows DPAPI")
    def test_encrypted_restore_and_refresh(self):
        client = {"client_id": "mock"}
        def request(_, grant):
            if "refresh_token" in grant:
                self.assertEqual(grant["refresh_token"], "mock-refresh")
                return dict(access_token="renewed", expires_in=3600)
            return dict(access_token="mock-access", refresh_token="mock-refresh", expires_in=10)
        blob = app.run(client, "", lambda _: {}, request)["saved"]
        self.assertNotIn(b"mock-refresh", app.base64.b64decode(blob))
        self.assertEqual(app.run(client, blob, request=request)["access"], "renewed")
        with self.assertRaises(ValueError):
            app.run({"client_id": "different"}, blob, request=request)


if __name__ == "__main__":
    unittest.main()
