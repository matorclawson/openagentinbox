#!/usr/bin/env python3
"""Black-box contract for any binary implementing `roster DATABASE`."""
import pathlib
import os
import sqlite3
import subprocess
import sys
import tempfile

binary = pathlib.Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory(prefix="roster-contract-") as tmp:
    root = pathlib.Path(tmp)
    db = root / "store.sqlite"
    writer = sqlite3.connect(db)
    writer.executescript("""
        PRAGMA journal_mode=WAL;
        PRAGMA wal_autocheckpoint=0;
        CREATE TABLE agents(name TEXT PRIMARY KEY, key BLOB);
        CREATE TABLE addresses(address TEXT, box TEXT, current INTEGER);
        CREATE TABLE archived_boxes(box TEXT);
        INSERT INTO agents VALUES ('one','k'),('two',NULL),('three','k'),('four','k');
        INSERT INTO addresses VALUES ('old','one',0),('z-renamed','one',1),
          ('revoked','two',1),('archived','three',1),('a-current','four',1);
        INSERT INTO archived_boxes VALUES ('three');
    """)
    def run(path):
        return subprocess.run([binary, "roster", str(path)], capture_output=True, check=False)
    result = run(db)
    assert result.returncode == 0, result.stderr
    assert result.stdout == b"a-current\nz-renamed\n", result.stdout
    if os.geteuid() != 0:
        db.chmod(0)
        try:
            result = run(db)
            assert result.returncode != 0 and result.stdout == b""
        finally:
            db.chmod(0o600)
    else:
        print("permission refusal skipped: privileged user")
    missing = root / "missing.sqlite"
    result = run(missing)
    assert result.returncode != 0 and result.stdout == b"" and not missing.exists()
    writer.execute("DROP TABLE archived_boxes")
    writer.commit()
    result = run(db)
    assert result.returncode != 0 and result.stdout == b"", (result.returncode, result.stdout)
    writer.close()
print("local roster contract passed")
