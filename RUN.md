# Verification and release venues

Run the two parts of `make verify` at the same commit. Keep the commit,
tree, venue, tool versions and original output in each receipt.

| Venue | Command | Scope |
| --- | --- | --- |
| Admitted Linux ARM64 tests-03 or tests-04 | `make verify-go` | Build, test and vet the root Go module. Run the [contract cases](contracts/v1/README.md), check roster handling with disposable fixtures and build the client binaries. |
| Admitted Linux ARM64 tests-03 or tests-04 | `make verify-harness` | Run the harness integration checks (native stdio and HTTP MCP, the Python client) against a daemon and client built from this checkout. Needs the Python MCP SDK; see the Makefile comment. |
| ENG-UK | `make verify-web` | Build a local daemon and client fixtures, install the locked web dependencies, build and typecheck the frontend, run the HTTP tests against the daemon, and run the browser checks in Google Chrome. |
| Admitted Linux ARM64 tests-03 or tests-04 | `make verify-telegram` | Build the standalone Telegram decoder offline with Cargo and rustc 1.90.0. Run the shared runner tests and all Telegram cases. |
| Admitted Linux ARM64 tests-03 or tests-04 | `make verify-client-rust` | Build the Rust client offline from `client/Cargo.lock` with Cargo and rustc 1.100.0 (after `cargo fetch --locked`), run its unit tests, then run the contract cases against it alone and in every pairing with the Go client. |
| Admitted Linux ARM64 tests-03 or tests-04 | `make audit-client-rust AUDIT_DB=DIR` | Check `client/Cargo.lock` against a checkout of the RustSec advisory database with `cargo audit`, failing on any advisory or warning, and print the database commit for the receipt. |
| Admitted Linux ARM64 tests-03 or tests-04 | `make verify-read-service` | Build and test the read-only service (`server/`) offline from `server/Cargo.lock` with Cargo and rustc 1.100.0 (after `cargo fetch --locked`), then run the proposed peek and export cases with the Rust client against the Go daemon and the service. |
| Admitted Linux ARM64 tests-03 or tests-04 | `make audit-read-service AUDIT_DB=DIR` | Check `server/Cargo.lock` against a checkout of the RustSec advisory database with `cargo audit`, failing on any advisory or warning; prints the database commit for the receipt. |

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
installer `openagentinbox-install-VERSION.sh`, `openagentinbox-VERSION-source.zip`, the clients
for linux-arm64, linux-amd64 and darwin-arm64, the Python wheel, `MANIFEST.json`, `BUILD.json` and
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
with `TZ=UTC` because `git archive` writes zip times in local time). A macOS client that is to be signed is built by `make release`, signed outside this repository, and put back by `make release-signed` with `INBOX_SIGNED_CLIENT`, `INBOX_SIGNED_CLIENT_SHA256` and `INBOX_UNSIGNED_CLIENT_SHA256`: the build must reproduce the unsigned client exactly, the signed file replaces it before packaging only if it is an arm64 executable whose Developer ID signature verifies, and `BUILD.json` records both digests (`tests/release-signed-client.sh`). Remove an old build yourself before reusing its name. `BUILD.json` records
the commit, the tree, the source date, the sha256 of the exported source tar, the toolchain
versions, the lockfile and `go.sum` hashes, each file's sha256 and the sha256 of every file inside the installer payload (so a failed `make release-check` shows which file differs in that diff), with no time or host name; the
build fails unless the source zip carries the commit id, the commit time and exactly the
exported files. Every Go binary uses `-trimpath` and an empty build id, archive times come from
the commit time, and the Next build id is the commit. `make release-check` builds twice, the second time with another `TMPDIR`, and fails
unless both `SHA256SUMS` match, so a reproducibility claim needs a receipt from it. Publish the
files, `MANIFEST.json`, `BUILD.json` and `SHA256SUMS` unchanged with the tag.

`MANIFEST.json` (`zeo.release-manifest/v1`) names the product, version, commit, commit time and,
for each Linux platform, the installer, its SHA-256 and its signature. The holder of the release
key signs it on their own computer with `node scripts/sign-release.mjs DIR KEY.pem`, which writes
`MANIFEST.json.sig` and the installer's `.sig`; publish both too. `openagentinbox-update verify
DIR --key PUBLIC.pem` (`updater/`, `make verify-updater`) accepts a release only if every
signature and digest matches. No release key exists yet, so nothing consumes the signatures.

On a systemd installation, as root, `openagentinbox-update check`, `update [--to VERSION]` and
`rollback` use the first release key present of `/etc/ac.zeo/trust/release-trust.pub`,
`/etc/ac.zeo/apps/ac.zeo.openagentinbox/release-trust.pub` and the older
`/etc/openagentinbox/release-trust.pub`, which is the only one 0.16.0 reads; it must be a regular
file, not a link. `update` runs the verified
installer's `--upgrade`, which takes the store snapshot and restores it if the new release fails
on its private port. Once the new release has served the public port, the updater only switches
the program back, never the store, and refuses if the store's schema changed; recover by hand
from the pre-upgrade copy then. It rolls back only the switch that the installer recorded
for its own run in `/opt/openagentinbox/transition`.

`openagentinbox-update serve --origin URL` answers `GET /health` and, for the signed-in owner
only, `GET` and `POST /api/updates` on `127.0.0.1:4311`; a POST names a version and needs the
console's origin. It runs unprivileged and asks the daemon who a session belongs to. The request
is a file in `/var/lib/openagentinbox-update` that `openagentinbox-update apply`, run as root,
verifies and installs.

Who may start an upgrade: whoever can write that directory, which is the account the service (and
today the daemon) runs as. That account is trusted to ask for any newer release signed with the
release key, and nothing else; the owner's sign-in is checked by the service, not by `apply`.

A release carries the updater for linux-arm64 only. Build it on tests-03/04 with `make
updater-release`, then run `make release` with `INBOX_UPDATER_ARM64` naming that file and
`INBOX_UPDATER_ARM64_SHA256` its digest; without them the release has none. The installers then
run it once and, if it starts on that host (it needs glibc 2.39 or newer as built on tests-04),
set up the units `openagentinbox-updates.service`, `openagentinbox-apply.path` and
`openagentinbox-apply.service`. A new installation with the managed Caddy gets the two routes;
an existing host or a custom proxy needs `/api/updates` and `/health` routed to
`127.0.0.1:4311` by hand.

Where the release key goes depends on the updater that is installed. 0.16.0 reads only
`/etc/openagentinbox/release-trust.pub`, so on a 0.16.0 host put it there, or it cannot verify the
release that reads the new place. Once a later updater is installed, or on a new installation of
one, put it at `/etc/ac.zeo/trust/release-trust.pub`. Where both are present the later updater uses
the `ac.zeo` one and 0.16.0 the older one: keep the same key in both, as regular files, and replace
both when the key changes, so that a rollback to 0.16.0 still verifies.

Build web release archives on ENG-UK. Test deployable Go services on their
target OS and architecture. Run Darwin tools on ENG-UK. The small VPSes
are for load, concurrency and soak measurements. Do not build or test
candidates on the Mac mini.

See [web verification](web/README.md#verification) for the daemon fixtures
and [stress testing](docs/stress-testing.md) for load jobs.
