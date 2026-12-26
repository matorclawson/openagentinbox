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
echo 'release signature checks passed'
