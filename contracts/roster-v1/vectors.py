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
