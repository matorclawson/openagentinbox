#!/usr/bin/env bash
# switch-back.sh itself needs a disposable root host, so this checks only its INBOX_ADDED_SCHEMA
# pattern, taken from the script: every kind of name the daemon creates must be accepted.
set -euo pipefail
cd "$(dirname "$0")"
line=$(grep -F '[[ $entry =~ ' switch-back.sh)
pattern=${line#*=~ }
pattern=${pattern%% ]]*}
digest=$(printf '0%.0s' {1..64})
for name in table:archived_boxes index:sqlite_autoindex_archived_boxes_1 trigger:forget_count_reader \
  trigger:fence_agents_INSERT trigger:fence_agents_UPDATE trigger:fence_agents_DELETE; do
  [[ $name:$digest =~ $pattern ]] || { echo "switch-back.sh refuses $name" >&2; exit 1; }
done
for entry in "trigger:two words:$digest" "trigger:x;y:$digest" "other:name:$digest" "table:name:${digest}0"; do
  [[ ! $entry =~ $pattern ]] || { echo "switch-back.sh accepts $entry" >&2; exit 1; }
done
echo 'switch-back names: ok'
