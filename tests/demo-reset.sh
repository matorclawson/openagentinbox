#!/usr/bin/env bash
# The demo workspace is never reset under a daemon, and a stopped seeder leaves none behind.
# Usage: tests/demo-reset.sh DAEMON   (needs the built console in web/out)
set -euo pipefail
daemon=$1
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
base=$((19000 + $$ % 2000))
pids=()
cleanup() { for p in ${pids[@]+"${pids[@]}"}; do kill "$p" 2>/dev/null || true; done; sleep 1; rm -rf "$work"; }
trap cleanup EXIT
fail() { echo "FAIL: $*" >&2; tail -5 "$work"/*.log >&2; exit 1; }
# exec, so that $! and every signal below are the seeder itself and not a wrapper shell.
seed() { DEMO_PORT=$1 exec node "$root/scripts/seed-stress-fixtures.mjs" "$daemon" "$work/demo" --demo-user >"$work/$1.log" 2>&1; }
up() { curl -sf "http://127.0.0.1:$1/api/health" >/dev/null; }
ready() { for _ in $(seq 1 180); do grep -q '^Press Ctrl+C' "$work/$1.log" 2>/dev/null && return 0; sleep 1; done; return 1; }
refused() { if (seed "$1"); then fail "the run on $1 was not refused"; fi; grep -q "$2" "$work/$1.log" || fail "the run on $1 gave another reason"; }

seed $base & first=$!; pids+=("$first"); ready $base || fail "the demo did not start"
touch "$work/demo/keep"
refused $((base + 1)) 'Another demo run is using'
test -f "$work/demo/keep" && up $base || fail "a second run on another port touched the served workspace"
kill "$first"; wait "$first" || true
up $base && fail "the daemon outlived a stopped demo"

seed $((base + 2)) & a=$!; seed $((base + 3)) & b=$!; pids+=("$a" "$b")
for _ in $(seq 1 180); do grep -qs '^Press Ctrl+C' "$work/$((base + 2)).log" "$work/$((base + 3)).log" && break; sleep 1; done
winners=0; up $((base + 2)) && winners=$((winners + 1)); up $((base + 3)) && winners=$((winners + 1))
test "$winners" = 1 || fail "$winners of two simultaneous runs are serving"
kill "$a" "$b" 2>/dev/null || true; wait "$a" "$b" 2>/dev/null || true

# Stopped while starting and while seeding: the daemon is gone when the seeder is, and the next run may start.
n=4
for after in 0.3 1 6; do
  seed $((base + n)) & p=$!; pids+=("$p"); sleep $after
  kill "$p"; wait "$p" && fail "a stopped seeding run reported success"
  up $((base + n)) && fail "a daemon outlived a seeder stopped after ${after}s"
  n=$((n + 1))
done

seed $((base + 8)) & p=$!; pids+=("$p"); ready $((base + 8)) || fail "the demo did not restart after a stop"
orphan=$(pgrep -P "$p"); pids+=("$orphan")
kill -9 "$p"; wait "$p" 2>/dev/null || true
up $((base + 8)) || fail "no orphaned daemon to test"
touch "$work/demo/keep"
refused $((base + 9)) 'already serving'
test -f "$work/demo/keep" || fail "a workspace was reset under an orphaned daemon"
kill "$orphan"; sleep 2

seed $((base + 10)) & p=$!; pids+=("$p"); ready $((base + 10)) || fail "the demo did not reset"
test ! -e "$work/demo/keep" || fail "the reset kept old files"
kill "$p"; wait "$p" || fail "a served demo did not stop cleanly"
echo "PASS: demo reset refuses a served or orphaned workspace, and stopping leaves no daemon"
