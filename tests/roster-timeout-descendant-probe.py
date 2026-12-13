#!/usr/bin/env python3
"""Diagnostic for the draft publisher; TMPDIR must point to the gate stage."""
import importlib.util
import os
from pathlib import Path
import tempfile
import time
from unittest.mock import patch

root = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('publisher', root / 'scripts/roster-publish-draft.py')
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)

with tempfile.TemporaryDirectory(prefix='publisher-descendant-') as tmp:
    directory = Path(tmp)
    destination = directory / 'roster.json'
    destination.write_text('old')
    marker = directory / 'descendant-finished'
    producer = directory / 'producer'
    producer.write_text('''#!/usr/bin/env python3
import os, time
if os.fork() == 0:
    os.setsid()
    time.sleep(0.8)
    with open(os.path.join(os.path.dirname(__file__), "descendant-finished"), "w") as f:
        f.write("finished")
    os._exit(0)
time.sleep(30)
''')
    producer.chmod(0o700)
    try:
        with patch.object(publisher, 'EXPORT_TIMEOUT_SECONDS', 0.3):
            publisher.publish(str(producer), 'db', tmp)
        raise AssertionError('sleeping producer did not time out')
    except publisher.subprocess.TimeoutExpired:
        pass
    # Wait for the bounded child before the temporary directory is removed.
    deadline = time.monotonic() + 5
    while not marker.exists() and time.monotonic() < deadline:
        time.sleep(0.05)
    print('session_escaping_descendant_finished_after_timeout=' + str(marker.exists()).lower())
    if not marker.exists():
        raise RuntimeError('descendant did not finish; probe is inconclusive')
    assert destination.read_text() == 'old'
    assert not any(p.name.startswith('.roster.') and p.name != '.roster.lock' for p in directory.iterdir())
    print('old_snapshot_preserved=true temporary_output_removed=true')
