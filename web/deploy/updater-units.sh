#!/usr/bin/env bash
# updater-units.sh: after an installer has activated a release, install or remove the units of
# openagentinbox-update for it. The paths can be overridden for tests only.
set -euo pipefail
base=${UPDATER_BASE:-/opt/openagentinbox}
units=${UPDATER_UNITS:-/etc/systemd/system}
spool=${UPDATER_SPOOL:-/var/lib/openagentinbox-update}
owner=${UPDATER_OWNER:-openagentinbox}
binary=$base/active/openagentinbox-update
if [[ ! -x $binary ]]; then
  # This release has no updater for this machine: leave nothing that would fail to start.
  if [[ -e $units/openagentinbox-updates.service ]]; then
    systemctl disable --now openagentinbox-updates.service openagentinbox-apply.path || true
    rm -f "$units/openagentinbox-updates.service" "$units/openagentinbox-apply.path" "$units/openagentinbox-apply.service"
    systemctl daemon-reload
  fi
  exit 0
fi
install -d -m 0700 -o "$owner" -g "$owner" "$spool"
write(){ cat > "$units/$1.next"; chmod 0644 "$units/$1.next"; mv -f "$units/$1.next" "$units/$1"; }
write openagentinbox-updates.service <<UNIT
[Unit]
Description=OpenAgentInbox update status and requests
After=network.target openagentinbox.service

[Service]
Type=simple
User=$owner
Group=$owner
EnvironmentFile=/etc/openagentinbox/origin.env
ExecStart=$binary serve --origin \${INBOX_ORIGIN} --spool $spool
Restart=on-failure
RestartSec=3
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes
ProtectHome=yes
ProtectSystem=strict
ReadWritePaths=$spool

[Install]
WantedBy=multi-user.target
UNIT
write openagentinbox-apply.path <<UNIT
[Unit]
Description=Watch for an OpenAgentInbox upgrade request

[Path]
PathExists=$spool/request

[Install]
WantedBy=multi-user.target
UNIT
# Root, and unsandboxed: it runs the verified installer.
write openagentinbox-apply.service <<UNIT
[Unit]
Description=Apply a requested OpenAgentInbox upgrade

[Service]
Type=oneshot
ExecStart=$binary apply --spool $spool
TimeoutStartSec=30min
UNIT
systemctl daemon-reload
systemctl enable openagentinbox-updates.service openagentinbox-apply.path
# The service takes up the new binary; an apply that is running this is left to finish.
systemctl restart openagentinbox-updates.service
systemctl start openagentinbox-apply.path
