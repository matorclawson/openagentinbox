#!/usr/bin/env python3
"""Test the roster against a disposable database created by ImportBatch."""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile

fixture, exporter = map(os.path.abspath, sys.argv[1:])
with tempfile.TemporaryDirectory(prefix='roster-real-import-') as tmp:
    db = os.path.join(tmp, 'store.sqlite')
    subprocess.run([fixture, db], check=True)
    with sqlite3.connect(db) as con:
        assert con.execute("SELECT accepted_at, created_milli FROM deliveries WHERE seat='recipient'").fetchone() == (1700000003000, 1700000009000)
    result = subprocess.run([exporter, 'roster-snapshot', db], capture_output=True, check=True)
    entries = {entry['name']: entry for entry in json.loads(result.stdout)['entries']}
    assert entries['recipient']['last_received_at'] == '2023-11-14T22:13:23.000Z'
    assert entries['sender']['last_sent_at'] == '2023-11-14T22:13:23.000Z'
print('real importer roster contract passed')
