#!/usr/bin/env python3
"""Buffer-only cases: these do not start, drain, stop or reap a process."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('capture', Path(__file__).resolve().parent.parent / 'scripts/bounded_capture_candidate.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class CaptureTest(unittest.TestCase):
    def test_exact_cap_and_chunks(self):
        c = module.Capture(4)
        for part in (b'a', b'bc', b'd', b''):
            c.append(part)
        self.assertEqual(c.value(), b'abcd')

    def test_overflow_is_sticky_and_never_returns_prefix(self):
        for parts in ((b'12345',), (b'12', b'345')):
            c = module.Capture(4)
            with self.subTest(parts=parts), self.assertRaises(module.OutputLimitExceeded):
                for part in parts:
                    c.append(part)
            with self.assertRaises(module.OutputLimitExceeded):
                c.value()
            with self.assertRaises(module.OutputLimitExceeded):
                c.append(b'')

    def test_zero_and_invalid_input(self):
        c = module.Capture(0)
        self.assertEqual(c.value(), b'')
        with self.assertRaises(module.OutputLimitExceeded):
            c.append(b'a')
        for limit in (-1, True, 1.0):
            with self.assertRaises(ValueError):
                module.Capture(limit)
        with self.assertRaises(TypeError):
            module.Capture(1).append('x')

if __name__ == '__main__':
    unittest.main()
