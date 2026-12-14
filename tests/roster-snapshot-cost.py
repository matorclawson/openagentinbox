#!/usr/bin/env python3
"""Diagnostic only: measure roster snapshots on a synthetic WAL store."""
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

binary = os.path.abspath(sys.argv[1])
with tempfile.TemporaryDirectory(prefix='roster-cost-') as tmp:
    db = os.path.join(tmp, 'store.sqlite')
    con = sqlite3.connect(db)
    con.executescript('''
        PRAGMA journal_mode=WAL;
        CREATE TABLE agents(name TEXT PRIMARY KEY, key TEXT);
        CREATE TABLE addresses(address TEXT PRIMARY KEY, box TEXT, current INTEGER);
        CREATE TABLE mailbox_ids(box TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE);
        CREATE TABLE archived_boxes(box TEXT PRIMARY KEY, mailbox_id TEXT NOT NULL);
        CREATE TABLE messages(seq INTEGER PRIMARY KEY, sender TEXT, created_at INTEGER);
        CREATE INDEX messages_sender_created ON messages(sender, created_at);
        CREATE TABLE deliveries(seat TEXT, seq INTEGER, accepted_at INTEGER, PRIMARY KEY(seat, seq));
    ''')
    con.executemany('INSERT INTO agents VALUES (?, ?)', ((f'box{i:03}', 'key') for i in range(100)))
    con.executemany('INSERT INTO mailbox_ids VALUES (?, ?)', ((f'box{i:03}', f'id{i:03}') for i in range(100)))
    con.executemany('INSERT INTO addresses VALUES (?, ?, 1)', ((f'box{i:03}', f'box{i:03}') for i in range(100)))
    # One large mailbox and 99 small ones; timestamps are synthetic milliseconds.
    con.executemany('INSERT INTO deliveries VALUES (?, ?, ?)', (('box000', i, 1700000000000+i) for i in range(1000000)))
    con.executemany('INSERT INTO deliveries VALUES (?, ?, ?)', ((f'box{i:03}', 1, 1700000000000) for i in range(1, 100)))
    con.commit()
    print('synthetic: 100 mailboxes, 1000099 deliveries, largest 1000000; no concurrent writer', flush=True)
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
    stop = threading.Event()
    ready = threading.Event()
    commits = []
    errors = []
    def writer():
        try:
            with sqlite3.connect(db, timeout=5) as conn:
                seq = 1000000
                while not stop.is_set():
                    conn.executemany('INSERT INTO deliveries VALUES (?, ?, ?)',
                                     (('box000', seq+j, 1700000000000+seq+j) for j in range(100)))
                    conn.commit()
                    seq += 100
                    commits.append(time.monotonic())
                    ready.set()
        except Exception as exc:
            errors.append(repr(exc))
            ready.set()
    thread = threading.Thread(target=writer)
    thread.start()
    try:
        if not ready.wait(10) or errors:
            raise RuntimeError(f'writer failed to start: {errors}')
        print('concurrent writer: batches of 100 deliveries per commit', flush=True)
        overlap = 0
        for i in range(5):
            start = time.monotonic()
            result = subprocess.run([binary, 'roster-snapshot', db], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=False)
            end = time.monotonic()
            count = sum(start <= t <= end for t in commits)
            overlap += count
            print(f'concurrent run {i+1}: exit={result.returncode} elapsed_seconds={end-start:.6f} commits_during={count}', flush=True)
            if result.returncode:
                sys.stderr.buffer.write(result.stderr)
                raise SystemExit(result.returncode)
        if not overlap or errors:
            raise RuntimeError(f'no observed writer overlap or writer error: {errors}')
    finally:
        stop.set()
        thread.join()
    if errors:
        raise RuntimeError(f'writer failed: {errors}')
    con.close()
