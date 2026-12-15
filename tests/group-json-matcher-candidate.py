#!/usr/bin/env python3
"""Focused decoder-to-matcher checks; no external client or endpoint."""
import importlib.util
from pathlib import Path
import unittest

root = Path(__file__).resolve().parent.parent

def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

runner = load('conformance', root / 'scripts/conformance.py')
decoder = load('group_json_candidate', root / 'scripts/group_json_candidate.py')

class GroupMatcher(unittest.TestCase):
    def matches(self, expected, raw):
        runner.match(expected, decoder.decode(raw), {}, 'nested')

    def test_exact_and_partial(self):
        self.matches({'count': 1, 'ok': True}, '{"ok":true,"count":1}')
        self.matches({'$has': {'count': 1}}, '{"count":1,"ok":true}')

    def test_bool_is_not_integer(self):
        for expected, raw in [({'count': 1}, '{"count":true}'),
                              ({'count': True}, '{"count":1}'),
                              ({'$has': {'count': 1}}, '{"count":true}')]:
            with self.subTest(expected=expected, raw=raw), self.assertRaises(runner.Failed):
                self.matches(expected, raw)

    def test_no_lossy_or_ambiguous_json(self):
        for raw in ['{"count":1.0}', '{"count":1e-9999}',
                    '{"count":1,"count":2}', '{"count":NaN}']:
            with self.subTest(raw=raw), self.assertRaises(decoder.Invalid):
                self.matches({'count': 1}, raw)

if __name__ == '__main__':
    unittest.main()
