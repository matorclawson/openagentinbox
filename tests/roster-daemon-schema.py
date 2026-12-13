#!/usr/bin/env python3
"""Run the exporter against a disposable store initialized by the real daemon."""
import json
import os
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid

daemon, exporter = map(os.path.abspath, sys.argv[1:])
with tempfile.TemporaryDirectory(prefix='roster-daemon-') as tmp:
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    origin = f'http://127.0.0.1:{port}'
    with open(os.path.join(tmp, 'index.html'), 'w') as ui:
        ui.write('<title>fixture</title>')
    instance = str(uuid.uuid4())
    env = dict(PATH=os.defpath, HOME=tmp, INBOX_DATA=tmp, INBOX_UI=tmp,
               INBOX_PORT=str(port), INBOX_ORIGIN=origin, INBOX_DEPLOY_INSTANCE=instance)
    proc = subprocess.Popen([daemon, 'serve'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        for _ in range(200):
            if proc.poll() is not None:
                raise RuntimeError('daemon exited before health check: ' + proc.stderr.read().decode(errors='replace'))
            try:
                with urllib.request.urlopen(origin + '/api/health', timeout=1) as response:
                    health = json.load(response)
                    assert (health['product'], health['instance']) == ('openagentinbox', instance)
                break
            except (OSError, urllib.error.URLError):
                time.sleep(.05)
        else:
            raise RuntimeError('daemon health check timed out')
        db = os.path.join(tmp, 'console.sqlite')
        with sqlite3.connect(db) as con:
            con.execute("INSERT INTO agents(name,key) VALUES ('fixture','fixture-key')")
            con.execute("UPDATE addresses SET current=0 WHERE box='fixture'")
            con.execute("INSERT INTO addresses(address,box,current) VALUES ('renamed','fixture',1)")
            mailbox_id = con.execute("SELECT id FROM mailbox_ids WHERE box='fixture'").fetchone()[0]
            con.execute("INSERT INTO archived_boxes(box,mailbox_id,at) VALUES ('fixture',?,1)", (mailbox_id,))
        result = subprocess.run([exporter, 'roster-snapshot', db], capture_output=True, check=True, timeout=30)
        entries = {entry['name']: entry for entry in json.loads(result.stdout)['entries']}
        entry = entries['renamed']
        assert entry['archived'] is True and entry['credential_enabled'] is True
        assert entry['last_sent_at'] is None and entry['last_received_at'] is None
        assert 'fixture' not in entries
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=10)
        proc.stderr.close()
print('daemon schema roster contract passed')
