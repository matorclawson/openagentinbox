#!/usr/bin/env python3
"""Offline check of openagentinbox-pomar-bridge BINARY against stand-in mail and pomar programs."""
import fcntl
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

BRIDGE = str(Path(sys.argv[1]).resolve(strict=True))

OAI = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["FAKE"]
cmd = sys.argv[3]
if cmd == "inbox" and os.path.exists(d + "/paged"):
    older = len(sys.argv) > 4
    assert not older or sys.argv[4] == "2"
    rows = [{"id": "m1", "seq": 1, "src": "boss", "subject": "task one"}] if older else [
        {"id": "m2", "seq": 2, "src": "boss", "subject": "task two"}]
    open(d + "/pages", "a").write(("older" if older else "newest") + "\n")
    print(json.dumps({"rows": rows, "next": "" if older else "2"}))
elif cmd == "inbox":
    print(json.dumps({"rows": [
        {"id": "m2", "seq": 2, "src": "boss", "subject": "task two"},
        {"id": "m1", "seq": 1, "src": "boss", "subject": "task one"},
        {"id": "x1", "seq": 3, "src": "stranger", "subject": "task evil"},
        {"id": "f1", "seq": 4, "src": "boss", "subject": "fyi"}]}))
elif cmd == "read":
    print(json.dumps({"body": "body of " + sys.argv[4]}))
elif cmd == "reply":
    if os.path.exists(d + "/reply-fails"):
        sys.exit(1)
    open(d + "/replies", "a").write(json.dumps(sys.argv[4:]) + "\n")
'''

POMAR = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["FAKE"]
def log(x): open(d + "/calls", "a").write(x + "\n")
if sys.argv[1] == "acp-bridge":
    log("policy " + (sys.argv[sys.argv.index("--work-policy") + 1] if "--work-policy" in sys.argv else "default"))
    for line in sys.stdin:
        f = json.loads(line)
        if f.get("method") == "initialize":
            print(json.dumps({"id": 0, "result": {}}), flush=True)
        elif f.get("method") == "session/new":
            print(json.dumps({"id": 1, "result": {"sessionId": "s"}}), flush=True)
        elif f.get("method") == "session/prompt":
            log("prompt " + f["params"]["prompt"][0]["text"])
            command = "echo " + f["params"]["prompt"][0]["text"].split()[-1]
            print(json.dumps({"id": "p", "method": "session/request_permission", "params": {
                "toolCall": {"kind": "execute", "rawInput": {"CommandLine": command}}, "options": [
                {"kind": "allow_always", "optionId": "always"},
                {"kind": "allow_once", "optionId": "once"},
                {"kind": "reject_once", "optionId": "no"}]}}), flush=True)
            answer = json.loads(sys.stdin.readline())
            log("permission " + answer["result"]["outcome"]["optionId"])
            if os.path.exists(d + "/first-turn-fails") and f["params"]["prompt"][0]["text"].endswith(" m1"):
                print(json.dumps({"id": 2, "error": {"message": "boom"}}), flush=True)
            else:
                print(json.dumps({"id": 2, "result": {"stopReason": "end_turn"}}), flush=True)
else:
    log(" ".join(sys.argv[1:]))
    assert "POMAR_SOCKET" not in os.environ and sys.argv[-2:] == ["--socket", d + "/pomar.sock"]
    op = sys.argv[2]
    row = {"id": "s", "phase": "stopped", "clean": True, "incarnation": "i-1"}
    if op == "wake":
        # Like the daemon: a named predecessor must still be current.
        if "--incarnation" in sys.argv:
            current = "i-2" if os.path.exists(d + "/rebooted") else "i-1"
            if sys.argv[sys.argv.index("--incarnation") + 1] != current:
                sys.exit(1)
        print(json.dumps(dict(row, phase="running")))
    elif op == "diff":
        if os.path.exists(d + "/diff-fails"):
            sys.exit(1)
        print("patch")
    elif os.path.exists(d + "/park-fails"):
        sys.exit(1)
    else:
        if os.path.exists(d + "/unclean"):
            row["clean"] = False
        print(json.dumps(row))
'''


def state_dir(d, seat="s"):
    key = hashlib.sha256(f"{d}\0{seat}".encode()).hexdigest()
    return d / "home/.local/state/openagentinbox/pomar-bridge" / key


def fake_env(d, **extra):
    # XDG_STATE_HOME must not move the claims: state_dir() expects them under HOME.
    return dict(os.environ, FAKE=str(d), HOME=str(d / "home"), XDG_STATE_HOME=str(d / "xdg"), **extra)


def stand_ins(d):
    for name, text in (("oai", OAI), ("pomar", POMAR)):
        (d / name).write_text(text)
        (d / name).chmod(0o700)
    (d / ".control").mkdir(mode=0o700)
    argv = [BRIDGE, "--mailbox", "me", "--seat", "s",
            "--venue", str(d), "--oai", str(d / "oai"), "--pomar", str(d / "pomar"),
            "--allow-sender", "boss", "--subject-prefix", "task", "--since", "0",
            "--out", str(d / "out"), "--once"]
    # An inherited socket must not redirect any call to another venue.
    env = fake_env(d, POMAR_SOCKET="/nonexistent/pomar.sock")
    return lambda *extra: subprocess.run(argv + list(extra), env=env, capture_output=True, timeout=120)


def check(extra, fault=None):
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        if fault:
            (d / fault).touch()
        first = bridge(*extra)
        state = json.loads((state_dir(d) / "state.json").read_text())
        calls = (d / "calls").read_text().splitlines()
        replies = (d / "replies").read_text().splitlines()
        if fault:
            # The hold outlives the process and the fault, until released.
            (d / fault).unlink()
            again = bridge()
            assert again.returncode == 1 and b"seat held" in again.stderr, again.stderr
            assert (d / "calls").read_text().splitlines() == calls, "held seat took input"
            assert bridge("--reconcile", "m1").returncode == 0
            released = json.loads((state_dir(d) / "state.json").read_text())["m1"]
            assert released["reconciled"] and released["patch_sha256"], released
            assert released["incarnation"] == "i-1", released
            # The requester hears how the held claim ended.
            sent = (d / "replies").read_text().splitlines()
            assert len(sent) == 2 and "reconciled: true" in sent[1], sent
            assert (d / "out" / "m1.patch").read_text() == "patch\n"
            assert bridge().returncode == 0
            assert "prompt body of m2" in (d / "calls").read_text().splitlines()
        else:
            assert bridge(*extra).returncode == 0
            assert (d / "calls").read_text().splitlines() == calls, "a message ran twice"
        assert (state_dir(d) / "state.json").stat().st_mode & 0o077 == 0
        return first.returncode, state, calls, replies


def check_single_writer():
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        state_dir(d).mkdir(parents=True, mode=0o700)
        with open(state_dir(d) / "state.json.lock", "a") as other:
            fcntl.flock(other, fcntl.LOCK_EX)
            second = bridge()
        assert second.returncode == 1 and b"holds this state" in second.stderr, second.stderr
        assert not (d / "calls").exists()
        # A claim left by a crash holds the seat.
        claim = {"status": "claimed", "incarnation": "i-1"}
        (state_dir(d) / "state.json").write_text(json.dumps({"m1": claim}))
        restart = bridge()
        assert restart.returncode == 1 and b"seat held" in restart.stderr, restart.stderr
        assert not (d / "calls").exists()
        # Recovering the diff comes first: no export, no release.
        (d / "diff-fails").touch()
        assert bridge("--reconcile", "m1").returncode == 1
        calls = (d / "calls").read_text().splitlines()
        assert any(c.startswith("seat wake s --mode rpc --incarnation i-1 --socket ")
                   for c in calls), calls
        assert bridge().returncode == 1
        (d / "diff-fails").unlink()
        # A seat booted since the claim cannot supply that claim's diff.
        (d / "rebooted").touch()
        late = bridge("--reconcile", "m1")
        assert late.returncode == 1 and b"cannot be attributed" in late.stderr, late.stderr
        assert bridge().returncode == 1
        assert bridge("--reconcile", "m1", "--without-diff").returncode == 0
        released = json.loads((state_dir(d) / "state.json").read_text())["m1"]
        assert released["diff_discarded"] and "patch" not in released, released
        (d / "rebooted").unlink()
        # Lost claims must not read as no claims.
        (state_dir(d) / "state.json").rename(state_dir(d) / "kept.json")
        lost = bridge()
        assert lost.returncode == 1 and b"is missing" in lost.stderr, lost.stderr
        assert not (state_dir(d) / "state.json").exists()
        (state_dir(d) / "kept.json").rename(state_dir(d) / "state.json")
        # A bridge built into Pomar that still runs keeps this one out, and its file is only read.
        old = d / ".control/mail-bridge-s"
        old.write_text("elsewhere")
        with open(old) as other:
            fcntl.flock(other, fcntl.LOCK_EX)
            both = bridge()
        assert both.returncode == 1 and b"still running" in both.stderr, both.stderr
        assert old.read_text() == "elsewhere"
        assert [p.name for p in (d / ".control").iterdir()] == ["mail-bridge-s"]
        # An open state directory is not private enough to hold claims.
        state_dir(d).chmod(0o750)
        shared = bridge()
        assert shared.returncode == 1 and b"mode 0700" in shared.stderr, shared.stderr


def check_reply_retry():
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        (d / "reply-fails").touch()
        assert bridge().returncode == 1
        state = json.loads((state_dir(d) / "state.json").read_text())
        # A lost reply does not stop intake; it stays owed.
        assert sorted(state) == ["m1", "m2"] and not any(r["replied"] for r in state.values()), state
        calls = (d / "calls").read_text()
        (d / "reply-fails").unlink()
        assert bridge().returncode == 0 and bridge().returncode == 0
        assert (d / "calls").read_text() == calls, "a retry ran a turn"
        replies = [json.loads(x) for x in (d / "replies").read_text().splitlines()]
        assert [r[0] for r in replies] == ["m1", "m2"], replies
        assert replies[0][2] == "Re: task one" and len(replies[0][4]) == 36, replies
        assert replies[0][4] != replies[1][4]
        assert all(r["replied"] for r in json.loads((state_dir(d) / "state.json").read_text()).values())


def check_correction_after_lost_reply():
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        (d / "reply-fails").touch()
        (d / "unclean").touch()
        assert bridge().returncode == 1
        first = json.loads((state_dir(d) / "state.json").read_text())["m1"]["owed"]
        assert bridge("--reconcile", "m1").returncode == 0
        record = json.loads((state_dir(d) / "state.json").read_text())["m1"]
        assert record["owed"][0] == first[0] and len(record["owed"]) == 2, record
        (d / "reply-fails").unlink()
        (d / "unclean").unlink()
        assert bridge().returncode == 0
        replies = [json.loads(x) for x in (d / "replies").read_text().splitlines()]
        held = [r for r in replies if r[0] == "m1"]
        # The first text is unchanged, so its key still matches a delivered copy.
        assert [r[3] for r in held] == record["owed"] and held[0][4] != held[1][4], held
        assert "reconciled: true" in held[1][3], held


def check_intake_is_explicit():
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        stand_ins(d)
        base = [BRIDGE, "--mailbox", "me", "--seat", "s", "--venue", str(d),
                "--oai", str(d / "oai"), "--pomar", str(d / "pomar"), "--allow-sender", "boss",
                "--out", str(d / "out"), "--once"]
        env = fake_env(d)
        for extra in ([], ["--subject-prefix", "task"], ["--since", "0"],
                      ["--subject-prefix", " ", "--since", "0"]):
            r = subprocess.run(base + extra, env=env, capture_output=True, timeout=120)
            assert r.returncode == 1 and not (d / "calls").exists(), (extra, r.stderr)
        r = subprocess.run(base + ["--subject-prefix", "task", "--since", "1"], env=env,
                           capture_output=True, timeout=120)
        assert r.returncode == 0, r.stderr
        assert sorted(json.loads((state_dir(d) / "state.json").read_text())) == ["m2"]


def check_every_page_is_read():
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        (d / "paged").touch()
        assert bridge().returncode == 0
        assert (d / "pages").read_text().split() == ["newest", "older"]
        state = json.loads((state_dir(d) / "state.json").read_text())
        assert sorted(state) == ["m1", "m2"], state
        assert [c for c in (d / "calls").read_text().splitlines() if c.startswith("prompt")] == [
            "prompt body of m1", "prompt body of m2"]
        # A restart walks the pages again and runs nothing twice.
        (d / "pages").unlink()
        calls = (d / "calls").read_text()
        assert bridge().returncode == 0
        assert (d / "pages").read_text().split() == ["newest", "older"]
        assert (d / "calls").read_text() == calls


def check_widened_filter_finds_older_mail():
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        (d / "paged").touch()
        assert bridge("--subject-prefix", "task two").returncode == 0
        assert sorted(json.loads((state_dir(d) / "state.json").read_text())) == ["m2"]
        assert bridge().returncode == 0
        assert sorted(json.loads((state_dir(d) / "state.json").read_text())) == ["m1", "m2"]


def main():
    code, state, calls, replies = check([])
    assert code == 0 and sorted(state) == ["m1", "m2"], state
    assert [c for c in calls if c.startswith("prompt")] == ["prompt body of m1", "prompt body of m2"]
    assert [c for c in calls if c.startswith("permission")] == ["permission no"] * 2
    assert state["m1"]["denied"] == 1 and state["m1"]["allowed"] == 0 and state["m1"]["parked"]
    assert any(c.startswith("seat park s --incarnation i-1 ") for c in calls), calls
    assert any(c.startswith("seat diff s --incarnation i-1 ") for c in calls), calls
    assert len(replies) == 2

    with tempfile.TemporaryDirectory() as raw:
        policy = Path(raw) / "policy.json"
        policy.write_text(json.dumps({"commands": ["echo m1"]}))
        code, state, calls, _ = check(["--policy", str(policy)])
        assert [c for c in calls if c.startswith("permission")] == ["permission once", "permission no"]
        assert state["m1"]["allowed"] == 1 and state["m2"]["denied"] == 1
        assert len(state["m1"]["policy_sha256"]) == 64

    assert [c for c in calls if c.startswith("policy")] == ["policy default"] * 2

    _, _, calls, _ = check(["--allow-dirty"])
    assert [c for c in calls if c.startswith("policy")] == ["policy allow-dirty"] * 2

    # A failed turn that exports and parks does not stop intake, so the next
    # patch may carry its changes. Every such record and status says so.
    with tempfile.TemporaryDirectory() as raw:
        d = Path(raw).resolve()
        bridge = stand_ins(d)
        (d / "first-turn-fails").touch()
        assert bridge("--allow-dirty").returncode == 0
        state = json.loads((state_dir(d) / "state.json").read_text())
        assert [state[m]["status"] for m in ("m1", "m2")] == ["failed", "done"], state
        assert all(r["cumulative_patch"] for r in state.values()), state
        replies = (d / "replies").read_text().splitlines()
        assert len(replies) == 2 and all("cumulative_patch: true" in r for r in replies), replies
    for fault in ("park-fails", "unclean", "diff-fails"):
        code, state, calls, replies = check([], fault)
        assert code == 1 and list(state) == ["m1"] and len(replies) == 1, state
        # A clean stop without the diff still holds the seat.
        assert state["m1"]["parked"] == (fault == "diff-fails"), state
        stop = {"park-fails": "unconfirmed", "unclean": "unclean", "diff-fails": "clean"}[fault]
        assert state["m1"]["stop"] == stop and "stop: " + stop in replies[0], (state, replies)
    check_single_writer()
    check_reply_retry()
    check_correction_after_lost_reply()
    check_intake_is_explicit()
    check_every_page_is_read()
    check_widened_filter_finds_older_mail()
    print("PASS pomar mail bridge")


if __name__ == "__main__":
    main()
