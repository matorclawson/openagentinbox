#!/usr/bin/env bash
# Require the expected vVERSION tag to resolve to the exact release commit.
set -euo pipefail
repo=${1:?repository required}
version=${2:?version required}
commit=${3:?commit required}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$ ]] || { echo 'invalid release version' >&2; exit 2; }
actual=$(git -C "$repo" rev-parse --verify "refs/tags/v${version}^{commit}") || { echo 'release tag missing or invalid' >&2; exit 2; }
[[ $actual == "$commit" ]] || { echo 'release tag does not point at the release commit' >&2; exit 2; }
printf 'release tag v%s resolves to %s\n' "$version" "$actual"
