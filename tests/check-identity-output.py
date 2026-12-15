#!/usr/bin/env python3
"""Byte-level controls for version output; no executable is launched."""
import importlib.util
import io
import pathlib
import unittest

spec = importlib.util.spec_from_file_location("identity_output", pathlib.Path(__file__).resolve().parents[1] / "scripts/check-identity-output.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class OutputTest(unittest.TestCase):
    def test_exact_bytes_only(self):
        args = ("openagentinboxd", "1.2.3", "0123456789abcdef" * 2 + "01234567", "linux/arm64")
        expected = (f"{args[0]} {args[1]} ({args[2]}, {args[3]})\n").encode()
        self.assertTrue(module.matches(io.BytesIO(expected), *args))
        for invalid in (expected[:-1], expected + b"\n", expected + b"extra", expected[:-1] + b"\0\n", expected.replace(b"1.2.3", b"1.2.4"), expected.replace(b"\n", b"\r\n")):
            with self.subTest(invalid=invalid):
                self.assertFalse(module.matches(io.BytesIO(invalid), *args))

    def test_invalid_expectations(self):
        for args in (("wrong", "1.2.3", "a" * 40, "linux/arm64"), ("openagentinboxd", "dev", "a" * 40, "linux/arm64"), ("openagentinboxd", "1.2.3", "a" * 39, "linux/arm64"), ("openagentinboxd", "1.2.3", "a" * 40, "other")):
            self.assertFalse(module.matches(io.BytesIO(b""), *args))


if __name__ == "__main__":
    unittest.main()
