#!/usr/bin/env bash
# Prove one case of the in-place upgrade's automatic rollback: a candidate that has already
# migrated the store and then fails its private check must leave the previous release
# serving from its pre-upgrade copy. tests/upgrade-rollback.sh covers the other failures.
#
# Run as root on a DISPOSABLE Linux systemd host that has no OpenAgentInbox installation,
# with synthetic data only:
#
#   sudo env INBOX_ROLLBACK_TEST_DISPOSABLE=yes bash tests/upgrade-failed-migration.sh PREVIOUS-INSTALLER CANDIDATE-INSTALLER
#
# Both arguments are packaged installers (openagentinbox-install-X.Y.Z.sh). The candidate
# must support upgrading from the previous release's version and must change the store
# schema: with equal schemas there is no migration to roll back and the test fails.
#
# The one failure is forced by a wrapper put in front of the candidate daemon in an unpacked
# copy of its installer. The installer's check with a new database passes through. In the
# check against the store, the wrapper runs the real candidate on a spare port until it
# answers, stops it and exits with an error. Then the unmodified candidate is installed.
#
# Stdout is one JSON receipt; the log goes to stderr. Destroy the host afterwards.
set -euo pipefail
shopt -s nullglob
work=
die(){
  echo "FAIL: $*" >&2
  local f
  for f in "${work:-/nonexistent}/upgrade.err" "${work:-/nonexistent}/upgrade.out"; do
    [[ ! -s $f ]] || { echo "--- last lines of $(basename "$f")" >&2; tail -n 40 "$f" >&2; }
  done
  exit 1
}
[[ $EUID == 0 ]] || die 'run as root'
[[ ${INBOX_ROLLBACK_TEST_DISPOSABLE:-} == yes ]] || die 'set INBOX_ROLLBACK_TEST_DISPOSABLE=yes to confirm this host is disposable'
[[ $# == 2 && -f $1 && -f $2 ]] || die 'usage: upgrade-failed-migration.sh PREVIOUS-INSTALLER CANDIDATE-INSTALLER'
real=/opt/oai-failed-migration-test
for p in /opt/openagentinbox /var/lib/openagentinbox /etc/systemd/system/openagentinbox.service /etc/systemd/system/ac.zeo.openagentinbox.daemon.service "$real"; do
  [[ ! -e $p ]] || die "$p exists; refusing to touch a host that was already used"
done
previous_installer=$(readlink -f "$1")
candidate_installer=$(readlink -f "$2")
domain=inbox.test
origin="https://$domain"
health=http://127.0.0.1:4310/api/health
password='rollback-test-only-password'
store=/var/lib/openagentinbox/console.sqlite
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
case $(uname -m) in aarch64|arm64) arch=arm64;; x86_64) arch=amd64;; *) die 'unsupported architecture';; esac

version_of(){ curl -fsS --max-time 3 "$health" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
wait_version(){
  local i
  for ((i=0;i<120;i++)); do
    [[ $(version_of 2>/dev/null || true) == "$1" ]] && return 0
    sleep 0.5
  done
  return 1
}
status(){ curl -sS --max-time 5 -o /dev/null -w '%{http_code}' -X POST -H "Origin: $origin" -H 'content-type: application/json' --data "$2" "http://127.0.0.1:4310$1"; }
login_ok(){ [[ $(status /api/login "{\"username\":\"owner\",\"password\":\"$password\"}") == 200 ]]; }
count_matches(){ local -a m=($1); echo "${#m[@]}"; }
# Order-independent digest of the store's schema: every sqlite_master entry with its SQL and
# the user_version. The service user reads the store; root must not open it. A store that
# cannot be read, or has no schema, makes this fail.
schema_digest(){
  runuser -u openagentinbox -- python3 -I -c 'import sqlite3,hashlib,sys
c=sqlite3.connect("file:"+sys.argv[1]+"?mode=ro",uri=True)
rows=sorted(repr(tuple(r)) for r in c.execute("select type,name,tbl_name,sql from sqlite_master"))
if not rows: sys.exit("store has no schema")
rows.append("user_version="+str(c.execute("pragma user_version").fetchone()[0]))
print(hashlib.sha256("\n".join(rows).encode()).hexdigest())' "$1"
}

echo '1. install the previous release and create the owner' >&2
bash "$previous_installer" --vps "$domain" --existing-proxy >&2
old=$(version_of); [[ -n $old ]] || die 'previous release reports no version'
before_target=$(readlink -e /opt/openagentinbox/active)
code=$(cat /var/lib/openagentinbox/setup-code)
[[ $(status /api/setup "{\"username\":\"owner\",\"password\":\"$password\",\"code\":\"$code\"}") == 200 ]] || die 'owner setup failed'
code=''
login_ok || die 'owner login failed before the upgrade'
digest_before=$(schema_digest "$store") || die 'cannot read the store schema'

echo '2. prepare a candidate that migrates the store and then fails' >&2
mkdir "$work/forced"
# The same extraction the packaged installer's header performs.
sed -n "/^base64 -d <<'INBOX_PAYLOAD'/,/^INBOX_PAYLOAD\$/p" "$candidate_installer" | sed '1d;$d' | base64 -d | tar -xz -C "$work/forced"
daemon="$work/forced/dist/linux-$arch/openagentinboxd"
[[ -x $daemon ]] || die "candidate has no linux-$arch daemon"
new=$(sed -n 's/^version=//p' "$work/forced/web/deploy/upgrade-native.sh")
[[ -n $new && $new != "$old" ]] || die 'candidate does not name a newer version'
# The service account runs this copy of the real daemon.
install -d -m 0755 "$real"
install -m 0755 "$daemon" "$real/openagentinboxd"
cat > "$daemon" <<WRAPPER
#!/bin/bash
export INBOX_UI="\$(dirname "\$(readlink -f "\$0")")/ui"
real=$real/openagentinboxd
port=\${INBOX_PORT:-4310}
# Only the private check against the store fails; everything else is the real candidate.
if [[ \${INBOX_DATA:-} != /var/lib/openagentinbox || \${1:-} != serve || \$port == 4310 ]]; then exec \$real "\$@"; fi
other=\$((port + 1))
# Run it where the installer's readiness probe never looks.
INBOX_PORT=\$other INBOX_DEPLOY_INSTANCE=none \$real "\$@" &
child=\$!
ready=0
for ((i=0;i<240;i++)); do
  if curl -fsS --max-time 1 "http://127.0.0.1:\$other/api/health" 2>/dev/null | grep -Fq '"version"'; then ready=1; break; fi
  kill -0 "\$child" 2>/dev/null || break
  sleep 0.5
done
kill -9 "\$child" 2>/dev/null; wait "\$child" 2>/dev/null
if (( ready )); then echo 'forced failure: migrated the store, then failed' >&2; else echo 'forced failure: the candidate never became ready' >&2; fi
exit 1
WRAPPER
chmod 0755 "$daemon"

echo '3. upgrade with it: the installer must restore the previous release and its data' >&2
rc=0
bash "$work/forced/install-openagentinbox.sh" --upgrade >"$work/upgrade.out" 2>"$work/upgrade.err" || rc=$?
cat "$work/upgrade.err" >&2
[[ $rc != 0 ]] || die 'the forced-failure upgrade reported success'
grep -Fq 'forced failure: migrated the store, then failed' "$work/upgrade.err" || die 'the candidate did not become ready on the store, so no migration was proven'
grep -Fq 'Restored the previous running release and its data' "$work/upgrade.err" || die 'the installer did not report the restored release and data'
systemctl is-active --quiet openagentinbox.service || die 'service is not active after rollback'
[[ $(version_of) == "$old" ]] || die "service does not answer on $old"
[[ $(readlink -e /opt/openagentinbox/active) == "$before_target" ]] || die 'active release is not the previous one'
login_ok || die 'owner login failed after rollback'
[[ $(status /api/setup '{"username":"x","password":"another-long-password","code":"x"}') != 200 ]] || die 'a fresh setup was accepted: data was lost'
digest_after=$(schema_digest "$store") || die 'cannot read the restored store schema'
[[ $digest_after == "$digest_before" ]] || die 'the restored store does not have the previous schema'
[[ $(count_matches '/var/lib/openagentinbox/failed-upgrade-*') == 1 ]] || die 'the failed store was not kept'
[[ $(count_matches '/var/lib/openagentinbox/upgrade-snapshots/pre-*.sqlite') == 1 ]] || die 'the pre-upgrade copy was not kept'
failed=(/var/lib/openagentinbox/failed-upgrade-*/attempt.0/console.sqlite)
[[ ${#failed[@]} == 1 ]] || die 'the kept failed store has no database'
digest_failed=$(schema_digest "${failed[0]}") || die 'cannot read the schema of the failed store'
[[ $digest_failed != "$digest_before" ]] || die 'the failed store has the previous schema: these two releases do not exercise a migration'

echo '4. upgrade with the unmodified candidate' >&2
bash "$candidate_installer" --upgrade >&2
wait_version "$new" || die "unmodified candidate is not serving $new"
login_ok || die 'owner login failed after the real upgrade'
digest_new=$(schema_digest "$store") || die 'cannot read the upgraded store schema'
[[ $digest_new != "$digest_before" ]] || die 'the upgraded store has the previous schema'

printf '{"schema":"openagentinbox.upgrade-failed-migration/v1","status":"pass","previous_version":"%s","candidate_version":"%s","previous_installer_sha256":"%s","candidate_installer_sha256":"%s","arch":"%s"}\n' \
  "$old" "$new" "$(sha256sum <"$previous_installer" | cut -d' ' -f1)" "$(sha256sum <"$candidate_installer" | cut -d' ' -f1)" "$arch"
