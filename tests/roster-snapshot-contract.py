#!/usr/bin/env python3
"""Proposed contract: invoke BINARY roster-snapshot DATABASE; no production access."""
import datetime
import json
import os
import sqlite3
import subprocess
import sys
import tempfile

binary = os.path.abspath(sys.argv[1])
with tempfile.TemporaryDirectory(prefix="roster-snapshot-") as tmp:
    db = os.path.join(tmp, "store.sqlite")
    con = sqlite3.connect(db)
    con.executescript("""
        PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        CREATE TABLE agents(name TEXT PRIMARY KEY, key TEXT);
        CREATE TABLE addresses(address TEXT PRIMARY KEY, box TEXT, current INTEGER);
        CREATE TABLE mailbox_ids(box TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE);
        CREATE TABLE archived_boxes(box TEXT PRIMARY KEY, mailbox_id TEXT NOT NULL);
        CREATE TABLE messages(seq INTEGER PRIMARY KEY, sender TEXT, created_at INTEGER);
        CREATE TABLE deliveries(seat TEXT, seq INTEGER, accepted_at INTEGER, created_milli INTEGER);
        INSERT INTO agents VALUES ('box1','key'),('box2',NULL),('box3','key');
        INSERT INTO addresses VALUES ('old','box1',0),('renamed','box1',1),('revoked','box2',1),('archived','box3',1);
        INSERT INTO mailbox_ids VALUES ('box1','id1'),('box2','id2'),('box3','id3');
        INSERT INTO archived_boxes VALUES ('box3','id3');
        INSERT INTO messages VALUES (1,'box1',1700000000000),(2,'box2',1700000001000);
        INSERT INTO deliveries (seat,seq,accepted_at) VALUES ('box1',2,1700000002000);
    """)
    con.commit()
    def run(path):
        return subprocess.run([binary, 'roster-snapshot', path], capture_output=True, check=False)
    result = run(db)
    assert result.returncode == 0, result.stderr.decode(errors='replace')
    snapshot = json.loads(result.stdout)
    assert snapshot['schema'] == 'openagentinbox.roster/v1'
    datetime.datetime.fromisoformat(snapshot['generated_at'].replace('Z', '+00:00'))
    entries = snapshot['entries']
    assert [e['name'] for e in entries] == ['archived', 'renamed', 'revoked']
    indexed = {e['name']: e for e in entries}
    assert indexed['archived']['archived'] is True
    assert indexed['revoked']['credential_enabled'] is False
    assert indexed['renamed']['credential_enabled'] is True
    assert indexed['renamed']['last_sent_at'] == '2023-11-14T22:13:20.000Z'
    assert indexed['renamed']['last_received_at'] == '2023-11-14T22:13:22.000Z'
    assert indexed['archived']['last_sent_at'] is None
    # The importer uses the message time for accepted_at, even when the
    # recipient copy has a different created_milli. It is not proof of delivery.
    con.execute("INSERT INTO messages VALUES (4,'box2',1700000003000)")
    con.execute("INSERT INTO deliveries VALUES ('box1',4,1700000003000,1700000009000)")
    con.commit()
    imported = run(db)
    assert imported.returncode == 0, imported.stderr.decode(errors='replace')
    imported_entries = {e['name']: e for e in json.loads(imported.stdout)['entries']}
    assert imported_entries['renamed']['last_received_at'] == '2023-11-14T22:13:23.000Z'
    con.execute('DELETE FROM deliveries WHERE seq=4')
    con.execute('DELETE FROM messages WHERE seq=4')
    con.commit()
    # A stored event outside SQLite's timestamp range must not become a false null.
    con.execute("INSERT INTO messages VALUES (3,'box1',9223372036854775807)")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute("DELETE FROM messages WHERE seq=3")
    con.commit()
    # An unrepresentable received timestamp must also fail without output.
    con.execute("INSERT INTO deliveries (seat,seq,accepted_at) VALUES (?, ?, ?)", ("box1", 99, 9223372036854775807))
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    assert b'mailbox snapshot contains an unrepresentable event timestamp' in failed.stderr
    con.execute("DELETE FROM deliveries WHERE seq=99")
    con.commit()
    # Negative out-of-range maxima must fail as well; test each event source
    # in isolation so a valid later event cannot mask the invalid maximum.
    con.execute("UPDATE messages SET created_at=? WHERE sender='box1'", (-9223372036854775808,))
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    assert b'mailbox snapshot contains an unrepresentable event timestamp' in failed.stderr
    con.execute("UPDATE messages SET created_at=1700000000000 WHERE sender='box1'")
    con.execute("UPDATE deliveries SET accepted_at=? WHERE seat='box1'", (-9223372036854775808,))
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    assert b'mailbox snapshot contains an unrepresentable event timestamp' in failed.stderr
    con.execute("UPDATE deliveries SET accepted_at=1700000002000 WHERE seat='box1'")
    con.commit()
    # Encoded output includes the envelope and newline; the byte cap is inclusive.
    con.execute("INSERT INTO agents VALUES ('boundary', 'key')")
    con.execute("INSERT INTO mailbox_ids VALUES ('boundary', 'id-boundary')")
    con.execute("INSERT INTO addresses VALUES ('x', 'boundary', 1)")
    con.commit()
    baseline = run(db)
    assert baseline.returncode == 0, baseline.stderr.decode(errors='replace')
    boundary_name = 'x' * (1 + 4 * 1024 * 1024 - len(baseline.stdout))
    con.execute("UPDATE addresses SET address=? WHERE box='boundary'", (boundary_name,))
    con.commit()
    at_byte_limit = run(db)
    assert at_byte_limit.returncode == 0, at_byte_limit.stderr.decode(errors='replace')
    assert len(at_byte_limit.stdout) == 4 * 1024 * 1024
    con.execute("UPDATE addresses SET address=? WHERE box='boundary'", (boundary_name + 'x',))
    con.commit()
    over_byte_limit = run(db)
    assert over_byte_limit.returncode != 0 and not over_byte_limit.stdout
    assert b'mailbox snapshot exceeds byte limit' in over_byte_limit.stderr
    con.execute("DELETE FROM addresses WHERE box='boundary'")
    con.execute("DELETE FROM mailbox_ids WHERE box='boundary'")
    con.execute("DELETE FROM agents WHERE name='boundary'")
    con.commit()
    # A refresh that exceeds either bound must emit no partial JSON.
    con.execute("INSERT INTO agents VALUES (?, ?)", ("large", "key"))
    con.execute("INSERT INTO mailbox_ids VALUES (?, ?)", ("large", "id-large"))
    con.execute("INSERT INTO addresses VALUES (?, ?, 1)", ("x" * (4 * 1024 * 1024), "large"))
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    assert b'mailbox snapshot exceeds byte limit' in failed.stderr
    con.execute("DELETE FROM addresses WHERE box='large'")
    con.execute("DELETE FROM agents WHERE name='large'")
    con.execute("DELETE FROM mailbox_ids WHERE box='large'")
    con.executemany("INSERT INTO agents VALUES (?, NULL)", ((f"bulk{i}",) for i in range(9998)))
    con.executemany("INSERT INTO mailbox_ids VALUES (?, ?)", ((f"bulk{i}", f"bulk-id{i}") for i in range(9998)))
    con.executemany("INSERT INTO addresses VALUES (?, ?, 1)", ((f"bulk{i}", f"bulk{i}") for i in range(9998)))
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    assert b'mailbox snapshot exceeds entry limit' in failed.stderr
    # The maximum is inclusive: one fewer mailbox must still be exported.
    con.execute("DELETE FROM addresses WHERE box='bulk9997'")
    con.execute("DELETE FROM mailbox_ids WHERE box='bulk9997'")
    con.execute("DELETE FROM agents WHERE name='bulk9997'")
    con.commit()
    at_limit = run(db)
    assert at_limit.returncode == 0, at_limit.stderr.decode(errors='replace')
    assert len(json.loads(at_limit.stdout)['entries']) == 10000
    con.execute("DELETE FROM addresses WHERE box LIKE 'bulk%'")
    con.execute("DELETE FROM agents WHERE name LIKE 'bulk%'")
    con.execute("DELETE FROM mailbox_ids WHERE box LIKE 'bulk%'")
    con.commit()
    con.execute("DELETE FROM addresses WHERE box='box3'")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute("INSERT INTO addresses VALUES ('archived','box3',1)")
    con.commit()
    # Equal total row counts do not establish one current address per mailbox.
    con.execute("DELETE FROM addresses WHERE box='box3'")
    con.execute("INSERT INTO addresses VALUES ('extra','box1',1)")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute("DELETE FROM addresses WHERE address='extra'")
    con.execute("INSERT INTO addresses VALUES ('archived','box3',1)")
    con.commit()
    # A malformed schema can give two mailboxes the same current address.
    con.executescript("""
        ALTER TABLE addresses RENAME TO addresses_original;
        CREATE TABLE addresses(address TEXT, box TEXT, current INTEGER);
        INSERT INTO addresses SELECT * FROM addresses_original;
        UPDATE addresses SET address='renamed' WHERE box='box2';
    """)
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.executescript("DROP TABLE addresses; ALTER TABLE addresses_original RENAME TO addresses;")
    # Ordering and uniqueness use BINARY even if a source column has NOCASE.
    con.executescript("""
        ALTER TABLE addresses RENAME TO addresses_original;
        CREATE TABLE addresses(address TEXT COLLATE NOCASE, box TEXT, current INTEGER);
        INSERT INTO addresses SELECT * FROM addresses_original;
        UPDATE addresses SET address='Beta' WHERE box='box1' AND current=1;
        UPDATE addresses SET address='alpha' WHERE box='box2';
        UPDATE addresses SET address='ALPHA' WHERE box='box3';
    """)
    ordered = run(db)
    assert ordered.returncode == 0, ordered.stderr.decode(errors='replace')
    assert [e['name'] for e in json.loads(ordered.stdout)['entries']] == ['ALPHA', 'Beta', 'alpha']
    con.executescript("DROP TABLE addresses; ALTER TABLE addresses_original RENAME TO addresses;")
    # A retained archive row with a different stable identity is inconsistent.
    con.execute("UPDATE archived_boxes SET mailbox_id='wrong' WHERE box='box3'")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute("UPDATE archived_boxes SET mailbox_id='id3' WHERE box='box3'")
    con.commit()
    # An archive record cannot name a missing agent or missing stable identity.
    con.execute("INSERT INTO mailbox_ids VALUES ('ghost', 'id-ghost')")
    con.execute("INSERT INTO archived_boxes VALUES ('ghost', 'id-ghost')")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute("DELETE FROM archived_boxes WHERE box='ghost'")
    con.execute("DELETE FROM mailbox_ids WHERE box='ghost'")
    con.execute("DELETE FROM mailbox_ids WHERE box='box3'")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute("INSERT INTO mailbox_ids VALUES ('box3', 'id3')")
    con.commit()
    # An unarchived mailbox also needs the stable identity expected by the daemon.
    con.execute("DELETE FROM mailbox_ids WHERE box='box1'")
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    assert b'mailbox snapshot has missing mailbox identity' in failed.stderr
    con.execute("INSERT INTO mailbox_ids VALUES ('box1', 'id1')")
    con.commit()
    # A malformed schema may permit NULL even though the daemon schema does not.
    con.executescript("""
        ALTER TABLE archived_boxes RENAME TO archived_original;
        CREATE TABLE archived_boxes(box TEXT PRIMARY KEY, mailbox_id TEXT);
        INSERT INTO archived_boxes VALUES ('box3', NULL);
    """)
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.executescript("DROP TABLE archived_boxes; ALTER TABLE archived_original RENAME TO archived_boxes;")
    # A legacy or damaged store lacking archive status is not an empty archive.
    con.execute('DROP TABLE archived_boxes')
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    con.execute('CREATE TABLE archived_boxes(box TEXT PRIMARY KEY, mailbox_id TEXT NOT NULL)')
    con.commit()
    con.execute('DROP TABLE deliveries')
    con.commit()
    failed = run(db)
    assert failed.returncode != 0 and not failed.stdout
    missing = os.path.join(tmp, 'missing.sqlite')
    failed = run(missing)
    assert failed.returncode != 0 and not failed.stdout and not os.path.exists(missing)
    con.close()
print('roster snapshot contract passed')
