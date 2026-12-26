#!/usr/bin/env bash
# A release written by release-manifest.py and signed by sign-release.mjs passes the Rust verifier,
# and any change to it does not. Keys are made here and thrown away.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
update=${1:?path to openagentinbox-update}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
node -e '
const { generateKeyPairSync } = require("node:crypto"), { writeFileSync } = require("node:fs")
for (const name of ["release", "other"]) {
  const k = generateKeyPairSync("ed25519")
  writeFileSync(process.argv[1] + "/" + name + ".pem", k.privateKey.export({ type: "pkcs8", format: "pem" }))
  writeFileSync(process.argv[1] + "/" + name + ".pub", k.publicKey.export({ type: "spki", format: "pem" }))
}' "$tmp"
mkdir "$tmp/built"
echo 'installer' > "$tmp/built/openagentinbox-install-1.2.3.sh"
python3 -I - "$repo" "$tmp/built" <<'PY'
import importlib.util, os, sys
spec = importlib.util.spec_from_file_location("m", os.path.join(sys.argv[1], "scripts/release-manifest.py"))
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
m.write_manifest(sys.argv[2], "1.2.3", "a" * 40, 1798249271)
PY
node "$repo/scripts/sign-release.mjs" "$tmp/built" "$tmp/release.pem"
"$update" verify "$tmp/built" --key "$tmp/release.pub" | grep -F "verified 1.2.3 at $(printf 'a%.0s' {1..40}), released 2026-12-26T"
refused(){
  local why=$1 key=${2:-release}
  if out=$("$update" verify "$tmp/case" --key "$tmp/$key.pub" 2>&1); then echo "accepted: $why" >&2; exit 1; fi
  grep -qF -- "$why" <<<"$out" || { echo "wanted '$why', got: $out" >&2; exit 1; }
}
fresh(){ rm -rf "$tmp/case"; cp -R "$tmp/built" "$tmp/case"; }
fresh; refused 'MANIFEST.json: the signature does not verify' other
fresh; echo ' ' >> "$tmp/case/MANIFEST.json"; refused 'MANIFEST.json: the signature does not verify'
fresh; echo x >> "$tmp/case/openagentinbox-install-1.2.3.sh"; refused 'the SHA-256 does not match'
fresh; cp "$tmp/case/MANIFEST.json.sig" "$tmp/case/openagentinbox-install-1.2.3.sh.sig"; refused 'sh: the signature does not verify'
for missing in MANIFEST.json.sig openagentinbox-install-1.2.3.sh.sig openagentinbox-install-1.2.3.sh; do
  fresh; rm "$tmp/case/$missing"; refused "$missing"
done
# The signer refuses a manifest the verifier would refuse, and writes no signature.
while IFS='|' read -r from to; do
  fresh; rm "$tmp/case/"*.sig; echo untouched > "$tmp/outside"
  sed -i.bak "s|$from|$to|g" "$tmp/case/MANIFEST.json"
  if node "$repo/scripts/sign-release.mjs" "$tmp/case" "$tmp/release.pem" >/dev/null 2>&1; then echo "signed with $to" >&2; exit 1; fi
  if compgen -G "$tmp/case/*.sig" >/dev/null || [[ -e $tmp/outside.sig ]]; then echo "wrote a signature with $to" >&2; exit 1; fi
done <<'CASES'
"file": "openagentinbox-install-1.2.3.sh"|"file": "../outside"
"sig_file": "openagentinbox-install-1.2.3.sh.sig"|"sig_file": "../outside.sig"
"product": "openagentinbox"|"product": "other"
zeo.release-manifest/v1|zeo.release-manifest/v2
"version": "1.2.3"|"version": "1.2"
"linux-arm64"|"darwin-arm64"
CASES
# Nor a second spelling of a member, a linked installer, or a signature written through a link.
fresh; rm "$tmp/case/"*.sig; sed -i.bak 's|"product": "openagentinbox",|&\n  "product": "openagentinbox",|' "$tmp/case/MANIFEST.json"
if node "$repo/scripts/sign-release.mjs" "$tmp/case" "$tmp/release.pem" >/dev/null 2>&1; then echo 'signed a duplicate member' >&2; exit 1; fi
fresh; mv "$tmp/case/openagentinbox-install-1.2.3.sh" "$tmp/real"; ln -s "$tmp/real" "$tmp/case/openagentinbox-install-1.2.3.sh"
if node "$repo/scripts/sign-release.mjs" "$tmp/case" "$tmp/release.pem" >/dev/null 2>&1; then echo 'signed a linked installer' >&2; exit 1; fi
refused 'not a regular file'
fresh; rm "$tmp/case/openagentinbox-install-1.2.3.sh"; mkfifo "$tmp/case/openagentinbox-install-1.2.3.sh"
if node "$repo/scripts/sign-release.mjs" "$tmp/case" "$tmp/release.pem" >/dev/null 2>&1; then echo 'signed a pipe' >&2; exit 1; fi
refused 'not a regular file'
fresh; echo untouched > "$tmp/outside"; ln -sf "$tmp/outside" "$tmp/case/MANIFEST.json.sig"
node "$repo/scripts/sign-release.mjs" "$tmp/case" "$tmp/release.pem" >/dev/null
[[ $(cat "$tmp/outside") == untouched && ! -L $tmp/case/MANIFEST.json.sig ]] || { echo 'wrote through a link' >&2; exit 1; }
# Signed by the release key all the same, the verifier refuses duplicates, and reads nothing oversized or odd.
resign(){ node -e 'const c=require("node:crypto"),f=require("node:fs")
  f.writeFileSync(process.argv[1]+".sig", c.sign(null, f.readFileSync(process.argv[1]), c.createPrivateKey(f.readFileSync(process.argv[2]))).toString("base64")+"\n")' "$tmp/case/MANIFEST.json" "$tmp/release.pem"; }
for member in '"product": "openagentinbox",' '"linux-amd64": {"file": "x"},'; do
  fresh
  case $member in
    '"product"'*) sed -i.bak "s|\"product\": \"openagentinbox\",|&$member|" "$tmp/case/MANIFEST.json";;
    *) sed -i.bak "s|\"artifacts\": {|&$member|" "$tmp/case/MANIFEST.json";;
  esac
  resign; refused 'duplicate member'
done
fresh; head -c 70000 /dev/zero >> "$tmp/case/MANIFEST.json"; refused 'larger than 65536 bytes'
fresh; head -c 2000 /dev/zero >> "$tmp/case/MANIFEST.json.sig"; refused 'larger than 1024 bytes'
fresh; rm "$tmp/case/MANIFEST.json"; mkfifo "$tmp/case/MANIFEST.json"; refused 'not a regular file'
echo 'release signature checks passed'
