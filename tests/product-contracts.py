"""Black-box OpenAgentInbox contracts. See docs/design/go-ownership.md."""
import concurrent.futures
import contextlib
import hashlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
import unittest
from urllib.error import HTTPError, URLError
from urllib.request import ProxyHandler, Request, build_opener
from uuid import uuid4


class ProductContracts(unittest.TestCase):
    def setUp(self):
        self.candidate = Path(os.environ["OAI_BIN_DIR"]).resolve()
        reference = Path(os.environ.get("OAI_REFERENCE_BIN_DIR", self.candidate)).resolve()
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.data = self.root / "store"
        self.ui = self.root / "ui"
        self.ui.mkdir()
        (self.ui / "index.html").write_text("<title>fixture</title>")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            self.port = sock.getsockname()[1]
        self.origin = f"http://127.0.0.1:{self.port}"
        self.env = {"HOME": str(self.root), "PATH": os.defpath, "INBOX_DATA": str(self.data),
                    "INBOX_UI": str(self.ui), "INBOX_PORT": str(self.port), "INBOX_ORIGIN": self.origin}
        self.cookie = ""
        self.tokens = {}
        self.proc = None
        self.addCleanup(self.stop)
        self.start(reference)
        _, headers = self.http("setup", data={"username": "owner", "password": "temporary-password",
                                              "code": (self.data / "setup-code").read_text().strip()})
        self.cookie = headers["Set-Cookie"].split(";")[0]
        for seat in ("writer", "editor", "visitor"):
            result, _ = self.http("desk/agents", data={"name": seat})
            self.tokens[seat] = result["credential"]

    def stop(self):
        if self.proc is not None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
            self.proc = None

    def start(self, binaries):
        instance = str(uuid4())
        self.proc = subprocess.Popen([binaries / "openagentinboxd", "serve"], env=dict(self.env, INBOX_DEPLOY_INSTANCE=instance),
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(200):
            if self.proc.poll() is not None:
                self.fail(f"fixture daemon exited with {self.proc.returncode}")
            try:
                health, _ = self.http("health")
                self.assertEqual((health["product"], health["instance"]), ("openagentinbox", instance))
                return
            except URLError:
                time.sleep(.05)
        self.fail("fixture daemon never became ready")

    def cutover(self):
        self.stop()
        self.start(self.candidate)

    def http(self, path, seat=None, data=None, expected=200):
        headers = {"Content-Type": "application/json", "Origin": self.origin}
        if seat:
            headers["Authorization"] = "Bearer " + self.tokens[seat]
        elif self.cookie:
            headers["Cookie"] = self.cookie
        url = self.origin + (path if path.startswith("/") else "/api/" + path)
        request = Request(url, None if data is None else json.dumps(data).encode(), headers)
        try:
            response = build_opener(ProxyHandler({})).open(request, timeout=6)
        except HTTPError as exc:
            response = exc
        with response:
            self.assertEqual(response.status, expected, f"{request.get_method()} {path}")
            return json.load(response), response.headers

    def letter(self, **overrides):
        return {"to": "editor", "subject": "Révision", "body": "Private draft λ", "key": str(uuid4()), **overrides}

    def tool(self, name, *args, ok=True, env=None, error=""):
        result = subprocess.run([self.candidate / name, *args], env=env or self.env, timeout=10,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, ok, f"{name} {args[:1]} exit {result.returncode}")
        self.assertIn(error, result.stderr, f"{name} {args[:1]} failed for another reason")
        return result.stdout

    def test_a_stalled_reader_of_notification_status_holds_nothing(self):
        client = str(self.candidate / "openagentinbox-client")
        subprocess.run([client, "--seat", "editor", "bind", self.origin, "--token-stdin"], input=self.tokens["editor"],
                       env=self.env, timeout=10, capture_output=True, text=True, check=True)
        read, write = os.pipe()
        self.addCleanup(os.close, read)
        os.set_blocking(write, False)
        for size in (4096, 1):  # until not even one more byte fits
            with contextlib.suppress(BlockingIOError):
                while True:
                    os.write(write, b"x" * size)
        os.set_blocking(write, True)
        stalled = subprocess.Popen([client, "--seat", "editor", "notify", "mute"], env=self.env, stdout=write,
                                   stderr=subprocess.DEVNULL)
        os.close(write)
        def finish():
            stalled.kill()
            stalled.wait()
        self.addCleanup(finish)
        for _ in range(100):
            done = subprocess.run([client, "--seat", "editor", "notify", "status"], env=self.env, timeout=5,
                                  capture_output=True, text=True, check=True)
            if json.loads(done.stdout)["mode"] == "mute":
                break
            time.sleep(.05)
        self.assertEqual(json.loads(done.stdout)["mode"], "mute")
        self.assertIsNone(stalled.poll(), "the stalled command should still be waiting to write")

    def test_one_supervisor_wakes_every_configured_agent(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        client = str(self.candidate / "openagentinbox-client")
        for agent in ("editor", "visitor"):
            subprocess.run([client, "--seat", agent, "bind", self.origin, "--token-stdin"], input=self.tokens[agent],
                           env=self.env, timeout=10, capture_output=True, text=True, check=True)
        woken = self.root / "woken"
        wake = self.root / "wake"
        wake.write_text('#!/bin/sh\necho "$OPENAGENTINBOX_SEAT_NAME" >>"$1"\n')
        wake.chmod(0o700)
        config = self.root / "supervise.json"
        def configure(*agents):
            fresh = self.root / "supervise.new"
            fresh.touch(mode=0o600)
            fresh.write_text(json.dumps({"wake": [str(wake), str(woken)], "agents": list(agents)}))
            fresh.replace(config)
        def wait_for(agents):
            for _ in range(600):
                done = subprocess.run([client, "notify", "supervise", "status", str(config)], env=self.env,
                                      timeout=5, capture_output=True, text=True)
                names = woken.read_text().split() if woken.exists() else []
                if done.returncode == 0 and sorted(names) == sorted(agents):
                    return json.loads(done.stdout)
                time.sleep(.05)
            self.fail(f"supervisor did not connect and wake {agents}: {done.stdout} {done.stderr}")
        for agent in ("editor", "visitor"):
            self.http("agent/send", "writer", self.letter(to=agent))
        configure("editor")
        running = subprocess.Popen([client, "notify", "supervise", str(config)], env=self.env,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def finish():
            running.terminate()
            running.wait(timeout=10)
        self.addCleanup(finish)
        self.assertEqual(wait_for(["editor"])["agents"], {"configured": 1, "connected": 1})
        configure("editor", "visitor")  # a new agent is only a configuration change
        self.assertEqual(wait_for(["editor", "visitor"])["agents"], {"configured": 2, "connected": 2})

    def test_one_wake_service_finds_the_profiles_on_the_host(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        client = str(self.candidate / "openagentinbox-client")
        def bind(agent):
            subprocess.run([client, "--seat", agent, "bind", self.origin, "--token-stdin"], input=self.tokens[agent],
                           env=self.env, timeout=10, capture_output=True, text=True, check=True)
        woken = self.root / "woken"
        wake = self.root / "wake"
        wake.write_text('#!/bin/sh\necho "$OPENAGENTINBOX_SEAT_NAME" >>"$1"\n')
        wake.chmod(0o700)
        bind("editor")
        config = self.root / ".config/openagentinbox/serve.json"
        config.touch(mode=0o600)
        config.write_text(json.dumps({"wake": [str(wake), str(woken)]}))
        for agent in ("editor", "visitor"):
            self.http("agent/send", "writer", self.letter(to=agent))
        log = self.root / "serve.log"
        with log.open("w") as errors:
            running = subprocess.Popen([client, "notify", "serve"], env=self.env, stdout=subprocess.DEVNULL, stderr=errors)
        def finish():
            running.terminate()
            running.wait(timeout=20)
        self.addCleanup(finish)
        def wait_for(agents):
            for _ in range(600):
                done = subprocess.run([client, "notify", "serve", "status"], env=self.env, timeout=5,
                                      capture_output=True, text=True)
                names = woken.read_text().split() if woken.exists() else []
                if done.returncode == 0 and sorted(names) == agents and json.loads(done.stdout)["agents"]["connected"] == len(agents):
                    return
                time.sleep(.05)
            self.fail(f"the service did not connect and wake {agents}: {done.stdout} {done.stderr}")
        wait_for(["editor"])
        bind("visitor")  # a new profile is found without a restart or a list
        wait_for(["editor", "visitor"])
        self.assertIsNone(running.poll())
        for agent in ("editor", "visitor"):
            self.assertRegex(log.read_text(), rf"(?m)^\S+Z {agent} wake submitted$")

    def test_mail_counts_are_numbers_only_and_need_the_owners_grant(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        route, grant = "agent/mail-counts", "desk/mail-counts-access"
        self.http(route, "visitor", expected=403)
        self.http(grant, "visitor", {"name": "visitor", "allow": True}, expected=401)
        self.http(route, "visitor", expected=403)
        self.http(grant, data={"name": "visitor", "allow": True})
        self.http(grant, data={"name": "operator", "allow": True}, expected=400)
        self.http("agent/send", "writer", self.letter(subject="quiet-subject", body="quiet-body"))
        urgent = self.http("agent/send", "writer", self.letter(intent="urgent"))[0]["id"]

        def counts():
            result, _ = self.http(route, "visitor")
            self.assertEqual(set(result), {"at", "mailboxes"})
            rows = {row["name"]: row for row in result["mailboxes"]}
            self.assertEqual(sorted(rows), ["editor", "visitor", "writer"])
            for row in rows.values():
                self.assertEqual(set(row), {"name", "unread", "pending", "oldest_pending_at"})
            self.assertNotIn("quiet", json.dumps(result))
            editor = rows["editor"]
            return editor["unread"], editor["pending"], editor["oldest_pending_at"] is not None

        self.assertEqual(counts(), (2, 1, True))
        self.http(route, "writer", expected=403)
        self.http("agent/message/" + urgent, "editor")
        self.assertEqual(counts(), (1, 1, True))
        self.http("agent/request", "editor", {"id": urgent, "action": "resolve"})
        self.assertEqual(counts(), (1, 0, False))

        client = str(self.candidate / "openagentinbox-client")
        subprocess.run([client, "--seat", "visitor", "bind", self.origin, "--token-stdin"], input=self.tokens["visitor"],
                       env=self.env, timeout=10, capture_output=True, text=True, check=True)
        done = subprocess.run([client, "--seat", "visitor", "mail-counts"], env=self.env, timeout=10,
                              capture_output=True, text=True, check=True)
        self.assertEqual(len(json.loads(done.stdout)["mailboxes"]), 3)

        self.http(grant, data={"name": "visitor", "allow": False})
        self.http(route, "visitor", expected=403)
        self.http(grant, data={"name": "visitor", "allow": True})
        def reissue(name):
            self.tokens["visitor"] = self.http("desk/rotate", data={"name": name})[0]["credential"]
            self.http(route, "visitor", expected=403)  # the right never passes to a new credential

        reissue("visitor")
        self.http(grant, data={"name": "visitor", "allow": True})
        move = {"from": "visitor", "to": "monitor"}
        self.assertTrue(self.http("desk/addresses", data={"moves": [move], "apply": True})[0]["applied"])
        names = {row["name"] for row in self.http(route, "visitor")[0]["mailboxes"]}  # a rename keeps the grant
        self.assertEqual(names, {"editor", "monitor", "writer"})
        self.http("desk/revoke", data={"name": "monitor"})
        self.http(route, "visitor", expected=401)
        self.http(grant, data={"name": "monitor", "allow": True}, expected=409)
        reissue("monitor")
        self.http(grant, data={"name": "monitor", "allow": True})
        preview = self.http("desk/revoke-batch", data={"names": ["monitor"]})[0]["preview"]
        self.http("desk/revoke-batch", data={"names": ["monitor"], "preview": preview})
        self.http(route, "visitor", expected=401)
        reissue("monitor")

    def test_a_waiting_request_shows_whether_a_paired_client_asked(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        client = str(self.candidate / "openagentinbox-client")
        pairing, _ = self.http("desk/pair", data={"names": []})
        subprocess.run([client, "login", self.origin], input=pairing["code"] + "\n", env=self.env, timeout=20,
                       capture_output=True, text=True, check=True)
        subprocess.run([client, "join", self.origin, "known"], env=dict(self.env, OPENAGENTINBOX_PROFILE=str(self.root / "known.json")),
                       timeout=20, capture_output=True, text=True, check=True)
        body = json.dumps({"name": "stranger", "host": "claimed\u0007 machine"}).encode()
        request = Request(self.origin + "/api/agent/enroll", body, {"Content-Type": "application/json",
                          "Authorization": "Bearer " + "s" * 43, "X-Inbox-Paired-Client": "p" * 43})
        with build_opener(ProxyHandler({})).open(request, timeout=6):
            pass
        rows = {row[0]: row[4:] for row in self.http("desk/live")[0]["pending"]}
        self.assertTrue(rows["known"][0])
        self.assertTrue(rows["known"][1])
        self.assertEqual(rows["stranger"], ["claimed machine", ""])
        # A pairing withdrawn while its request waits no longer vouches for it.
        paired = [row[0] for row in self.http("desk/live")[0]["clients"] if row[3]]
        self.http("desk/pair/revoke", data={"id": paired[0]})
        rows = {row[0]: row[4:] for row in self.http("desk/live")[0]["pending"]}
        self.assertTrue(rows["known"][0])
        self.assertEqual(rows["known"][1], "")

    def test_an_ended_enrollment_request_says_so(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        token = "n" * 43
        def ask():
            request = Request(self.origin + "/api/agent/enroll", json.dumps({"name": "newcomer"}).encode(),
                              {"Content-Type": "application/json", "Authorization": "Bearer " + token})
            with build_opener(ProxyHandler({})).open(request, timeout=6) as response:
                return json.load(response)
        pending = ask()
        self.assertEqual(pending["status"], "pending")
        route = "desk/enrollment/" + pending["code"]
        self.assertEqual(self.http(route)[0]["name"], "newcomer")
        decision = {"name": "newcomer", "code": pending["code"], "approve": True}
        self.http("desk/enrollment", data=decision)
        ended = "This enrollment request has expired or was already handled"
        for result, _ in (self.http(route, expected=404), self.http("desk/enrollment", data=decision, expected=404),
                          self.http("desk/enrollment/000000000000", expected=404)):
            self.assertEqual(result, {"error": ended})
        self.assertEqual(ask()["status"], "active")

    def test_send_retry_scope_and_thread_after_cutover(self):
        letter = self.letter(intent="urgent")
        mid = self.http("agent/send", "writer", letter)[0]["id"]
        self.cutover()
        def replay(_):
            return self.http("agent/send", "writer", letter)[0]["id"]
        with concurrent.futures.ThreadPoolExecutor(max_workers=6) as workers:
            self.assertEqual(list(workers.map(replay, range(12))), [mid] * 12)
        self.http("agent/send", "writer", dict(letter, body="changed"), 409)
        inbox = self.http("agent/inbox", "editor")[0]["rows"]
        self.assertEqual([row["id"] for row in inbox], [mid])
        self.assertEqual([r["id"] for r in self.http("agent/inbox?folder=sent", "writer")[0]["rows"]], [mid])
        receipt = "agent/receipt/" + mid
        before = self.http(receipt, "writer")[0]
        self.assertEqual((before["state"], before["opened"], before["replied"]), ("pending", 0, 0))
        self.assertGreater(before["due"], 0)
        self.http("agent/message/" + mid, "visitor", expected=404)
        self.http(receipt, "visitor", expected=404)
        self.assertEqual(self.http("agent/message/" + mid, "writer")[0]["opened"], 0)
        first = self.http("agent/message/" + mid, "editor")[0]
        self.assertEqual(first["body"], letter["body"])
        self.assertGreater(first["opened"], 0)
        self.assertEqual(self.http("agent/message/" + mid, "editor")[0]["opened"], first["opened"])
        reply = self.letter(to="visitor", replyTo=mid, body="done")
        self.http("agent/send", "editor", reply, 400)
        reply["to"] = "writer"
        rid = self.http("agent/send", "editor", reply)[0]["id"]
        self.assertEqual(self.http("agent/message/" + rid, "writer")[0]["thread"], mid)
        after = self.http(receipt, "writer")[0]
        self.assertEqual((after["opened"], after["state"], after["due"]), (first["opened"], "resolved", 0))
        self.assertGreaterEqual(after["replied"], first["opened"])

    def test_identity_rename_is_atomic_and_old_credentials_revoke(self):
        identity = self.http("agent/whoami", "editor")[0]["mailbox_id"]
        msg = self.letter()
        mid = self.http("agent/send", "writer", msg)[0]["id"]
        self.cutover()
        move = {"from": "editor", "to": "reviews"}
        def rename(moves, apply):
            return self.http("desk/addresses", data={"moves": moves, "apply": apply})[0]
        self.assertFalse(rename([move], False)["applied"])
        self.assertFalse(rename([move, {"from": "visitor", "to": "writer"}], True)["applied"])
        self.assertEqual(self.http("agent/whoami", "editor")[0]["name"], "editor")
        self.assertTrue(rename([move], True)["applied"])
        self.assertEqual(self.http("agent/send", "writer", dict(msg, to="reviews"))[0]["id"], mid)
        fresh = self.http("desk/rotate", data={"name": "reviews"})[0]["credential"]
        self.http("agent/whoami", "editor", expected=401)
        self.tokens["reviews"] = fresh
        who = self.http("agent/whoami", "reviews")[0]
        self.assertEqual((who["mailbox_id"], who["name"], who["original_address"]), (identity, "reviews", "editor"))
        self.assertEqual(self.http("agent/message/" + mid, "reviews")[0]["body"], msg["body"])

    def test_cli_profile_and_mcp_use_the_same_authority(self):
        mid = self.http("agent/send", "writer", self.letter())[0]["id"]
        self.cutover()
        profiles = self.root / ".config/openagentinbox/seats"
        profiles.mkdir(parents=True)
        for seat in ("visitor", "editor"):
            profile = profiles / (seat + ".json")
            profile.touch(mode=0o600)
            profile.write_text(json.dumps({"name": seat, "token": self.tokens[seat], "origin": self.origin}))
        ambient = dict(self.env, OPENAGENTINBOX_PROFILE=str(profiles / "editor.json"))
        refused = self.tool("openagentinbox-client", "--seat", "visitor", "read", mid, env=ambient, ok=False, error="HTTP 404:")
        self.assertNotIn("Private draft", refused)
        read = self.tool("openagentinbox-client", "--seat", "editor", "read", mid)
        self.assertEqual(json.loads(read)["id"], mid)
        rpc = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read", "arguments": {"id": mid}}}
        denied = self.http("/mcp", "visitor", rpc)[0]["result"]
        self.assertTrue(denied["isError"])
        self.assertNotIn("Private draft", json.dumps(denied))
        allowed = self.http("/mcp", "editor", rpc)[0]["result"]
        self.assertFalse(allowed["isError"])
        self.assertEqual(json.loads(allowed["content"][0]["text"])["id"], mid)

    def test_a_seat_that_cannot_take_notices_is_reported_once(self):
        self.cutover()
        since = int(time.time()) - 600
        problem = {"reason": "blocked", "since": since}
        self.http("agent/wake-problem", "editor", dict(problem, reason="unheard-of"), 400)
        self.http("agent/wake-problem", "editor", problem)
        self.http("agent/wake-problem", "editor", problem)
        self.http("agent/wake-problem", "editor", dict(problem, since=since - 60))
        self.http("agent/wake-problem", "editor", dict(problem, line="screen text"), 400)
        rows = self.http("desk/list?box=operator")[0]["rows"]
        self.assertEqual([r["subject"] for r in rows], ["Seat editor cannot take mail notices (blocked)"])
        body = self.http("desk/message/" + rows[0]["id"])[0]["body"]
        self.assertIn("it needs a person", body)
        # A long turn took its notice, and is reported in its own words.
        self.http("agent/wake-problem", "editor", dict(problem, reason="long-turn"))
        rows = self.http("desk/list?box=operator")[0]["rows"]
        self.assertIn("Seat editor has had a turn running for 30 minutes", [r["subject"] for r in rows])

    def test_acknowledged_reply_survives_abrupt_exit(self):
        msg = self.letter(intent="request")
        mid = self.http("agent/send", "writer", msg)[0]["id"]
        reply = self.letter(to="writer", replyTo=mid)
        rid = self.http("agent/send", "editor", reply)[0]["id"]
        self.proc.kill()
        self.proc.wait(timeout=5)
        self.proc = None
        self.start(self.candidate)
        self.assertEqual(self.http("agent/send", "editor", reply)[0]["id"], rid)
        receipt = self.http("agent/receipt/" + mid, "writer")[0]
        self.assertEqual((receipt["state"], receipt["due"]), ("resolved", 0))
        self.assertGreater(receipt["replied"], 0)
        self.assertEqual([r["id"] for r in self.http("agent/inbox", "writer")[0]["rows"]], [rid])

    def test_reply_marks_the_request_answered_in_the_store(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        # Issue 36. The store is the contract here: every implementation must leave it so.
        mid = self.http("agent/send", "writer", self.letter(intent="request"))[0]["id"]
        self.http("agent/send", "editor", self.letter(to="writer", replyTo=mid))
        self.assertEqual(self.http("agent/receipt/" + mid, "writer")[0]["state"], "resolved")
        self.stop()
        with contextlib.closing(sqlite3.connect(self.data / "console.sqlite")) as db:
            row = db.execute("SELECT d.answered_at FROM deliveries d JOIN messages m ON m.seq=d.seq"
                             " WHERE m.id=? AND d.seat='editor'", (mid,)).fetchone()
        self.assertIsNotNone(row)
        self.assertIsNotNone(row[0], "the answered request has no answered_at")

    def test_snapshot_reopens_with_receipts_and_excludes_later_mail(self):
        letter = self.letter()
        mid = self.http("agent/send", "writer", letter)[0]["id"]
        opened = self.http("agent/message/" + mid, "editor")[0]["opened"]
        snapshot = self.root / "snapshot.db"
        db = self.data / "console.sqlite"
        args = ("-db", db, "-out", snapshot)
        manifest = json.loads(self.tool("openagentinbox-backup", *args))
        self.assertEqual(manifest["sha256"], hashlib.sha256(snapshot.read_bytes()).hexdigest())
        self.assertEqual((manifest["messages"], manifest["deliveries"]), (1, 1))
        self.assertEqual(snapshot.stat().st_mode & 0o077, 0)
        self.tool("openagentinbox-backup", *args, ok=False)
        self.assertEqual(json.loads(self.tool("openagentinbox-backup", "-verify", "-db", snapshot)), manifest)
        later = self.http("agent/send", "writer", self.letter())[0]["id"]
        self.stop()
        self.data = self.root / "restored"
        self.data.mkdir(mode=0o700)
        snapshot.rename(self.data / "console.sqlite")
        self.env["INBOX_DATA"] = str(self.data)
        self.start(self.candidate)
        self.assertEqual(self.http("agent/send", "writer", letter)[0]["id"], mid)
        self.assertEqual(self.http("agent/receipt/" + mid, "writer")[0]["opened"], opened)
        self.http("agent/message/" + later, "editor", expected=404)

    def test_cursor_survives_cutover_and_concurrent_arrivals(self):
        ids = []
        for i in range(43):
            msg = self.letter(subject=f"Revision {i}")
            ids.append(self.http("agent/send", "writer", msg)[0]["id"])
        first = self.http("agent/inbox", "editor")[0]
        self.assertEqual([row["id"] for row in first["rows"]], ids[::-1][:40])
        self.assertTrue(first["next"])
        self.cutover()
        new = self.http("agent/send", "writer", self.letter())[0]["id"]
        older = self.http("agent/inbox?before=" + first["next"], "editor")[0]
        self.assertEqual([row["id"] for row in older["rows"]], ids[::-1][40:])
        self.assertIsNone(older["next"])
        self.assertEqual(self.http("agent/inbox", "editor")[0]["rows"][0]["id"], new)
        private_search = "agent/threads?folder=inbox&preview=1&q=Revision"
        self.assertTrue(self.http(private_search, "editor")[0]["rows"])
        self.assertEqual(self.http(private_search, "visitor")[0]["rows"], [])
        self.assertEqual(self.http("agent/receipt/" + ids[-1], "editor")[0]["opened"], 0)

    def test_notice_is_private_body_free_and_does_not_open_mail(self):
        msg = self.letter(intent="request")
        mid = self.http("agent/send", "writer", msg)[0]["id"]
        self.cutover()
        notice = self.http("agent/notice?after=0", "editor")[0]
        self.assertEqual(set(notice), {"cursor", "count"})
        self.assertEqual(notice["count"], 1)
        self.assertGreater(notice["cursor"], 0)
        self.assertEqual(self.http(f"agent/notice?after={notice['cursor']}", "editor")[0]["count"], 0)
        self.assertEqual(self.http("agent/notice?after=0", "visitor")[0], {"cursor": 0, "count": 0})
        self.http("agent/notice?after=-1", "editor", expected=400)
        self.assertEqual(self.http("agent/receipt/" + mid, "editor")[0]["opened"], 0)

    def test_a_seat_holds_eight_watchers_and_the_ninth_is_refused(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        def watch(seat, after, timeout):
            request = Request(f"{self.origin}/api/agent/watch?after={after}",
                              headers={"Origin": self.origin, "Authorization": "Bearer " + self.tokens[seat]})
            try:
                with build_opener(ProxyHandler({})).open(request, timeout=timeout) as response:
                    return response.status, json.load(response)
            except HTTPError as exc:
                with exc:
                    return exc.code, None
            except (TimeoutError, URLError):
                return None, None  # admitted and still waiting when the client gave up
        self.http("agent/send", "writer", self.letter())
        self.http("agent/send", "editor", self.letter(to="writer"))
        status, body = watch("editor", 0, 6)
        self.assertEqual((status, body["name"]), (200, "editor"))
        latest = body["cursor"]
        self.assertGreater(latest, 0)
        for bad in ("-1", "x", ""):
            self.assertEqual(watch("editor", bad, 6)[0], 400)
        with concurrent.futures.ThreadPoolExecutor(max_workers=9) as pool:
            # Nine waiters at once: whichever arrives last is refused, the other eight wait.
            waiters = [pool.submit(watch, "editor", latest, 30) for _ in range(9)]
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline and not any(f.done() for f in waiters):
                time.sleep(0.05)
            time.sleep(0.5)  # a second refusal, if there were one, would arrive as fast as the first
            refused = [f.result() for f in waiters if f.done()]
            self.assertEqual([status for status, _ in refused], [429], "exactly one of nine waiters on one seat is refused")
            held = [f for f in waiters if not f.done()]
            # The limit is per seat: another seat is still served.
            self.assertEqual(watch("writer", 0, 6)[0], 200)
            # A commit wakes every waiter with a cursor past the one it waited on.
            self.http("agent/send", "writer", self.letter())
            woken = [f.result(timeout=10) for f in held]
        self.assertEqual(len(woken), 8)
        self.assertTrue(all(status == 200 and body["cursor"] > latest for status, body in woken), woken)
        # The slots are released: the seat is served again.
        self.assertEqual(watch("editor", 0, 6)[0], 200)

    def test_external_send_requires_separate_grant(self):
        self.cutover()
        msg = self.letter(to="human@outside.example")
        self.http("agent/send", "writer", msg, 403)
        self.assertEqual(self.http("agent/inbox?folder=sent", "writer")[0]["rows"], [])
        local = dict(msg, to="editor")
        mid = self.http("agent/send", "writer", local)[0]["id"]
        self.assertEqual(self.http("agent/message/" + mid, "editor")[0]["body"], msg["body"])

    def test_local_deploy_plan_has_no_side_effects(self):
        destination = self.root / "proposed-install"
        env = dict(self.env, INBOX_INSTALL_DIR=str(destination))
        command = ("openagentinboxd", "deploy", "plan", "--target", "local")
        plan = json.loads(self.tool(*command, env=env))
        self.assertEqual((plan["schema"], plan["status"]), ("openagentinbox.deploy/v1", "planned"))
        self.tool(*command, "--port", "65536", env=env, ok=False)
        self.assertFalse(destination.exists())

    def test_offline_admin_requires_exact_fence_reason(self):
        self.stop()
        args = ("-db", self.data / "console.sqlite")
        def admin(*action, ok=True):
            return self.tool("openagentinbox-store-admin", *args, *action, ok=ok)
        admin("-fence", "migration-A")
        admin("-clear-fence", "migration-B", ok=False)
        admin("-clear-fence", "migration-A")
        admin("-clear-fence", "migration-A", ok=False)

    def test_offline_admin_registers_seats_and_reports_rename_impact(self):
        first = self.http("agent/send", "writer", self.letter())[0]["id"]
        self.http("agent/send", "writer", self.letter())
        self.http("agent/send", "editor", self.letter(to="writer", replyTo=first))
        self.stop()
        store = self.data / "console.sqlite"
        def admin(*action, ok=True):
            return self.tool("openagentinbox-store-admin", "-db", store, *action, ok=ok)
        def seats():
            with contextlib.closing(sqlite3.connect(store)) as db:
                return db.execute("SELECT seat, generation, seat_type, status, CAST(record AS BLOB) FROM seats"
                                  " ORDER BY seat").fetchall()
        def impact(move):
            return json.loads(admin("-rename-impact", move))
        before = seats()
        # Every unread delivery waits in the Runtime outbox, and no Runtime runs here to give a receipt.
        self.assertEqual(impact("editor=reviews"), {
            "old": "editor", "new": "reviews", "old_exists": False, "new_exists": False, "deliveries": 2,
            "open_obligations": 1, "also_delivered_to_target": 0, "unreceipted_runtime_deliveries": 2})
        self.assertEqual(impact("writer=editor"), {
            "old": "writer", "new": "editor", "old_exists": False, "new_exists": False, "deliveries": 1,
            "open_obligations": 1, "also_delivered_to_target": 0, "unreceipted_runtime_deliveries": 1})

        # The record is kept byte for byte; a second registration replaces the first.
        record = self.root / "reviews.json"
        sent = b'{ "message_generation": 3,\n  "seat_type": "agent", "status": "active", "runtime": "r" }\n'
        record.write_bytes(sent)
        admin("-register-seat", "reviews", "-record", record)
        self.assertEqual(seats(), sorted(before + [("reviews", 3, "agent", "active", sent)]))
        moved = impact("editor=reviews")
        self.assertEqual((moved["old_exists"], moved["new_exists"], moved["deliveries"]), (False, True, 2))
        # A record of exactly 1 MiB is within the limit.
        record.write_bytes(b"{" + b" " * ((1 << 20) - 2) + b"}")
        admin("-register-seat", "reviews", "-record", record)
        record.write_bytes(b"{}")
        admin("-register-seat", "reviews", "-record", record)
        registered = seats()
        self.assertEqual(registered, sorted(before + [("reviews", 1, "", "", b"{}")]))

        # Refusals change nothing: a record that is not the registry shape or is over 1 MiB, a missing record,
        # a move that is not two distinct names, and anything but exactly one operation with -db.
        for body in (b'{"message_generation": "3"}', b'{"message_generation": 2', b"{" + b" " * ((1 << 20) - 1) + b"}"):
            record.write_bytes(body)
            admin("-register-seat", "reviews", "-record", record, ok=False)
        admin("-register-seat", "reviews", "-record", self.root / "absent.json", ok=False)
        admin("-register-seat", "reviews", ok=False)
        for move in ("editor", "=reviews", "editor=", "editor=editor"):
            admin("-rename-impact", move, ok=False)
        admin(ok=False)
        admin("-rename-impact", "editor=reviews", "-fence", "migration-A", ok=False)
        self.tool("openagentinbox-store-admin", "-rename-impact", "editor=reviews", ok=False)
        self.assertEqual(seats(), registered)
        admin("-clear-fence", "migration-A", ok=False)

    def test_a_fenced_store_serves_reads_and_refuses_mail(self):
        mid = self.http("agent/send", "writer", self.letter())[0]["id"]
        self.stop()
        store = self.data / "console.sqlite"
        def admin(*action, ok=True):
            return self.tool("openagentinbox-store-admin", "-db", store, *action, ok=ok)
        admin("-fence", "moved-to-B")
        self.cutover()
        inbox = self.http("agent/inbox", "editor")[0]
        self.assertEqual([row["id"] for row in inbox["rows"]], [mid])
        self.assertEqual(self.http("agent/whoami", "editor")[0]["name"], "editor")
        self.assertEqual(self.http("agent/receipt/" + mid, "writer")[0]["opened"], 0)
        self.http("agent/send", "writer", self.letter(), 503)
        self.http("agent/send", "editor", self.letter(to="writer", replyTo=mid), 503)
        self.assertEqual(self.http("agent/inbox", "editor")[0], inbox)
        self.assertEqual(self.http("agent/inbox", "writer")[0]["rows"], [])
        self.stop()
        record = self.root / "seat.json"
        record.write_bytes(b"{}")
        admin("-register-seat", "reviews", "-record", record, ok=False)
        # Fencing again replaces the reason: only the latest one clears.
        admin("-fence", "moved-to-C")
        admin("-clear-fence", "moved-to-B", ok=False)
        admin("-clear-fence", "moved-to-C")
        self.cutover()
        self.http("agent/send", "writer", self.letter())

    def test_backup_refuses_unsafe_destinations_and_damaged_snapshots(self):
        self.http("agent/send", "writer", self.letter())
        db = self.data / "console.sqlite"
        def backup(*args, ok=True, env=None):
            return self.tool("openagentinbox-backup", *args, ok=ok, env=env)
        # A snapshot goes only into an existing private directory, never over a file.
        shared = self.root / "shared"
        shared.mkdir(mode=0o700)
        shared.chmod(0o750)
        backup("-db", db, "-out", shared / "snapshot.db", ok=False)
        backup("-db", db, "-out-dir", shared, ok=False)
        backup("-db", db, "-out", self.root / "absent" / "snapshot.db", ok=False)
        backup("-db", db, "-out", db, ok=False)
        self.assertEqual(list(shared.iterdir()), [])
        # -out-dir names the snapshot by its UTC time and leaves nothing else behind.
        private = self.root / "private"
        private.mkdir(mode=0o700)
        manifest = json.loads(backup("-db", db, "-out-dir", private))
        made = list(private.iterdir())
        self.assertEqual(len(made), 1)
        self.assertRegex(made[0].name, r"\Asnapshot-\d{8}T\d{6}\.\d{9}Z\.db\Z")
        self.assertTrue(os.path.samefile(manifest["path"], made[0]))
        self.assertEqual(made[0].stat().st_mode & 0o077, 0)
        good = made[0].read_bytes()
        self.assertEqual((manifest["bytes"], manifest["sha256"]), (len(good), hashlib.sha256(good).hexdigest()))
        # -verify refuses a damaged copy, a SQLite file that is not a mailbox store, and a missing file.
        damaged = private / "damaged.db"
        for data in (good[:len(good) // 2], good[:4096] + bytes(len(good) - 4096)):
            damaged.write_bytes(data)
            backup("-verify", "-db", damaged, ok=False)
        foreign = private / "foreign.db"
        with contextlib.closing(sqlite3.connect(foreign)) as other:
            other.execute("CREATE TABLE notes (x)")
            other.commit()
        backup("-verify", "-db", foreign, ok=False)
        backup("-verify", "-db", private / "absent.db", ok=False)
        # An upload goes only to an HTTPS URL.
        env = dict(self.env, OPENAGENTINBOX_BACKUP_PUT_URL="http://127.0.0.1:9/upload")
        backup("-verify", "-db", made[0], ok=False, env=env)
        self.assertEqual(json.loads(backup("-verify", "-db", made[0]))["sha256"], manifest["sha256"])

    def test_mcp_takes_only_strict_json_rpc(self):
        self.cutover()  # with OAI_REFERENCE_BIN_DIR, the candidate daemon answers, not the one that set up the store
        def post(body, seat="editor", method="POST", headers=None):
            sent = {"Content-Type": "application/json", "Origin": self.origin}
            if seat:
                sent["Authorization"] = "Bearer " + self.tokens[seat]
            sent.update(headers or {})
            data = body if isinstance(body, bytes) else json.dumps(body).encode()
            request = Request(self.origin + "/mcp", None if method == "GET" else data, sent, method=method)
            try:
                response = build_opener(ProxyHandler({})).open(request, timeout=6)
            except HTTPError as exc:
                response = exc
            with response:
                return response.status, response.headers, response.read()
        def rpc(body, **options):
            status, headers, raw = post(body, **options)
            self.assertEqual((status, headers.get_content_type()), (200, "application/json"), body)
            return json.loads(raw)
        ping = {"jsonrpc": "2.0", "id": 7, "method": "ping"}
        self.assertEqual(rpc(ping), {"jsonrpc": "2.0", "id": 7, "result": {}})

        # HTTP refusals come before JSON-RPC: method, origin, credential, protocol version, media type and size.
        status, headers, _ = post(ping, method="GET")
        self.assertEqual((status, headers["Allow"]), (405, "POST"))
        self.assertEqual(post(ping, headers={"Origin": "http://elsewhere.example"})[0], 403)
        status, headers, _ = post(ping, seat=None)
        self.assertEqual((status, headers["WWW-Authenticate"]), (401, "Bearer"))
        self.assertEqual(post(ping, headers={"MCP-Protocol-Version": "2024-11-05"})[0], 400)
        for version in ("2025-03-26", "2025-06-18", "2025-11-25"):
            self.assertEqual(rpc(ping, headers={"MCP-Protocol-Version": version})["result"], {}, version)
        self.assertEqual(rpc(ping, headers={"Content-Type": "application/json; charset=utf-8"})["result"], {})
        self.assertEqual(post(ping, headers={"Content-Type": "text/plain"})[0], 415)
        # The body limit is 240000 bytes: that size is served and one byte more is refused.
        def sized(size):
            empty = len(json.dumps(dict(ping, params={"pad": ""})))
            return json.dumps(dict(ping, params={"pad": "x" * (size - empty)})).encode()
        self.assertEqual(rpc(sized(240000))["result"], {})
        self.assertEqual(post(sized(240001))[0], 413)

        # A request is exactly one JSON-RPC 2.0 object: no name twice at any depth, no unknown field,
        # nothing after it, a version of 2.0 and a method. Names are exact: another spelling is an unknown field.
        for body in (b'{"jsonrpc":"2.0","id":1,"method":"ping","method":"ping"}',
                     b'{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"whoami","arguments":{"a":1,"a":2}}}',
                     b'{"jsonrpc":"2.0","id":1,"method":"ping","extra":true}',
                     b'{"jsonrpc":"2.0","id":1,"method":"ping"} {}',
                     b'{"jsonrpc":"2.0","id":1,"method":"ping"}x',
                     b'[{"jsonrpc":"2.0","id":1,"method":"ping"}]',
                     b'{"jsonrpc":"1.0","id":1,"method":"ping"}',
                     b'{"jsonrpc":"2.0","id":1,"method":""}',
                     b'{"jsonrpc":"2.0","id":1}',
                     b'{"JSONRPC":"2.0","ID":1,"METHOD":"ping"}',
                     b'{"jsonrpc":"2.0","id":1,"method":"tools/list","Method":"ping"}',
                     b"not json", b""):
            self.assertEqual(post(body)[0], 400, body)

        # A notification (no id) is accepted with 202 and no body; errors use the JSON-RPC codes.
        status, _, raw = post({"jsonrpc": "2.0", "method": "notifications/initialized"})
        self.assertEqual((status, raw), (202, b""))
        self.assertEqual(rpc({"jsonrpc": "2.0", "id": "x", "method": "nope"})["error"]["code"], -32601)
        call = {"jsonrpc": "2.0", "id": 2, "method": "tools/call"}
        for params in (None, {"name": "nope"}, {"name": "whoami", "extra": 1}, {"arguments": {}},
                       {"Name": "whoami", "Arguments": {}}):
            body = call if params is None else dict(call, params=params)
            self.assertEqual(rpc(body)["error"]["code"], -32602, params)
        refused = rpc(dict(call, params={"name": "whoami", "arguments": {"x": 1}}))["result"]
        self.assertTrue(refused["isError"])
        respelled = rpc(dict(call, params={"name": "inbox", "arguments": {"Before": ""}}))["result"]
        self.assertTrue(respelled["isError"])

        # Every tool takes its arguments as its schema spells them, and no other way.
        def tool(name, arguments, **options):
            return rpc(dict(call, params={"name": name, "arguments": arguments}), **options)["result"]
        for name, arguments in (("inbox", {"before": ""}), ("sent", {}), ("threads", {"folder": "inbox"}), ("alerts", {})):
            self.assertFalse(tool(name, arguments)["isError"], name)
        letter = {"to": "editor", "subject": "Names", "body": "as spelled",
                  "key": "22222222-0000-4000-8000-000000000001", "intent": "request"}
        self.assertTrue(tool("send", {k.title(): v for k, v in letter.items()}, seat="writer")["isError"])
        sent = tool("send", letter, seat="writer")
        self.assertFalse(sent["isError"], sent)
        mid = json.loads(sent["content"][0]["text"])["id"]
        for name in ("read", "receipt"):
            self.assertTrue(tool(name, {"ID": mid})["isError"], name)
            self.assertFalse(tool(name, {"id": mid})["isError"], name)
        self.assertTrue(tool("request", {"Id": mid, "Action": "accept"})["isError"])
        self.assertFalse(tool("request", {"id": mid, "action": "accept"})["isError"])
        answered = rpc(dict(call, params={"name": "whoami", "arguments": {}}))["result"]
        self.assertFalse(answered["isError"])
        self.assertEqual(json.loads(answered["content"][0]["text"])["name"], "editor")

        # initialize keeps a supported version and offers the newest for any other.
        def initialize(version):
            return rpc({"jsonrpc": "2.0", "id": 5, "method": "initialize", "params": {"protocolVersion": version}})["result"]
        for version in ("2025-03-26", "2025-06-18", "2025-11-25"):
            self.assertEqual(initialize(version)["protocolVersion"], version)
        offered = initialize("2024-11-05")
        self.assertEqual((offered["protocolVersion"], offered["serverInfo"]["name"]), ("2025-11-25", "openagentinbox"))
        tools = rpc({"jsonrpc": "2.0", "id": 6, "method": "tools/list"})["result"]["tools"]
        self.assertEqual(sorted(tool["name"] for tool in tools), ["alerts", "inbox", "read", "receipt", "request",
                                                                  "send", "sent", "threads", "whoami"])
        self.assertTrue(all(tool["inputSchema"]["additionalProperties"] is False for tool in tools))

    def test_daemon_snapshot_copies_any_store_into_a_new_private_file(self):
        # The upgrade script relies on this entry point of the running release to keep a restorable copy.
        letter = self.letter()
        mid = self.http("agent/send", "writer", letter)[0]["id"]
        db = self.data / "console.sqlite"
        def daemon(*args):
            return subprocess.run([self.candidate / "openagentinboxd", *map(str, args)], env=self.env, timeout=30,
                                  capture_output=True, text=True)
        def refused(*args):
            done = daemon(*args)
            self.assertNotEqual(done.returncode, 0, args)
            self.assertEqual(done.stdout, "", args)
        copies = self.root / "copies"
        copies.mkdir(mode=0o700)
        live = copies / "live.db"
        done = daemon("snapshot", db, live)
        self.assertEqual(done.returncode, 0, done.stderr)
        data = live.read_bytes()
        # Counts are not taken: a snapshot also serves a store from an older schema.
        self.assertEqual(json.loads(done.stdout), {"path": str(live), "bytes": len(data),
                                                   "sha256": hashlib.sha256(data).hexdigest(),
                                                   "messages": 0, "deliveries": 0})
        self.assertEqual(live.stat().st_mode & 0o077, 0)
        foreign = copies / "foreign.db"
        with contextlib.closing(sqlite3.connect(foreign)) as other:
            other.execute("CREATE TABLE notes (x)")
            other.commit()
        self.assertEqual(daemon("snapshot", foreign, copies / "foreign-copy.db").returncode, 0)

        shared = self.root / "shared"
        shared.mkdir(mode=0o700)
        shared.chmod(0o750)
        damaged = copies / "damaged.db"
        damaged.write_bytes(data[:4096] + bytes(len(data) - 4096))
        refused("snapshot", db, live)
        refused("snapshot", db, shared / "copy.db")
        refused("snapshot", db, db)
        refused("snapshot", damaged, copies / "damaged-copy.db")
        refused("snapshot", db)
        self.assertEqual(live.read_bytes(), data)
        self.assertEqual(sorted(p.name for p in copies.iterdir()), ["damaged.db", "foreign-copy.db", "foreign.db",
                                                                     "live.db"])
        self.assertEqual(list(shared.iterdir()), [])

        # Help goes to standard output; an unknown command prints the same text to standard error and fails.
        shown = {daemon(*args).stdout for args in ((), ("help",), ("--help",), ("-h",), ("serve", "--help"))}
        self.assertEqual(len(shown), 1)
        text = shown.pop()
        self.assertIn("openagentinboxd snapshot DATABASE NEW-FILE", text)
        unknown = daemon("bogus")
        self.assertNotEqual(unknown.returncode, 0)
        self.assertEqual((unknown.stdout, unknown.stderr), ("", text))

        # The copy reopens as a store with its mail.
        self.stop()
        self.data = self.root / "restored"
        self.data.mkdir(mode=0o700)
        live.rename(self.data / "console.sqlite")
        self.env["INBOX_DATA"] = str(self.data)
        self.start(self.candidate)
        self.assertEqual(self.http("agent/message/" + mid, "editor")[0]["body"], letter["body"])

    def test_backup_workflow_uploads_once_per_window_and_drills_a_restore(self):
        # age and the Connect adapter are stand-ins that keep the interface: age writes to standard output; the
        # adapter's get exits 44 only for a missing object, and put reads exactly the given number of bytes.
        self.http("agent/send", "writer", self.letter())
        tools, remote = self.root / "tools", self.root / "remote"
        tools.mkdir(mode=0o700)
        remote.mkdir(mode=0o700)
        calls = self.root / "calls.log"
        age, adapter, identity = tools / "age", tools / "adapter", tools / "identity.txt"
        age.write_text('#!/bin/sh\nprintf \'age %s\\n\' "$1 $2 $3" >> "$CALLS"\ncase "$1" in\n'
                       '  --encrypt) printf \'STANDIN\\n\'; cat "$4" ;;\n'
                       '  --decrypt) test -r "$3" || exit 3; tail -c +9 "$4" ;;\n  *) exit 2 ;;\nesac\n')
        adapter.write_text('#!/bin/sh\nprintf \'adapter %s\\n\' "$*" >> "$CALLS"\ncase "$1" in\n'
                           '  put) cat > "$REMOTE/$2.part" && test "$(wc -c < "$REMOTE/$2.part")" -eq "$3"'
                           ' && mv "$REMOTE/$2.part" "$REMOTE/$2" ;;\n'
                           '  get) test -z "$FAIL_GET" || exit 5\n'
                           '       test -f "$REMOTE/$2" || exit 44; cat "$REMOTE/$2" ;;\n'
                           '  *) exit 2 ;;\nesac\n')
        for tool in (age, adapter):
            tool.chmod(0o700)
        identity.write_text("AGE-SECRET-KEY-STANDIN\n")
        identity.chmod(0o600)
        state = self.root / "state"
        env = dict(self.env, CALLS=str(calls), REMOTE=str(remote))
        recipient = "age1" + "q" * 58
        def backup(*args, ok=True, extra=None):
            done = subprocess.run([self.candidate / "openagentinbox-backup", *map(str, args)],
                                  env=dict(env, **(extra or {})), timeout=90, capture_output=True, text=True)
            self.assertEqual(done.returncode == 0, ok, (args[:1], done.stderr))
            return done.stdout
        def log():
            return calls.read_text().splitlines() if calls.exists() else []
        common = ("-state-dir", state, "-connect-adapter", adapter, "-age", age)
        def run(window, to=recipient, **options):
            return backup("backup-run", *common, "-db", self.data / "console.sqlite", "-instance", "inst1",
                          "-window", window, "-recipient", to, **options)

        # A failed existence check (any exit but 44) fails the run; the next run of the window resumes from the
        # sealed ciphertext without encrypting again.
        run("2026-12-06", ok=False, extra={"FAIL_GET": "1"})
        self.assertEqual(list(remote.iterdir()), [])
        receipt = json.loads(run("2026-12-06"))
        objects = list(remote.iterdir())
        self.assertEqual(len(objects), 1)
        cipher = objects[0].read_bytes()
        key = f"inst1-2026-12-06-{hashlib.sha256(cipher).hexdigest()}.age"
        self.assertEqual(objects[0].name, key)
        self.assertEqual(receipt, {"instance": "inst1", "window": "2026-12-06",
                                   "snapshot_sha256": hashlib.sha256(cipher[8:]).hexdigest(),
                                   "snapshot_bytes": len(cipher) - 8, "messages": 1, "deliveries": 1,
                                   "ciphertext_sha256": hashlib.sha256(cipher).hexdigest(),
                                   "ciphertext_bytes": len(cipher), "status": "remote-readback-verified"})
        uploaded = log()
        self.assertEqual([line.split(" /")[0] for line in uploaded],
                         [f"age --encrypt --recipient {recipient}", f"adapter get {key}", f"adapter get {key}",
                          f"adapter put {key} {len(cipher)}", f"adapter get {key}"])
        self.assertEqual(sorted(p.name for p in state.iterdir()), ["workflows.db"])
        self.assertEqual(state.stat().st_mode & 0o777, 0o700)

        # The window replays to the same receipt without touching age or the remote; another recipient is refused.
        self.assertEqual(json.loads(run("2026-12-06")), receipt)
        run("2026-12-06", to="age1" + "p" * 58, ok=False)
        self.assertEqual(log(), uploaded)

        # A restore drill reads the object back through the adapter and decrypts it with the custodian identity.
        nightly = self.root / "receipt.json"
        nightly.write_text(json.dumps(receipt))
        drill = ("restore-drill", *common, "-drill-id", "drill1", "-receipt", nightly, "-identity", identity)
        restored = json.loads(backup(*drill))
        self.assertEqual(restored, dict(receipt, drill_id="drill1", status="restore-verified"))
        self.assertEqual([line.split(" /")[0] for line in log()[len(uploaded):]],
                         [f"adapter get {key}", "age --decrypt --identity"])
        drilled = log()
        self.assertEqual(json.loads(backup(*drill)), restored)
        self.assertEqual(log(), drilled)
        self.assertEqual(sorted(p.name for p in state.iterdir()), ["workflows.db"])

        # Refused before any tool runs.
        relative = ("-state-dir", "state", "-connect-adapter", adapter, "-age", age)
        backup("backup-run", *relative, "-db", self.data / "console.sqlite", "-instance", "inst1", "-window", "w",
               "-recipient", recipient, ok=False)
        run("w", to="age1short", ok=False)
        backup("backup-run", *common, "-db", self.data / "console.sqlite", "-instance", "Inst1", "-window", "w",
               "-recipient", recipient, ok=False)
        backup("backup-run", *common, "-db", self.data / "console.sqlite", "-instance", "inst1", "-window", "w",
               "-recipient", recipient, "extra", ok=False)
        unverified = self.root / "unverified.json"
        unverified.write_text(json.dumps(dict(receipt, status="uploaded")))
        backup("restore-drill", *common, "-drill-id", "drill2", "-receipt", unverified, "-identity", identity, ok=False)
        self.assertEqual(log(), drilled)

    # The read-only service (docs/design/read-service.md) beside the daemon, on the daemon's own store.
    def read_service(self, data=None):
        """Start openagentinbox-read on the daemon's variables and a port of its own. Returns its origin and
        instance, or None if the process ended before it answered."""
        binary = self.candidate / "openagentinbox-read"
        if not binary.exists():
            # Skipped only until the service's crate is in the tree; from then the gate must build it.
            if (Path(__file__).resolve().parent.parent / "server" / "Cargo.toml").exists():
                self.fail("server/ is in the tree but openagentinbox-read is not in OAI_BIN_DIR")
            self.skipTest("openagentinbox-read does not exist yet (no server/Cargo.toml)")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin, instance = f"http://127.0.0.1:{port}", str(uuid4())
        env = dict(self.env, INBOX_PORT=str(port), INBOX_ORIGIN=origin, INBOX_DEPLOY_INSTANCE=instance,
                   INBOX_DATA=str(data or self.data))
        process = subprocess.Popen([binary, "serve"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def stop():
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
        self.addCleanup(stop)
        for _ in range(200):
            if process.poll() is not None:
                return None
            try:
                if self.fetch(origin, "/api/health")[0] == 200:
                    return origin, instance, stop
            except URLError:
                pass
            time.sleep(.05)
        self.fail("openagentinbox-read never answered and never exited")

    def fetch(self, origin, path, seat=None, method="GET"):
        headers = {"Origin": origin}
        if seat:
            headers["Authorization"] = "Bearer " + self.tokens[seat]
        request = Request(origin + path, b"{}" if method == "POST" else None, headers, method=method)
        try:
            response = build_opener(ProxyHandler({})).open(request, timeout=6)
        except HTTPError as exc:
            response = exc
        with response:
            return response.status, response.headers, response.read()

    def store_state(self):
        """Every table's rows and the bytes of the store files that hold data, read without writing (no checkpoint).
        A reader may leave an empty -wal and a -shm index beside a WAL store; neither holds data."""
        files = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(self.data.glob("console.sqlite*"))
                 if not p.name.endswith("-shm") and p.stat().st_size > 0}
        uri = "file:" + str(self.data / "console.sqlite") + "?mode=ro"
        with contextlib.closing(sqlite3.connect(uri, uri=True)) as db:
            names = [r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")]
            rows = {n: sorted(db.execute(f'SELECT * FROM "{n}"').fetchall(), key=repr) for n in names}
        return files, rows

    def test_read_service_answers_beside_a_running_daemon(self):
        mid = self.http("agent/send", "writer", self.letter())[0]["id"]
        started = self.read_service()
        self.assertIsNotNone(started, "openagentinbox-read exited instead of serving the daemon's store")
        origin, instance, _ = started
        status, _, body = self.fetch(origin, "/api/health")
        health = json.loads(body)
        self.assertEqual((status, health["product"], health["instance"]), (200, "openagentinbox", instance))
        self.assertIn("version", health)
        self.assertEqual(health["setup"], self.http("health")[0]["setup"])
        status, headers, _ = self.fetch(origin, "/api/no-such-route")
        self.assertEqual((status, headers.get_content_type()), (404, "text/plain"))
        status, headers, _ = self.fetch(origin, "/api/health", method="POST")
        self.assertEqual(status, 405)
        self.assertIn("GET", headers["Allow"])
        # whoami answers for the same mailbox as the daemon (no mail domain is set in this fixture).
        status, _, body = self.fetch(origin, "/api/agent/whoami", seat="editor")
        own = self.http("agent/whoami", "editor")[0]
        fields = ("mailbox_id", "name", "original_address")
        self.assertEqual((status, {k: json.loads(body)[k] for k in fields}), (200, {k: own[k] for k in fields}))
        self.assertEqual(self.fetch(origin, "/api/agent/whoami")[0], 401)
        # It keeps answering while the daemon takes a burst of sends on the same store.
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            sends = [pool.submit(self.http, "agent/send", "writer", self.letter()) for _ in range(40)]
            reads = [self.fetch(origin, "/api/agent/whoami", seat="editor")[0] for _ in range(40)]
            for send in sends:
                send.result()
        self.assertEqual(set(reads), {200})
        self.assertEqual(self.http("agent/message/" + mid, "editor")[0]["id"], mid)

    def test_read_service_writes_nothing_and_reads_a_fenced_store(self):
        self.http("agent/send", "writer", self.letter())
        self.stop()
        before = self.store_state()
        started = self.read_service()
        self.assertIsNotNone(started, "openagentinbox-read did not start on a stopped daemon's store")
        origin, _, stop = started
        for seat in ("writer", "editor", None):
            self.fetch(origin, "/api/agent/whoami", seat=seat)
        self.fetch(origin, "/api/health")
        stop()
        self.assertEqual(self.store_state(), before)
        # A fenced store (moved elsewhere) is still readable, and stays unchanged.
        self.tool("openagentinbox-store-admin", "-db", self.data / "console.sqlite", "-fence", "moved-to-B")
        fenced = self.store_state()
        started = self.read_service()
        self.assertIsNotNone(started, "openagentinbox-read did not start on a fenced store")
        origin, _, stop = started
        self.assertEqual(self.fetch(origin, "/api/health")[0], 200)
        self.fetch(origin, "/api/agent/whoami", seat="editor")
        stop()
        self.assertEqual(self.store_state(), fenced)

    def test_read_service_refuses_a_store_without_its_tables(self):
        self.stop()
        copy = self.root / "copy.db"
        self.tool("openagentinboxd", "snapshot", self.data / "console.sqlite", copy)
        for table in ("owner", "agents", "mailbox_ids", "addresses", "messages", "deliveries"):
            broken = self.root / ("without-" + table)
            broken.mkdir(mode=0o700)
            (broken / "console.sqlite").write_bytes(copy.read_bytes())
            with contextlib.closing(sqlite3.connect(broken / "console.sqlite")) as db:
                db.execute(f'DROP TABLE "{table}"')
                db.commit()
            self.assertIsNone(self.read_service(data=broken), f"openagentinbox-read served a store without {table}")
        self.assertIsNone(self.read_service(data=self.root / "absent"), "openagentinbox-read served no store")

    def test_read_service_checks_the_columns_it_reads(self):
        # The store has no schema version; the service detects the columns it reads, for whoami, peek and export,
        # and ignores what it does not read.
        self.stop()
        copy = self.root / "copy.db"
        self.tool("openagentinboxd", "snapshot", self.data / "console.sqlite", copy)
        def store(name, *changes):
            folder = self.root / name
            folder.mkdir(mode=0o700)
            (folder / "console.sqlite").write_bytes(copy.read_bytes())
            with contextlib.closing(sqlite3.connect(folder / "console.sqlite")) as db:
                # The service reads tables and columns only; triggers and views would block a rename.
                found = "SELECT type, name FROM sqlite_master WHERE type IN ('trigger', 'view')"
                for kind, name in db.execute(found).fetchall():
                    db.execute(f'DROP {kind.upper()} "{name}"')
                for change in changes:
                    db.execute(change)
                db.commit()
            return folder
        read = {"agents": ("key", "name"), "mailbox_ids": ("id", "box"), "addresses": ("address", "box", "current"),
                "messages": ("seq", "id", "sender", "subject", "body", "created_text", "parent_id", "conversation_id",
                             "record_json"),
                "deliveries": ("seq", "seat", "answered_at", "delivered_at", "noticed_at", "record_json"),
                "mail_receipts": ("id", "seat", "opened", "replied", "state", "due"),
                "message_readers": ("id", "seat"), "thread_members": ("seq", "root"), "email_outbox": ("id", "state")}
        for table, columns in read.items():
            for column in columns:
                change = f'ALTER TABLE "{table}" RENAME COLUMN "{column}" TO "{column}_old"'
                renamed = store(f"{table}-{column}", change)
                self.assertIsNone(self.read_service(data=renamed), f"served a store without {table}.{column}")
        wider = store("wider", "ALTER TABLE agents ADD COLUMN note TEXT", "CREATE TABLE later_feature(x)")
        started = self.read_service(data=wider)
        self.assertIsNotNone(started, "openagentinbox-read refused a store with an extra table and column")
        origin = started[0]
        status, _, body = self.fetch(origin, "/api/agent/whoami", seat="editor")
        self.assertEqual((status, json.loads(body)["original_address"]), (200, "editor"))
        # A column that disappears while it runs is found on the next connection: whoami no longer answers.
        with contextlib.closing(sqlite3.connect(wider / "console.sqlite")) as db:
            db.execute('ALTER TABLE addresses RENAME COLUMN "current" TO "current_old"')
            db.commit()
        self.assertNotEqual(self.fetch(origin, "/api/agent/whoami", seat="editor")[0], 200)

    def test_a_fenced_store_writes_nothing_outside_mail(self):
        # The fence means all writes: after a move nothing may land in the old store and diverge from the new one.
        msg = self.letter()
        mid = self.http("agent/send", "writer", msg)[0]["id"]
        self.stop()
        store = self.data / "console.sqlite"
        def admin(*action):
            return self.tool("openagentinbox-store-admin", "-db", store, *action)
        tables = ("agents", "addresses", "mailbox_ids", "sessions", "enrollments", "mail_receipts", "message_readers",
                  "email_outbox")
        def rows():
            with contextlib.closing(sqlite3.connect(store)) as db:
                return {t: sorted(db.execute(f"SELECT * FROM {t}").fetchall(), key=repr) for t in tables}
        admin("-fence", "moved-to-B")
        before = rows()
        self.cutover()
        self.http("desk/agents", data={"name": "fresh"}, expected=503)
        self.http("desk/addresses", data={"moves": [{"from": "editor", "to": "reviews"}], "apply": True}, expected=503)
        self.http("login", data={"username": "owner", "password": "temporary-password"}, expected=503)
        enroll = Request(self.origin + "/api/agent/enroll", json.dumps({"name": "newcomer"}).encode(),
                         {"Content-Type": "application/json", "Authorization": "Bearer " + "n" * 43})
        with self.assertRaises(HTTPError) as refused:
            build_opener(ProxyHandler({})).open(enroll, timeout=6).close()
        refused.exception.close()
        self.assertEqual(refused.exception.code, 503)
        # A read is still served, but its opened time is not kept.
        self.assertEqual(self.http("agent/message/" + mid, "editor")[0]["body"], msg["body"])
        self.assertEqual(self.http("agent/receipt/" + mid, "writer")[0]["opened"], 0)
        self.stop()
        self.assertEqual(rows(), before)
        admin("-clear-fence", "moved-to-B")
        self.cutover()
        self.assertEqual(self.http("agent/receipt/" + mid, "writer")[0]["opened"], 0)
        self.assertEqual(self.http("agent/whoami", "editor")[0]["name"], "editor")


if __name__ == "__main__":
    unittest.main(verbosity=2)
