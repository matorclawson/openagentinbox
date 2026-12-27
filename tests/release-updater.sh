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
grep -qF "ExecStopPost=/bin/sh -c '[ \"\$\$SERVICE_RESULT\" = success ] || sleep 60'" "$tmp/units/openagentinbox-apply.service"
if grep -q '^User=' "$tmp/units/openagentinbox-apply.service"; then echo 'apply must run as root' >&2; exit 1; fi
grep -q '^enable openagentinbox-updates.service openagentinbox-apply.path' "$tmp/systemctl.log"
rm "$tmp/base/active/openagentinbox-update"; units
[[ -z $(ls "$tmp/units") ]]; grep -q '^disable --now' "$tmp/systemctl.log"
for script in scripts/use-updater.sh web/deploy/updater-units.sh web/deploy/install-native.sh web/deploy/upgrade-native.sh; do bash -n "$repo/$script"; done
# What each installer does with the updater once the inbox is up, run as written.
block(){ sed -n "/# BEGIN $2\$/,/# END $2\$/p" "$repo/web/deploy/$1"; }
printf '#!/usr/bin/env bash\necho "openagentinbox-update: usage: stand-in" >&2; exit 1\n' > "$tmp/base/active/openagentinbox-update"
chmod +x "$tmp/base/active/openagentinbox-update"
setup(){ # installer, account for the units, extra assignments
  (export PATH=$tmp/bin:$PATH UPDATER_BASE=$tmp/base UPDATER_UNITS=$tmp/units UPDATER_SPOOL=$tmp/spool UPDATER_OWNER=$2
   set -euo pipefail; base=$tmp/base release=$tmp/base/active root=$repo src=$repo/web domain=inbox.example cfg=$tmp managed=$3 site=$tmp/published
   publish(){ cp "$1" "$2"; }
   eval "$(block install-native.sh write_site)"
   eval "$(block "$1" updater_setup)") 2>&1
}
out=$(setup upgrade-native.sh "$(id -un)" 0); grep -q 'route /api/updates and /health' <<<"$out"
if grep -q 'command not found' <<<"$out"; then echo "$out" >&2; exit 1; fi
mkdir -p "$tmp/tmpsite"; tmp_site=$tmp/published; rm -f "$tmp_site" "$tmp/updates.routed"
out=$(setup install-native.sh "$(id -un)" 1); [[ -e $tmp/updates.routed && ! -e $tmp_site ]]
out=$(setup install-native.sh "$(id -un)" 0); grep -q 'Also forward' <<<"$out"
# The units cannot be written: the managed site goes back to having no routes.
rm -f "$tmp/updates.routed" "$tmp/bin/install"; printf '#!/usr/bin/env bash\nexit 1\n' > "$tmp/bin/install"; chmod +x "$tmp/bin/install"
out=$(setup install-native.sh "$(id -un)" 1); grep -q 'could not be set up' <<<"$out"
grep -q 'reverse_proxy 127.0.0.1:4310' "$tmp_site"; if grep -q 4311 "$tmp_site"; then echo 'route left behind' >&2; exit 1; fi
[[ ! -e $tmp/updates.routed ]]
echo 'release updater checks passed'
