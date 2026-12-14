#!/usr/bin/env python3
"""Run the standalone owner tests with a process-group watchdog (Unix only)."""
import os
import signal
import subprocess
import sys

if len(sys.argv) != 2:
    raise SystemExit("usage: notify-owner-watchdog.py TEST_BINARY")
process = subprocess.Popen([sys.argv[1], "--test-threads=1"], start_new_session=True)
try:
    status = process.wait(timeout=15)
except subprocess.TimeoutExpired:
    os.killpg(process.pid, signal.SIGKILL)
    process.wait()
    raise SystemExit("owner tests timed out; process group killed")
finally:
    # Clean up any descendants even if the test binary exits unexpectedly.
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
if status:
    raise SystemExit(status)

def ignore_sigchld():
    signal.signal(signal.SIGCHLD, signal.SIG_IGN)

process = subprocess.Popen(
    [sys.argv[1], "--ignored", "--nocapture", "--exact", "tests::inherited_ignored_sigchld_keeps_slot_on_wait_error"],
    start_new_session=True,
    preexec_fn=ignore_sigchld,
)
try:
    status = process.wait(timeout=15)
except subprocess.TimeoutExpired:
    os.killpg(process.pid, signal.SIGKILL)
    process.wait()
    raise SystemExit("SIGCHLD test timed out; process group killed")
finally:
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
raise SystemExit(status)
