#!/usr/bin/env bash
set -euo pipefail
out=${1:?expected static UI directory}/clients
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."
version=${INBOX_RELEASE_VERSION:-dev}
commit=${INBOX_RELEASE_COMMIT:-unknown}
[[ $version =~ ^[0-9A-Za-z.+-]+$ && $commit =~ ^[0-9A-Za-z]+$ ]] || { echo 'invalid build identity' >&2; exit 2; }
ldflags="-s -w -buildid= -X github.com/rodriveracom/openagentinbox/internal/buildinfo.Version=$version -X github.com/rodriveracom/openagentinbox/internal/buildinfo.Commit=$commit"
for target in linux-arm64 linux-amd64 darwin-arm64; do
  (CGO_ENABLED=0 GOOS=${target%-*} GOARCH=${target#*-} go build -trimpath -ldflags="$ldflags" -o "$out/$target" ./cmd/openagentinbox-client)
done
(cd "$out"; for target in linux-* darwin-*; do shasum -a 256 "$target"; done > SHA256SUMS)
