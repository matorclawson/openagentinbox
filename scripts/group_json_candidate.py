"""Unintegrated group MCP test-oracle candidate; not a protocol implementation."""
import json

MAX_BYTES = 240_000
MAX_DEPTH = 64

class Invalid(ValueError):
    pass

def decode(text):
    try:
        if not isinstance(text, str) or len(text) > MAX_BYTES or len(text.encode('utf-8')) > MAX_BYTES:
            raise Invalid()
        depth = 0
        quoted = escaped = False
        for ch in text:
            if quoted:
                if escaped:
                    escaped = False
                elif ch == '\\':
                    escaped = True
                elif ch == '"':
                    quoted = False
            elif ch == '"':
                quoted = True
            elif ch in '[{':
                depth += 1
                if depth > MAX_DEPTH:
                    raise Invalid()
            elif ch in ']}':
                depth -= 1
                if depth < 0:
                    raise Invalid()
        if depth or quoted:
            raise Invalid()
        def pairs(items):
            result = {}
            for key, value in items:
                if key in result:
                    raise Invalid()
                result[key] = value
            return result
        def constant(_):
            raise Invalid()
        def integer(raw):
            if len(raw) > 20:
                raise Invalid()
            result = int(raw)
            if not -(2 ** 63) <= result <= 2 ** 63 - 1:
                raise Invalid()
            return result
        # The proposed group oracle needs integer counts only. Refuse decimal and
        # exponent forms rather than silently rounding or underflowing them.
        value = json.loads(text, object_pairs_hook=pairs, parse_constant=constant,
                           parse_int=integer, parse_float=constant)
        if not isinstance(value, dict):
            raise Invalid()
        def validate(item):
            if isinstance(item, str):
                item.encode('utf-8')
            elif isinstance(item, dict):
                for k, v in item.items():
                    validate(k)
                    validate(v)
            elif isinstance(item, list):
                for v in item:
                    validate(v)
        validate(value)
        return value
    except (ValueError, UnicodeError, RecursionError):
        raise Invalid('invalid nested JSON') from None
