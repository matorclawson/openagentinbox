#!/usr/bin/env python3
"""Compare bounded version output; the caller must bound time and contain its producer.

This parser authenticates neither the expected identity nor the producer. It is not
an executable runner and must not be used alone for privileged verification.
"""
import re
import sys


def matches(stream, app, version, commit, platform):
    if app not in ("openagentinboxd", "openagentinbox-client"):
        return False
    if len(version) > 128 or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:[+-][0-9A-Za-z.-]+)?", version):
        return False
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        return False
    if platform not in ("linux/arm64", "linux/amd64", "darwin/arm64"):
        return False
    expected = f"{app} {version} ({commit}, {platform})\n".encode("ascii")
    # Read at most one byte beyond the expected response; EOF is required.
    return stream.read(len(expected) + 1) == expected


def main():
    if len(sys.argv) != 5:
        return 2
    return 0 if matches(sys.stdin.buffer, *sys.argv[1:]) else 1


if __name__ == "__main__":
    sys.exit(main())
