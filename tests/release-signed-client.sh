#!/usr/bin/env bash
# The signed macOS client goes in only when it was signed from exactly the client this build
# made, what goes in is the file that was named, and it is an arm64 executable whose signature
# verifies. A stand-in for codesign answers here, so this shows what is asked of it and what a
# refusal does, not that any real signature is good. Writes only to a temporary directory.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf -- "$work"' EXIT
fail(){ echo "FAIL: $*" >&2; exit 1; }
digest(){ shasum -a 256 < "$1" | cut -d' ' -f1; }
mkdir "$work/clients"
echo built > "$work/clients/darwin-arm64"; echo other > "$work/clients/linux-arm64"
(cd "$work/clients"; for name in linux-* darwin-*; do shasum -a 256 "$name"; done > SHA256SUMS)
header(){ printf '\317\372\355\376\014\000\000\001\000\000\000\000\002\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000'; }
{ header; echo signed; } > "$work/signed"
echo 'not an executable' > "$work/text"
mkdir "$work/bin"
# The production script uses the system verifier; only this private copy is redirected.
grep -qF '/usr/bin/codesign --verify' scripts/use-signed-client.sh || fail 'system verifier not pinned'
sed "s|/usr/bin/codesign|$work/bin/codesign|g" scripts/use-signed-client.sh > "$work/use-signed-client.sh"
printf '#!/bin/sh\necho "$*" >> "%s/asked"\n[ ! -e "%s/bad" ]\n' "$work" "$work" > "$work/bin/codesign"
chmod 755 "$work/bin/codesign"
unsigned=$(digest "$work/clients/darwin-arm64"); signed=$(digest "$work/signed")
run(){ env -u INBOX_SIGNED_CLIENT -u INBOX_SIGNED_CLIENT_SHA256 -u INBOX_UNSIGNED_CLIENT_SHA256 PATH="$work/bin:$PATH" "$@" bash "$work/use-signed-client.sh" "$work/clients"; }
state(){ (cd "$work/clients"; cat darwin-arm64 SHA256SUMS); }
before=$(state)
# A hostile PATH must not redirect the unmodified production script to the fake verifier.
printf '#!/bin/sh\necho called > "%s/tool-called"\nexit 1\n' "$work" > "$work/bin/shasum"
chmod 755 "$work/bin/shasum"
if env PATH="$work/bin:$PATH" INBOX_SIGNED_CLIENT="$work/signed" INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned" bash scripts/use-signed-client.sh "$work/clients" >/dev/null 2>&1; then
  fail 'unmodified script accepted synthetic file'
fi
[[ ! -e $work/asked ]] || fail 'unmodified script invoked PATH verifier'
[[ ! -e $work/tool-called ]] || fail 'unmodified script invoked PATH digest tool'
rm "$work/bin/shasum"
echo built > "$work/clients/darwin-arm64"
run >/dev/null || fail 'nothing asked for'
refused(){ local why=$1; shift; ! run "$@" >/dev/null 2>&1 || fail "accepted: $why"; }
refused 'a file alone' INBOX_SIGNED_CLIENT="$work/signed"
refused 'no file' INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
refused 'signed from another build' INBOX_SIGNED_CLIENT="$work/signed" INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$signed"
refused 'an unsigned file' INBOX_SIGNED_CLIENT="$work/clients/darwin-arm64" INBOX_SIGNED_CLIENT_SHA256="$unsigned" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
[[ $(state) == "$before" ]] || fail 'a refusal changed the clients'
ln -s signed "$work/link"
refused 'a link' INBOX_SIGNED_CLIENT="$work/link" INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
# A wrong digest for the file stops the build; what was copied is never packaged.
refused 'another file than named' INBOX_SIGNED_CLIENT="$work/signed" INBOX_SIGNED_CLIENT_SHA256="$unsigned"x INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
echo built > "$work/clients/darwin-arm64"
[[ ! -e $work/asked ]] || fail 'verified something that was refused earlier'
refused 'bytes that are no executable' INBOX_SIGNED_CLIENT="$work/text" INBOX_SIGNED_CLIENT_SHA256="$(digest "$work/text")" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
echo built > "$work/clients/darwin-arm64"
printf '\317\372\355\376\014\000\000\001' > "$work/truncated"
refused 'truncated Mach-O header' INBOX_SIGNED_CLIENT="$work/truncated" INBOX_SIGNED_CLIENT_SHA256="$(digest "$work/truncated")" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
echo built > "$work/clients/darwin-arm64"
{ printf '\317\372\355\376\014\000\000\001\000\000\000\000\006\000\000\000'; printf '\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000'; } > "$work/dylib"
refused 'Mach-O dylib' INBOX_SIGNED_CLIENT="$work/dylib" INBOX_SIGNED_CLIENT_SHA256="$(digest "$work/dylib")" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
echo built > "$work/clients/darwin-arm64"
{ printf '\317\372\355\376\007\000\000\001\000\000\000\000\002\000\000\000'; printf '\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000'; } > "$work/x86"
refused 'Mach-O x86_64 executable' INBOX_SIGNED_CLIENT="$work/x86" INBOX_SIGNED_CLIENT_SHA256="$(digest "$work/x86")" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
echo built > "$work/clients/darwin-arm64"
header | head -c 31 > "$work/short-header"
refused '31-byte Mach-O header' INBOX_SIGNED_CLIENT="$work/short-header" INBOX_SIGNED_CLIENT_SHA256="$(digest "$work/short-header")" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
[[ ! -e $work/asked ]] || fail 'verified a rejected Mach-O header'
echo built > "$work/clients/darwin-arm64"
: > "$work/bad"
refused 'a signature that does not verify' INBOX_SIGNED_CLIENT="$work/signed" INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
grep -qF -- '--verify --strict -R=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6]' "$work/asked" || fail 'a Developer ID signature was not required'
grep -qF 'certificate leaf[subject.OU] = "4CY8NU24K8"' "$work/asked" || fail 'the authorized team was not required'
rm "$work/bad"
# With no verifier on the host, nothing is accepted.
echo built > "$work/clients/darwin-arm64"
mv "$work/bin/codesign" "$work/bin/codesign.saved"
refused 'a file nothing can verify' INBOX_SIGNED_CLIENT="$work/signed" INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned"
mv "$work/bin/codesign.saved" "$work/bin/codesign"
echo built > "$work/clients/darwin-arm64"
run INBOX_SIGNED_CLIENT="$work/signed" INBOX_SIGNED_CLIENT_SHA256="$signed" INBOX_UNSIGNED_CLIENT_SHA256="$unsigned" >/dev/null || fail 'the signed file'
cmp -s "$work/signed" "$work/clients/darwin-arm64" || fail 'the signed file is not in place'
(cd "$work/clients" && shasum -a 256 -c SHA256SUMS >/dev/null) || fail 'the client checksums were not rewritten'
grep -qFx 'bash "$src/scripts/use-signed-client.sh" "$stage/dist/ui/clients"' scripts/build-release.sh || fail 'the release build does not use the captured export'
echo 'release-signed-client: ok'
