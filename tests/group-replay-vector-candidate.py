#!/usr/bin/env python3
"""Independent check of the proposed v1 group replay byte vectors.

This is a fixed-vector check, not an input parser or production encoder.
"""
import hashlib


def string(value):
    encoded = value.encode("utf-8")
    return b"\x03" + len(encoded).to_bytes(4, "big") + encoded


def string_list(values):
    return b"\x04" + len(values).to_bytes(4, "big") + b"".join(map(string, values))


def candidate(except_field):
    return (b"OAI-GROUP-REPLAY\x00\x01" + string_list(["a"]) + except_field
            + b"\x02" + (1).to_bytes(8, "big") + string("S") + string("B")
            + string("fyi"))


def main():
    vectors = (
        (b"\x00", "a91f24b7d5428d70ceb2831f11951b594b75ef5d3ed78abaafdd1027dd225000"),
        (b"\x01", "1fd40925a7d245a538b9a1df9e60e36efb24bb3bfdb8fad92876edd6518277d2"),
        (string_list([]), "04c5496f12cf871d7da13e1ebdf2846a9e7cbaabaf7fdb0b494dc2bf0076a840"),
    )
    for field, expected in vectors:
        actual = hashlib.sha256(candidate(field)).hexdigest()
        if actual != expected:
            raise AssertionError((field.hex(), actual, expected))
    expected_bytes = bytes.fromhex(
        "4f41492d47524f55502d5245504c415900010400000001030000000161"
        "04000000000200000000000000010300000001530300000001420300000003667969"
    )
    if candidate(string_list([])) != expected_bytes:
        raise AssertionError("empty-list bytes differ")
    # Literal expected bytes check UTF-8 byte lengths and preserve array order.
    components = (
        (string("\u00e9"), "0300000002c3a9"),
        (string("e\u0301"), "030000000365cc81"),
        (string("\U0001f600"), "0300000004f09f9880"),
        (string_list(["a", "b"]), "0400000002030000000161030000000162"),
        (string_list(["b", "a"]), "0400000002030000000162030000000161"),
    )
    for actual, expected_hex in components:
        if actual != bytes.fromhex(expected_hex):
            raise AssertionError((actual.hex(), expected_hex))
    print("three candidate replay vectors and five components match")


if __name__ == "__main__":
    main()
