#!/usr/bin/env bash
# Check a trusted binary against identity obtained from the verified release.
set -euo pipefail
[[ $# == 5 ]] || { echo 'usage: verify-binary-identity.sh BINARY APP VERSION COMMIT OS/ARCH' >&2; exit 2; }
binary=$1 app=$2 version=$3 commit=$4 platform=$5
[[ $app == openagentinboxd || $app == openagentinbox-client ]] || { echo 'invalid app' >&2; exit 2; }
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$ && $commit =~ ^[0-9a-f]{40}$ ]] || { echo 'invalid expected identity' >&2; exit 2; }
[[ $platform == linux/arm64 || $platform == linux/amd64 || $platform == darwin/arm64 ]] || { echo 'invalid platform' >&2; exit 2; }
[[ $binary == /* ]] || { echo 'binary path must be absolute' >&2; exit 2; }
[[ -f $binary && -x $binary && ! -L $binary ]] || { echo 'binary unavailable' >&2; exit 2; }
actual=$("$binary" --version) || { echo 'version command failed' >&2; exit 1; }
[[ $actual == "$app $version ($commit, $platform)" ]] || { echo 'binary identity mismatch' >&2; exit 1; }
echo 'binary identity verified'
