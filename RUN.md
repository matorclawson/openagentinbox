# Verification and release venues

Run the two parts of `make verify` at the same commit. Keep the commit,
tree, venue, tool versions and original output in each receipt.

| Venue | Command | Scope |
| --- | --- | --- |
| Admitted Linux ARM64 production-03 or production-04 | `make verify-go` | Build, test and vet the root Go module. Run the [contract cases](contracts/v1/README.md), check roster handling with disposable fixtures and build the client binaries. |
| Admitted Linux ARM64 production-03 or production-04 | `make verify-harness` | Run the harness integration checks (native stdio and HTTP MCP, the Python client) against a daemon and client built from this checkout. Needs the Python MCP SDK; see the Makefile comment. |
| ENG-UK | `make verify-web` | Build a local daemon and client fixtures, install the locked web dependencies, build and typecheck the frontend, run the HTTP tests against the daemon, and run the browser checks in Google Chrome. |
| Admitted Linux ARM64 production-03 or production-04 | `make verify-telegram` | Build the standalone Telegram decoder offline with Cargo and rustc 1.90.0. Run the shared runner tests and all Telegram cases. |
| Admitted Linux ARM64 production-03 or production-04 | `make verify-client-rust` | Build the Rust client offline from `client/Cargo.lock` with Cargo and rustc 1.100.0 (after `cargo fetch --locked`), run its unit tests, then run the contract cases against it alone and in every pairing with the Go client. |
| Admitted Linux ARM64 production-03 or production-04 | `make audit-client-rust AUDIT_DB=DIR` | Check `client/Cargo.lock` against a checkout of the RustSec advisory database with `cargo audit`, failing on any advisory or warning, and print the database commit for the receipt. |
| Admitted Linux ARM64 production-03 or production-04 | `make verify-read-service` | Build and test the read-only service (`server/`) offline from `server/Cargo.lock` with Cargo and rustc 1.100.0 (after `cargo fetch --locked`), then run the proposed peek and export cases with the Rust client against the Go daemon and the service. |
| Admitted Linux ARM64 production-03 or production-04 | `make audit-read-service AUDIT_DB=DIR` | Check `server/Cargo.lock` against a checkout of the RustSec advisory database with `cargo audit`, failing on any advisory or warning; prints the database commit for the receipt. |

Plain `make verify` selects the applicable command on the approved host.
The full gate requires both receipts. The Architect runs ENG-UK jobs.
Use the assigned toolchains under `/opt/zeo/runtimes` on ENG-UK.

```sh
CHROME_PATH='/Applications/Google Chrome.app' make verify-web
```

`CHROME_PATH` defaults to `/Applications/Google Chrome.app`.
`npm ci` installs Playwright Core at the version and integrity in the lockfile.
The browser journey uses the installed Chrome and the daemon and client built
from this checkout. It starts the daemon with private fixture state on a fresh
loopback port and checks the instance in its health response before opening Chrome.
The HTTP tests receive the built daemon path through `INBOX_DAEMON`.

If the browser journey fails after opening a page, retain
`build/browser-failure.png` alongside the run log. Set
`INBOX_BROWSER_FAILURE_SCREENSHOT` to direct it to a different path.

Run the Telegram gate separately at the decoder commit. Put the installed
Cargo and rustc 1.90.0 on PATH and make the locked dependencies available in
a local Cargo cache or through a vendored source configured in Cargo.

## Release artifacts

`make release` builds the artifacts on ENG-UK into a new directory `build/release-COMMIT`: the
installer `openagentinbox-install-VERSION.sh`, its standalone payload
`openagentinbox-VERSION-release.tar.gz`, `openagentinbox-VERSION-source.zip`, the clients
for linux-arm64, linux-amd64 and darwin-arm64, the Python wheel, `MANIFEST.json` and
`SHA256SUMS`. It prints the toolchain versions, the commit and every checksum.

The build never touches the working tree and never deletes a path it was given. It refuses a
dirty tree (there is no override) and captures the commit once; the tree, the source date and
both exports (the build tree and the source zip) derive from that commit, never from HEAD again.
It builds in a work directory whose path depends only on the commit (`/tmp/openagentinbox-release-COMMIT`, whatever `TMPDIR` is, claimed with one `mkdir` system call; a leftover is refused, never reused; `INBOX_RELEASE_WORKROOT` names another existing parent directory than `/tmp`, and every build that must give the same bytes uses the same one), so a tool whose output depends on the build path gives the same bytes every time (the work directory's parent, `/tmp` unless `INBOX_RELEASE_WORKROOT` names another, therefore needs room for the exported source, its installed dependencies and the staged files, even when `TMPDIR` points elsewhere), with `npm ci` from the lockfile, `GOTOOLCHAIN=local` and
read-only Go modules, and fails if HEAD or the tree moved during the build. The output must be
a new name directly under `build/` (which must exist): the directory is claimed with one
`mkdir` system call, so two builds cannot share it, and three tests in `make verify-go` check it: `tests/release-outdir.sh` (the output guard),
`tests/release-package.sh` (the installer and wheel are packaged to the same bytes from the same
files, with Python's standard library only, no `tar` or `gzip` binary) and
`tests/release-source-time.sh` (the source-zip check under several time zones; the build runs
with `TZ=UTC` because `git archive` writes zip times in local time). A macOS client that is to be signed is built by `make release`, signed outside this repository, and put back by `make release-signed` with `INBOX_SIGNED_CLIENT`, `INBOX_SIGNED_CLIENT_SHA256` and `INBOX_UNSIGNED_CLIENT_SHA256`: the build must reproduce the unsigned client exactly, the signed file replaces it before packaging only if it is an arm64 executable whose Developer ID signature verifies, and `MANIFEST.json` records both digests (`tests/release-signed-client.sh`). Remove an old build yourself before reusing its name. `MANIFEST.json` records
the commit, the tree, the source date, the sha256 of the exported source tar, the toolchain
versions, the lockfile and `go.sum` hashes, each file's sha256 and the sha256 of every file inside the installer payload (so a failed `make release-check` shows which file differs in the manifest diff), with no time or host name; the
build fails unless the source zip carries the commit id, the commit time and exactly the
exported files. Every Go binary uses `-trimpath` and an empty build id, archive times come from
the commit time, and the Next build id is the commit. `make release-check` builds twice, the second time with another `TMPDIR`, and fails
unless both `SHA256SUMS` match, so a reproducibility claim needs a receipt from it. Publish the
files, `MANIFEST.json` and `SHA256SUMS` unchanged with the tag.

Build web release archives on ENG-UK. Test deployable Go services on their
target OS and architecture. Run Darwin tools on ENG-UK. The small VPSes
are for load, concurrency and soak measurements. Do not build or test
candidates on the Mac mini.

See [web verification](web/README.md#verification) for the daemon fixtures
and [stress testing](docs/stress-testing.md) for load jobs.

## Signed native upgrades

After building and verifying a release, sign the exact bytes of `MANIFEST.json`
with the release team's Ed25519 key. Do this in the signing environment after
`make release-check`, so the build never needs the signing key:

```sh
openssl pkeyutl -sign -rawin -inkey "$RELEASE_SIGNING_KEY" \
  -in MANIFEST.json -out MANIFEST.json.sig
```

Publish `MANIFEST.json.sig` with the original manifest and tarball under the
matching stable GitHub release. Settings offers one-click installation only
when the package, manifest and detached signature are published.

On a native Linux systemd installation whose installed daemon supports staged
upgrades, provision the PEM public key obtained from the release team through a
trusted channel. Run the packaged installer with `--enable-upgrades`, then
restart the existing service to load the staging setting:

```sh
sudo bash "$INSTALLER" --enable-upgrades "$RELEASE_PUBLIC_KEY"
sudo systemctl restart openagentinbox.service
```

The owner's Settings request downloads the package and signing files, checks
their GitHub sizes and SHA-256 digests, and publishes a typed request in
`/var/lib/openagentinbox/upgrade-staging/pending`. The root-owned
`ac.zeo.openagentinbox.upgrade-apply.path` starts the helper. The helper verifies
the manifest signature against `/etc/openagentinbox/release-signing.pub` and
hashes an independent private copy of the archive before running its native
upgrader. The native upgrader can restore the database after a failed private
check. After any public start attempt it preserves the current store and the
pre-upgrade copy, because the candidate may have accepted writes.

Inspect `journalctl -u ac.zeo.openagentinbox.upgrade-apply.service` for an attempt.
An interrupted or failed native apply leaves
`/var/lib/openagentinbox-upgrade/applying`. Inspect the journal and resolve the
native service and data state before removing this marker to allow a retry.
The existing rollback fixtures in `tests/upgrade-rollback.sh` and
`tests/upgrade-failed-migration.sh` require disposable Linux systemd hosts.
