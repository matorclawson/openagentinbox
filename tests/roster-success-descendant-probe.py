#!/usr/bin/env python3
"""Bounded diagnostic of a descendant retaining the draft publisher's output."""
import importlib.util
from pathlib import Path
import tempfile
import time

root = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('publisher', root / 'scripts/roster-publish-draft.py')
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)

with tempfile.TemporaryDirectory(prefix='publisher-success-descendant-') as tmp:
    directory = Path(tmp)
    producer = directory / 'producer'
    producer.write_text('''#!/usr/bin/env python3
import os, time
os.write(1, b'{"schema":"openagentinbox.roster/v1","generated_at":"2026-12-13T20:00:00.000Z","entries":[]}')
if os.fork() == 0:
    time.sleep(0.8)
    os.lseek(1, 0, os.SEEK_SET)
    os.write(1, b'X')
    with open(os.path.join(os.path.dirname(__file__), 'finished'), 'w') as f:
        f.write('done')
    os._exit(0)
''')
    producer.chmod(0o700)
    publisher.publish(str(producer), 'db', tmp)
    destination = directory / 'roster.json'
    before = destination.read_bytes()
    deadline = time.monotonic() + 5
    marker = directory / 'finished'
    while not marker.exists() and time.monotonic() < deadline:
        time.sleep(0.05)
    if not marker.exists():
        raise RuntimeError('descendant did not finish; probe inconclusive')
    after = destination.read_bytes()
    print('valid_before_descendant=' + str(before.startswith(b'{')).lower())
    print('published_bytes_changed=' + str(before != after and after.startswith(b'X')).lower())
    if not before.startswith(b'{') or before == after or not after.startswith(b'X'):
        raise RuntimeError('expected diagnostic conditions not observed')
