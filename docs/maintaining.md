# Maintaining OpenAgentInbox

Rules that are easy to miss when changing this repository. Gates and release venues are in
[RUN.md](../RUN.md).

## Every change

- A material change adds an entry to [CHANGELOG.md](../CHANGELOG.md) under Unreleased, in words a
  user of the product understands. Leave out host names, local paths and internal process.

## The Rust port

- The Go and Rust programs must behave alike. A fix to behaviour they share comes with a case in
  [contracts/v1](../contracts/v1/README.md) that both run. Cases compare codes and effects, not
  message text.
- Do not write a case that depends on two file names differing only in letter case: macOS file
  systems usually fold them together.
- The web app stays in TypeScript.

## Web app

- `make verify-web` runs the design token check, `scripts/check-zeo-tokens.mjs`.
- Check a layout change against a full mailbox as well as an empty one. `make demo` starts a
  populated sample workspace; two messages will not show what a long list does to a row of buttons.

## macOS services

- A login service does not start from an external or shared volume, so the client and its
  definition have to be on the startup disk. The installer refuses a path under `/Volumes`.
- Run the Go tests with `TMPDIR` on the startup disk. With it under `/Volumes`,
  `TestServeServiceIsNotInstalledFromAMountedVolume` fails.
- A running process is not proof that a listener works. Check that the server shows it connected.

## Releases

- The version is written in more places than `VERSION`. Before a release pull request, run
  `git grep -F OLD_VERSION` and update the pins in the clients, the daemon, the updater and read
  service manifests, the upgrade and roster scripts, the guides under `web/public` and `docs`, and
  the READMEs.
- Publication dates in the changelog and the README's release line follow publication, in their own
  pull request.
