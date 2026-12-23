#!/usr/bin/env bash
# Enable the native staged updater with an operator-supplied trust root.
set -euo pipefail
umask 077
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[[ $EUID == 0 && $# == 1 && -f $1 && -d /run/systemd/system ]] || {
  echo 'Usage on a native systemd install: sudo bash INSTALLER --enable-upgrades RELEASE-PUBLIC-KEY.pem' >&2
  exit 2
}

base=/opt/openagentinbox
config=/etc/openagentinbox
units=/etc/systemd/system
label=ac.zeo.openagentinbox.upgrade-apply
src=$(cd "$(dirname "$0")" && pwd)
[[ -x $base/active/openagentinboxd && -f $units/openagentinbox.service ]] || {
  echo 'Install an OpenAgentInbox release with staged upgrade support first.' >&2
  exit 1
}
exec 9>"$base/install.lock"
flock -n 9 || { echo 'Another OpenAgentInbox installation is running.' >&2; exit 1; }

key=$(mktemp "$config/.release-signing.XXXXXXXX")
trap 'rm -f -- "$key"' EXIT
head -c 4097 -- "$1" > "$key"
"$base/active/openagentinboxd" validate-release-key "$key"
mv -Tf -- "$key" "$config/release-signing.pub"
for suffix in service path; do
  install -m 0644 "$src/$label.$suffix" "$units/$label.$suffix"
done
install -d -m 0755 "$units/openagentinbox.service.d"
printf '[Service]\nEnvironmentFile=%s/staged-upgrades.env\n' "$config" > "$units/openagentinbox.service.d/50-staged-upgrades.conf"
printf 'INBOX_STAGE_UPGRADES=1\n' > "$config/staged-upgrades.env"
systemctl daemon-reload
exec 9>&-
systemctl enable --now "$label.path"
echo 'Staged upgrades enabled. Restart openagentinbox.service to load the new settings.'
