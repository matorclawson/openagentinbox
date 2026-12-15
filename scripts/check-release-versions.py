#!/usr/bin/env python3
"""Refuse packaging when shipped package versions differ from VERSION."""
import json
from pathlib import Path
import sys
import tomllib

root = Path(sys.argv[1])
version = (root / "VERSION").read_text().strip()
web = json.loads((root / "web/package.json").read_text())
lock = json.loads((root / "web/package-lock.json").read_text())
python = tomllib.loads((root / "integrations/python/pyproject.toml").read_text())
values = {
    "web/package.json": web["version"],
    "web/package-lock.json": lock["version"],
    "web/package-lock.json root package": lock["packages"][""]["version"],
    "integrations/python/pyproject.toml": python["project"]["version"],
}
for name, found in values.items():
    if found != version:
        sys.exit(f"{name} version {found!r} does not match VERSION {version!r}")
print(f"release metadata matches VERSION {version}")
