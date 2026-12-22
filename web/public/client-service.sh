#!/usr/bin/env bash
# Register one watcher per OS user and private profile.
set -euo pipefail
umask 077
action=${1:-start}
bin=${INBOX_BIN_DIR:-"$HOME/.local/bin"}/openagentinbox-client
profile=${OPENAGENTINBOX_PROFILE:-"$HOME/.config/openagentinbox/agent.json"}
case "$profile" in /*) ;; *) echo 'Use an absolute profile path' >&2; exit 2;; esac
[[ $action == start || $action == stop || $action == status ]] || exit 2
platform=$(uname -s)
case "$platform" in
 Darwin) hash=$(printf %s "$profile" | shasum -a 256);;
 Linux) hash=$(printf %s "$profile" | sha256sum);;
 *) exit 2;;
esac
label="ac.zeo.openagentinbox.watch.${hash:0:16}"
legacy="org.openagentinbox.watch.${hash:0:16}"
if [[ $platform == Darwin ]]; then
 definitions="$HOME/Library/LaunchAgents"
 suffix=.plist
else
 definitions="$HOME/.config/systemd/user"
 suffix=.service
fi
legacy_path="$definitions/$legacy$suffix"
if [[ $action == start && -f $legacy_path ]]; then
 if [[ -e $definitions/$label$suffix || -L $definitions/$label$suffix ]]; then
   echo "Both watcher definitions exist. Resolve the duplicate definitions before migrating." >&2
   exit 1
 fi
 if [[ $platform == Darwin ]]; then
   [[ $(plutil -extract Label raw -o - "$legacy_path") == "$legacy" &&
      $(plutil -extract ProgramArguments.0 raw -o - "$legacy_path") == "$HOME/.local/share/openagentinbox-client/$legacy" ]] || {
     echo "Unexpected watcher definition at $legacy_path" >&2
     exit 1
   }
 else
   grep -Fxq "Description=OpenAgentInbox remote watcher" "$legacy_path" &&
   grep -Fxq "ExecStart=\"%h/.local/share/openagentinbox-client/$legacy\"" "$legacy_path" || {
     echo "Unexpected watcher definition at $legacy_path" >&2
     exit 1
   }
 fi
fi
if [[ $action != start && ! -f $definitions/$label$suffix && -f $legacy_path ]]; then
 label=$legacy
fi

# Place paths in a private wrapper using Bash's shell quoting.
wrapper="$HOME/.local/share/openagentinbox-client/$label"
if [[ $action == start ]]; then
 [[ -f $profile && -x $bin ]] || { echo 'Install the client and enroll first.' >&2; exit 1; }
 mkdir -p "$(dirname "$wrapper")"
 tmp=$(mktemp "$wrapper.XXXXXXXX")
 printf '#!/bin/bash\nexport OPENAGENTINBOX_PROFILE=%q\nexec %q watch\n' "$profile" "$bin" > "$tmp"
 chmod 700 "$tmp"; mv -f "$tmp" "$wrapper"
fi
if [[ $platform == Darwin ]]; then
 plist="$definitions/$label.plist"
 domain="gui/$(id -u)"
 case "$action" in
 start)
 mkdir -p "$(dirname "$plist")"
 plutil -create xml1 "$plist.tmp"
 plutil -insert Label -string "$label" "$plist.tmp"
 plutil -insert ProgramArguments -xml '<array/>' "$plist.tmp"
 plutil -insert ProgramArguments.0 -string "$wrapper" "$plist.tmp"
 plutil -insert RunAtLoad -bool true "$plist.tmp"
 plutil -insert KeepAlive -bool true "$plist.tmp"
 plutil -insert ThrottleInterval -integer 30 "$plist.tmp"
 if [[ -f $legacy_path ]]; then
   if launchctl print "$domain/$label" >/dev/null 2>&1; then
     rm -f "$plist.tmp"
     echo "The canonical watcher is already loaded. Resolve the duplicate jobs before migrating." >&2
     exit 1
   fi
   legacy_active=0
   if launchctl print "$domain/$legacy" >/dev/null 2>&1; then
     launchctl bootout "$domain/$legacy"
     legacy_active=1
   fi
   if ! mv -f "$plist.tmp" "$plist" ||
      ! launchctl bootstrap "$domain" "$plist" ||
      ! rm -f "$legacy_path"; then
     if launchctl print "$domain/$label" >/dev/null 2>&1 &&
        ! launchctl bootout "$domain/$label"; then
       echo "Could not stop $label. Kept both watcher definitions for recovery." >&2
       exit 1
     fi
     rm -f "$plist" "$plist.tmp"
     if (( legacy_active )); then launchctl bootstrap "$domain" "$legacy_path"; fi
     exit 1
   fi
   exit 0
 fi
 mv -f "$plist.tmp" "$plist"
 launchctl print "$domain/$label" >/dev/null 2>&1 || launchctl bootstrap "$domain" "$plist";;
 status) launchctl print "$domain/$label";;
 stop) launchctl bootout "$domain/$label"; rm -f "$plist";;
 esac
else
 unit="$definitions/$label.service"
 case "$action" in
 start)
 mkdir -p "$(dirname "$unit")"
 cat > "$unit.tmp" <<UNIT
[Unit]
Description=OpenAgentInbox remote watcher
[Service]
ExecStart="%h/.local/share/openagentinbox-client/$label"
Restart=on-failure
RestartSec=30
[Install]
WantedBy=default.target
UNIT
 if [[ -f $legacy_path ]]; then
   legacy_enabled=0; legacy_active=0
   systemctl --user is-enabled --quiet "$legacy.service" && legacy_enabled=1
   systemctl --user is-active --quiet "$legacy.service" && legacy_active=1
   if ! systemctl --user disable --now "$legacy.service" ||
      ! mv -f "$unit.tmp" "$unit" || ! systemctl --user daemon-reload ||
      ! systemctl --user enable --now "$label.service" ||
      ! rm -f "$legacy_path"; then
     if [[ -f $unit ]] && ! systemctl --user disable --now "$label.service"; then
       echo "Could not stop $label. Kept both watcher definitions for recovery." >&2
       exit 1
     fi
     rm -f "$unit" "$unit.tmp"
     systemctl --user daemon-reload
     if (( legacy_enabled )); then systemctl --user enable "$legacy.service"; fi
     if (( legacy_active )); then systemctl --user start "$legacy.service"; fi
     exit 1
   fi
   systemctl --user daemon-reload
   exit 0
 fi
 mv -f "$unit.tmp" "$unit"
 systemctl --user daemon-reload; systemctl --user enable --now "$label.service";;
 status) systemctl --user status "$label.service";;
 stop) systemctl --user disable --now "$label.service";;
 esac
fi
