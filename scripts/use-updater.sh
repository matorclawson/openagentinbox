#!/usr/bin/env bash
# use-updater.sh STAGE: put the Linux updater, built on an admitted Linux host with
# `make updater-release`, into the installer payload. Releases are built on macOS, which cannot
# build it. Both must be set:
#   INBOX_UPDATER_ARM64          the built file
#   INBOX_UPDATER_ARM64_SHA256   its digest
# With neither set the release carries no updater, and says so.
set -euo pipefail
die(){ echo "updater refused: $*" >&2; exit 2; }
stage=${1:?usage: use-updater.sh STAGE}
file=${INBOX_UPDATER_ARM64:-}; want=${INBOX_UPDATER_ARM64_SHA256:-}
if [[ -z $file$want ]]; then echo 'no updater in this release (INBOX_UPDATER_ARM64 is not set)'; exit 0; fi
[[ -n $file && -n $want ]] || die 'set INBOX_UPDATER_ARM64 and INBOX_UPDATER_ARM64_SHA256 together'
[[ -f $file && ! -L $file ]] || die "$file is not a regular file"
target=$stage/dist/linux-arm64/openagentinbox-update
mkdir -p "$(dirname "$target")"
# Copy first, then judge the copy, so that the bytes checked are the bytes packaged.
install -m 755 "$file" "$target"
digest=$(if command -v sha256sum >/dev/null; then sha256sum < "$target"; else shasum -a 256 < "$target"; fi)
[[ ${digest%% *} == "$want" ]] || { rm -f "$target"; die "$file does not have the digest $want"; }
# A 64-bit little-endian ELF for AArch64 (e_machine 183).
[[ $(head -c 6 "$target" | od -An -tx1 | tr -d ' \n') == 7f454c460201 && $(od -An -tx1 -j18 -N2 "$target" | tr -d ' \n') == b700 ]] ||
  { rm -f "$target"; die 'it is not a Linux AArch64 executable'; }
echo "updater $want packaged for linux-arm64"
