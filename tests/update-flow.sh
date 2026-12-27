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
[[ $(cat "$tmp/base/active/openagentinboxd") == 1.0.0 ]]
out=$(run update); want 'updated 1.0.0 to 1.1.0'; serving 1.1.0
out=$(run update); want '1.1.0 is already serving'
out=$(run update --to 1.0.0 2>&1) && exit 1; want 'is older than'
out=$(run rollback); want 'switched back to 1.0.0'; serving 1.0.0; [[ $(mail) == 1 ]]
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
echo 'update flow checks passed'
