#!/usr/bin/env python3
"""Run contracts/v1 against client binaries. See contracts/v1/README.md. Standard library only."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.error import HTTPError, URLError
from urllib.request import ProxyHandler, Request, build_opener
from uuid import uuid4

ROOT = Path(__file__).resolve().parent.parent
CASES = ROOT / "contracts" / "v1" / "cases"
TIMEOUT = 30
VARIABLE = re.compile(r"\$\{([a-z0-9_]+)\}")


class Failed(Exception):
    pass


def substitute(value, names):
    """Replace ${name} everywhere in case data. An unknown name fails the case."""
    if isinstance(value, dict):
        return {substitute(k, names): substitute(v, names) for k, v in value.items()}
    if isinstance(value, list):
        return [substitute(v, names) for v in value]
    if not isinstance(value, str):
        return value

    def lookup(found):
        if found.group(1) not in names:
            raise Failed(f"case names unknown variable {found.group(1)}")
        return str(names[found.group(1)])

    return VARIABLE.sub(lookup, value)


def match(expected, actual, names, where):
    """Objects and lists compare exactly, with JSON types. An object with a "$" key is a matcher."""
    if isinstance(expected, dict) and any(k.startswith("$") for k in expected):
        unknown = set(expected) - {"$any", "$match", "$save", "$has"}
        if unknown:
            raise Failed(f"{where}: unknown matcher {sorted(unknown)}")
        if "$match" in expected:
            if not isinstance(actual, str) or not re.fullmatch(substitute(expected["$match"], names), actual):
                raise Failed(f"{where}: {actual!r} does not match {expected['$match']!r}")
        if "$has" in expected:
            if not isinstance(actual, dict):
                raise Failed(f"{where}: expected an object, got {actual!r}")
            for key, value in expected["$has"].items():
                if key not in actual:
                    raise Failed(f"{where}: missing {key!r}")
                match(value, actual[key], names, f"{where}.{key}")
        if "$save" in expected:
            names[expected["$save"]] = actual
        return
    expected = substitute(expected, names) if isinstance(expected, str) else expected
    if type(expected) is not type(actual):
        raise Failed(f"{where}: expected {expected!r}, got {actual!r}")
    if isinstance(expected, dict):
        keys = {substitute(k, names): v for k, v in expected.items()}
        if set(keys) != set(actual):
            raise Failed(f"{where}: expected keys {sorted(keys)}, got {sorted(actual)}")
        for key, value in keys.items():
            match(value, actual[key], names, f"{where}.{key}")
    elif isinstance(expected, list):
        if len(expected) != len(actual):
            raise Failed(f"{where}: expected {len(expected)} items, got {actual!r}")
        for index, value in enumerate(expected):
            match(value, actual[index], names, f"{where}[{index}]")
    elif expected != actual:
        raise Failed(f"{where}: expected {expected!r}, got {actual!r}")


def parse_json(text, where):
    try:
        return json.loads(text)
    except ValueError:
        raise Failed(f"{where}: not JSON: {text[:200]!r}") from None


def build_text(spec, names):
    """A text is a string, or a list of strings and {"fill": CHARACTER, "count": N} parts."""
    parts = spec if isinstance(spec, list) else [spec]
    return "".join(substitute(p, names) if isinstance(p, str) else p["fill"] * p["count"] for p in parts)


class Stub:
    """A server that answers from the case's script and records every request."""

    def __init__(self):
        self.answers, self.seen = [], []
        stub = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def answer(self):
                length = int(self.headers.get("Content-Length") or 0)
                stub.seen.append((self.command, self.path, self.headers, self.rfile.read(length)))
                reply = stub.answers.pop(0) if stub.answers else {"status": 599, "text": "unscripted request"}
                if "json" in reply:
                    body = json.dumps(reply["json"]).encode()
                else:
                    body = reply.get("text", "").encode()
                with contextlib.suppress(BrokenPipeError, ConnectionResetError):
                    self.send_response(reply.get("status", 200))
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    for key, value in reply.get("headers", {}).items():
                        self.send_header(key, value)
                    self.end_headers()
                    self.wfile.write(body)

            do_GET = do_POST = answer

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.origin = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


class Daemon:
    """A real server with a fresh store and a signed-in owner, for cases a script cannot judge."""

    def __init__(self, binary, root):
        ui = root / "ui"
        ui.mkdir()
        (ui / "index.html").write_text("<title>fixture</title>")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        self.origin = f"http://127.0.0.1:{port}"
        data = root / "store"
        instance = str(uuid4())
        env = {"HOME": str(root), "PATH": os.defpath, "INBOX_DATA": str(data), "INBOX_UI": str(ui),
               "INBOX_PORT": str(port), "INBOX_ORIGIN": self.origin, "INBOX_DEPLOY_INSTANCE": instance}
        self.cookie = ""
        self.process = subprocess.Popen([binary, "serve"], env=env, stdout=subprocess.DEVNULL,
                                        stderr=subprocess.DEVNULL)
        try:
            for _ in range(200):
                if self.process.poll() is not None:
                    raise Failed(f"the daemon exited with {self.process.returncode}")
                with contextlib.suppress(URLError):
                    health, _ = self.call("health")
                    if health.get("instance") != instance:
                        raise Failed("another server answers on the daemon's port")
                    break
                time.sleep(.05)
            else:
                raise Failed("the daemon never became ready")
            _, headers = self.call("setup", {"username": "owner", "password": "temporary-password",
                                             "code": (data / "setup-code").read_text().strip()})
            self.cookie = headers["Set-Cookie"].split(";")[0]
        except BaseException:
            self.close()
            raise

    def call(self, path, data=None, token=None, expected=200):
        headers = {"Content-Type": "application/json", "Origin": self.origin}
        if token:
            headers["Authorization"] = "Bearer " + token
        elif self.cookie:
            headers["Cookie"] = self.cookie
        request = Request(f"{self.origin}/api/{path}", None if data is None else json.dumps(data).encode(), headers)
        try:
            response = build_opener(ProxyHandler({})).open(request, timeout=10)
        except HTTPError as exc:
            response = exc
        with response:
            if response.status != expected:
                raise Failed(f"{path}: server answered {response.status}, expected {expected}")
            return json.load(response), response.headers

    def close(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def snapshot(path):
    if not path.exists():
        return None
    return stat.S_IMODE(path.stat().st_mode), path.read_bytes()


class Case:
    def __init__(self, spec, writer, reader, daemon_binary, root):
        self.spec, self.client, self.reader = spec, writer, reader
        self.home = root / "home"
        self.home.mkdir(mode=0o700)
        self.kept = {}
        if spec.get("server") == "daemon":
            if not daemon_binary:
                raise Failed("this case needs --daemon")
            self.stub, self.daemon = None, Daemon(daemon_binary, root)
            origin = self.daemon.origin
        else:
            self.stub, self.daemon = Stub(), None
            origin = self.stub.origin
        self.names = {"origin": origin, "home": str(self.home), "hostname": socket.gethostname(),
                      "origin_id": hashlib.sha256(origin.encode()).hexdigest(),
                      "version": (ROOT / "VERSION").read_text().strip()}

    def close(self):
        (self.daemon or self.stub).close()

    def path(self, name):
        found = (self.home / substitute(name, self.names)).resolve()
        if self.home.resolve() not in found.parents and found != self.home.resolve():
            raise Failed(f"path leaves the case home: {name}")
        return found

    def step(self, step):
        kinds = [k for k in ("run", "write", "file", "dir", "keep", "kept", "do", "api") if k in step]
        if len(kinds) != 1:
            raise Failed(f"a step needs exactly one kind, found {kinds}")
        getattr(self, "step_" + kinds[0])(step)

    def step_do(self, step):
        if step["do"] != "switch":
            raise Failed(f"unknown action {step['do']!r}")
        self.client = self.reader

    def step_write(self, step):
        path = self.path(step["write"])
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        if "json" in step:
            path.write_text(json.dumps(substitute(step["json"], self.names)) + "\n")
        else:
            path.write_text(build_text(step["text"], self.names))
        path.chmod(int(step.get("mode", "0600"), 8))

    def step_file(self, step):
        path = self.path(step["file"])
        if step.get("absent"):
            if path.exists() or path.is_symlink():
                raise Failed(f"{step['file']} exists")
            return
        if not path.is_file():
            raise Failed(f"{step['file']} is missing")
        if "mode" in step and stat.S_IMODE(path.stat().st_mode) != int(step["mode"], 8):
            raise Failed(f"{step['file']} has mode {stat.S_IMODE(path.stat().st_mode):04o}, expected {step['mode']}")
        if "json" in step:
            match(step["json"], parse_json(path.read_text(), step["file"]), self.names, step["file"])
        if "text" in step:
            match(step["text"], path.read_text(), self.names, step["file"])

    def step_dir(self, step):
        path = self.path(step["dir"])
        if not path.is_dir():
            raise Failed(f"{step['dir']} is not a directory")
        if "mode" in step and stat.S_IMODE(path.stat().st_mode) != int(step["mode"], 8):
            raise Failed(f"{step['dir']} has mode {stat.S_IMODE(path.stat().st_mode):04o}, expected {step['mode']}")
        if "entries" in step:
            match(step["entries"], sorted(p.name for p in path.iterdir()), self.names, step["dir"])

    def step_keep(self, step):
        for name in step["keep"]:
            self.kept[name] = snapshot(self.path(name))

    def step_kept(self, step):
        for name in step["kept"]:
            if snapshot(self.path(name)) != self.kept[name]:
                raise Failed(f"{name} changed")

    def step_api(self, step):
        if not self.daemon:
            raise Failed("api steps need a daemon case")
        token = substitute(step["token"], self.names) if "token" in step else None
        data = substitute(step["data"], self.names) if "data" in step else None
        result, _ = self.daemon.call(substitute(step["api"], self.names), data, token, step.get("status", 200))
        if "json" in step:
            match(step["json"], result, self.names, step["api"])

    def step_run(self, step):
        if self.stub:
            self.stub.answers = substitute(step.get("answers", []), self.names)
            self.stub.seen = []
        elif "answers" in step or "requests" in step:
            raise Failed("a daemon case cannot script or inspect requests")
        args = substitute(step["run"], self.names)
        env = {"HOME": str(self.home), "PATH": os.defpath}
        env.update(substitute(step.get("env", {}), self.names))
        try:
            done = subprocess.run([self.client, *args], env=env, cwd=self.home, timeout=TIMEOUT, capture_output=True,
                                  input=build_text(step.get("stdin", ""), self.names).encode())
        except subprocess.TimeoutExpired:
            raise Failed(f"{args[:2]} did not exit within {TIMEOUT}s") from None
        label = " ".join(args[:3])
        stdout = done.stdout.decode("utf-8", "replace")
        stderr = done.stderr.decode("utf-8", "replace")
        if done.returncode != step.get("exit", 0):
            raise Failed(f"{label}: exit {done.returncode}, expected {step.get('exit', 0)}; stderr {stderr[-400:]!r}")
        # A refusal prints nothing a caller could mistake for a result.
        if "stdout" in step or done.returncode != 0:
            match(step.get("stdout", ""), stdout, self.names, f"{label} stdout")
        if "stdout_json" in step:
            match(step["stdout_json"], parse_json(stdout, f"{label} stdout"), self.names, f"{label} stdout")
        if "stdout_lines" in step:
            lines = [parse_json(line, f"{label} stdout") for line in stdout.splitlines()]
            match(step["stdout_lines"], lines, self.names, f"{label} stdout")
        if self.stub:
            self.check_requests(step.get("requests", []), label)
        # Standard error is text for people. A case may require a value inside it, never a sentence.
        if "stderr_has" in step:
            wanted = substitute(step["stderr_has"], self.names)
            if wanted not in stderr:
                raise Failed(f"{label}: stderr lacks {wanted!r}")

    def check_requests(self, expected, label):
        seen = self.stub.seen
        if len(seen) != len(expected):
            raise Failed(f"{label}: sent {len(seen)} requests {[s[:2] for s in seen]}, expected {len(expected)}")
        if self.stub.answers:
            raise Failed(f"{label}: {len(self.stub.answers)} scripted answers were never asked for")
        for index, (want, (method, target, headers, body)) in enumerate(zip(expected, seen)):
            where = f"{label} request {index}"
            match(want["method"], method, self.names, where + " method")
            match(want["target"], target, self.names, where + " target")
            # Credentials are always compared: a case that names none requires none.
            for key, header in (("bearer", "Authorization"), ("paired", "X-Inbox-Paired-Client")):
                values = headers.get_all(header) or []
                if key not in want:
                    if values:
                        raise Failed(f"{where}: unexpected {header}")
                    continue
                if len(values) != 1:
                    raise Failed(f"{where}: expected one {header}, got {len(values)}")
                value = values[0]
                if key == "bearer":
                    if not value.startswith("Bearer "):
                        raise Failed(f"{where}: Authorization is not a bearer credential")
                    value = value[len("Bearer "):]
                match(want[key], value, self.names, f"{where} {header}")
            for header, value in want.get("headers", {}).items():
                match(value, headers.get(header), self.names, f"{where} {header}")
            if "json" in want:
                match(want["json"], parse_json(body.decode("utf-8", "replace"), where), self.names, where + " body")
            elif "body" in want:
                match(want["body"], body.decode("utf-8", "replace"), self.names, where + " body")
            elif body:
                raise Failed(f"{where}: unexpected body {body[:200]!r}")


def run_case(path, writer, reader, daemon):
    spec = json.loads(path.read_text())
    unknown = set(spec) - {"about", "server", "steps"}
    if unknown or spec.get("server", "script") not in ("script", "daemon"):
        raise Failed(f"unknown case fields {sorted(unknown)} or server")
    with tempfile.TemporaryDirectory(prefix="oai-conform-") as temp:
        case = Case(spec, writer, reader, daemon, Path(temp))
        try:
            for number, step in enumerate(spec["steps"], 1):
                try:
                    case.step(step)
                except Failed as exc:
                    raise Failed(f"step {number}: {exc}") from None
        finally:
            case.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--client", action="append", required=True, metavar="NAME=PATH")
    parser.add_argument("--daemon", metavar="PATH", help="server binary for cases that need a real one")
    parser.add_argument("--case", action="append", metavar="NAME", help="run only these cases")
    options = parser.parse_args()
    clients = {}
    for item in options.client:
        name, found, path = item.partition("=")
        if not found or not name or name in clients or not Path(path).is_file():
            parser.error(f"--client needs a new NAME and an existing binary: {item}")
        clients[name] = str(Path(path).resolve())
    daemon = str(Path(options.daemon).resolve()) if options.daemon else None
    cases = sorted(CASES.glob("*.json"))
    if options.case:
        cases = [c for c in cases if c.stem in options.case]
        if len(cases) != len(set(options.case)):
            parser.error("unknown case name")
    if not cases:
        parser.error("no cases")
    failures = total = 0
    for path in cases:
        switches = any(s.get("do") == "switch" for s in json.loads(path.read_text())["steps"])
        for writer in clients:
            # Without a switch step the reader never runs, so each writer runs the case once.
            for reader in clients if switches else [writer]:
                total += 1
                label = f"{path.stem} [{writer} -> {reader}]"
                try:
                    run_case(path, clients[writer], clients[reader], daemon)
                    print("ok  ", label, flush=True)
                except Exception as exc:  # a broken case or fixture is a failure, never a skip
                    failures += 1
                    print("FAIL", label, f"{type(exc).__name__}: {exc}", flush=True)
    print(f"{total - failures}/{total} passed, {len(cases)} cases")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
