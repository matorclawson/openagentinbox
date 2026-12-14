#!/usr/bin/env python3
"""Diagnostic only: measure roster snapshots on a synthetic WAL store."""
import os
import sqlite3
import subprocess
import sys
import tempfile
import time

binary = os.path.abspath(sys.argv[1])
with tempfile.TemporaryDirectory(prefix='roster-cost-') as tmp:
    db = os.path.join(tmp, 'store.sqlite')
    con = sqlite3.connect(db)
    con.executescript('''
        PRAGMA journal_mode=WAL;
        CREATE TABLE agents(name TEXT PRIMARY KEY, key TEXT);
        CREATE TABLE addresses(address TEXT PRIMARY KEY, box TEXT, current INTEGER);
        CREATE TABLE archived_boxes(box TEXT PRIMARY KEY);
        CREATE TABLE messages(seq INTEGER PRIMARY KEY, sender TEXT, created_at INTEGER);
        CREATE INDEX messages_sender_created ON messages(sender, created_at);
        CREATE TABLE deliveries(seat TEXT, seq INTEGER, accepted_at INTEGER, PRIMARY KEY(seat, seq));
    ''')
    con.executemany('INSERT INTO agents VALUES (?, ?)', ((f'box{i:03}', 'key') for i in range(100)))
    con.executemany('INSERT INTO addresses VALUES (?, ?, 1)', ((f'box{i:03}', f'box{i:03}') for i in range(100)))
    # One large mailbox and 99 small ones; timestamps are synthetic milliseconds.
    con.executemany('INSERT INTO deliveries VALUES (?, ?, ?)', (('box000', i, 1700000000000+i) for i in range(100000)))
    con.executemany('INSERT INTO deliveries VALUES (?, ?, ?)', ((f'box{i:03}', 1, 1700000000000) for i in range(1, 100)))
    con.commit()
    print('synthetic: 100 mailboxes, 100099 deliveries, largest 100000; no concurrent writer', flush=True)
    for row in con.execute('EXPLAIN QUERY PLAN SELECT MAX(accepted_at) FROM deliveries WHERE seat=?', ('box000',)):
        print('plan:', row, flush=True)
    for i in range(5):
        start = time.monotonic()
        result = subprocess.run([binary, 'roster-snapshot', db], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=False)
        elapsed = time.monotonic()-start
        print(f'run {i+1}: exit={result.returncode} elapsed_seconds={elapsed:.6f}', flush=True)
        if result.returncode:
            sys.stderr.buffer.write(result.stderr)
            raise SystemExit(result.returncode)
    con.close()
