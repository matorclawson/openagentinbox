#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
verify=$PWD/scripts/verify-binary-identity.sh
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
commit=0123456789abcdef0123456789abcdef01234567
cat > "$work/binary" <<'FAKE'
#!/usr/bin/env bash
[[ $# == 1 && $1 == --version ]] || exit 2
printf '%s\n' "$FIXTURE_IDENTITY"
FAKE
chmod +x "$work/binary"
export FIXTURE_IDENTITY="openagentinboxd 1.2.3 ($commit, linux/arm64)"
bash "$verify" "$work/binary" openagentinboxd 1.2.3 "$commit" linux/arm64 >/dev/null
if bash "$verify" "$work/binary" openagentinboxd 1.2.4 "$commit" linux/arm64 >/dev/null 2>&1; then exit 1; fi
if bash "$verify" "$work/binary" openagentinboxd 1.2.3 1123456789abcdef0123456789abcdef01234567 linux/arm64 >/dev/null 2>&1; then exit 1; fi
if bash "$verify" "$work/binary" openagentinboxd 1.2.3 "$commit" linux/amd64 >/dev/null 2>&1; then exit 1; fi
if bash "$verify" "$work/binary" openagentinbox-client 1.2.3 "$commit" linux/arm64 >/dev/null 2>&1; then exit 1; fi
# A bare name would be checked relative to cwd but invoked through PATH.
if (cd "$work" && PATH="$work:$PATH" bash "$verify" binary openagentinboxd 1.2.3 "$commit" linux/arm64 >/dev/null 2>&1); then exit 1; fi
ln -s "$work/binary" "$work/link"
if bash "$verify" "$work/link" openagentinboxd 1.2.3 "$commit" linux/arm64 >/dev/null 2>&1; then exit 1; fi
echo 'verify-binary-identity: ok'
