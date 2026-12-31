> Historical f8c2 record. [Alpha.9 corrections, current commands and release holds](docs/OpenAgentInbox-Review-9d41.md) take precedence.

# OpenAgentInbox installation review

**Decision on 30 December 2026 — source candidate only. Production activation is blocked.** This archive is for engineering review. It is not a release bundle. The older alpha.3 executable and installer do not satisfy the policy. No operator should use them to deploy this change.

## Compliance by policy section

| Requirement | Implemented in this candidate | Still required before activation |
| --- | --- | --- |
| 1. Product boundary | One Rust executable, TypeScript console, zero Go files. No installed scripts, OS package setup, Caddy edits, SSH credential handling for deployment or service-manager writes. Requests for install, updates and rollback fail closed. | Have Nonlinear approve a profile and verify the exact protocol. There is no active Nonlinear endpoint in this build. OpenPassword provisioning, Pomar execution and HarnessDoctor monitoring need integration checks. SQLite remains a C dependency. |
| 2. Identity | Product ID ac.zeo.openagentinbox. Service identities end in server, notify or onboard. The plan uses the explicit Linux and macOS account rules. | Nonlinear must create and verify the service accounts, executable link, ACLs, system units and host-specific paths. No account was created. |
| 3. Layout | Read-only plan, private state and backups, canonical profile resolution and a shared entrypoint. No default installation into a general-purpose bin directory. Removed the shell bootstrap, roster installer, Postfix installer and packaging script. Old direct downloads return 410. | Verify ownership, filesystems and symlink boundaries on the target. Linux user state is an interpretation of the unspecified user layout. |
| 4. CLI | A single Cargo binary named openagentinbox. Server, backup, admin, operator, migration, release inspection and upgrade discovery share the same dispatcher. The optional oai spelling is reserved for an operator-managed shell alias. | Test supported platforms. Other ZEO products are outside this checkout. |
| 5. Release | Local manifest verification pins the public trust location, Ed25519, raw manifest bytes, product, stable version, platform names and SHA-256 for every listed artifact. Duplicate JSON fields, modified payloads, unexpected files and symlink files are refused. An independent tar layout check rejects extra entries, links and wrong modes. | Match the proposed schema with Nonlinear. Establish signing custody, Developer ID, notarization, trusted GitHub delivery, archive inspection inside the deployment boundary, atomic activation, health checks and automatic rollback. No signing key or release was generated. |
| 5. UI | Original settings, inbox, compose, notifications, conversation and responsive views retained. Added Security and recovery pages. Existing Updates shows the activation block and a disabled rollback action. Old links resolve to canonical paths. | Verified one-click upgrade and rollback remain blocked. Recovery hands off to the provider and does not reset local credentials. OpenPassword requires real issuer tests. |
| 6. Privilege | Root execution refused. Managed Linux gate checks the dedicated account, on-disk checkout, toolchain paths and exclusive host lease. The ordinary build refuses all operational commands. | Nonlinear must enforce nologin, ownership, drift rules, production compiler exclusion, approved runners, monitoring and separate Apple roles. The managed gate was unavailable here. |
| 7. Migration and review | Canonical profiles win. Legacy fallback warns once and refuses mutations. Migrations retain backups, verify contents, preserve old references and refuse ambiguous destinations. The review script checks the binary inventory, Go sources, forbidden host operations, paths and helper files. | Host service-label changes belong to Nonlinear. Test real data and launchd/systemd cutovers. Require the review and managed gate as protected checks in the repository. This source archive cannot configure remote branch rules. |

## Exact layout decisions

| Layer | Destination |
| --- | --- |
| Linux system command | `/opt/ac.zeo/bin/openagentinbox` |
| Linux user command | `~/.local/share/ac.zeo/bin/openagentinbox` |
| macOS user command | `~/Library/Application Support/ac.zeo/bin/openagentinbox` |
| System release tree | `/opt/ac.zeo/apps/ac.zeo.openagentinbox/releases/<semver>/` with a sibling current link |
| Linux user state | `~/.local/share/ac.zeo.openagentinbox/` with server, pomar, logs and backups below it |
| macOS user state | `~/Library/Application Support/ac.zeo.openagentinbox/` |
| User configuration | `~/.config/ac.zeo/openagentinbox/` |
| macOS user logs | `~/Library/Logs/ac.zeo/openagentinbox/` |
| Linux system configuration | `/etc/ac.zeo/apps/ac.zeo.openagentinbox/` |
| Linux system state | `/var/lib/ac.zeo/ac.zeo.openagentinbox/` |
| Linux system logs | `/var/log/ac.zeo/openagentinbox/` |
| Linux service | `ac.zeo.openagentinbox.server.service` running as `ac-zeo-openagentinbox` |
| macOS system configuration | `/Library/Application Support/ac.zeo/openagentinbox/` |
| macOS system state | `/private/var/db/ac.zeo/openagentinbox/` |
| macOS system logs | `/Library/Logs/ac.zeo/openagentinbox/` |
| macOS system service | `ac.zeo.openagentinbox.server.plist` running as `_zs-openagentinbox` |

The Linux state templates in sections 3 and 6 differ. The plan follows the explicit section 3 table. Grant write access to exactly that location and the product log directory. The two account formats come from section 6. The Linux user state location mirrors the macOS product root. Confirm those choices in the host profile. The system layout is a proposal for Nonlinear. The application has no enabled system deployment mode.

## Migration behavior and limits

The isolated fixture uses a disposable HOME. Never point it at live data. The application reads the canonical profile directory first. If absent it can read the previous flat reverse-DNS profile directory or the original bare product directory. Conflicting legacy trees stop migration. Legacy profile reads include inbox, search, peek and read with the peek flag. Operations that could persist changes require migration.

With writers stopped, the migration takes a private lock, copies and checks each state tree, moves it with a filesystem rename, checks database integrity and message schema, and retains a compatibility link. Separate profile logic verifies readable profiles and link targets. The older wake log path has a checked backup. The previous server directory, local inbox-data, Pomar claims and notification logs have migration handlers. A missing or invalid database cannot silently start a replacement writer. Existing binaries and host units are reported for operator review. Links are retained only for compatibility. Each tree moves independently. There is no atomic transaction across volumes, host services and every data tree. An interrupted migration requires inspecting the reported paths before resumption. A complete live service migration has not been attempted.

## Release and identity interfaces

The proposed manifest uses schema `zeo.release-manifest/v1`, product `openagentinbox`, version and an artifacts object keyed by linux-amd64, linux-arm64, darwin-amd64 or darwin-arm64. Each entry contains only file and sha256. The expected filename is `openagentinbox-<version>-<platform>.tar.gz`. MANIFEST.json.sig is a detached base64 Ed25519 signature over the exact MANIFEST.json bytes. The key is a root-owned PEM at `/etc/ac.zeo/trust/release-trust.pub`. The advisory archive review consumes the verifier report and the same directory. The controller must independently validate the signed bytes it deploys. No reviewed file path or report alone authorizes activation.

A future controlled release must use a stable version, signed platform tarballs covered by the manifest and a signed GitHub release. The macOS release requires Developer ID Application, identifier ac.zeo.openagentinbox, hardened runtime, timestamp and Apple notarization. The host controller must validate provenance and drift, stage a new immutable version, verify candidate health, atomically switch current, check the running version and readiness, and restore the previous version on failure. A successful HTTP response alone is insufficient.

The OIDC candidate pins https://pass.zeo.ac and an HTTPS inbox origin. It uses a public client, authorization code, PKCE S256, one-use browser-bound state, nonce, expiring attempts and a pinned Ed25519 key. The public configuration fields are OPENPASSWORD_APP, OPENPASSWORD_AUTHORIZATION_ENDPOINT, OPENPASSWORD_TOKEN_ENDPOINT, OPENPASSWORD_KID, OPENPASSWORD_ED25519_X and INBOX_ORIGIN. The callback path is /api/callback. Linking requires an authenticated owner session and an unlinked owner. Subsequent access requires the stored issuer and subject. Existing delegated principals need a separately verified mapping. No identity matching by email is attempted. Key rotation, live logout, revocation, recovery, upstream delegation and real provider claims remain unqualified. Do not put secrets in source or profile plans.

## Review controls

The mandatory managed entry point is make gate. Run it only inside the approved isolated checkout. The host runner must supply non-root identity, trusted tools, an exclusive lease and a clean checkout. Opaque profile path types and the mailbox file wrapper protect the migrated writers. The static review recognizes specific legacy literals in their owning modules, migration fixtures, existing tmux discovery and historical contract generation. The scan is a regression check and cannot prove the absence of dynamically constructed paths. Host enforcement must remain independent of the application.

The test feature isolated-fixtures exists only to exercise disposable workflows. It permits fixture data paths and test credentials. A path check is not a security boundary. Deny this feature in signing and publication jobs. The normal build exposes discovery and offline verification. It has no operational unlock flag.
