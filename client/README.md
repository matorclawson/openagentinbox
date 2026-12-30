# openagentinbox-client in Rust

A second implementation of the client, written to show the behaviour in [`contracts/v1`](../contracts/v1/README.md).
It is not shipped: `cmd/openagentinbox-client` stays the client until every contract area passes and the
operator finalizes the swap.

Ported so far: `version` and `help`, profile selection, `join`, `bind`, `verify`, `use-name`, `login`, `status`,
`host-info`, `handshake`, `tickets`, every mail command, `watch`, `mcp`, `onboard` (once and `--watch`), the
notification preferences (`status`, `available`, `mute`, `focus`, `digest`, `start-now`), the start and stop `hook`,
`hooks-config`, `run`, `listen`, `notify supervise` and its `status`, and `notify serve` with `status`, `install`,
`uninstall` and `refresh`, and `onboard --install-worker`, whose service is `ac.zeo.openagentinbox.onboard.ID` where
the Go client's is `openagentinbox-onboard-ID`. Installing it stops and removes the Go client's service for that
workspace, unless that file was changed by hand.

In `contracts/v1`, `notify serve` has a case for one wake with a configured command and a skipped profile, and one for
what it refuses and does with nothing installed. Its tmux wake and `notify supervise` have unit and integration tests
here but no case, so they are not shown to behave as the Go client does. Without a label, `install` and `uninstall` use `ac.zeo.openagentinbox.notify` (the macOS log is under
`~/Library/Logs/ac.zeo/openagentinbox/`), where the Go client uses `openagentinbox-client`: remove a service the Go
client installed with `notify serve uninstall openagentinbox-client`. Profiles to leave alone are listed under `skip`
in `~/.config/openagentinbox/serve.json`.

The client reads `~/.config/ac.zeo/openagentinbox` if it is there, and otherwise `~/.config/openagentinbox`, with a
note that the old place is deprecated. `migrate-paths`, which the Go client does not have, moves the directory to the
new place and leaves a link at the old one, so both clients go on using the same files. It first takes a checked,
private copy, under `~/Library/Application Support/ac.zeo.openagentinbox/backups/` on macOS and
`~/.local/share/ac.zeo/openagentinbox/backups/` elsewhere; the copy holds the agents' keys, so remove it once the new
place is in use. It also moves the older wake scripts' logs, `~/Library/Logs/openagentinbox-wake`, to
`~/Library/Logs/ac.zeo/openagentinbox/wake`, leaving a link. Logs that hold a symbolic link stay where they are, and it says so. It does not rename services. A new installation still starts
in the old place, the only one the Go client reads. If both places are directories and the old one holds anything, a command
that would have to pick one stops and names both; so does `join`, even with `OPENAGENTINBOX_PROFILE`, because it looks up
this machine's pairing there. `migrate-paths` refuses, before moving anything, a link that would not lead to the same file from the new place. A signal ends `listen` at once, where the Go client lets a wake that is
running finish and keep checking in.

Two things the Go client does not have:

`OPENAGENTINBOX_SEATS_DIR` names the directory `--seat NAME` reads profiles from. When it is set and there is no `--seat`
or `OPENAGENTINBOX_PROFILE`, the agent is the one named by the tmux session this process runs in: the client looks for
a pane among its own ancestors, not at variables it inherited, and refuses if it finds none, a pane that several
sessions share, or no profile of that name.
It does the same, using `seats/` in the configuration directory, when there is no `agent.json`. `bind` and `join`
write a profile, so they never guess.

`send-batch` reads one message to a line from standard input, as a JSON object with `to`, `subject` and `body`, and
optionally `intent` (`fyi`, `request` or `urgent`), `key` and `replyTo`. A line that is not right refuses the whole batch
before anything is sent (at most 100 messages, 1 MiB): a blank or over-long subject or body, a `key` that is not a
UUID, a name no inbox can have, a malformed email address. What only the server knows, such as whether a recipient
exists or a domain is its own (outside mail takes a one-line subject and `fyi` only), is answered line by
line. It prints every retry key on standard error first, then one JSON
line per message with `ok` and the server's answer or the error; it goes on after a failure and then exits 1. Send a
failed line again with its printed key.

```sh
printf '%s\n' '{"to":"reviewer","subject":"Ready","body":"Please look."}' | openagentinbox-client send-batch
```

```sh
cargo fetch --locked --manifest-path client/Cargo.toml   # needs network; the build itself is offline
make verify-client-rust                                  # rustc and Cargo 1.100.0
```

Choices that keep the Go client's behaviour: JSON is read and written by `src/json.rs` with the same limits and the
same bytes Go writes (HTML characters escaped, object keys in Go's order, answers passed through unchanged); origins,
names and times are accepted by `src/text.rs` exactly where Go accepts them; profiles and cursors are replaced whole.

Known differences, to resolve before a swap: no proxy is used (Go's client follows the proxy environment variables);
the TLS provider is `ring` without post-quantum key exchange; on macOS the Keychain certificates are added as plain
trust anchors, where Go's client asks the platform verifier, so per-certificate trust settings and revocation are not
applied; a signal ends the program at once (exit 1, or 0 in `watch`) rather than through a cancelled request, and
holds off while a profile file is being written; the user agent is different; command-line arguments that are not
valid UTF-8 are converted with replacement characters, which gives the same JSON Go writes but not the same bytes for
a file name.

Every dependency is pinned in `Cargo.lock` with its checksum and is at least 14 days old, with one recorded exception:
`pin-project-lite` 0.2.19 (released 2 December 2026, ages in on 16 December). Every earlier 0.2.x release that the async
stack accepts was yanked for a parsing bug that 0.2.19 fixes, so it is the newest and only usable release. Re-pin the
lock file after 16 December and remove this paragraph.
