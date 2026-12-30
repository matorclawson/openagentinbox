#!/usr/bin/env bash
# check, update and rollback against a stand-in installation: signed stand-in installers, a
# systemctl that only records, and health read from a file. Nothing outside a temporary directory.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
update=${1:?path to openagentinbox-update built with the fixture feature}
shipped=${2:?path to openagentinbox-update as shipped}
tmp=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
export tmp repo
node -e '
const { generateKeyPairSync } = require("node:crypto"), { writeFileSync } = require("node:fs")
const k = generateKeyPairSync("ed25519")
writeFileSync(process.argv[1] + "/release.pem", k.privateKey.export({ type: "pkcs8", format: "pem" }))
writeFileSync(process.argv[1] + "/release.pub", k.publicKey.export({ type: "spki", format: "pem" }), { mode: 0o644 })' "$tmp"

publish(){ # version, and whether it is the latest
  local dir=$tmp/www/download/v$1
  mkdir -p "$dir"
  cat > "$dir/openagentinbox-install-$1.sh" <<INSTALLER
set -e
[[ \$1 == --upgrade ]]
[[ \${FAKE:-ok} != restored ]] || exit 1
# Another installer takes the lock after the request was claimed, once.
if [[ \${FAKE:-ok} == contended && ! -e \$tmp/contended ]]; then
  touch "\$tmp/contended"
  python3 -I -c 'import fcntl,sys,time; f=open(sys.argv[1],"a"); fcntl.flock(f, fcntl.LOCK_EX); open(sys.argv[2],"w"); time.sleep(1)' "\$tmp/base/install.lock" "\$tmp/taken" </dev/null >/dev/null 2>&1 &
  until [[ -e \$tmp/taken ]]; do sleep 0.05; done
  exit 1
fi
[[ \${FAKE:-ok} != unswitched ]] || { rm -f "\$tmp/health.json"; exit 1; }
mkdir -p "\$tmp/base/releases/r$1"; echo $1 > "\$tmp/base/releases/r$1/openagentinboxd"
# The switch is recorded with the installer's own function, so what it writes is what is read.
[[ \${FAKE:-ok} == silent ]] || { base=\$tmp/base previous=\$(cd "\$tmp/base/active" && pwd -P) release=\$tmp/base/releases/r$1
  eval "\$(sed -n '/^# BEGIN record_transition/,/^# END record_transition/p' "\$repo/web/deploy/upgrade-native.sh")"; record_transition; }
ln -sfn "\$tmp/base/releases/r$1" "\$tmp/base/active"
[[ \${FAKE:-ok} != migrate* ]] || python3 -I -c 'import sqlite3,sys; sqlite3.connect(sys.argv[1]).execute("CREATE TABLE added(x)")' "\$tmp/console.sqlite"
python3 -I -c 'import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute("INSERT INTO mail VALUES(1)"); c.commit()' "\$tmp/console.sqlite"
# A failure after the public port leaves the new release active and the service stopped.
if [[ \${FAKE:-ok} == *public ]]; then rm -f "\$tmp/health.json"; exit 1; fi
echo '{"product":"openagentinbox","version":"$1"}' > "\$tmp/health.json"
INSTALLER
  python3 -I - "$repo" "$dir" "$1" <<'PY'
import importlib.util, os, sys
spec = importlib.util.spec_from_file_location("m", os.path.join(sys.argv[1], "scripts/release-manifest.py"))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
m.write_manifest(sys.argv[2], sys.argv[3], "a" * 40, 1798249271)
PY
  node "$repo/scripts/sign-release.mjs" "$dir" "$tmp/release.pem" >/dev/null
  if [[ ${2:-} == latest ]]; then mkdir -p "$tmp/www/latest"; rm -rf "$tmp/www/latest/download"; cp -R "$dir" "$tmp/www/latest/download"; fi
}
publish 1.0.0
publish 1.1.0 latest

mkdir -p "$tmp/bin"
cat > "$tmp/bin/systemctl" <<'STUB'
#!/usr/bin/env bash
echo "$*" >> "$tmp/systemctl.log"
case $1 in
  start) printf '{"product":"openagentinbox","version":"%s"}' "$(cat "$tmp/base/active/openagentinboxd")" > "$tmp/health.json";;
  stop) [[ $2 != openagentinbox.service ]] || rm -f "$tmp/health.json";;
  show)
    if [[ $5 == openagentinbox.service && -f $tmp/health.json ]]; then state=active pid=42; else state=inactive pid=0; fi
    case $3 in ActiveState) echo $state;; MainPID) echo $pid;; ControlGroup) echo "/system.slice/$5";; esac;;
esac
STUB
chmod +x "$tmp/bin/systemctl"
export PATH=$tmp/bin:$PATH OAI_CGROUP_ROOT=$tmp/cgroup

fresh(){
  rm -rf "$tmp/base" "$tmp/console.sqlite" "$tmp/systemctl.log" "$tmp/cgroup"
  mkdir -p "$tmp/base/releases/old"; echo 1.0.0 > "$tmp/base/releases/old/openagentinboxd"
  ln -s "$tmp/base/releases/old" "$tmp/base/active"
  python3 -I -c 'import sqlite3,sys; sqlite3.connect(sys.argv[1]).execute("CREATE TABLE mail(x)")' "$tmp/console.sqlite"
  echo '{"product":"openagentinbox","version":"1.0.0"}' > "$tmp/health.json"
}
run(){ "$update" "$@" --key "$tmp/release.pub" --releases "file://$tmp/www" --base "$tmp/base" --db "$tmp/console.sqlite" --health "file://$tmp/health.json" --wait 0; }
want(){ grep -qF -- "$1" <<<"$out" || { echo "wanted '$1', got: $out" >&2; exit 1; }; }
serving(){ grep -qF "\"version\":\"$1\"" "$tmp/health.json" && [[ $(cat "$tmp/base/active/openagentinboxd") == "$1" ]] || { echo "not serving $1" >&2; exit 1; }; }
mail(){ python3 -I -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute("SELECT count(*) FROM mail").fetchone()[0])' "$tmp/console.sqlite"; }

fresh; out=$(run check); want '"current":"1.0.0"'; want '"latest":"1.1.0"'; want '"update_available":true'
want "\"sha256\":\"$(sha256sum "$tmp/www/download/v1.1.0/openagentinbox-install-1.1.0.sh" | cut -d' ' -f1)\""
# A signed manifest that gives two digests for the one installer is refused, so none of them is shown.
cp -R "$tmp/www/latest/download" "$tmp/www/latest.good"
node -e '
const { createPrivateKey, sign } = require("node:crypto"), { readFileSync, writeFileSync } = require("node:fs")
const [dir, key] = process.argv.slice(1), m = JSON.parse(readFileSync(dir + "/MANIFEST.json"))
m.artifacts["linux-arm64"].sha256 = "0".repeat(64)
const bytes = Buffer.from(JSON.stringify(m, null, 2) + "\n")
writeFileSync(dir + "/MANIFEST.json", bytes)
writeFileSync(dir + "/MANIFEST.json.sig", sign(null, bytes, createPrivateKey(readFileSync(key))).toString("base64") + "\n")' "$tmp/www/latest/download" "$tmp/release.pem"
out=$(run check 2>&1) && exit 1; want 'a different SHA-256 for the same installer'
rm -rf "$tmp/www/latest/download"; mv "$tmp/www/latest.good" "$tmp/www/latest/download"
[[ $(cat "$tmp/base/active/openagentinboxd") == 1.0.0 ]]
out=$(run update); want 'updated 1.0.0 to 1.1.0'; serving 1.1.0
remembered(){ python3 -I -c 'import json,sys; print(",".join(e["from"]+">"+e["to"]+" "+e["result"] for e in json.load(open(sys.argv[1]))))' "$tmp/base/history.json"; }
[[ $(remembered) == '1.0.0>1.1.0 updated' ]]
out=$(run update); want '1.1.0 is already serving'
out=$(run update --to 1.0.0 2>&1) && exit 1; want 'is older than'
out=$(run rollback); want 'switched back to 1.0.0'; serving 1.0.0; [[ $(mail) == 1 ]]
# One entry for each run, holding how it ended.
[[ $(remembered) == '1.0.0>1.1.0 rolled back' ]]
out=$(run rollback 2>&1) && exit 1; want 'nothing to roll back'
# The installer restored the previous release itself.
fresh; out=$(FAKE=restored run update 2>&1) && exit 1; want '1.0.0 is serving'; serving 1.0.0
[[ ! -e $tmp/systemctl.log ]]
# It failed without switching releases: what it left stopped stays stopped.
fresh; out=$(FAKE=unswitched run update 2>&1) && exit 1; want "follow the installer's message"
[[ ! -e $tmp/systemctl.log && ! -e $tmp/health.json ]]
# The updater died after the installer switched: the record says started, and rollback still works.
fresh; out=$(run update); sed -i.bak 's/"result":"updated"/"result":"started"/' "$tmp/base/update-state.json"
grep -q '"result":"started"' "$tmp/base/update-state.json"; out=$(run rollback); want 'switched back to 1.0.0'; serving 1.0.0
# An installer still running, or an active release this record did not activate, is left alone.
fresh; out=$(run update)
locked(){ # command: refused while something holds the installer's lock
  python3 -I -c 'import fcntl,sys; f=open(sys.argv[1],"a"); fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True); sys.stdin.read()' "$tmp/base/install.lock" < "$tmp/hold" > "$tmp/held" &
  exec 7>"$tmp/hold"
  until grep -q held "$tmp/held" 2>/dev/null; do sleep 0.05; done
  out=$(run "$1" 2>&1) && { echo "$1 ran beside an installer" >&2; exit 1; }
  want 'an installer is still running'
  exec 7>&-; wait; rm "$tmp/held"
}
mkfifo "$tmp/hold"
locked rollback; serving 1.1.0
fresh; locked update; serving 1.0.0; [[ ! -e $tmp/base/update-state.json ]]
fresh; out=$(run update)
serving 1.1.0
mkdir -p "$tmp/base/releases/other"; echo 1.1.0 > "$tmp/base/releases/other/openagentinboxd"; ln -sfn "$tmp/base/releases/other" "$tmp/base/active"
out=$(run rollback 2>&1) && exit 1; want 'not the one this update activated'
# An interrupted run is still bound by what the installer recorded, and by nothing else.
fresh; out=$(run update); sed -i.bak 's/"result":"updated"/"result":"started"/' "$tmp/base/update-state.json"
grep -q '"result":"started"' "$tmp/base/update-state.json"; out=$(run rollback); want 'switched back to 1.0.0'; serving 1.0.0
fresh; out=$(run update); sed -i.bak '1s/.*/another-run/' "$tmp/base/transition"
out=$(run rollback 2>&1) && exit 1; want 'recorded no switch'; serving 1.1.0
fresh; out=$(FAKE=silent run update); out=$(run rollback 2>&1) && exit 1; want 'recorded no switch'; serving 1.1.0
# A process left in either unit's control group: nothing is switched.
for unit in openagentinbox.service openagentinbox-upgrade-check.service; do
  fresh; out=$(run update); mkdir -p "$tmp/cgroup/system.slice/$unit"; echo 4242 > "$tmp/cgroup/system.slice/$unit/cgroup.procs"
  out=$(run rollback 2>&1) && exit 1; want "could not confirm $unit stopped"; [[ $(cat "$tmp/base/active/openagentinboxd") == 1.1.0 ]]
done
# The shipped command takes no stand-in addresses, whatever the caller says.
fresh
out=$("$shipped" check --key "$tmp/release.pub" --releases "file://$tmp/www" 2>&1) && exit 1; want 'over https only'
out=$("$shipped" update --key "$tmp/release.pub" --base "$tmp/base" --db "$tmp/console.sqlite" --health "file://$tmp/health.json" --releases https://example.invalid 2>&1) && exit 1
out=$("$shipped" check --key "$tmp/release.pub" --releases "http://127.0.0.1:1" 2>&1) && exit 1; want 'over https only'
# A file larger than its limit is refused however it is served.
fresh; cp -R "$tmp/www" "$tmp/www.keep"; head -c 70000 /dev/zero >> "$tmp/www/latest/download/MANIFEST.json"
out=$(run check 2>&1) && exit 1; grep -qE 'larger than|Maximum file size|Exceeded' <<<"$out" || { echo "no size refusal: $out" >&2; exit 1; }
rm -rf "$tmp/www"; mv "$tmp/www.keep" "$tmp/www"
# The limit holds when curl is not told the length and so does not apply its own.
mkdir "$tmp/flood"; printf '#!/usr/bin/env bash\nhead -c 200000 /dev/zero\n' > "$tmp/flood/curl"; chmod +x "$tmp/flood/curl"
out=$(PATH=$tmp/flood:$PATH run check 2>&1) && exit 1; want 'larger than 65536 bytes'
# It failed after the public port: the program is switched back and what was written stays.
fresh; out=$(FAKE=public run update 2>&1) && exit 1; want 'switched back to 1.0.0 and kept the store'; serving 1.0.0; [[ $(mail) == 1 ]]
# With a changed schema nothing is switched, by itself or by hand.
fresh; out=$(FAKE=migrate-public run update 2>&1) && exit 1; want "schema changed"; [[ $(cat "$tmp/base/active/openagentinboxd") == 1.1.0 && ! -e $tmp/health.json ]]
if grep -q '^start' "$tmp/systemctl.log"; then echo 'started a service the installer had stopped' >&2; exit 1; fi
out=$(run rollback 2>&1) && exit 1; want 'schema changed'
fresh; out=$(FAKE=migrate run update); want 'updated'; out=$(run rollback 2>&1) && exit 1; want 'schema changed'; serving 1.1.0
# Nothing unverified runs: a changed installer, a changed manifest, a key others can write.
fresh; cp -R "$tmp/www" "$tmp/www.good"
echo 'touch "$tmp/ran"' >> "$tmp/www/download/v1.1.0/openagentinbox-install-1.1.0.sh"
out=$(run update 2>&1) && exit 1; want 'SHA-256 does not match'; [[ ! -e $tmp/ran ]]; serving 1.0.0
rm -rf "$tmp/www"; cp -R "$tmp/www.good" "$tmp/www"; echo ' ' >> "$tmp/www/latest/download/MANIFEST.json"
out=$(run update 2>&1) && exit 1; want 'signature does not verify'; serving 1.0.0
rm -rf "$tmp/www"; cp -R "$tmp/www.good" "$tmp/www"; chmod 666 "$tmp/release.pub"
out=$(run update 2>&1) && exit 1; want 'others can write the release key'; serving 1.0.0
if compgen -G "$tmp/base/oai-update.*" >/dev/null; then echo 'staging left behind' >&2; exit 1; fi
# The service: health for anyone, updates for the owner only, and a request that names a version.
rm -rf "$tmp/www"; cp -R "$tmp/www.good" "$tmp/www"; chmod 644 "$tmp/release.pub"; fresh; mkdir -p "$tmp/spool"
# Each server takes a port from the system and says which: a port picked beforehand can be gone.
python3 -I - "$tmp/daemon.port" "$tmp/health.json" <<'PY' &
import http.server, os, sys
told, health = sys.argv[1], sys.argv[2]
class Daemon(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/api/health":
            body = open(health, "rb").read()
        else:
            body = b'{"name":"owner"}' if self.headers.get("Cookie") == "oai_session=good" else b'{"name":null}'
        self.send_response(200); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
server = http.server.HTTPServer(("127.0.0.1", 0), Daemon)
with open(told + ".new", "w") as f: f.write(str(server.server_address[1]))
os.rename(told + ".new", told)
server.serve_forever()
PY
daemon_pid=$!
disown "$daemon_pid"
trap 'kill $daemon_pid 2>/dev/null; rm -rf "$tmp"' EXIT
for _ in $(seq 100); do [[ -s $tmp/daemon.port ]] && break; sleep 0.05; done
daemon=$(cat "$tmp/daemon.port")
"$update" serve --origin https://inbox.example --listen 127.0.0.1:0 --spool "$tmp/spool" --key "$tmp/release.pub" \
  --releases "file://$tmp/www" --base "$tmp/base" --db "$tmp/console.sqlite" --health "http://127.0.0.1:$daemon/api/health" --wait 0 > "$tmp/serve.log" &
serve_pid=$!
disown "$serve_pid"
trap 'kill $daemon_pid $serve_pid 2>/dev/null; rm -rf "$tmp"' EXIT
for _ in $(seq 100); do grep -q '^listening on ' "$tmp/serve.log" && break; sleep 0.05; done
service=$(sed -n 's/^listening on 127\.0\.0\.1://p' "$tmp/serve.log")
[[ $service =~ ^[1-9][0-9]*$ ]] || { echo 'serve did not say where it listens' >&2; exit 1; }
web(){ curl -s -w ' %{http_code}' "$@"; }
at="http://127.0.0.1:$service/api/updates"
out=$(web "http://127.0.0.1:$service/health"); want '"status":"ok"'; want '"version":"1.0.0"'; want '"commit":null'; want ' 200'
out=$(web "$at"); want ' 401'
out=$(web -b oai_session=bad "$at"); want ' 401'
out=$(web -b oai_session=good "$at"); want '"update_available":true'; want '"latest":"1.1.0"'; want '"pending":false'; want ' 200'
ask(){ web -b "oai_session=$1" -H "Origin: $2" --data-binary "$3" "$at"; }
out=$(ask good https://evil.example '{"version":"1.1.0"}'); want ' 403'
out=$(web -b oai_session=good --data-binary '{"version":"1.1.0"}' "$at"); want ' 403'
out=$(ask bad https://inbox.example '{"version":"1.1.0"}'); want ' 401'
out=$(ask good https://inbox.example '{"version":"1.1.0; id"}'); want ' 400'
out=$(ask good https://inbox.example '{"version":"1.1.0","base":"/"}'); want ' 400'
out=$(ask good https://inbox.example "$(printf 'x%.0s' {1..600})"); want ' 413'
[[ ! -e $tmp/spool/request ]]
out=$(ask good https://inbox.example '{"version":"1.1.0"}'); want ' 202'; [[ $(cat "$tmp/spool/request") == 1.1.0 ]]
out=$(ask good https://inbox.example '{"version":"1.1.0"}'); want ' 409'
out=$(run apply --spool "$tmp/spool"); want 'updated 1.0.0 to 1.1.0'; serving 1.1.0; [[ ! -e $tmp/spool/request ]]
out=$(web "http://127.0.0.1:$service/health"); want '"commit":"aaaa'; want '"released_at":"2026-12-26T'
out=$(web -b oai_session=good "$at"); want '"result":"updated"'; want '"update_available":false'
# The root half trusts nothing in the spool.
echo untouched > "$tmp/target"; ln -s "$tmp/target" "$tmp/spool/request"
out=$(run apply --spool "$tmp/spool" 2>&1) && exit 1; want 'not a regular file'; [[ ! -e $tmp/spool/request && $(cat "$tmp/target") == untouched ]]
printf '1.1.0 --base /' > "$tmp/spool/request"; out=$(run apply --spool "$tmp/spool" 2>&1) && exit 1; want 'not a version'
# A second Origin header is not the console's.
out=$(web -b oai_session=good -H 'Origin: https://inbox.example' -H 'Origin: https://evil.example' --data-binary '{"version":"1.1.0"}' "$at"); want ' 403'
# Whoever can write the spool may ask for a newer signed release, and nothing older: no session is involved.
fresh; rm -f "$tmp/spool/"*; printf '1.1.0' > "$tmp/spool/request"; out=$(run apply --spool "$tmp/spool"); want 'updated 1.0.0 to 1.1.0'
grep -q '"error":null' "$tmp/base/apply.json"
printf '1.0.0' > "$tmp/spool/request"; out=$(run apply --spool "$tmp/spool" 2>&1) && exit 1; want 'is older than'; serving 1.1.0
out=$(web -b oai_session=good "$at"); want '"version":"1.0.0"'; want 'is older than'
# Twenty runs are kept and served newest first, also when the check itself fails.
fresh; python3 -I -c 'import json; print(json.dumps([{"run":str(n),"from":"0.0.%d"%n,"to":"1.0.0","result":"updated","at":n} for n in range(1,21)]))' > "$tmp/base/history.json"
out=$(run update); want 'updated 1.0.0 to 1.1.0'
listed(){ curl -s -b oai_session=good "$at" | python3 -I -c 'import json,sys; h=json.load(sys.stdin)["history"]; assert not any("run" in e for e in h); print(len(h), h[0]["from"], h[1]["from"], h[-1]["from"])'; }
[[ $(listed) == '20 1.0.0 0.0.20 0.0.2' ]]
mv "$tmp/www/latest" "$tmp/latest.away"
out=$(web -b oai_session=good "$at"); want ' 502'; [[ $(listed) == '20 1.0.0 0.0.20 0.0.2' ]]
mv "$tmp/latest.away" "$tmp/www/latest"
# A run whose updater died shows as interrupted before another begins, but not while a lock is held.
fresh; printf '[{"run":"gone","from":"1.0.0","to":"1.1.0","result":"started","at":1}]' > "$tmp/base/history.json"
shown(){ curl -s -b oai_session=good "$at" | python3 -I -c 'import json,sys; print(",".join(e["result"] for e in json.load(sys.stdin)["history"]))'; }
[[ $(shown) == interrupted ]]
for held in update.lock install.lock; do
  python3 -I -c 'import fcntl,sys,time; f=open(sys.argv[1],"a"); fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True); time.sleep(2)' "$tmp/base/$held" > "$tmp/held" &
  holder=$!
  until grep -q held "$tmp/held" 2>/dev/null; do sleep 0.05; done
  [[ $(shown) == started ]]
  wait "$holder"; rm "$tmp/held"; [[ $(shown) == interrupted ]]
done
[[ $(remembered) == '1.0.0>1.1.0 started' ]]
# A lock that cannot be looked at may be held.
ln -sfn install.lock "$tmp/base/install.lock"; [[ $(shown) == started ]]
rm "$tmp/base/install.lock"; [[ $(shown) == interrupted ]]
# A busy updater or installer does not lose the request: it is taken once both are free.
for held in update.lock install.lock; do
  fresh; printf '1.1.0' > "$tmp/spool/request"
  python3 -I -c 'import fcntl,sys,time; f=open(sys.argv[1],"a"); fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True); time.sleep(2)' "$tmp/base/$held" > "$tmp/held" &
  holder=$!
  until grep -q held "$tmp/held" 2>/dev/null; do sleep 0.05; done
  run apply --spool "$tmp/spool" > "$tmp/applied" 2>&1 & applying=$!
  sleep 1; [[ -f $tmp/spool/request ]] || { echo "claimed while $held was held" >&2; exit 1; }
  wait "$applying"; grep -q 'updated 1.0.0 to 1.1.0' "$tmp/applied"; wait "$holder"; rm "$tmp/held"
done
[[ -z $(ls "$tmp/spool") ]]
fresh; rm -f "$tmp/contended" "$tmp/taken"; printf '1.1.0' > "$tmp/spool/request"
out=$(FAKE=contended run apply --spool "$tmp/spool"); want 'updated 1.0.0 to 1.1.0'; [[ -e $tmp/contended && -z $(ls "$tmp/spool") ]]
grep -q '"state":"done"' "$tmp/base/apply.json"
[[ $(remembered) == '1.0.0>1.1.0 interrupted,1.0.0>1.1.0 updated' ]]
# A run whose updater died is not left as started once another begins.
fresh; printf '[{"run":"gone","from":"0.9.0","to":"1.0.0","result":"started","at":1}]' > "$tmp/base/history.json"
out=$(run update); want 'updated 1.0.0 to 1.1.0'; [[ $(remembered) == '0.9.0>1.0.0 interrupted,1.0.0>1.1.0 updated' ]]
# Interrupted after the claim: it is still pending, no second request is taken, and apply resumes it.
fresh; printf '1.1.0' > "$tmp/spool/claim"
out=$(web -b oai_session=good "$at"); want '"pending":true'
out=$(ask good https://inbox.example '{"version":"1.1.0"}'); want ' 409'
out=$(run apply --spool "$tmp/spool"); want 'updated 1.0.0 to 1.1.0'; [[ -z $(ls "$tmp/spool") ]]
# The updater died after the switch: the resumed request finds its version serving, and closes the
# run in the history while the update record still allows a rollback.
fresh; out=$(run update); sed -i.bak 's/"result":"updated"/"result":"started"/' "$tmp/base/update-state.json" "$tmp/base/history.json"
[[ $(remembered) == '1.0.0>1.1.0 started' ]]; printf '1.1.0' > "$tmp/spool/claim"
out=$(run apply --spool "$tmp/spool"); want 'already serving'; [[ $(remembered) == '1.0.0>1.1.0 interrupted' && -z $(ls "$tmp/spool") ]]
grep -q '"result":"started"' "$tmp/base/update-state.json"
out=$("$update" serve --origin https://inbox.example --listen 0.0.0.0:1 2>&1) && exit 1; want 'loopback only'
echo 'update flow checks passed'
