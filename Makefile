CHROME_PATH ?= /Applications/Google Chrome.app
export CHROME_PATH

PYTHON ?= python3

.PHONY: conformance verify verify-go verify-web verify-harness release release-signed release-check check-go-venue check-web-venue

# Full verification requires a receipt from each venue. Dispatch only the
# portion eligible to run on the current machine.
verify:
	@case "$$(uname -s)" in \
	  Linux) $(MAKE) verify-go ;; \
	  Darwin) $(MAKE) verify-web ;; \
	  *) echo 'Use Linux ARM64 tests-03/04 or ENG-UK for verification.' >&2; exit 2 ;; \
	esac

check-go-venue:
	@case "$$(uname -s)/$$(uname -m)/$$(hostname -s)" in \
	  Linux/aarch64/zeo-internal-tests-03|Linux/aarch64/zeo-internal-tests-04) ;; \
	  *) echo 'Run Go verification on admitted Linux ARM64 tests-03/04.' >&2; exit 2 ;; \
	esac

check-web-venue:
	@case "$$(uname -s)/$$(hostname -s)" in \
	  Darwin/ENG-UK|Darwin/ENG-UK-*) ;; \
	  *) echo 'Run web verification on ENG-UK.' >&2; exit 2 ;; \
	esac
	@if [ -d "$$CHROME_PATH" ]; then chrome="$$CHROME_PATH/Contents/MacOS/Google Chrome"; else chrome="$$CHROME_PATH"; fi; \
	  test -f "$$chrome" && test -x "$$chrome" || { echo 'Set CHROME_PATH to Google Chrome.app or its executable.' >&2; exit 2; }

verify-go: check-go-venue
	go build ./...
	go test ./...
	go vet ./...
	bash tests/roster-apply.sh
	$(MAKE) conformance
	bash tests/switch-back-names.sh
	bash tests/release-outdir.sh
	bash tests/release-package.sh
	bash tests/release-signed-client.sh
	bash tests/release-source-time.sh
	bash scripts/build-clients.sh dist/ui

verify-web: check-web-venue
	node scripts/check-zeo-tokens.mjs . --ui-dir web
	mkdir -p build
	go build -o build/openagentinboxd ./cmd/openagentinboxd
	bash scripts/build-clients.sh dist/ui
	cd web && npm ci --include=dev && npm run build && npm run typecheck
	cd web && INBOX_DAEMON="$(CURDIR)/build/openagentinboxd" npm test
	cd web && env -i PATH="$$PATH" CHROME_PATH="$$CHROME_PATH" TMPDIR="$$TMPDIR" \
	  INBOX_BROWSER_FAILURE_SCREENSHOT="$$INBOX_BROWSER_FAILURE_SCREENSHOT" INBOX_SCREENSHOT_DIR="$$INBOX_SCREENSHOT_DIR" \
	  node tests/browser.cjs "$(CURDIR)/build/openagentinboxd"
	cd web && env -i PATH="$$PATH" CHROME_PATH="$$CHROME_PATH" TMPDIR="$$TMPDIR" \
	  node tests/enrollment-browser.cjs "$(CURDIR)/build/openagentinboxd"
	cd web && env -i PATH="$$PATH" CHROME_PATH="$$CHROME_PATH" INBOX_SCREENSHOT_DIR="$$INBOX_SCREENSHOT_DIR" TMPDIR="$$TMPDIR" \
	  node tests/requests-browser.cjs "$(CURDIR)/build/openagentinboxd"
	bash tests/demo-reset.sh "$(CURDIR)/build/openagentinboxd"

# A populated sample workspace on loopback, for evaluators. Running it again resets it.
.PHONY: demo
demo:
	mkdir -p build
	go build -o build/openagentinboxd ./cmd/openagentinboxd
	cd web && npm ci --include=dev && npm run build
	node scripts/seed-stress-fixtures.mjs build/openagentinboxd build/demo --demo-user

# contracts/v1: black-box client cases as data. A second implementation joins with another --client.
conformance:
	mkdir -p build/conformance
	go build -o build/conformance/ ./cmd/openagentinbox-client ./cmd/openagentinboxd
	$(PYTHON) tests/conformance-runner.py
	$(PYTHON) scripts/conformance.py --client go=build/conformance/openagentinbox-client --daemon build/conformance/openagentinboxd

# The standalone Telegram decoder has its own offline gate.
.PHONY: verify-telegram
verify-telegram:
	@rustc --version | grep -Eq '^rustc 1\.90\.0([[:space:]]|$$)' || { echo 'Use rustc 1.90.0 for the Telegram gate.' >&2; exit 2; }
	@cargo --version | grep -Eq '^cargo 1\.90\.0([[:space:]]|$$)' || { echo 'Use Cargo 1.90.0 for the Telegram gate.' >&2; exit 2; }
	CARGO_TARGET_DIR="$(CURDIR)/build/telegram" cargo build --manifest-path connectors/telegram/Cargo.toml --locked --offline
	$(PYTHON) tests/conformance-runner.py
	$(PYTHON) scripts/conformance.py --case-directory contracts/v1/connectors/telegram/cases --client rust=build/telegram/debug/openagentinbox-telegram

# The Rust client is built from client/ and must show the same behaviour as the Go client: it runs the
# same contract cases alone and, for each case with a switch, in every pairing with the Go client.
# The cases the Rust client answers: every case except those of commands it does not port yet, today
# `onboard --install-worker`, which the refusal case also exercises.
RUST_NOT_PORTED = client.onboard.refused client.onboard.worker-%
RUST_CASES = $(addprefix --case ,$(filter-out $(RUST_NOT_PORTED),$(basename $(notdir $(wildcard contracts/v1/cases/*.json)))))

# Run `cargo fetch --locked --manifest-path client/Cargo.toml` first on a host with network access.
.PHONY: verify-client-rust
verify-client-rust:
	@rustc --version | grep -Eq '^rustc 1\.100\.0([[:space:]]|$$)' || { echo 'Use rustc 1.100.0 for the Rust client gate.' >&2; exit 2; }
	@cargo --version | grep -Eq '^cargo 1\.100\.0([[:space:]]|$$)' || { echo 'Use Cargo 1.100.0 for the Rust client gate.' >&2; exit 2; }
	CARGO_TARGET_DIR="$(CURDIR)/build/client-rust" cargo build --manifest-path client/Cargo.toml --locked --offline
	CARGO_TARGET_DIR="$(CURDIR)/build/client-rust" cargo test --manifest-path client/Cargo.toml --locked --offline
	mkdir -p build/conformance
	go build -o build/conformance/ ./cmd/openagentinbox-client ./cmd/openagentinboxd
	$(PYTHON) scripts/conformance.py --client rust=build/client-rust/debug/openagentinbox-client --daemon build/conformance/openagentinboxd $(RUST_CASES)
	$(PYTHON) scripts/conformance.py --client go=build/conformance/openagentinbox-client --client rust=build/client-rust/debug/openagentinbox-client --daemon build/conformance/openagentinboxd $(RUST_CASES)

# Known-vulnerability check of client/Cargo.lock against a local copy of the RustSec advisory database
# (AUDIT_DB, a git checkout; its commit is printed for the receipt). cargo-audit must be on PATH.
# The read-only service (server/) and what reads through it. Run `cargo fetch --locked` for both crates first on a host
# with network access. The proposed peek and export cases run here with the Rust client, which implements them.
.PHONY: verify-read-service
verify-read-service:
	@rustc --version | grep -Eq '^rustc 1\.100\.0([[:space:]]|$$)' || { echo 'Use rustc 1.100.0 for the read service gate.' >&2; exit 2; }
	@cargo --version | grep -Eq '^cargo 1\.100\.0([[:space:]]|$$)' || { echo 'Use Cargo 1.100.0 for the read service gate.' >&2; exit 2; }
	CARGO_TARGET_DIR="$(CURDIR)/build/read-service" cargo build --manifest-path server/Cargo.toml --locked --offline
	CARGO_TARGET_DIR="$(CURDIR)/build/read-service" cargo test --manifest-path server/Cargo.toml --locked --offline
	CARGO_TARGET_DIR="$(CURDIR)/build/client-rust" cargo build --manifest-path client/Cargo.toml --locked --offline
	mkdir -p build/conformance
	go build -o build/conformance/ ./cmd/openagentinbox-client ./cmd/openagentinboxd
	$(PYTHON) tests/conformance-runner.py
	$(PYTHON) scripts/conformance.py --client rust=build/client-rust/debug/openagentinbox-client --daemon build/conformance/openagentinboxd --read-service build/read-service/debug/openagentinbox-read --case-directory contracts/v1/read-service

# Known-vulnerability check of server/Cargo.lock, as for the client.
.PHONY: audit-read-service
audit-read-service:
	@test -n "$(AUDIT_DB)" || { echo 'Set AUDIT_DB to a checkout of the RustSec advisory database.' >&2; exit 2; }
	git -C "$(AUDIT_DB)" rev-parse HEAD
	cargo audit --no-fetch --db "$(AUDIT_DB)" --file server/Cargo.lock --deny warnings

.PHONY: audit-client-rust
audit-client-rust:
	@test -n "$(AUDIT_DB)" || { echo 'Set AUDIT_DB to a checkout of the RustSec advisory database.' >&2; exit 2; }
	git -C "$(AUDIT_DB)" rev-parse HEAD
	cargo audit --no-fetch --db "$(AUDIT_DB)" --file client/Cargo.lock --deny warnings

# The harness integration checks need the Python MCP SDK in $(PYTHON)'s environment:
#   python3 -m venv .venv && .venv/bin/pip install 'mcp>=1.29,<2' && make verify-harness PYTHON=.venv/bin/python
# They use disposable accounts and no provider key.
verify-harness: check-go-venue
	mkdir -p build
	go build -o build/openagentinboxd ./cmd/openagentinboxd
	go build -o build/openagentinbox-client ./cmd/openagentinbox-client
	INBOX_DAEMON="$(CURDIR)/build/openagentinboxd" INBOX_CLIENT="$(CURDIR)/build/openagentinbox-client" $(PYTHON) tests/harnesses.py

# Release artifacts, built on ENG-UK from a clean working tree and the exact committed tree.
# Each build claims a NEW directory directly under build/ (see scripts/release-outdir.sh); nothing
# is ever deleted, so remove an old build/release-* directory yourself before reusing a name.
# release-check builds twice and fails unless every checksum, MANIFEST.json included, matches.
COMMIT = $(shell git rev-parse --short=12 HEAD)

release: check-web-venue
	mkdir -p build
	bash scripts/build-release.sh build/release-$(COMMIT)

# The same release with a macOS client signed elsewhere (see scripts/use-signed-client.sh): run
# `make release` first, have its darwin-arm64 client signed, then run this with the three variables.
release-signed: check-web-venue
	@test -n "$$INBOX_SIGNED_CLIENT" || { echo 'Set INBOX_SIGNED_CLIENT and its two digests.' >&2; exit 2; }
	mkdir -p build
	bash scripts/build-release.sh build/release-signed-$(COMMIT)

release-check: check-web-venue
	mkdir -p build build/release-check-tmp
	bash scripts/build-release.sh build/release-check-$(COMMIT)-a
	# A different TMPDIR for the second build: the artifacts must not depend on it.
	TMPDIR="$(CURDIR)/build/release-check-tmp" bash scripts/build-release.sh build/release-check-$(COMMIT)-b
	diff build/release-check-$(COMMIT)-a/MANIFEST.json build/release-check-$(COMMIT)-b/MANIFEST.json
	diff build/release-check-$(COMMIT)-a/BUILD.json build/release-check-$(COMMIT)-b/BUILD.json
	diff build/release-check-$(COMMIT)-a/SHA256SUMS build/release-check-$(COMMIT)-b/SHA256SUMS
	@echo 'reproducible: both builds have identical checksums'

# Language-independent mailbox behavior. Supply already built binaries in OAI_BIN_DIR.
.PHONY: verify-product-contracts
verify-product-contracts:
	@test -n "$(OAI_BIN_DIR)" || { echo 'Set OAI_BIN_DIR to the candidate binary directory.' >&2; exit 2; }
	OAI_BIN_DIR="$(OAI_BIN_DIR)" OAI_REFERENCE_BIN_DIR="$(or $(OAI_REFERENCE_BIN_DIR),$(OAI_BIN_DIR))" $(PYTHON) tests/product-contracts.py

# The same contracts with the read-only service in the candidate directory, beside the Go binaries. Needs server/ and
# Cargo 1.100.0 with its crates fetched; the read-service cases fail rather than skip once server/ is in the tree.
.PHONY: verify-product-contracts-read
verify-product-contracts-read:
	CARGO_TARGET_DIR="$(CURDIR)/build/read-service" cargo build --manifest-path server/Cargo.toml --locked --offline
	mkdir -p build/product-read
	go build -o "$(CURDIR)/build/product-read/" ./cmd/...
	cp build/read-service/debug/openagentinbox-read build/product-read/
	$(MAKE) verify-product-contracts OAI_BIN_DIR="$(CURDIR)/build/product-read"

# The Pomar mail bridge builds offline from its own lockfile and runs against stand-in programs.
.PHONY: verify-pomar-bridge
verify-pomar-bridge:
	CARGO_TARGET_DIR="$(CURDIR)/build/pomar-bridge" cargo test --manifest-path connectors/pomar/Cargo.toml --locked --offline
	CARGO_TARGET_DIR="$(CURDIR)/build/pomar-bridge" cargo build --manifest-path connectors/pomar/Cargo.toml --locked --offline
	$(PYTHON) tests/pomar-mail-bridge.py "$(CURDIR)/build/pomar-bridge/debug/openagentinbox-pomar-bridge"

# The release verifier and the signing script it must agree with. Builds offline from updater/Cargo.lock.
.PHONY: verify-updater
verify-updater:
	cargo fmt --manifest-path updater/Cargo.toml --check
	CARGO_TARGET_DIR="$(CURDIR)/build/updater" cargo clippy --manifest-path updater/Cargo.toml --locked --offline -- -D warnings
	CARGO_TARGET_DIR="$(CURDIR)/build/updater" cargo test --manifest-path updater/Cargo.toml --locked --offline
	CARGO_TARGET_DIR="$(CURDIR)/build/updater" cargo build --manifest-path updater/Cargo.toml --locked --offline
	bash tests/release-updater.sh
	bash tests/release-signature.sh "$(CURDIR)/build/updater/debug/openagentinbox-update"
	CARGO_TARGET_DIR="$(CURDIR)/build/updater-fixture" cargo clippy --manifest-path updater/Cargo.toml --features fixture --locked --offline -- -D warnings
	CARGO_TARGET_DIR="$(CURDIR)/build/updater-fixture" cargo build --manifest-path updater/Cargo.toml --features fixture --locked --offline
	bash tests/update-flow.sh "$(CURDIR)/build/updater-fixture/debug/openagentinbox-update" "$(CURDIR)/build/updater/debug/openagentinbox-update"

# The Linux ARM64 updater that a release carries (scripts/use-updater.sh), built on tests-03/04.
.PHONY: updater-release
updater-release: check-go-venue
	RUSTFLAGS="--remap-path-prefix=$(CURDIR)=/openagentinbox" CARGO_TARGET_DIR="$(CURDIR)/build/updater-release" cargo build --release --manifest-path updater/Cargo.toml --locked --offline
	sha256sum "$(CURDIR)/build/updater-release/release/openagentinbox-update"
