# The legacy alias keeps existing drop-ins and old operational commands working.
service=ac.zeo.openagentinbox.daemon.service
legacy_service=openagentinbox.service
unit_dir=/etc/systemd/system

# Call under the installer lock, with the old service stopped and a saved copy of
# its unit. Atomically replace the old unit with an alias of the canonical unit.
link_legacy_unit(){
  local target=${1:-$service} stage
  stage=$(mktemp -d "$unit_dir/.openagentinbox.XXXXXXXX") || return
  if ! ln -s "$target" "$stage/$legacy_service" ||
     ! mv -Tf "$stage/$legacy_service" "$unit_dir/$legacy_service"; then
    rm -rf -- "$stage"
    return 1
  fi
  rmdir "$stage"
}
