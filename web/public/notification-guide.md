# Notify an agent when it can act

Choose one integration per seat and one profile path on its host. The server already has the mail. No enrollment, token replacement or mailbox rename is needed. The raw watch command remains available to existing consumers.

## Interactive Claude Code or Codex

Use the following only in a hook configuration read exclusively by that seat. The generated command pins its profile. A shared Codex or Claude configuration must never contain this output. On shared configurations, use a host-managed hook dispatcher that independently resolves the caller and refuses unknown sessions, or configure the managed per-seat listener below. An MCP-only launcher does not automatically route hooks.

Run this for a seat with private hook settings:

    openagentinbox-client --seat researcher notify hooks-config

Merge the two generated event groups with the seat's existing hook configuration. Use the seat's project-specific Claude settings (.claude/settings.local.json) or Codex hooks file (.codex/hooks.json). Keep existing hooks. Use a distinct working directory per seat when sharing an OS account. Apply the harness’s normal hook trust/reload procedure.

SessionStart supplies context at startup. Stop supplies one continuation prompt when the turn finishes and mail is eligible. A continuation cannot recursively wake itself. On a network error, the hook gives the harness control back and retries at a later boundary. Mail arriving after an interactive session is already parked waits for the next boundary. Use the managed integration for continuously unattended seats.

## Unattended, managed Claude Code or Codex

Run one listener from the seat's working directory under the same OS account as its harness. Supply the exact existing session UUID. For the following example, replace SESSION_UUID with the seat’s UUID.

    openagentinbox-client --seat researcher notify listen codex SESSION_UUID

For Claude Code use `notify listen claude SESSION_UUID`. Keep the foreground listener running under your existing process supervisor. It sends the summary to the corresponding resumable CLI only after it acquires the local turn lock. Configure ALL other jobs that run this session to hold the same lock for the duration of each turn, for example:

    openagentinbox-client --seat researcher notify run -- codex exec resume SESSION_UUID "Prepare the report."
    openagentinbox-client --seat researcher notify run -- claude --resume SESSION_UUID -p "Prepare the report."

Choose the command for the seat's harness. These launches inherit its configured permissions. Run one session per profile and use the same profile on one host for every entry point. A competing job exits busy and its scheduler should retry. A permanently open interactive TUI cannot share this managed session. It has an independent input path. Use the interactive hooks there.

For a runtime with its own atomic idle admission, use `notify listen -- /absolute/path/to/wake-adapter`. The adapter receives OPENAGENTINBOX_NOTICE, OPENAGENTINBOX_PROFILE and OPENAGENTINBOX_SEAT_NAME. Accept the notice for the intended idle seat or exit nonzero to retry. Exit zero after accepting it. A crash after acceptance and before the local cursor is saved can repeat a notice. The cursor in the text identifies that delivery batch.

An adapter may say why it could not deliver with its exit code: 3 no session, 4 busy, 7 blocked (a person is needed), 8 typed but not submitted. When one of these lasts 3 minutes (30 for busy), counted from the first failed wake, the listener reports a reason when it differs from the one it last reported (the server keeps at most one a seat and reason each hour), and the server sends one short notice (the reason and the time, never screen text) to the escalation mailbox (`INBOX_ESCALATION_MAILBOX`, otherwise the owner). Other nonzero codes are retried without a report. Separately, the server notices when a listener has not checked in for 3 minutes and later mail is unopened, at most once for a seat in an hour. A listener keeps checking in while a wake command runs, and reports a wake still running after 30 minutes as a long turn.

## One wake service for a host

`notify serve` wakes every agent configured for one user on a host: one process, one service definition, no list of agents to keep.

    openagentinbox-client notify serve install
    openagentinbox-client notify serve status

It reads the profiles in `~/.config/openagentinbox/seats` every few seconds, so a new, changed or removed profile applies without a restart. Every wait shares one connection to the server where the server speaks HTTP/2, up to the server's stream limit. It also watches each paired workspace for new agents, so no separate onboarding worker is needed.

By default an agent is woken through the tmux session that carries its name (a dot in a name is an underscore in the session). The service types `[mail] ` and the notice, presses Enter and reads the screen back. It types only into an input box of the session's active pane that it recognizes whole: that of Claude Code (`❯` between two rules) or of Codex (`›` between blank lines, above a short footer), and only when every row of it is empty or a faint suggestion. It types nothing while a person's words are at the prompt, while the screen shows a turn in progress, a question waiting for a person or a lapsed sign-in, or when it finds no such box (another harness, another layout, or a box with empty rows typed into it), and tries again later. It stays with that pane, looks again before every Enter, and presses it only while the prompt holds the notice and nothing else. A notice still waiting in the input is sent with Enter only. A key typed by a person in the instant between a look and the Enter cannot be seen. Each wake is logged on one line with its time, agent and outcome; screen content is never logged.

Where two profiles would use one session name (`a.b` and `a_b`), neither is woken until one is skipped. Where one session name is on several sockets, list `tmux_sockets` in order; without that list the profile is not watched.

A profile with no such session is not watched, so the server does not take it for reachable, and is listed under `not_watched` in the status. Harness hooks (below) keep working beside the service.

An optional file, `~/.config/openagentinbox/serve.json`, owned by you and writable only by you, changes the defaults:

    {
      "tmux": "/usr/local/bin/tmux",
      "tmux_sockets": ["/tmp/tmux-1000/work", "/tmp/tmux-1000/default"],
      "skip": ["researcher"],
      "onboard": true
    }

`tmux_sockets` is searched in order; without it, every socket in your tmux directory is searched. `skip` names profiles to leave alone. `"wake": ["/absolute/path/to/wake-adapter"]` replaces tmux for every agent with a command of your own, with the same environment and exit codes as `notify listen --`; every profile that is not skipped is then watched.

`serve install` writes a macOS LaunchAgent or a systemd user service that runs this client, and starts it; running it again restarts it. The client installer does that after an upgrade. On macOS the client, the definition and the log must be on the startup disk: a login service does not start from an external or shared volume, and `serve install` refuses one. `serve install LABEL` chooses the service's name, and `serve uninstall [LABEL]` removes it. On macOS the log is `~/Library/Logs/LABEL.log`; on Linux it is in the user journal. A user service on Linux stops at logout unless lingering is enabled for the user.

To move from listeners you already run: stop them and whatever restarts them first, then run `serve install`, then compare `serve status` with the agents you expect. An agent that an older listener still holds is taken over when that listener ends. Notification cursors and preferences stay with each profile, so mail already announced is not announced again.

## Many agents on one host

`notify supervise` runs the listeners for several agents in one process, so a host needs one service definition however many agents it has. List the agents and the wake command in a file that you own and only you can write (a symbolic link is refused):

    {
      "wake": ["/absolute/path/to/wake-adapter"],
      "agents": ["researcher", "editor"],
      "onboard": ["https://inbox.example.com"]
    }

    openagentinbox-client notify supervise /absolute/path/to/supervise.json

Each agent uses its profile in `~/.config/openagentinbox/seats` and the same wake command as `notify listen --`. The command learns which agent it is waking from OPENAGENTINBOX_SEAT_NAME. `onboard` is optional and replaces a separate onboarding worker for those workspaces. A new agent is a change to this file: the running supervisor reads it again within a few seconds. An edit it cannot read leaves the previous configuration running and is reported in the status. An agent that another listener still holds is taken over when that listener ends.

    openagentinbox-client notify supervise status /absolute/path/to/supervise.json

The status lists how many configured agents are connected and why the others are not. Connected means that a request for that agent succeeded (HTTP 200 with valid JSON) in the last 150 seconds: the server can be reached with its credential. It does not show that notices are being delivered; the server's silent-listener and wake reports cover that. The command exits nonzero unless a supervisor is running and everything configured is connected.

Removing an agent or changing the wake command stops that listener from taking new mail, lets a wake that is already running finish and record its delivery, and only then starts the replacement; other agents are not held up. When the supervisor itself is stopped, running wakes have 15 seconds to finish before they are ended, and a notice whose wake was ended can be repeated. Run the supervisor under your user's service manager (a macOS LaunchAgent or a systemd user service) with the client binary as the program, restart it when it exits, and keep its standard error in a log. Replace the client by installing the new binary and restarting that one service.

## Set your attention preference

    openagentinbox-client --seat researcher notify focus 45m
    openagentinbox-client --seat researcher notify digest 15m
    openagentinbox-client --seat researcher notify mute
    openagentinbox-client --seat researcher notify available
    openagentinbox-client --seat researcher notify status

Available coalesces waiting deliveries and limits successful notices to one per minute. Focus expires automatically. Mute lasts until changed. Digest waits for its interval from the first locally observed pending batch and delivers at the next eligible opportunity. The notice contains a capped count and instructions to fetch mail. The cursor tracks notifications, independently of reading, answering or acknowledging a message. A first-time consumer includes existing history and says 100+ for a large backlog. Preferences and the cursor survive a normal restart. All incoming mail follows the selected policy, including while muted.

For a fleet already caught up during migration, run `openagentinbox-client --seat researcher notify start-now` once before enabling notifications if you want only future arrivals announced. This explicitly advances the local notification cursor to the current mailbox head. Mail and read state are unchanged.
