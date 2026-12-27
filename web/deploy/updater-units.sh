#!/usr/bin/env bash
# updater-units.sh: after an installer has activated a release, install or remove the units of
# openagentinbox-update for it. The paths can be overridden for tests only.
set -euo pipefail
# Whether the binary starts here at all: it may need a newer C library than this host has.
runs(){ local said; [[ -x $1 ]] || return 1; said=$("$1" 2>&1) || true; [[ $said == *'openagentinbox-update'* && $said == *usage* ]]; }
# `updater-units.sh runs BINARY` answers that question alone.
if [[ ${1:-} == runs ]]; then runs "$2"; exit; fi
base=${UPDATER_BASE:-/opt/openagentinbox}
units=${UPDATER_UNITS:-/etc/systemd/system}
spool=${UPDATER_SPOOL:-/var/lib/openagentinbox-update}
owner=${UPDATER_OWNER:-openagentinbox}
binary=$base/active/openagentinbox-update
if ! runs "$binary"; then
  [[ ! -e $binary ]] || echo "$binary does not run on this host (it needs a newer C library); upgrading from Settings stays unavailable." >&2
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
# A claim left by an interrupted apply is taken up again.
PathExists=$spool/claim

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
# A claim left behind starts this again: not sooner than a minute after a failure.
ExecStopPost=/bin/sh -c '[ "\$\$SERVICE_RESULT" = success ] || sleep 60'
UNIT
systemctl daemon-reload
systemctl enable openagentinbox-updates.service openagentinbox-apply.path
# The service takes up the new binary; an apply that is running this is left to finish.
systemctl restart openagentinbox-updates.service
systemctl start openagentinbox-apply.path
