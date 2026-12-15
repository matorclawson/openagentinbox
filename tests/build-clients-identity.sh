#!/usr/bin/env bash
# Check identity and target propagation without executing a compiled binary.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/bin" "$work/out"
cat > "$work/bin/go" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
printf '%s/%s %s\n' "$GOOS" "$GOARCH" "$*" >> "$CALLS"
while (($#)); do
  if [[ $1 == -o ]]; then printf 'fixture\n' > "$2"; exit 0; fi
  shift
done
exit 1
FAKE
chmod +x "$work/bin/go"
export PATH="$work/bin:$PATH" CALLS="$work/calls"
export INBOX_RELEASE_VERSION=1.2.3 INBOX_RELEASE_COMMIT=abc123
bash scripts/build-clients.sh "$work/out"
[[ $(wc -l < "$CALLS" | tr -d ' ') == 3 ]]
for target in linux/arm64 linux/amd64 darwin/arm64; do
  line=$(grep -F "$target " "$CALLS")
  [[ $line == *'internal/buildinfo.Version=1.2.3'* && $line == *'internal/buildinfo.Commit=abc123'* ]]
done
rm "$CALLS"
if INBOX_RELEASE_COMMIT='bad value' bash scripts/build-clients.sh "$work/out" >/dev/null 2>&1; then exit 1; fi
[[ ! -e $CALLS ]]
echo 'build-clients-identity: ok'
