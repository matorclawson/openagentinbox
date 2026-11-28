#!/usr/bin/env bash
# Rehearse going back AFTER a successful upgrade: upgrade, write mail, point `active` at the
# previous release, restart, use that mail on the previous release, then upgrade again.
# It applies when both releases have the same store schema; it does not check that.
#
# Run as root on a DISPOSABLE Linux systemd host that has no OpenAgentInbox installation.
#   sudo env INBOX_ROLLBACK_TEST_DISPOSABLE=yes bash tests/switch-back.sh PREVIOUS-INSTALLER CANDIDATE-INSTALLER
# Stdout is one JSON receipt; the log goes to stderr. No secret is printed.
#
# Rehearsal on a copy of a real store: also set INBOX_SEED_STORE=/path/to/copy.sqlite, a
# single-file snapshot written by the previous release (`openagentinboxd snapshot`).
# Isolate the host from every network before copying the store to it, so nothing in the copy
# can be delivered anywhere. The script also refuses to start while any interface other than
# loopback is up; that check is a backstop, not the isolation.
# Two throwaway agents are added to the disposable copy, never to the file given.
# The host must be destroyed afterwards: the copy and the installer's snapshots stay on it.
# This script cannot do that. Record the destruction, with its time, beside the receipt.
# The installer's own log excerpts may name seats.
#
# Checked in both modes: every owner record, agent, message and delivery present before the
# first upgrade is still there, with the same identity and content, at the end. The service
# may add rows and update delivery state, so row counts are not compared.
set -euo pipefail
die(){ echo "FAIL: $*" >&2; exit 1; }
[[ $EUID == 0 ]] || die 'run as root'
[[ ${INBOX_ROLLBACK_TEST_DISPOSABLE:-} == yes ]] || die 'set INBOX_ROLLBACK_TEST_DISPOSABLE=yes to confirm this host is disposable'
[[ $# == 2 && -f $1 && -f $2 ]] || die 'usage: switch-back.sh PREVIOUS-INSTALLER CANDIDATE-INSTALLER'
for p in /opt/openagentinbox /var/lib/openagentinbox /etc/systemd/system/openagentinbox.service; do
  [[ ! -e $p ]] || die "$p exists; refusing to touch a host that already has an installation"
done
seed=${INBOX_SEED_STORE:-}
if [[ -n $seed ]]; then
  [[ -f $seed && ! -e $seed-wal && ! -e $seed-journal ]] || die 'INBOX_SEED_STORE must be a single-file snapshot'
  links=$(ip -o link show up) || die 'cannot list network interfaces'
  [[ -n $links ]] || die 'cannot list network interfaces'
  others=$(awk -F': ' '$2 != "lo" {print $2}' <<<"$links") || die 'cannot check network interfaces'
  [[ -z $others ]] || die "a rehearsal on a real store needs a host with only loopback up; also up: ${others//$'\n'/ }"
  seed=$(readlink -f "$seed")
fi
previous_installer=$(readlink -f "$1"); candidate_installer=$(readlink -f "$2")
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
store=/var/lib/openagentinbox/console.sqlite
health=http://127.0.0.1:4310/api/health
version_of(){ curl -fsS --max-time 3 "$health" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
wait_version(){ local i; for ((i=0;i<120;i++)); do [[ $(version_of 2>/dev/null || true) == "$1" ]] && return 0; sleep 0.5; done; return 1; }

cat > "$work/mail.py" <<'PY'
import json, sys, uuid
from urllib.request import Request, ProxyHandler, build_opener
state_path, phase = sys.argv[1], sys.argv[2]
base, origin = "http://127.0.0.1:4310", "https://inbox.test"
password = "switch-back-test-only-password"
def call(path, data=None, token=None, cookie=None):
    headers = {"Content-Type": "application/json", "Origin": origin}
    if token: headers["Authorization"] = "Bearer " + token
    if cookie: headers["Cookie"] = cookie
    body = None if data is None else json.dumps(data).encode()
    with build_opener(ProxyHandler({})).open(Request(base + path, body, headers), timeout=15) as r:
        return json.load(r), r.headers
def letter(to, subject, **extra):
    return dict({"to": to, "subject": subject, "body": subject + " body", "key": str(uuid.uuid4())}, **extra)
def need(ok, what):
    if not ok: sys.exit("FAIL: " + phase + ": " + what)
def send(who, msg): return call("/api/agent/send", msg, token=s["tokens"][who])[0]["id"]
def inbox(who): return [r["id"] for r in call("/api/agent/inbox", token=s["tokens"][who])[0]["rows"]]
def receipt(who, mid): return call("/api/agent/receipt/" + mid, token=s["tokens"][who])[0]
def read(who, mid): return call("/api/agent/message/" + mid, token=s["tokens"][who])[0]
def to(who): return s["names"][who]

if phase == "create":
    # A fresh store: create the owner and the two agents through the API.
    code = open("/var/lib/openagentinbox/setup-code").read().strip()
    _, h = call("/api/setup", {"username": "owner", "password": password, "code": code})
    cookie = h["Set-Cookie"].split(";")[0]
    names = {"writer": "writer", "editor": "editor"}
    s = {"owner": True, "names": names,
         "tokens": {k: call("/api/desk/agents", {"name": n}, cookie=cookie)[0]["credential"] for k, n in names.items()}}
    json.dump(s, open(state_path, "w"))
    sys.exit()
s = json.load(open(state_path))
if phase == "seed":
    s["m1"] = send("writer", letter(to("editor"), "before upgrade", intent="request"))
elif phase == "candidate":
    s["opened1"] = read("editor", s["m1"])["opened"]
    s["l2"] = letter(to("editor"), "written by the candidate", intent="request")
    s["m2"] = send("writer", s["l2"])
elif phase == "previous":
    # No owner password is known for a copied store, so owner sign-in is only tried on a fresh one.
    if s["owner"]: call("/api/login", {"username": "owner", "password": password})
    need({s["m1"], s["m2"]} <= set(inbox("editor")), "mail missing on the previous release")
    need(read("editor", s["m2"])["body"] == s["l2"]["body"], "candidate mail unreadable")
    need(read("editor", s["m1"])["opened"] == s["opened1"], "first-open time changed")
    need(send("writer", s["l2"]) == s["m2"], "replayed operation key made another message")
    reply = send("editor", letter(to("writer"), "reply on the previous release", replyTo=s["m2"]))
    need(reply in inbox("writer"), "reply not delivered")
    need(receipt("writer", s["m2"])["state"] == "resolved", "request not resolved")
    s["m3"] = send("writer", letter(to("editor"), "new mail after switching back"))
    need(s["m3"] in inbox("editor"), "new mail not delivered")
elif phase == "again":
    need({s["m1"], s["m2"], s["m3"]} <= set(inbox("editor")), "mail missing after upgrading again")
json.dump(s, open(state_path, "w"))
PY

# One hashed line per row that must survive. Read as the service user, so that root never
# creates the store's -shm file. Nothing from a row is printed in clear.
fingerprint(){
  runuser -u openagentinbox -- python3 -I -c 'import hashlib,sqlite3
c=sqlite3.connect("file:/var/lib/openagentinbox/console.sqlite?mode=ro",uri=True)
for table,query in (("owner","select id,username,salt,password,principal from owner"),
                    ("agents","select name,key from agents"),
                    ("messages","select seq,id,sender,subject,body from messages"),
                    ("deliveries","select seat,seq,accepted_at from deliveries")):
    for row in c.execute(query):
        print(table, hashlib.sha256(repr(row).encode()).hexdigest())' | LC_ALL=C sort
}

echo '1. install the previous release' >&2
bash "$previous_installer" --vps inbox.test --existing-proxy >&2
old=$(version_of); [[ -n $old ]] || die 'previous release reports no version'
before=$(readlink -e /opt/openagentinbox/active)
if [[ -n $seed ]]; then
  echo 'rehearsal: replace the fresh store with the copy' >&2
  rm -f /etc/openagentinbox/settings.env
  systemctl stop openagentinbox.service
  rm -f "$store" "$store-wal" "$store-shm"
  install -m 0600 -o openagentinbox -g openagentinbox "$seed" "$store"
  fingerprint > "$work/rows.before" || die 'could not read the copy'
  # Two throwaway agents, written straight into the disposable copy.
  python3 -I - "$work/state.json" > "$work/agents" <<'PY'
import hashlib, json, secrets, sys
tag = secrets.token_hex(4)
s = {"owner": False, "names": {}, "tokens": {}}
for role in ("writer", "editor"):
    s["names"][role] = "rehearsal-" + role + "-" + tag
    s["tokens"][role] = secrets.token_urlsafe(32)
    print(s["names"][role], hashlib.sha256(s["tokens"][role].encode()).hexdigest())
json.dump(s, open(sys.argv[1], "w"))
PY
  runuser -u openagentinbox -- python3 -I -c 'import sqlite3,sys
c=sqlite3.connect("/var/lib/openagentinbox/console.sqlite")
with c:
    for line in sys.stdin:
        c.execute("insert into agents(name,key) values(?,?)", line.split())
c.close()' < "$work/agents" || die 'could not add the throwaway agents'
  systemctl start openagentinbox.service
  wait_version "$old" || die 'the previous release did not start on the copy'
else
  python3 -I "$work/mail.py" "$work/state.json" create
fi
python3 -I "$work/mail.py" "$work/state.json" seed
[[ -n $seed ]] || fingerprint > "$work/rows.before" || die 'could not read the store'
for t in owner agents messages; do grep -q "^$t " "$work/rows.before" || die "no $t rows to preserve"; done

echo "2. upgrade from $old" >&2
bash "$candidate_installer" --upgrade >"$work/upgrade.out" 2>&1 || { tail -n 40 "$work/upgrade.out" >&2; die 'upgrade failed'; }
cat "$work/upgrade.out" >&2
new=$(version_of); [[ -n $new && $new != "$old" ]] || die 'version did not change'
printed=$(sed -n 's/.*Previous release retained at \([^ ]*\)\. Pre-upgrade copy.*/\1/p' "$work/upgrade.out")
[[ $printed == "$before" ]] || die 'installer did not print the previous release path'
python3 -I "$work/mail.py" "$work/state.json" candidate

echo "3. switch back to $old" >&2
ln -sfn "$printed" /opt/openagentinbox/active
systemctl restart openagentinbox.service
wait_version "$old" || { journalctl -u openagentinbox -n 30 --no-pager >&2; die 'previous release did not start on the upgraded store'; }
python3 -I "$work/mail.py" "$work/state.json" previous

echo '4. upgrade again' >&2
bash "$candidate_installer" --upgrade >&2 || die 'second upgrade failed'
wait_version "$new" || die 'candidate not serving after the second upgrade'
python3 -I "$work/mail.py" "$work/state.json" again
fingerprint > "$work/rows.after" || die 'could not read the store at the end'
lost=$(LC_ALL=C comm -23 "$work/rows.before" "$work/rows.after")
[[ -z $lost ]] || die "rows lost or changed: $(cut -d' ' -f1 <<<"$lost" | sort | uniq -c | tr '\n' ' ')"

if [[ -n $seed ]]; then
  store_fields="\"store\":\"copy\",\"store_sha256\":\"$(sha256sum < "$seed" | cut -d' ' -f1)\",\"owner_sign_in\":\"not tried\",\"host_disposal\":\"required, not performed by this script\""
else
  store_fields='"store":"synthetic","owner_sign_in":"passed"'
fi
printf '{"schema":"openagentinbox.switch-back/v2","status":"pass",%s,"preserved_rows":%s,"previous_version":"%s","candidate_version":"%s","previous_installer_sha256":"%s","candidate_installer_sha256":"%s","arch":"%s"}\n' \
  "$store_fields" "$(wc -l < "$work/rows.before" | tr -d ' ')" "$old" "$new" "$(sha256sum < "$previous_installer" | cut -d' ' -f1)" "$(sha256sum < "$candidate_installer" | cut -d' ' -f1)" "$(uname -m)"
