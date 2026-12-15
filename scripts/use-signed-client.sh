#!/usr/bin/env bash
# use-signed-client.sh CLIENTSDIR: put a macOS client that was signed elsewhere in place of the
# built one, before anything is packaged. Signing is not done here. All three must be set:
#   INBOX_SIGNED_CLIENT           the signed file
#   INBOX_SIGNED_CLIENT_SHA256    its digest
#   INBOX_UNSIGNED_CLIENT_SHA256  the digest of the build it was signed from
# The build must reproduce that unsigned digest exactly, so a file signed from another commit or
# toolchain is refused. The file must be an arm64 macOS executable whose Developer ID signature
# verifies, so this runs on macOS. With none of the three set nothing happens.
set -euo pipefail
die(){ echo "signed client refused: $*" >&2; exit 2; }
clients=${1:?usage: use-signed-client.sh CLIENTSDIR}
file=${INBOX_SIGNED_CLIENT:-}; signed=${INBOX_SIGNED_CLIENT_SHA256:-}; unsigned=${INBOX_UNSIGNED_CLIENT_SHA256:-}
[[ -n $file$signed$unsigned ]] || exit 0
[[ -n $file && -n $signed && -n $unsigned ]] || die 'set INBOX_SIGNED_CLIENT, INBOX_SIGNED_CLIENT_SHA256 and INBOX_UNSIGNED_CLIENT_SHA256 together'
# Do not resolve packaging tools through the invoking environment.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH
digest(){ shasum -a 256 < "$1" | cut -d' ' -f1; }
target=$clients/darwin-arm64
[[ -f $target ]] || die "$target was not built"
[[ -f $file && ! -L $file ]] || die "$file is not a regular file"
[[ $(digest "$target") == "$unsigned" ]] || die "this build gives $(digest "$target"), not the unsigned digest $unsigned"
[[ $signed != "$unsigned" ]] || die 'the signed and unsigned digests are the same'
# Copy first, then judge the copy, so that the bytes checked are the bytes packaged.
install -m 755 "$file" "$target"
[[ $(digest "$target") == "$signed" ]] || die "$file does not have the digest $signed"
# A thin 64-bit Mach-O for arm64, signed by a certificate Apple issued for distribution
# outside its store. An ad-hoc or development signature does not satisfy this.
header=$(head -c 32 "$target" | od -An -tx1 | tr -d ' \n')
# mach_header_64: magic, cputype, cpusubtype, filetype, then four more words.
[[ ${#header} == 64 && ${header:0:16} == cffaedfe0c000001 && ${header:24:8} == 02000000 ]] || die 'it is not a complete arm64 Mach-O executable header'
[[ -x /usr/bin/codesign ]] || die 'its signature cannot be verified on this host; build the signed release on macOS'
developer_id='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "4CY8NU24K8"'
/usr/bin/codesign --verify --strict -R="$developer_id" "$target" || die 'its Developer ID signature does not verify'
(cd "$clients"; for name in linux-* darwin-*; do shasum -a 256 "$name"; done > SHA256SUMS)
echo "darwin-arm64 client replaced by the signed file $signed (built $unsigned)"
