#!/usr/bin/env python3
"""Experimental publisher smoke checks; TMPDIR must be set by the gate."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('publisher', Path(__file__).resolve().parents[1] / 'scripts/roster-publish-draft.py')
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)

with tempfile.TemporaryDirectory(prefix='publisher-') as tmp:
    directory = Path(tmp)
    destination = directory / 'roster.json'
    destination.write_text('old')
    # The experimental CLI must fail before running any exporter or publishing.
    marker = directory / 'launched'
    producer = directory / 'producer'
    producer.write_text('#!' + sys.executable + '\nfrom pathlib import Path\nPath(' + repr(str(marker)) + ').touch()\n')
    producer.chmod(0o700)
    disabled = subprocess.run([sys.executable, spec.origin, str(producer), str(marker), tmp], capture_output=True)
    assert disabled.returncode != 0 and b'containment is not qualified' in disabled.stderr
    assert not marker.exists() and destination.read_text() == 'old'
    producer.unlink()
    def successful(args, stdout, check, preexec_fn, timeout):
        stdout.write(json.dumps({'schema': 'openagentinbox.roster/v1', 'generated_at': '2026-12-13T20:00:00.000Z', 'entries': []}).encode())
        return type('Result', (), {'returncode': 0})()
    def failed(args, stdout, check, preexec_fn, timeout):
        stdout.write(b'partial')
        return type('Result', (), {'returncode': 1})()
    with patch.object(publisher.subprocess, 'run', failed):
        try:
            publisher.publish('binary', 'db', tmp)
            raise AssertionError('failed exporter accepted')
        except ValueError:
            pass
    assert destination.read_text() == 'old'
    # An unlink failure must abort before exporter execution or publication.
    unlink = os.unlink
    launched = []
    def deny_capture_unlink(path, *args, **kwargs):
        if str(path).startswith('.capture.'):
            raise PermissionError('injected capture unlink failure')
        return unlink(path, *args, **kwargs)
    with patch.object(publisher.os, 'unlink', side_effect=deny_capture_unlink), patch.object(publisher.subprocess, 'run', side_effect=lambda *a, **k: launched.append(True)):
        try:
            publisher.publish('binary', 'db', tmp)
            raise AssertionError('capture unlink failure accepted')
        except PermissionError:
            pass
    assert not launched and destination.read_text() == 'old'
    captures = list(directory.glob('.capture.*'))
    assert len(captures) == 1 and captures[0].stat().st_mode & 0o777 == 0o600
    captures[0].unlink()
    def malformed(args, stdout, check, preexec_fn, timeout):
        stdout.write(b'{\"schema\":\"openagentinbox.roster/v1\",\"schema\":\"openagentinbox.roster/v1\"}')
        return type('Result', (), {'returncode': 0})()
    with patch.object(publisher.subprocess, 'run', malformed):
        try:
            publisher.publish('binary', 'db', tmp)
            raise AssertionError('duplicate key accepted')
        except ValueError:
            pass
    assert destination.read_text() == 'old'
    def timed_out(args, stdout, check, preexec_fn, timeout):
        assert timeout == publisher.EXPORT_TIMEOUT_SECONDS
        stdout.write(b'partial')
        raise publisher.subprocess.TimeoutExpired(args, timeout)
    with patch.object(publisher.subprocess, 'run', timed_out):
        try:
            publisher.publish('binary', 'db', tmp)
            raise AssertionError('timeout accepted')
        except publisher.subprocess.TimeoutExpired:
            pass
    assert destination.read_text() == 'old'
    assert sorted(p.name for p in directory.iterdir()) == ['.roster.lock', 'roster.json']
    with patch.object(publisher.subprocess, 'run', successful):
        publisher.publish('binary', 'db', tmp)
    assert json.loads(destination.read_text())['entries'] == []
    assert destination.stat().st_mode & 0o777 == 0o640
    # The second publisher must not run its exporter until the first releases the lock.
    first_entered, second_entered, release_first = (threading.Event() for _ in range(3))
    errors = []
    def controlled(args, stdout, check, preexec_fn, timeout):
        if args[0] == 'first':
            first_entered.set()
            if not release_first.wait(5):
                raise RuntimeError('test timed out')
        else:
            second_entered.set()
        return successful(args, stdout, check, preexec_fn, timeout)
    def run_publisher(binary):
        try:
            publisher.publish(binary, 'db', tmp)
        except Exception as exc:
            errors.append(exc)
    with patch.object(publisher.subprocess, 'run', controlled):
        first = threading.Thread(target=run_publisher, args=('first',))
        second = threading.Thread(target=run_publisher, args=('second',))
        first.start()
        assert first_entered.wait(5)
        second.start()
        try:
            assert not second_entered.wait(0.2)
        finally:
            release_first.set()
            first.join(5)
            second.join(5)
        assert not first.is_alive() and not second.is_alive() and not errors
        assert second_entered.is_set()
    # Exercise subprocess timeout with a real direct child.
    sleeper = directory / 'sleeping-producer'
    sleeper.write_text('#!/usr/bin/env python3\nimport time\ntime.sleep(30)\n')
    sleeper.chmod(0o700)
    before_timeout = destination.read_bytes()
    try:
        with patch.object(publisher, 'EXPORT_TIMEOUT_SECONDS', 0.2):
            publisher.publish(str(sleeper), 'db', tmp)
        raise AssertionError('sleeping exporter accepted')
    except publisher.subprocess.TimeoutExpired:
        pass
    assert destination.read_bytes() == before_timeout
    assert not any(p.name.startswith('.roster.') and p.name != '.roster.lock' for p in directory.iterdir())
    sleeper.unlink()
    # An untrusted or broken exporter cannot fill the destination filesystem.
    producer = directory / 'large-producer'
    producer.write_text('#!/bin/sh\nexec python3 -c "import sys; sys.stdout.write(chr(120) * (5 * 1024 * 1024))"\n')
    producer.chmod(0o700)
    before = destination.read_bytes()
    try:
        publisher.publish(str(producer), 'db', tmp)
        raise AssertionError('oversized exporter accepted')
    except ValueError:
        pass
    assert destination.read_bytes() == before
    producer.unlink()
    (directory / '.roster.lock').unlink()
    (directory / '.roster.lock').symlink_to(destination)
    with patch.object(publisher.subprocess, 'run', successful):
        try:
            publisher.publish('binary', 'db', tmp)
            raise AssertionError('symlink lock accepted')
        except OSError:
            pass
print('draft publisher smoke checks passed')

# Exercise the publisher's proposed structural rules against shared vectors.
import base64
import subprocess
root = Path(__file__).resolve().parents[1]
result = subprocess.run(['python3', str(root / 'contracts/roster-v1/vectors.py')], capture_output=True, check=True)
for line in result.stdout.splitlines():
    vector = json.loads(line)
    raw = (base64.b64decode(vector['document_base64']) if 'document_base64' in vector
           else vector['document'].encode('utf-8'))
    try:
        if len(raw) > publisher.MAX_BYTES:
            raise ValueError('snapshot too large')
        publisher.check_depth(raw)
        doc = json.loads(raw.decode('utf-8'), object_pairs_hook=publisher.unique_object,
                         parse_constant=lambda _: (_ for _ in ()).throw(ValueError('invalid JSON constant')))
        publisher.validate(doc)
        valid = True
    except (ValueError, UnicodeError):
        valid = False
    assert valid == vector['valid'], vector['case']
print('draft publisher vector checks passed')
