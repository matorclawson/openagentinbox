"""Wait only for the exact daemon started by this test, including restarts."""
import json
import secrets
import subprocess
import time
from urllib.request import build_opener, HTTPRedirectHandler, ProxyHandler

class LocalOnly(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        raise RuntimeError("unexpected health redirect")

def launch(binary, env, origin, cwd=None):
    nonce = secrets.token_hex(24)
    child = subprocess.Popen([binary, "serve"], cwd=cwd,
                             env={**env, "INBOX_DEPLOY_INSTANCE": nonce})
    client = build_opener(ProxyHandler({}), LocalOnly())
    try:
        end = time.monotonic() + 10
        while time.monotonic() < end:
            if child.poll() is not None:
                raise RuntimeError(f"server exited before readiness ({child.returncode})")
            try:
                with client.open(origin + "/api/health", timeout=1) as reply:
                    health = json.loads(reply.read(4096))
            except OSError:
                time.sleep(.05)
                continue
            if (health.get("product") != "openagentinbox" or
                    health.get("instance") != nonce or child.poll() is not None):
                raise RuntimeError("unexpected listener on fixture port")
            return child
        raise RuntimeError("fixture startup timed out")
    except BaseException:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(3)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
        raise
