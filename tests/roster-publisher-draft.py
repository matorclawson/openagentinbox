#!/usr/bin/env python3
"""Experimental publisher smoke checks; TMPDIR must be set by the gate."""
import importlib.util
import json
import os
from pathlib import Path
import tempfile
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('publisher', Path(__file__).resolve().parents[1] / 'scripts/roster-publish-draft.py')
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)

with tempfile.TemporaryDirectory(prefix='publisher-') as tmp:
    directory = Path(tmp)
    destination = directory / 'roster.json'
    destination.write_text('old')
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
