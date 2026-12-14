#!/usr/bin/env python3
"""Exercise snapshots while paired status changes commit atomically in WAL mode."""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading

exporter = os.path.abspath(sys.argv[1])
with tempfile.TemporaryDirectory(prefix='roster-consistency-') as tmp:
    db = os.path.join(tmp, 'store.sqlite')
    con = sqlite3.connect(db)
    con.executescript('''
        PRAGMA journal_mode=WAL;
        CREATE TABLE agents(name TEXT PRIMARY KEY, key TEXT);
        CREATE TABLE addresses(address TEXT PRIMARY KEY, box TEXT, current INTEGER);
        CREATE TABLE mailbox_ids(box TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE);
        CREATE TABLE archived_boxes(box TEXT PRIMARY KEY, mailbox_id TEXT NOT NULL);
        CREATE TABLE messages(seq INTEGER PRIMARY KEY, sender TEXT, created_at INTEGER);
        CREATE TABLE deliveries(seat TEXT, seq INTEGER, accepted_at INTEGER);
        INSERT INTO agents VALUES ('alpha',NULL),('beta',NULL);
        INSERT INTO mailbox_ids VALUES ('alpha','id-alpha'),('beta','id-beta');
        INSERT INTO addresses VALUES ('alpha','alpha',1),('beta','beta',1);
    ''')
    con.commit()
    con.close()
    stop = threading.Event()
    errors = []
    commits = []
    def writer():
        try:
            with sqlite3.connect(db, timeout=5) as c:
                enabled = False
                while not stop.is_set():
                    enabled = not enabled
                    with c:
                        c.execute('UPDATE agents SET key=?', ('key' if enabled else None,))
                        if enabled:
                            c.execute("INSERT INTO archived_boxes VALUES ('alpha','id-alpha'),('beta','id-beta')")
                        else:
                            c.execute('DELETE FROM archived_boxes')
                    commits.append(enabled)
        except Exception as exc:
            errors.append(exc)
            stop.set()
    worker = threading.Thread(target=writer)
    worker.start()
    try:
        for _ in range(100):
            result = subprocess.run([exporter, 'roster-snapshot', db], capture_output=True, check=True, timeout=15)
            entries = json.loads(result.stdout)['entries']
            assert len(entries) == 2
            states = {(entry['credential_enabled'], entry['archived']) for entry in entries}
            assert states in ({(True, True)}, {(False, False)}), states
            assert not errors, errors
    finally:
        stop.set()
        worker.join(timeout=10)
    assert not worker.is_alive() and not errors, errors
    assert len(commits) >= 2, 'writer did not exercise both states'
print('concurrent roster snapshot consistency passed')
