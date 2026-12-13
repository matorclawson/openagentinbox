#!/usr/bin/env python3
"""Disposable synthetic SQLite roster cost probe; not a performance gate."""
import json
import os
import sqlite3
import sys
import threading
import time

root = sys.argv[1]
db = os.path.join(root, "roster-cost.sqlite")
fd = os.open(db, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
os.close(fd)
c = sqlite3.connect(db)
c.executescript("""PRAGMA journal_mode=WAL;
CREATE TABLE agents(name TEXT PRIMARY KEY, key TEXT);
CREATE TABLE addresses(address TEXT PRIMARY KEY, box TEXT, current INTEGER);
CREATE TABLE archived_boxes(box TEXT PRIMARY KEY);
CREATE TABLE messages(seq INTEGER PRIMARY KEY, sender TEXT, created_at INTEGER);
CREATE INDEX messages_sender_created ON messages(sender,created_at);
CREATE TABLE deliveries(seat TEXT, seq INTEGER, accepted_at INTEGER, PRIMARY KEY(seat,seq)) WITHOUT ROWID;
""")
names = [f"seat{i:03}" for i in range(117)]
c.executemany("INSERT INTO agents VALUES (?,?)", ((n, "key") for n in names))
c.executemany("INSERT INTO addresses VALUES (?,?,1)", ((n, n) for n in names))
c.executemany("INSERT INTO messages VALUES (?,?,?)", ((i, names[i % 117], 1700000000000 + i) for i in range(117000)))
c.executemany("INSERT INTO deliveries VALUES (?,?,?)", ((names[i % 117], i, 1700000000000 + i) for i in range(117000)))
c.commit()
q = """SELECT a.address, EXISTS(SELECT 1 FROM archived_boxes z WHERE z.box=g.name), g.key IS NOT NULL,
strftime('%Y-%m-%dT%H:%M:%fZ',(SELECT MAX(m.created_at) FROM messages m WHERE m.sender=g.name)/1000.0,'unixepoch'),
strftime('%Y-%m-%dT%H:%M:%fZ',(SELECT MAX(d.accepted_at) FROM deliveries d WHERE d.seat=g.name)/1000.0,'unixepoch'),
(SELECT MAX(m.created_at) FROM messages m WHERE m.sender=g.name),
(SELECT MAX(d.accepted_at) FROM deliveries d WHERE d.seat=g.name)
FROM agents g JOIN addresses a ON a.box=g.name AND a.current=1 ORDER BY a.address"""
plan = list(c.execute("EXPLAIN QUERY PLAN " + q))
stop = threading.Event()
ready = threading.Event()
writes, errors = [], []

def writer():
    try:
        conn = sqlite3.connect(db, timeout=5)
        i = 117000
        while not stop.is_set():
            start = time.perf_counter()
            with conn:
                conn.execute("INSERT INTO messages VALUES (?,?,?)", (i, names[i % 117], 1700000000000 + i))
                conn.execute("INSERT INTO deliveries VALUES (?,?,?)", (names[i % 117], i, 1700000000000 + i))
            writes.append(time.perf_counter() - start)
            ready.set()
            i += 1
            time.sleep(0.01)
        conn.close()
    except Exception as exc:
        errors.append(repr(exc))
        ready.set()

t = threading.Thread(target=writer)
t.start()
try:
    if not ready.wait(10) or errors:
        raise RuntimeError(f"writer failed to start: {errors}")
    timings, overlap = [], []
    for _ in range(5):
        before = len(writes)
        start = time.perf_counter()
        rows = c.execute(q).fetchall()
        timings.append(time.perf_counter() - start)
        overlap.append(len(writes) - before)
        if len(rows) != 117:
            raise RuntimeError("unexpected roster size")
finally:
    stop.set()
    t.join()
    c.close()
if errors:
    raise RuntimeError(f"writer failed: {errors}")
print(json.dumps({"sqlite": sqlite3.sqlite_version, "journal_mode": "WAL", "initial_agents": 117,
                  "initial_messages": 117000, "initial_deliveries": 117000, "plan": plan,
                  "query_seconds": timings, "commits_during_query": overlap,
                  "writer_commits": len(writes), "writer_seconds": writes,
                  "note": "synthetic warm SQL only; not production data, full exporter or acceptance threshold"}, indent=2))
