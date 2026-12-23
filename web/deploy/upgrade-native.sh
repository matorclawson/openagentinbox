#!/usr/bin/env bash
# In-place release change for a running systemd installation.
set -euo pipefail
[[ $EUID == 0 ]] || { echo 'Run sudo bash INSTALLER --upgrade on the VPS.' >&2; exit 2; }
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
umask 022
base=/opt/openagentinbox
service=openagentinbox.service
root=$(cd "$(dirname "$0")/../.." && pwd)
version=0.14.0
health=http://127.0.0.1:4310/api/health
staged_before=
if (( $# )); then
  if [[ $# == 3 && $1 == --staged-version && $2 == "$version" &&
        $3 =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ && $3 != "$version" ]]; then
    staged_before=$3
  else
    echo 'The verified upgrade target does not match this installer.' >&2
    exit 2
  fi
fi
if [[ -n $staged_before ]]; then
  [[ /proc/$$/fd/3 -ef $base/install.lock ]] || {
    echo 'The verified upgrade did not inherit the native installer lock.' >&2
    exit 1
  }
  exec 9<&3 3<&-
else
  exec 9>"$base/install.lock"
fi
flock -n 9 || { echo 'Another installer is running.' >&2; exit 1; }
previous=$(readlink -e "$base/active")
[[ $previous == "$base/releases/"* && -x $previous/openagentinboxd ]] || exit 1
systemctl is-active --quiet "$service"
old=$(curl -fsS --max-time 3 "$health")
if [[ -n $staged_before ]]; then
  # The helper identifies the installed version under the native installer lock.
  [[ $old == *"\"version\":\"$staged_before\""* ]] || {
    echo 'The active release changed while the upgrade was being prepared.' >&2
    exit 1
  }
  before=$staged_before
elif [[ $old == *"\"version\":\"$version\""* ]]; then
  echo "$version is already serving."
  exit 0
else
  case "$old" in
    *'"version":"0.13.4"'*) before=0.13.4;;
    *'"version":"0.13.3"'*) before=0.13.3;;
    *'"version":"0.13.2"'*) before=0.13.2;;
    *'"version":"0.13.1"'*) before=0.13.1;;
    *'"version":"0.13.0"'*) before=0.13.0;;
    *'"version":"0.12.14"'*) before=0.12.14;;
    *'"version":"0.12.13"'*) before=0.12.13;;
    *'"version":"0.12.12"'*) before=0.12.12;;
    *'"version":"0.12.11"'*) before=0.12.11;;
    *'"version":"0.11.0"'*) before=0.11.0;;
    *'"version":"0.12.0"'*) before=0.12.0;;
    *'"version":"0.12.1"'*) before=0.12.1;;
    *'"version":"0.12.2"'*) before=0.12.2;;
    *'"version":"0.12.3"'*) before=0.12.3;;
    *'"version":"0.12.4"'*) before=0.12.4;;
    *'"version":"0.12.5"'*) before=0.12.5;;
    *'"version":"0.12.6"'*) before=0.12.6;;
    *'"version":"0.12.7"'*) before=0.12.7;;
    *'"version":"0.12.8"'*) before=0.12.8;;
    *'"version":"0.12.9"'*) before=0.12.9;;
    *'"version":"0.12.10"'*) before=0.12.10;;
    *'"version":"0.10.4"'*) before=0.10.4;;
    *'"version":"0.10.3"'*) before=0.10.3;;
    *'"version":"0.10.2"'*) before=0.10.2;;
    *'"version":"0.10.1"'*) before=0.10.1;;
    *'"version":"0.10.0"'*) before=0.10.0;;
    *'"version":"0.9.2"'*) before=0.9.2;;
    *'"version":"0.9.1"'*) before=0.9.1;;
    *'"version":"0.9.0"'*) before=0.9.0;;
    *'"version":"0.8.0"'*) before=0.8.0;;
    *'"version":"0.7.0"'*) before=0.7.0;;
    *'"version":"0.6.0"'*) before=0.6.0;;
    *'"version":"0.5.0"'*) before=0.5.0;;
    *) echo 'This upgrade supports a running 0.5.0, 0.6.0, 0.7.0, 0.8.0, 0.9.0, 0.9.1, 0.9.2, 0.10.0, 0.10.1, 0.10.2, 0.10.3, 0.10.4, 0.11.0, 0.12.0, 0.12.1, 0.12.2, 0.12.3, 0.12.4, 0.12.5, 0.12.6, 0.12.7, 0.12.8, 0.12.9, 0.12.10, 0.12.11, 0.12.12, 0.12.13, 0.12.14, 0.13.0, 0.13.1, 0.13.2, 0.13.3 or 0.13.4 installation.' >&2; exit 1;;
  esac
fi
release=$(mktemp -d "$base/releases/build.XXXXXXXX")
bash "$root/scripts/build-console-release.sh" "$release"
chmod -R a+rX "$release"
# Start under the service account with a fresh private database on loopback.
probe=$(mktemp -d)
chown openagentinbox:openagentinbox "$probe"
# The candidate's output goes to a root-owned directory, through a descriptor root opens before
# the service account's process starts. Nothing the candidate does inside its own data directory
# (a link, a FIFO) can change what root later reads.
plog=$(mktemp -d)
port=$((20000 + RANDOM % 20000))
instance=$(cat /proc/sys/kernel/random/uuid)
pid=''
cleanup(){
  if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" || true; fi
  rm -rf -- "$probe" "$plog"
}
trap cleanup EXIT
runuser -u openagentinbox -- env -i PATH=/usr/bin:/bin HOME="$probe" INBOX_DATA="$probe" INBOX_PORT="$port" INBOX_DEPLOY_INSTANCE="$instance" "$release/openagentinboxd" serve >"$plog/log" 2>&1 9>&- &
pid=$!
# wait_health URL NEEDLE [UNIT]: poll until the page contains NEEDLE. With a UNIT, give up
# early when that unit is no longer active instead of waiting out the full two minutes.
wait_health(){
  local target=$1 needle=$2 unit=${3:-} i
  for ((i=0;i<480;i++)); do
    if curl -fsS --max-time 1 "$target" 2>/dev/null | grep -Fq "$needle"; then return 0; fi
    if [[ -n $unit && $i -ge 8 ]] && ! systemctl is-active --quiet "$unit"; then return 1; fi
    sleep 0.25
  done
  return 1
}
wait_health "http://127.0.0.1:$port/api/health" "$instance" &&
curl -fsS --max-time 3 "http://127.0.0.1:$port/api/health" | grep -Fq "\"version\":\"$version\"" &&
curl -fsS --max-time 3 -o /dev/null "http://127.0.0.1:$port/inboxes/operator" || {
  echo 'Candidate preflight failed. Current server is still serving.' >&2
  # The log is root's own regular file. Show a bounded printable excerpt. The daemon logs the
  # path of its setup code, never the code.
  { echo '  candidate output:'; tail -c 4096 "$plog/log" 2>/dev/null | tr -cd '[:print:]\n' | tail -n 20 | sed 's/^/  | /'; } >&2 || true
  exit 1
}
cleanup
pid=''
trap - EXIT
activate(){ ln -s "$1" "$base/active.next.$$"; mv -Tf "$base/active.next.$$" "$base/active"; }
data=/var/lib/openagentinbox
db=$data/console.sqlite
snaps=$data/upgrade-snapshots
check=openagentinbox-upgrade-check
# BEGIN confirm_stopped
# confirm_stopped UNIT: stop it and prove it is gone. Every query must succeed and show the
# unit inactive or failed, no main process, and no process in its control group, read from
# the group's member list. A query that fails counts as not confirmed.
cgroup_members(){
  local f=/sys/fs/cgroup$1/cgroup.procs
  [[ -n $1 && -e $f ]] || return 0
  cat "$f" 2>/dev/null || [[ ! -e $f ]]
}
confirm_stopped(){
  local unit=$1 i state pid cg members
  systemctl stop "$unit" 2>/dev/null || true
  for ((i=0;i<120;i++)); do
    if state=$(systemctl show -p ActiveState --value "$unit" 2>/dev/null) &&
       pid=$(systemctl show -p MainPID --value "$unit" 2>/dev/null) &&
       cg=$(systemctl show -p ControlGroup --value "$unit" 2>/dev/null) &&
       [[ $state == inactive || $state == failed ]] && [[ $pid == 0 ]] &&
       members=$(cgroup_members "$cg") && [[ -z $members ]]; then
      return 0
    fi
    sleep 0.5
  done
  return 1
}
# END confirm_stopped
show_logs(){
  journalctl -u "$check" -u "$service" --no-pager -n 30 -o cat 2>/dev/null | sed 's/^/  | /' >&2 || true
}
runuser -u openagentinbox -- test -f "$db" || { echo "No store at $db. Current server is still serving." >&2; exit 1; }
main_bytes=$(runuser -u openagentinbox -- stat -c %s "$db")
wal_bytes=$(runuser -u openagentinbox -- stat -c %s "$db-wal" 2>/dev/null || echo 0)
used=$(( main_bytes + wal_bytes ))
avail=$(df --output=avail -B1 "$data" | tail -n 1)
(( avail > 2 * used )) || { echo 'Not enough free disk space for a pre-upgrade copy. Current server is still serving.' >&2; exit 1; }
runuser -u openagentinbox -- install -d -m 0700 "$snaps"
stamp=$(date -u +%Y%m%dT%H%M%SZ)
snap="$snaps/pre-$before-to-$version-$stamp.sqlite"
failed="$data/failed-upgrade-$stamp"
# From here the store may change, so the previous service stops first and must be
# confirmed gone. No message accepted before the stop is missing from the copy, and none
# can arrive between the copy and the switch.
if ! confirm_stopped "$service"; then
  systemctl start "$service" || true
  echo 'Could not confirm the previous service stopped. Nothing was changed.' >&2
  exit 1
fi
if ! manifest=$(runuser -u openagentinbox -- "$release/openagentinboxd" snapshot "$db" "$snap"); then
  systemctl start "$service" || true
  echo 'Could not take the pre-upgrade copy. The store is unchanged; restarted the previous release.' >&2
  exit 1
fi
snap_sha=$(printf '%s' "$manifest" | sed -n 's/.*"sha256":"\([0-9a-f]\{64\}\)".*/\1/p')
if [[ -z $snap_sha ]]; then
  systemctl start "$service" || true
  echo 'The pre-upgrade copy reported no checksum. The store is unchanged; restarted the previous release.' >&2
  exit 1
fi
# BEGIN restore_store
# archive_failed_store DB DIR: keep the active store and its sidecars together in one
# attempt directory under DIR, so no archive ever holds the main file of one state with the
# sidecars of another. A directory is never reused for a different store: if one already
# holds this very file (an interrupted earlier run), the remaining sidecars join it.
archive_failed_store(){
  local db=$1 dir=$2 n=0 target='' a f
  install -d -m 0700 "$dir"
  for a in "$dir"/attempt.*; do
    [[ -e $a/console.sqlite && $db -ef $a/console.sqlite ]] && target=$a
  done
  if [[ -z $target ]]; then
    while [[ -e $dir/attempt.$n ]]; do n=$((n+1)); done
    target=$dir/attempt.$n
    install -d -m 0700 "$target"
    ln "$db" "$target/console.sqlite"
  fi
  for f in "$db-wal" "$db-shm"; do [[ ! -e $f ]] || mv -n "$f" "$target/$(basename "$f")"; done
}
# archive_stray_sidecars DB DIR: sidecars left beside a store that is not the failed one.
archive_stray_sidecars(){
  local db=$1 dir=$2 n=0 target f
  [[ -e $db-wal || -e $db-shm ]] || return 0
  install -d -m 0700 "$dir"
  while [[ -e $dir/attempt.$n ]]; do n=$((n+1)); done
  target=$dir/attempt.$n
  install -d -m 0700 "$target"
  for f in "$db-wal" "$db-shm"; do [[ ! -e $f ]] || mv -n "$f" "$target/$(basename "$f")"; done
}
# restore_store DB FAILED-DIR SNAPSHOT SNAPSHOT-SHA256 STAGING: console.sqlite is never absent.
# The active store is hard-linked into the archive with its sidecars, then the copy replaces
# it by atomic rename. If the active file already is the copy, an earlier run finished the
# replacement; any sidecar left beside it is archived, never replayed against the copy.
# Run it again after any interruption.
restore_store(){
  local db=$1 dir=$2 snap=$3 sha=$4 staging=$5
  if [[ $(sha256sum < "$db" | cut -d' ' -f1) == "$sha" ]]; then
    archive_stray_sidecars "$db" "$dir"
    return 0
  fi
  archive_failed_store "$db" "$dir"
  install -m 0600 "$snap" "$staging"
  mv -T "$staging" "$db"
}
# END restore_store
store_digest(){
  runuser -u openagentinbox -- sha256sum -- "$1" | cut -d' ' -f1
}
# The service reads this record from outside its data directory.
record_upgrade(){
  local rolled_back=$1 state=$base/state temporary at
  [[ ! -L $state ]] && install -d -o root -g root -m 0755 "$state" || return 1
  at=$(date +%s) || return 1
  temporary=$(mktemp "$state/.upgrade.XXXXXXXX") || return 1
  if printf '{"from":"%s","to":"%s","at":%s,"rolledBack":%s}\n' "$before" "$version" "$at" "$rolled_back" >"$temporary" &&
     chmod 0644 "$temporary" && sync -d "$temporary" && mv -Tf "$temporary" "$state/upgrade.json"; then
    sync -f "$state"
  else
    rm -f -- "$temporary"
    return 1
  fi
}
note_upgrade(){
  record_upgrade "$1" || echo 'Warning: could not record the upgrade outcome.' >&2
}
# Undo a failed upgrade: confirm nothing else holds the store, keep the failed store for
# reconciliation, restore the copy by atomic rename, and start the previous release.
# If this process dies partway, the copy is intact; stop both units and copy it over
# console.sqlite after saving the active file under a new name.
rollback(){
  show_logs
  if ! confirm_stopped "$check" || ! confirm_stopped "$service"; then
    echo "Could not confirm the upgrade processes stopped, so the store was not touched. The pre-upgrade copy is $snap. Stop openagentinbox.service and $check.service, then restore it by hand." >&2
    exit 1
  fi
  # The copy must still match the checksum taken when it was written.
  if [[ $(store_digest "$snap") != "$snap_sha" ]]; then
    echo "The pre-upgrade copy $snap no longer matches its checksum, so the store was not touched. Do not restore it." >&2
    exit 1
  fi
  trap '' INT TERM HUP
  runuser -u openagentinbox -- /bin/bash -euc "$(declare -f archive_failed_store archive_stray_sidecars restore_store)
restore_store \"\$@\"" restore "$db" "$failed" "$snap" "$snap_sha" "$data/.restore.$stamp"
  trap - INT TERM HUP
  if [[ $(store_digest "$db") != "$snap_sha" ]]; then
    echo "The restored store does not match the pre-upgrade copy $snap. The previous release was not started. The failed store is in $failed." >&2
    exit 1
  fi
  activate "$previous"
  if systemctl start "$service" && wait_health "$health" "\"version\":\"$before\"" "$service"; then
    note_upgrade true
    echo "Upgrade failed. Restored the previous running release and its data from $snap. The failed store is kept in $failed; it holds anything the candidate wrote after the copy." >&2
  else
    echo "Rollback readiness failed. The pre-upgrade copy is $snap and the failed store is in $failed. Inspect journalctl -u openagentinbox." >&2
  fi
  exit 1
}
# Start the candidate against the real store on a private loopback port, in a transient
# unit with the service's account, environment files and sandbox. Nothing reaches it
# through the public listener or the reverse proxy until it has migrated the store and
# answered. A candidate that fails here is rolled back before it could accept public writes.
cport=4310
while [[ $cport == 4310 ]] || (exec 3<>"/dev/tcp/127.0.0.1/$cport") 2>/dev/null; do cport=$((20000 + RANDOM % 20000)); done
cinstance=$(cat /proc/sys/kernel/random/uuid)
# The service's environment files override Environment= properties, so the port and the
# other settings that matter are applied by env(1) on the command line, where they win.
# Mail transport, the escalation mailbox and any non-loopback bind are removed: an
# unproven candidate must not receive mail, send mail or listen beyond loopback.
envbin=$(command -v env)
systemd-run --quiet --unit="$check" --collect --property=User=openagentinbox --property=Group=openagentinbox \
  --property=WorkingDirectory="$release" --property=UMask=0077 --property=NoNewPrivileges=yes --property=PrivateTmp=yes \
  --property=ProtectHome=yes --property=ProtectSystem=strict --property=ReadWritePaths="$data" \
  --property=Environment=INBOX_DATA="$data" --property=EnvironmentFile=/etc/openagentinbox/origin.env \
  --property=EnvironmentFile=-/etc/openagentinbox/settings.env \
  "$envbin" -u INBOX_EMAIL_DOMAIN -u INBOX_EMAIL_SOCKET -u INBOX_EMAIL_RELAY -u INBOX_EMAIL_SENDERS -u INBOX_ESCALATION_MAILBOX \
  INBOX_DATA="$data" INBOX_LISTEN=127.0.0.1 INBOX_PORT="$cport" INBOX_DEPLOY_INSTANCE="$cinstance" \
  "$release/openagentinboxd" serve || rollback
wait_health "http://127.0.0.1:$cport/api/health" "$cinstance" "$check" &&
curl -fsS --max-time 3 "http://127.0.0.1:$cport/api/health" | grep -Fq "\"version\":\"$version\"" || rollback
confirm_stopped "$check" || rollback
activate "$release"
# Once the installer has attempted to start the service on the public port, the candidate may have accepted
# writes that a restored copy would lose, and no check of the store can rule that out. So a
# failure from here on is never rolled back automatically: the service is stopped, the store
# and the pre-upgrade copy are kept, and the manual restore steps are printed. Automatic
# restore applies only to failures before this point, in the private check.
wait_public(){ wait_health "$health" "\"version\":\"$version\"" "$service"; }
public_failure(){
  local state='The service is stopped'
  show_logs
  confirm_stopped "$service" || state='The service could NOT be confirmed stopped; stop it first'
  cat >&2 <<MSG
Upgrade failed after the installer attempted to start the service on the public port, so writes may have been accepted. Nothing was restored. $state; release $release is active and its store at $db is kept.
The pre-upgrade copy is $snap
Its sha256 is $snap_sha
To fix forward, correct the cause and run: systemctl start $service
To go back to $before and lose anything written since the copy, run as root:
  (
    set -eu
    systemctl stop $service
    runuser -u openagentinbox -- /bin/bash -euc '
      echo "$snap_sha  $snap" | sha256sum -c -
      dest=$data/failed-by-hand-\$(date -u +%Y%m%dT%H%M%SZ)-\$\$
      mkdir "\$dest"
      for f in $db $db-wal $db-shm; do [ ! -e "\$f" ] || mv "\$f" "\$dest"/; done
      install -m 0600 $snap $db
    '
    ln -sfn $previous $base/active
    systemctl start $service
  )
This is one block: paste it whole. It stops at the first failure, before anything after it runs, and leaves your shell open.
The checksum must print OK before anything moves; mkdir refuses a destination that exists, so a repeated run never overwrites an earlier archive.
Run these as root.
MSG
  exit 1
}
if systemctl start "$service" && wait_public; then
  note_upgrade false
  echo "Serving $version. Previous release retained at $previous. Pre-upgrade copy: $snap"
  # Keep the newest three copies. Failed stores are never removed here.
  runuser -u openagentinbox -- /bin/bash -c '
    mapfile -t stale < <(ls -1t "$1"/pre-*.sqlite 2>/dev/null | tail -n +4)
    (( ${#stale[@]} == 0 )) || rm -f -- "${stale[@]}"
  ' prune "$snaps" || echo 'Warning: could not prune older upgrade copies.' >&2
else
  public_failure
fi
