#!/usr/bin/env bash
# The updater's way into a release and onto a host: use-updater.sh takes only the named AArch64
# file, and updater-units.sh writes units for a release that has it and removes them otherwise.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
sum(){ if command -v sha256sum >/dev/null; then sha256sum < "$1"; else shasum -a 256 < "$1"; fi | cut -d' ' -f1; }
printf '\177ELF\2\1\1\0\0\0\0\0\0\0\0\0\2\0\267\0rest' > "$tmp/arm"
printf '\177ELF\2\1\1\0\0\0\0\0\0\0\0\0\2\0\076\0rest' > "$tmp/amd"
take(){ INBOX_UPDATER_ARM64=$1 INBOX_UPDATER_ARM64_SHA256=$2 bash "$repo/scripts/use-updater.sh" "$tmp/stage" 2>&1; }
packaged=$tmp/stage/dist/linux-arm64/openagentinbox-update
take '' '' | grep -q 'no updater'; [[ ! -e $packaged ]]
refused(){ if out=$(take "$1" "$2"); then echo "accepted: $out" >&2; exit 1; fi; grep -qF -- "$3" <<<"$out"; [[ ! -e $packaged ]]; }
refused "$tmp/arm" '' 'together'
refused "$tmp/arm" "$(sum "$tmp/amd")" 'does not have the digest'
refused "$tmp/amd" "$(sum "$tmp/amd")" 'not a Linux AArch64'
ln -s "$tmp/arm" "$tmp/link"; refused "$tmp/link" "$(sum "$tmp/arm")" 'not a regular file'
take "$tmp/arm" "$(sum "$tmp/arm")" >/dev/null; cmp "$tmp/arm" "$packaged"; [[ -x $packaged ]]

mkdir -p "$tmp/bin" "$tmp/units" "$tmp/base/active"
printf '#!/usr/bin/env bash\necho "$*" >> "%s"\n' "$tmp/systemctl.log" > "$tmp/bin/systemctl"; chmod +x "$tmp/bin/systemctl"
units(){ PATH=$tmp/bin:$PATH UPDATER_BASE=$tmp/base UPDATER_UNITS=$tmp/units UPDATER_SPOOL=$tmp/spool UPDATER_OWNER=$(id -un) bash "$repo/web/deploy/updater-units.sh"; }
# `install -g` wants a group named like the service's account.
if [[ $(id -un) == "$(id -gn)" ]] || getent group "$(id -un)" >/dev/null 2>&1; then :; else
  printf '#!/usr/bin/env bash\nmkdir -p "${@: -1}"\n' > "$tmp/bin/install"; chmod +x "$tmp/bin/install"; fi
units; [[ ! -e $tmp/units/openagentinbox-updates.service && ! -e $tmp/systemctl.log ]]
# One that cannot run here gets no units, and is reported.
cp "$packaged" "$tmp/base/active/openagentinbox-update"
units 2> "$tmp/err"; grep -q 'does not run on this host' "$tmp/err"; [[ -z $(ls "$tmp/units") && ! -e $tmp/systemctl.log ]]
printf '#!/usr/bin/env bash\necho "openagentinbox-update: usage: stand-in" >&2; exit 1\n' > "$tmp/base/active/openagentinbox-update"; units
grep -qF "ExecStart=$tmp/base/active/openagentinbox-update serve --origin \${INBOX_ORIGIN} --spool $tmp/spool" "$tmp/units/openagentinbox-updates.service"
grep -qF "PathExists=$tmp/spool/request" "$tmp/units/openagentinbox-apply.path"
grep -qF "PathExists=$tmp/spool/claim" "$tmp/units/openagentinbox-apply.path"
grep -qF "ExecStart=$tmp/base/active/openagentinbox-update apply --spool $tmp/spool" "$tmp/units/openagentinbox-apply.service"
if grep -q '^User=' "$tmp/units/openagentinbox-apply.service"; then echo 'apply must run as root' >&2; exit 1; fi
grep -q '^enable openagentinbox-updates.service openagentinbox-apply.path' "$tmp/systemctl.log"
rm "$tmp/base/active/openagentinbox-update"; units
[[ -z $(ls "$tmp/units") ]]; grep -q '^disable --now' "$tmp/systemctl.log"
echo 'release updater checks passed'
