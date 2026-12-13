#!/usr/bin/env python3
"""Read-only Linux gate-context observations; not a containment test."""
import json
import os
from pathlib import Path

cgroup = Path('/sys/fs/cgroup')
proc = Path('/proc/self/cgroup').read_text().splitlines()
mounts = Path('/proc/self/mountinfo').read_text().splitlines()
unified = [line.split(':', 2)[2] for line in proc if line.startswith('0::')]
if len(unified) != 1 or not unified[0].startswith('/') or '..' in Path(unified[0]).parts:
    raise SystemExit('unified cgroup path unavailable or unsafe')
current = cgroup / unified[0].lstrip('/')
def info(path):
    return {'exists': path.exists(), 'writable': os.access(path, os.W_OK)}
print(json.dumps({'proc_cgroup': proc,
                  'cgroup2_mounts': [line for line in mounts if ' - cgroup2 ' in line],
                  'current_cgroup': str(current),
                  'current_dir': info(current),
                  'cgroup_procs': info(current / 'cgroup.procs'),
                  'cgroup_kill': info(current / 'cgroup.kill'),
                  'cgroup_events': info(current / 'cgroup.events'),
                  'note': 'read-only gate-context observations only; no delegation or production guarantee'}, indent=2))
