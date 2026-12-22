#!/usr/bin/env bash
# Rehearse going back AFTER a successful upgrade: upgrade, write mail, point `active` at the
# previous release, restart, use that mail on the previous release, then upgrade again.
# For a pair of releases with the same store schema, or one whose upgrade only adds objects you
# list: INBOX_ADDED_SCHEMA="TYPE:NAME:DIGEST ...", where DIGEST fixes the object's table and
# SQL. It stops before switching back if the upgrade changed or removed any schema object or
# user_version, added an object that is not listed exactly, or did not add one that is; the
# failure lists the entries it saw, to be checked against the candidate's source before they
# are used. When the table count_readers is listed, it also rehearses a mail count grant:
# the grant must work on the candidate, stay unserved on the previous release, and work again
# after the second upgrade; on a fresh store, a credential replaced on the previous release
# must have ended its grant.
#
# Run as root on a DISPOSABLE Linux systemd host that has no OpenAgentInbox installation.
#   sudo env INBOX_ROLLBACK_TEST_DISPOSABLE=yes bash tests/switch-back.sh PREVIOUS-INSTALLER CANDIDATE-INSTALLER
# Stdout is one JSON receipt; progress goes to stderr. No secret is printed.
#
# Rehearsal on a copy of a real store: also set INBOX_SEED_STORE=/path/to/copy.sqlite, a
# single-file snapshot written by the previous release (`openagentinboxd snapshot`).
# Isolate the host from every network before copying the store to it, so nothing in the copy
# can be delivered anywhere. The script also refuses to continue while any interface other
# than loopback is up; that check is a backstop, not the isolation.
# Two throwaway agents are added to the disposable copy, never to the file given.
# Installer output, error text and journal excerpts can name seats, so in this mode they are
# written only to a root-only directory on the host; stderr carries fixed progress lines.
# The host must be destroyed afterwards: the copy, those logs and the installer's snapshots
# stay on it. This script cannot do that. Record the destruction, with its time.
#
# What "preserved" means. Every row present before the first upgrade (before the throwaway
# agents are added, on a copy) must still exist after the upgrade, after switching back and
# after upgrading again, with the same values. This covers every ordinary table in the store, including ones
# this script does not know about, with these exceptions:
#   not compared (derived indexes, change feeds, rate counters or short-lived): see SKIP below,
#     and the search index and other virtual tables;
#   compared by rule: the three unread and pending counter tables in COUNTERS below are
#     recomputed from the deliveries; a seat may not newly disagree with that recomputation;
#   may change: only what this rehearsal itself causes. On any store, the deadline worker may
#     mark an overdue request relayed or escalated and fill in an alert's notice. On a fresh
#     store, the test agents also read their own earlier test mail, so its read and answer
#     marks may be filled in once and their list cursors may move. On a copy nobody acts on
#     the original mail, so those stay byte for byte. No relay or delivery worker is
#     configured, so queued email and delivery records are compared whole.
# After the first upgrade the schema must stay as the candidate left it, at both boundaries. A
# schema change by either release after that stops the rehearsal; it is not waived.
# Rows may be added.
set -euo pipefail
exec 3>&2
phase='checking the arguments'
say(){ echo "$*" >&3; }
die(){ say "FAIL: $*"; exit 1; }
[[ $EUID == 0 ]] || die 'run as root'
[[ ${INBOX_ROLLBACK_TEST_DISPOSABLE:-} == yes ]] || die 'set INBOX_ROLLBACK_TEST_DISPOSABLE=yes to confirm this host is disposable'
[[ $# == 2 && -f $1 && -f $2 ]] || die 'usage: switch-back.sh PREVIOUS-INSTALLER CANDIDATE-INSTALLER'
for p in /opt/openagentinbox /var/lib/openagentinbox /etc/systemd/system/openagentinbox.service /etc/systemd/system/ac.zeo.openagentinbox.daemon.service; do
  [[ ! -e $p ]] || die "$p exists; refusing to touch a host that already has an installation"
done
seed=${INBOX_SEED_STORE:-}
added=${INBOX_ADDED_SCHEMA:-}
for entry in $added; do
  [[ $entry =~ ^(table|index|trigger|view):[A-Za-z0-9_]+:[0-9a-f]{64}$ ]] || die 'each INBOX_ADDED_SCHEMA entry must be TYPE:NAME:DIGEST'
done
grants=; [[ " $added " != *' table:count_readers:'* ]] || grants=yes
offline(){
  [[ -n $seed ]] || return 0
  local links others
  links=$(ip -o link show up) || die 'cannot list network interfaces'
  [[ -n $links ]] || die 'cannot list network interfaces'
  others=$(awk -F': ' '$2 != "lo" {print $2}' <<<"$links") || die 'cannot check network interfaces'
  [[ -z $others ]] || die "a rehearsal on a real store needs a host with only loopback up; also up: ${others//$'\n'/ }"
}
if [[ -n $seed ]]; then
  [[ -f $seed && ! -e $seed-wal && ! -e $seed-journal ]] || die 'INBOX_SEED_STORE must be a single-file snapshot'
  offline
fi
work=$(mktemp -d); logs=
finish(){
  local status=$?
  rm -rf -- "$work"
  (( status == 0 )) || say "stopped while $phase${logs:+; full log on this host only (may name seats): $logs/run.log}"
}
trap finish EXIT
if [[ -n $seed ]]; then
  logs=$(mktemp -d /root/openagentinbox-switch-back.XXXXXX)
  exec 2>>"$logs/run.log"
fi
step(){ phase=$1; say "$1"; }
# Work from private copies, so the receipt's hashes are of what was actually run.
install -m 0700 "$1" "$work/previous.sh"; install -m 0700 "$2" "$work/candidate.sh"
previous_installer=$work/previous.sh; candidate_installer=$work/candidate.sh
previous_sha=$(sha256sum < "$previous_installer" | cut -d' ' -f1)
candidate_sha=$(sha256sum < "$candidate_installer" | cut -d' ' -f1)
if [[ -n $seed ]]; then install -m 0600 "$seed" "$work/seed.sqlite"; fi
store=/var/lib/openagentinbox/console.sqlite
health=http://127.0.0.1:4310/api/health
version_of(){ curl -fsS --max-time 3 "$health" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
wait_version(){ local i; for ((i=0;i<120;i++)); do [[ $(version_of 2>/dev/null || true) == "$1" ]] && return 0; sleep 0.5; done; return 1; }

cat > "$work/mail.py" <<'PY'
import json, sys, uuid
from urllib.error import HTTPError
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

def counts_status(who):
    try:
        body = call("/api/agent/mail-counts", token=s["tokens"][who])[0]
    except HTTPError as e:
        return e.code
    need(set(body) == {"at", "mailboxes"} and all(set(r) == {"name", "unread", "pending", "oldest_pending_at"} for r in body["mailboxes"])
         and to("editor") in {r["name"] for r in body["mailboxes"]}, "unexpected mail count response")
    return 200
def owner(): return call("/api/login", {"username": "owner", "password": password})[1]["Set-Cookie"].split(";")[0]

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
elif phase == "monitor":
    # A third agent, made after the first rows were recorded, whose credential may be replaced.
    s["tokens"]["monitor"] = call("/api/desk/agents", {"name": "monitor"}, cookie=owner())[0]["credential"]
    s["names"]["monitor"] = "monitor"
elif phase == "granted":
    for who in ("editor", "monitor"):
        if who in s["tokens"]: need(counts_status(who) == 200, "a granted agent could not read mail counts")
elif phase == "previous":
    # No owner password is known for a copied store, so owner sign-in is only tried on a fresh one.
    if s["owner"]: call("/api/login", {"username": "owner", "password": password})
    need({s["m1"], s["m2"]} <= set(inbox("editor")), "mail missing on the previous release")
    need(read("editor", s["m2"])["body"] == s["l2"]["body"], "candidate mail unreadable")
    need(read("editor", s["m1"])["opened"] == s["opened1"], "first-open time changed")
    need(send("writer", s["l2"]) == s["m2"], "replayed operation key made another message")
    s["reply"] = send("editor", letter(to("writer"), "reply on the previous release", replyTo=s["m2"]))
    need(s["reply"] in inbox("writer"), "reply not delivered")
    need(receipt("writer", s["m2"])["state"] == "resolved", "request not resolved")
    s["m3"] = send("writer", letter(to("editor"), "new mail after switching back"))
    need(s["m3"] in inbox("editor"), "new mail not delivered")
    if s.get("grants"):
        need(counts_status("editor") == 404, "the previous release did not answer 404 for mail counts")
        if "monitor" in s["tokens"]:
            s["tokens"]["monitor"] = call("/api/desk/rotate", {"name": "monitor"}, cookie=owner())[0]["credential"]
elif phase == "again":
    need({s["m1"], s["m2"], s["m3"]} <= set(inbox("editor")), "mail missing after upgrading again")
    need(s["reply"] in inbox("writer"), "reply missing after upgrading again")
    need(read("editor", s["m2"])["body"] == s["l2"]["body"], "candidate mail changed")
    need(read("editor", s["m3"])["body"] == "new mail after switching back body", "mail written after switching back changed")
    need(read("writer", s["reply"])["body"] == "reply on the previous release body", "reply changed")
    need(read("editor", s["m1"])["opened"] == s["opened1"], "first-open time changed")
    need(receipt("writer", s["m2"])["state"] == "resolved", "request no longer resolved")
    need(send("writer", s["l2"]) == s["m2"], "replayed operation key made another message")
    if s.get("grants"):
        need(counts_status("editor") == 200, "an untouched grant did not apply again")
        if "monitor" in s["tokens"]:
            need(counts_status("monitor") == 403, "a replaced credential kept its grant")
json.dump(s, open(state_path, "w"))
PY

# Read as the service user, so that root never creates the store's -shm file. Values are
# written only as hashes, into the root-only work directory.
cat > "$work/snapshot.py" <<'PY'
import hashlib, json, sqlite3, sys
SKIP = set("""sessions attempts enrollments roster roster_binding onboarding lifecycle host_probes listener_checks
 thread_heads history_keys mailbox_events sync_floor activity seat_presence
 notice_usage auto_once p0_budget""".split())
FRESH = sys.argv[1] == "fresh"
# What this rehearsal itself may change. See the header.
CHANGES = {"mail_receipts": {"relayed", "escalated"}}
ONCE = {"mail_alerts": {"notice"}}
# Keys of deliveries.record_json written by acknowledging and answering.
ACK = ["log_acked_at", "log_ack_generation", "log_answered_at", "log_answer_generation",
       "log_answer_message_id", "log_answer_operation_id", "log_answer_sha256"]
if FRESH:
    CHANGES["cursors"] = {"page_seq", "sync_seq"}
    ONCE["deliveries"] = {"delivered_at", "noticed_at", "answered_at", "answer_id"}
    ONCE["mail_receipts"] = {"opened", "replied"}
# Counter tables the store rewrites whenever mail arrives or is handled: (stored, recomputed).
# attention_state also carries a random revision, which has no rule and is not compared.
COUNTERS = {
 "attention_state": ("select seat,p0,p1,unread from attention_state",
  """select d.seat,sum(m.priority=0 and d.owed=1 and d.answered_at is null),
     sum(m.priority=1 and d.owed=1 and d.answered_at is null),sum(m.priority<2 and d.noticed_at is null)
     from deliveries d join messages m on m.seq=d.seq where m.priority<2 group by d.seat"""),
 "mailbox_counts": ("select seat,unread,pending from mailbox_counts",
  """select seat,sum(noticed_at is null),sum(owed=1 and answered_at is null) from deliveries group by seat"""),
 "priority_counts": ("select seat,priority,n from priority_counts",
  """select seat,priority,count(*) from deliveries where noticed_at is null group by seat,priority""")}
def digest(value): return hashlib.sha256(repr(value).encode()).hexdigest()
def drift(table):
    stored, recomputed = (c.execute(q).fetchall() for q in COUNTERS[table])
    width = 2 if table == "priority_counts" else 1
    def keyed(rows): return {r[:width]: r[width:] for r in rows if any(r[width:])}
    a, b = keyed(stored), keyed(recomputed)
    return sorted(digest(k) for k in set(a) | set(b) if a.get(k) != b.get(k))
def quote(name): return '"' + name.replace('"', '""') + '"'
c = sqlite3.connect("file:/var/lib/openagentinbox/console.sqlite?mode=ro", uri=True, isolation_level=None)
# One read transaction: every table is seen at the same moment, with the service running.
c.execute("begin")
master = c.execute("select type,name,sql from sqlite_master order by type,name").fetchall()
virtual = [n for t, n, q in master if t == "table" and (q or "").upper().startswith("CREATE VIRTUAL")]
version = c.execute("pragma user_version").fetchone()
out = {"schema": digest((master, version)), "user_version": version[0],
       "objects": {kind + " " + name: digest((table, sql)) for kind, name, table, sql in
                   c.execute("select type,name,tbl_name,sql from sqlite_master")},
       "tables": {}, "drift": {}}
for kind, table, _ in master:
    if kind == "table" and table in COUNTERS:
        out["drift"][table] = drift(table)
        continue
    if kind != "table" or table in SKIP or table.startswith("sqlite_") or any(table == v or table.startswith(v + "_") for v in virtual):
        continue
    info = c.execute("pragma table_info(" + quote(table) + ")").fetchall()
    columns = [r[1] for r in info]
    key = [r[1] for r in sorted(info, key=lambda r: r[5]) if r[5]]
    changes, once = CHANGES.get(table, set()), ONCE.get(table, set())
    fixed = [n for n in columns if n not in changes and n not in once]
    rows = {}
    for values in c.execute("select " + ",".join(map(quote, columns)) + " from " + quote(table)):
        row = dict(zip(columns, values))
        marks = {}
        if FRESH and table == "deliveries" and row.get("record_json"):
            record = json.loads(row["record_json"])
            marks = {k: digest(record.pop(k)) for k in ACK if k in record}
            record.pop("log_state", None)
            row["record_json"] = json.dumps(record, sort_keys=True)
        identity = digest([row[n] for n in (key or fixed)])
        marks.update({n: digest(row[n]) for n in once if row.get(n) is not None})
        rows.setdefault(identity, []).append([digest([row[n] for n in fixed]), marks])
    out["tables"][table] = rows
print(json.dumps(out))
PY
cat > "$work/schema.py" <<'PY'
import json, sys
before, after = (json.load(open(p)) for p in sys.argv[1:3])
named = set(sys.argv[3].split())
old, new = before["objects"], after["objects"]
extra = {"%s:%s:%s" % (*k.split(" ", 1), new[k]) for k in set(new) - set(old)}
problems = []
if before["user_version"] != after["user_version"]: problems.append("user_version changed")
problems += ["changed or removed: " + k for k in sorted(old) if new.get(k) != old[k]]
problems += ["added but not listed: " + n for n in sorted(extra - named)]
problems += ["listed but not added: " + n for n in sorted(named - extra)]
sys.exit("; ".join(problems) if problems else 0)
PY
cat > "$work/compare.py" <<'PY'
import json, sys
before, after = (json.load(open(p)) for p in sys.argv[1:3])
problems = []
for table, rows in sorted(before["tables"].items()):
    now = after["tables"].get(table)
    if now is None:
        problems.append(table + ": table gone"); continue
    missing = changed = 0
    for identity, old in rows.items():
        new = list(now.get(identity, []))
        for fixed, once in old:
            match = next((r for r in new if r[0] == fixed and all(r[1].get(k) == v for k, v in once.items())), None)
            if match: new.remove(match)
            elif identity in now: changed += 1
            else: missing += 1
    if missing or changed: problems.append("%s: %d missing, %d changed" % (table, missing, changed))
for table, wrong in sorted(before["drift"].items()):
    if table not in after["drift"]:
        problems.append(table + ": table gone"); continue
    new = set(after["drift"][table]) - set(wrong)
    if new: problems.append("%s: %d counters newly disagree with the deliveries" % (table, len(new)))
sys.exit("; ".join(problems) if problems else 0)
PY
mode=fresh; [[ -z $seed ]] || mode=copy
snapshot(){ runuser -u openagentinbox -- python3 -I -c "$(cat "$work/snapshot.py")" "$mode" > "$1"; }
schema_of(){ python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["schema"])' "$1"; }
# Table names and counts go to stderr (the private log on a copy); the FAIL line is fixed.
preserved(){
  local problems
  snapshot "$1" || die 'could not read the store'
  [[ $(schema_of "$1") == "$(schema_of "$work/rows.upgraded")" ]] || die "the store schema changed $2"
  problems=$(python3 -I "$work/compare.py" "$work/rows.before" "$1" 2>&1) || { echo "$problems" >&2; die "rows not preserved $2"; }
}

step 'installing the previous release'
bash "$previous_installer" --vps inbox.test --existing-proxy >&2
offline
old=$(version_of); [[ -n $old ]] || die 'previous release reports no version'
before=$(readlink -e /opt/openagentinbox/active)
if [[ -n $seed ]]; then
  step 'putting the copy in place of the fresh store'
  rm -f /etc/openagentinbox/settings.env
  systemctl stop openagentinbox.service
  rm -f "$store" "$store-wal" "$store-shm"
  install -m 0600 -o openagentinbox -g openagentinbox "$work/seed.sqlite" "$store"
  rm -f "$work/seed.sqlite"
  snapshot "$work/rows.before" || die 'could not read the copy'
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
  offline
  systemctl start openagentinbox.service
  wait_version "$old" || die 'the previous release did not start on the copy'
else
  python3 -I "$work/mail.py" "$work/state.json" create
fi
# The schema to compare with is the one the previous release is serving.
snapshot "$work/rows.started" || die 'could not read the store'
python3 -I "$work/mail.py" "$work/state.json" seed
if [[ -z $seed ]]; then snapshot "$work/rows.before" || die 'could not read the store'; fi
python3 -I -c 'import json,sys
t=json.load(open(sys.argv[1]))["tables"]
sys.exit(0 if all(t.get(n) for n in ("owner","agents","messages","deliveries")) else 1)' "$work/rows.before" || die 'owner, agents, messages or deliveries is empty: nothing to preserve'

step "upgrading from $old"
bash "$candidate_installer" --upgrade >"$work/upgrade.out" 2>&1 || { tail -n 40 "$work/upgrade.out" >&2; die 'upgrade failed'; }
cat "$work/upgrade.out" >&2
offline
new=$(version_of); [[ -n $new && $new != "$old" ]] || die 'version did not change'
printed=$(sed -n 's/.*Previous release retained at \([^ ]*\)\. Pre-upgrade copy.*/\1/p' "$work/upgrade.out")
[[ $printed == "$before" ]] || die 'installer did not print the previous release path'
snapshot "$work/rows.upgraded" || die 'could not read the upgraded store'
schema_problems=$(python3 -I "$work/schema.py" "$work/rows.started" "$work/rows.upgraded" "$added" 2>&1) ||
  { echo "$schema_problems" >&2; die 'the upgrade changed the store schema other than by the listed additions'; }
# Before anything else writes: the upgrade and the candidate's start must have kept every row.
row_problems=$(python3 -I "$work/compare.py" "$work/rows.before" "$work/rows.upgraded" 2>&1) ||
  { echo "$row_problems" >&2; die 'rows not preserved by the upgrade'; }
python3 -I "$work/mail.py" "$work/state.json" candidate
if [[ -n $grants ]]; then
  step 'granting mail counts on the candidate'
  [[ -n $seed ]] || python3 -I "$work/mail.py" "$work/state.json" monitor
  # Written straight into the disposable store: a copy has no owner password to grant with.
  python3 -I -c 'import json,sys
s=json.load(open(sys.argv[1])); s["grants"]=True
json.dump(s,open(sys.argv[1],"w"))
for who in ("editor","monitor"):
    if who in s["names"]: print(s["names"][who])' "$work/state.json" > "$work/granted"
  runuser -u openagentinbox -- python3 -I -c 'import sqlite3,sys
c=sqlite3.connect("/var/lib/openagentinbox/console.sqlite",timeout=10)
with c:
    for line in sys.stdin:
        c.execute("insert into count_readers(box,granted) values(?,0)", line.split())
c.close()' < "$work/granted" || die 'could not grant mail counts to the test agents'
  python3 -I "$work/mail.py" "$work/state.json" granted
fi

step "switching back to $old"
ln -sfn "$printed" /opt/openagentinbox/active
systemctl restart openagentinbox.service
wait_version "$old" || { journalctl -u openagentinbox -n 30 --no-pager >&2; die 'previous release did not start on the upgraded store'; }
python3 -I "$work/mail.py" "$work/state.json" previous
preserved "$work/rows.back" 'after switching back'

step 'upgrading again'
bash "$candidate_installer" --upgrade >&2 || die 'second upgrade failed'
offline
wait_version "$new" || die 'candidate not serving after the second upgrade'
python3 -I "$work/mail.py" "$work/state.json" again
preserved "$work/rows.after" 'after upgrading again'

# A copied store's size and hash are not repeated in the receipt.
if [[ -n $seed ]]; then
  store_fields='"store":"copy","owner_sign_in":"not tried","host_disposal":"required, not performed by this script"'
else
  store_fields='"store":"synthetic","owner_sign_in":"passed"'
fi
schema_fields='"same_schema":true'
if [[ -n $added ]]; then
  schema_fields=$(python3 -I -c 'import json,sys; print(json.dumps({"same_schema":False,"added_schema":sorted(sys.argv[1].split())},separators=(",",":"))[1:-1])' "$added")
fi
if [[ -n $grants ]]; then
  if [[ -n $seed ]]; then kept='unserved on the previous release, applied again'
  else kept='unserved on the previous release, applied again; ended by a credential replaced there'; fi
  schema_fields+=",\"mail_count_grant\":\"$kept\""
fi
permitted='deadline marks on mail receipts; alert notices'
[[ -n $seed ]] || permitted+='; read and answer marks and list cursors on the test mail'
phase='done'
printf '{"schema":"openagentinbox.switch-back/v2","status":"pass",%s,%s,"preserved":"rows present before the first upgrade, after the upgrade, after switching back and after upgrading again; see the script for excluded tables","permitted_changes":"%s","previous_version":"%s","candidate_version":"%s","previous_installer_sha256":"%s","candidate_installer_sha256":"%s","arch":"%s"}\n' \
  "$store_fields" "$schema_fields" "$permitted" "$old" "$new" "$previous_sha" "$candidate_sha" "$(uname -m)"
