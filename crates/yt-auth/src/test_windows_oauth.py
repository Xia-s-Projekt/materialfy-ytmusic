import threading
import unittest
import urllib.error
import windows_oauth as app


class Login(unittest.TestCase):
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
