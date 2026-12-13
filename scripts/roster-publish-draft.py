#!/usr/bin/env python3
"""Experimental publisher. Requires a service-owned directory and trusted parent chain."""
import fcntl
import datetime
import json
import os
import resource
import re
import secrets
import stat
import subprocess
import sys

MAX_BYTES = 4 * 1024 * 1024
EXPORT_TIMEOUT_SECONDS = 60


def check_depth(raw):
    depth = 0
    in_string = False
    escaped = False
    for byte in raw:
        if in_string:
            if escaped:
                escaped = False
            elif byte == 0x5c:
                escaped = True
            elif byte == 0x22:
                in_string = False
        elif byte == 0x22:
            in_string = True
        elif byte in (0x7b, 0x5b):
            depth += 1
            if depth > 128:
                raise ValueError('JSON nesting limit exceeded')
        elif byte in (0x7d, 0x5d):
            depth -= 1


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('duplicate JSON key')
        result[key] = value
    return result


def timestamp(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}Z", value):
        raise ValueError('invalid timestamp')
    datetime.datetime.strptime(value, '%Y-%m-%dT%H:%M:%S.%fZ')


def validate(doc):
    if not isinstance(doc, dict) or doc.get('schema') != 'openagentinbox.roster/v1':
        raise ValueError('invalid snapshot schema')
    timestamp(doc.get('generated_at'))
    entries = doc.get('entries')
    if not isinstance(entries, list) or len(entries) > 10_000:
        raise ValueError('invalid entries')
    previous = None
    for entry in entries:
        if not isinstance(entry, dict):
            raise ValueError('invalid entry')
        name = entry.get('name')
        if not isinstance(name, str) or not re.fullmatch(r'[a-z0-9][a-z0-9._-]{0,63}', name):
            raise ValueError('invalid name')
        if previous is not None and previous >= name:
            raise ValueError('duplicate or unordered name')
        previous = name
        for field in ('archived', 'credential_enabled'):
            if type(entry.get(field)) is not bool:
                raise ValueError('missing or invalid status')
        for field in ('last_sent_at', 'last_received_at'):
            if field not in entry:
                raise ValueError('missing timestamp')
            if entry[field] is not None:
                timestamp(entry[field])


def limit_child_file_size():
    # The extra byte distinguishes an oversized document from one at the limit.
    resource.setrlimit(resource.RLIMIT_FSIZE, (MAX_BYTES + 1, MAX_BYTES + 1))


def publish(binary, database, directory):
    dfd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    lockfd = None
    name = None
    renamed = False
    try:
        st = os.fstat(dfd)
        if st.st_uid != os.geteuid() or st.st_mode & 0o022:
            raise ValueError('directory must be owned by publisher and not group/world writable')
        lockfd = os.open('.roster.lock', os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600, dir_fd=dfd)
        st = os.fstat(lockfd)
        if not stat.S_ISREG(st.st_mode) or st.st_uid != os.geteuid() or st.st_nlink != 1 or st.st_mode & 0o077:
            raise ValueError('unsafe lock file')
        fcntl.flock(lockfd, fcntl.LOCK_EX)
        # The exporter must never receive a descriptor to the inode we publish.
        # A descendant can retain stdout even after the direct child exits.
        capture_name = '.capture.' + secrets.token_hex(16)
        capture_fd = os.open(capture_name, os.O_CREAT | os.O_EXCL | os.O_RDWR | os.O_NOFOLLOW, 0o600, dir_fd=dfd)
        try:
            os.unlink(capture_name, dir_fd=dfd)
        except BaseException:
            os.close(capture_fd)
            raise
        with os.fdopen(capture_fd, 'w+b') as capture:
            result = subprocess.run([binary, 'roster-snapshot', database], stdout=capture, check=False, preexec_fn=limit_child_file_size, timeout=EXPORT_TIMEOUT_SECONDS)
            if result.returncode:
                raise ValueError('snapshot command failed')
            capture.flush()
            if os.fstat(capture.fileno()).st_size > MAX_BYTES:
                raise ValueError('snapshot too large')
            capture.seek(0)
            raw = capture.read(MAX_BYTES + 1)
            if len(raw) > MAX_BYTES:
                raise ValueError('snapshot too large')
            check_depth(raw)
            doc = json.loads(raw.decode('utf-8'), object_pairs_hook=unique_object, parse_constant=lambda _: (_ for _ in ()).throw(ValueError('invalid JSON constant')))
            validate(doc)
        name = '.roster.' + secrets.token_hex(16)
        fd = os.open(name, os.O_CREAT | os.O_EXCL | os.O_RDWR | os.O_NOFOLLOW, 0o600, dir_fd=dfd)
        with os.fdopen(fd, 'w+b') as output:
            output.write(raw)
            os.fchmod(output.fileno(), 0o640)
            os.fsync(output.fileno())
        os.rename(name, 'roster.json', src_dir_fd=dfd, dst_dir_fd=dfd)
        renamed = True
        os.fsync(dfd)
    except Exception as exc:
        if renamed:
            raise RuntimeError('published, but directory durability is uncertain') from exc
        raise
    finally:
        if name is not None and not renamed:
            try:
                os.unlink(name, dir_fd=dfd)
            except FileNotFoundError:
                pass
        if lockfd is not None:
            os.close(lockfd)
        os.close(dfd)


if __name__ == '__main__':
    if len(sys.argv) != 4:
        sys.exit('usage: roster-publish-draft.py BINARY DATABASE DIRECTORY')
    publish(*sys.argv[1:])
