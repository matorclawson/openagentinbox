#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
check=$PWD/scripts/check-release-tag.sh
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git init -q "$work/repo"
git -C "$work/repo" -c user.name=fixture -c user.email=fixture@example.invalid commit -q --allow-empty -m one
first=$(git -C "$work/repo" rev-parse HEAD)
git -C "$work/repo" tag v1.2.3 "$first"
bash "$check" "$work/repo" 1.2.3 "$first" >/dev/null
git -C "$work/repo" -c user.name=fixture -c user.email=fixture@example.invalid commit -q --allow-empty -m two
second=$(git -C "$work/repo" rev-parse HEAD)
if bash "$check" "$work/repo" 1.2.3 "$second" >/dev/null 2>&1; then exit 1; fi
if bash "$check" "$work/repo" 1.2.4 "$second" >/dev/null 2>&1; then exit 1; fi
if bash "$check" "$work/repo" '1.2.3 invalid' "$first" >/dev/null 2>&1; then exit 1; fi
git -C "$work/repo" -c user.name=fixture -c user.email=fixture@example.invalid tag -a v1.2.4 -m fixture "$second"
bash "$check" "$work/repo" 1.2.4 "$second" >/dev/null
echo 'release-tag: ok'
