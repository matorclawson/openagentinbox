#!/usr/bin/env python3
"""Emit proposed v1 parser vectors as JSON Lines, with raw JSON in `document`."""
import json


def emit(name, document, valid, now='2026-12-13T20:00:00.000Z', freshness='fresh'):
    print(json.dumps({'case': name, 'document': document, 'valid': valid,
                      'now': now, 'freshness': freshness if valid else None}, separators=(',', ':')))


def doc(entries, generated='2026-12-13T20:00:00.000Z', **extra):
    return json.dumps({'schema': 'openagentinbox.roster/v1', 'generated_at': generated,
                       'entries': entries, **extra}, separators=(',', ':'))


def entry(name, archived=False, enabled=True, sent=None, received=None, **extra):
    return {'name': name, 'archived': archived, 'credential_enabled': enabled,
            'last_sent_at': sent, 'last_received_at': received, **extra}

emit('empty', doc([]), True)
emit('flags-and-additive', doc([entry('a', False, False, future_field=1), entry('b', True, True)], extension=True), True)
emit('rename-current-only', doc([entry('new-name', sent='2026-12-13T19:00:00.000Z')]), True)
emit('duplicate-name', doc([entry('same'), entry('same')]), False)
emit('duplicate-key', '{"schema":"openagentinbox.roster/v1","schema":"openagentinbox.roster/v1","generated_at":"2026-12-13T20:00:00.000Z","entries":[]}', False)
emit('unknown-schema', doc([]).replace('roster/v1', 'roster/v2'), False)
emit('missing-field', doc([{'name': 'a'}]), False)
emit('bad-name', doc([entry('Bad Name')]), False)
emit('bad-timestamp', doc([entry('a', sent='2026-02-30T00:00:00.000Z')]), False)
emit('clock-regression', doc([entry('a', received='2026-12-13T20:01:00.000Z')]), True)
# A plausible retained imported value: the wire format carries no provenance.
emit('imported-received-time-unproven', doc([entry('a', received='2026-12-13T19:00:00.000Z')]), True)
emit('stale', doc([], generated='2026-12-13T19:44:59.000Z'), True, freshness='stale')
emit('future-skew', doc([], generated='2026-12-13T20:02:01.000Z'), True, freshness='unavailable')
emit('entry-limit', doc([entry(f'a{i:05d}') for i in range(10001)]), False)
emit('byte-limit', doc([], padding='x' * (4 * 1024 * 1024)), False)
emit("all-status-combinations", doc([entry("a", False, False), entry("b", False, True), entry("c", True, False), entry("d", True, True)]), True)
emit("stale-boundary", doc([], generated="2026-12-13T19:45:00.000Z"), True, freshness="fresh")
emit("future-boundary", doc([], generated="2026-12-13T20:02:00.000Z"), True)
emit("maximum-name", doc([entry("a" * 64)]), True)
emit("name-too-long", doc([entry("a" * 65)]), False)
emit("unsorted-names", doc([entry("z"), entry("a")]), False)
emit('duplicate-entry-key', '{"schema":"openagentinbox.roster/v1","generated_at":"2026-12-13T20:00:00.000Z","entries":[{"name":"a","archived":false,"archived":true,"credential_enabled":true,"last_sent_at":null,"last_received_at":null}]}', False)
emit('nested-additive', doc([entry('a', extension={'nested': [1, {'x': True}]})], extension={'nested': {'x': 1}}), True)
emit('null-boolean', doc([entry('a', archived=None)]), False)
missing_boolean = entry('a'); del missing_boolean['credential_enabled']
emit('missing-boolean', doc([missing_boolean]), False)
missing_timestamp = entry('a'); del missing_timestamp['last_sent_at']
emit('missing-timestamp', doc([missing_timestamp]), False)
emit('null-timestamps', doc([entry('a', sent=None, received=None)]), True)
emit('trailing-json', doc([]) + '{}', False)
base = doc([], padding='')
exact = doc([], padding='x' * (4 * 1024 * 1024 - len(base.encode('utf-8'))))
assert len(exact.encode('utf-8')) == 4 * 1024 * 1024
emit('byte-limit-exact', exact, True)
emit('byte-limit-over-one', doc([], padding='x' * (4 * 1024 * 1024 - len(base.encode('utf-8')) + 1)), False)
# Base64 is necessary because JSON strings cannot carry invalid UTF-8 bytes.
import base64
bad_utf8 = b'{"schema":"openagentinbox.roster/v1","generated_at":"2026-12-13T20:00:00.000Z","entries":[],"x":"\xff"}'
print(json.dumps({'case': 'malformed-utf8', 'document_base64': base64.b64encode(bad_utf8).decode('ascii'), 'valid': False, 'now': '2026-12-13T20:00:00.000Z', 'freshness': None}, separators=(',', ':')))

prefix = '{"schema":"openagentinbox.roster/v1","generated_at":"2026-12-13T20:00:00.000Z","entries":[],"extension":'
emit('nesting-128', prefix + '[' * 127 + '0' + ']' * 127 + '}', True)
emit('nesting-129', prefix + '[' * 128 + '0' + ']' * 128 + '}', False)
