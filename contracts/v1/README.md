# Contracts, version 1

Behaviour every implementation must show, driven from outside and written as data. The first set covers
`openagentinbox-client`. It describes what the client does today; a second implementation joins by passing it.

On a build or gate host, at the checkout root (Python 3.10 or later, standard library only):

```sh
make conformance                       # the Go client against the Go server
python3 scripts/conformance.py --client go=PATH --client other=PATH --daemon PATH
```

A daemon case that sets `"read_service": true` also starts the read-only service (`--read-service PATH`, started as
`BINARY serve` from the same variables, on a port of its own and the daemon's data directory), so that mail is written
through the daemon and read through the service; see [the read service](../../docs/design/read-service.md). A case that
needs it without the option is a failure.

Every case with a `switch` step runs once for each ordered pair of writer and reader, so files and server state left by
one implementation are used by the other. A case that cannot run is a failure; nothing is skipped. The one exception is
a case that names a `platform` (`darwin` or `linux`) because the client itself behaves differently there: on another
platform it is listed as `n/a` and counted in the summary as not run.

## The read service suite

`read-service/` is the contract of the read-only service and of `read --peek` and `export`, which the daemon and its
client do not have. `make verify-read-service` runs it with the clients that implement them, today the Rust one;
`make conformance` does not. A client that adds the two commands joins by passing it.

| case | covers |
|---|---|
| `client.mail.read-origin` | a profile's `read_origin` takes `export` and `read --peek` and nothing else, and only on the host of `origin` |
| `client.mail.read-peek` | [reading without opening](../../docs/design/read-without-opening.md): the peek route, path escaping, a 404 exits 1 with no fallback to read, an unknown option refused before any request |
| `client.mail.read-peek-daemon` | against a real store: a peek changes no receipt and no count, across implementations; an unknown id is refused with its code; a later read opens |
| `client.mail.export` | [exporting a mailbox's own mail](../../docs/design/export-own-mail.md): the query, the cursor, bodies off, the page size, a refusal, an unknown option or a page size out of range refused before any request |
| `client.mail.export-daemon` | against a real store: own sent with all copies and own received with its own copy only, nothing addressed to others, export writes nothing, items without bodies exactly, a one-item page resumed from its next with a later arrival included once, a position that is not the caller's own resumed from, an exactly full last page ending with next null, a bad cursor refused with its code |

## What is compared

The client is driven as a user drives it: arguments, environment and standard input. A case compares the exit status,
the requests the server received, the printed result where it is data, and the files left in a temporary home with
their permissions. It never compares error text. The client's refusals have no codes of their own today, so a refusal
is exit status 1, nothing on standard output, unchanged files and only the requests the case lists. Standard error is
searched only for a value a caller needs, such as the retry key. MCP errors are compared by their numeric code.

## Case files

`cases/NAME.json` holds `about`, optionally `"server": "daemon"` and `platform`, and `steps`. By default the server
is a script: it answers with what the step lists, in order, and records what it received. A daemon case uses a real
server with a fresh store and a signed-in owner.

`${name}` stands for a value: `origin`, `read_service_origin` (in a case with `read_service`), `alias_origin` (the same server as `localhost`), `dot_origin` (the same server
as `localhost.`, which is not a loopback name the client accepts over plain HTTP), `home` (the temporary home, also the working directory), `hostname`, `version`
(from `VERSION`), `origin_id` (SHA-256 of the origin, hex) or a saved one.

| step | fields |
|---|---|
| `run` | arguments; `env`, `stdin`, `exit` (0), `answers`: `status`, `json` or `text`, `headers`; `requests`; `stdout` (exact text or a matcher), `stdout_json`, `stdout_lines` (one JSON value per line), `stderr_has`; `lanes`, `stop` |
| `write` | a file under the home; `json` or `text`, `mode` (`0600`) |
| `file` | `absent`, or `mode`, `json`, `text` |
| `dir` | `mode`, `entries` (sorted names) |
| `keep`, `kept` | remember files, then require the same bytes and mode, or the same absence |
| `do: "switch"` | later runs use the reader |
| `api` | daemon cases: an owner request, or an agent's with `token`; `data`, `status`, `json`; `via` (`daemon`, or `read-service` in a case with `read_service`) |

A request is `method`, `target` (path and query, byte for byte), `bearer`, `paired` (the paired client's credential
header), `headers`, and `json` or `body`. A request that names no `bearer` or `paired` must not carry one. A request that
names no body must have none. `stdin`, a written `text` and an answer's `text` may be a list of strings and `{"fill": CHARACTER, "count": N}`.

A command that keeps running, such as `onboard ORIGIN --watch`, takes `"stop": true`: the runner stops it with SIGTERM
once every scripted answer has been taken and no request has come for a second, and then compares its exit as usual. An
answer `{"hold": true}` is never sent; the request waits on it until the stop, so a loop that would otherwise go on
asking is held still. A command that runs two loops at once lists `lanes`, request paths such as
`["/api/agent/probe/", "/api/agent/"]`: each request belongs to the longest lane its target starts with, each answer
names its `lane` and is given only to that lane, in order, and requests are compared in order within each lane, so the
loops may interleave in any way. In such a step each expected `target` is a path, not a matcher.

Values compare exactly, with their JSON types. The matchers are `{"$match": REGEX}` (the whole string),
`{"$min": N}` (a number, at least N), `{"$same": NAME}` (exactly the value saved as NAME, with its JSON type),
`{"$clock": SECONDS}` (a whole Unix time: some second of this case plus that many), `{"$any": true}`,
`{"$has": {...}}` (these fields at least) and `"$save": NAME` beside any of them.

A refusal case gives the command everything it would need to reach the server if that refusal were missing, such as
an invalid form of the server's own origin, so that an unrelated failure cannot pass it. Inside `$match` a saved value
stands for its own characters.

A case is checked whole before it runs: it needs steps that run the client, and an unknown or misplaced field, an
expectation that would be ignored or a repeated name fails it. The scripted server records a request of any method, and
a malformed one, so "no request" means none. Compared text must be UTF-8. `tests/conformance-runner.py` holds the
runner to this.

## Cases

| area | covers |
|---|---|
| `client.cli` | version, help, refusals before any request |
| `client.profile` | selection of a profile, private and valid profiles only |
| `client.join` | origin and name rules, the profile created once, roster tickets, paired-client proof |
| `client.identity` | bind, verify, use-name |
| `client.host` | login and its recovery, status, host-info, handshake and tickets |
| `client.mail` | every mail command's request, retry keys, attachments, failed answers and redirects, retry across a switch |
| `client.watch` | the saved cursor, resumed by either implementation |
| `client.notify` | mute, focus and digest preferences and their timers, the start and stop hooks, start-now, run and hook wiring |
| `client.onboard` | one onboarding pass and each seat outcome, refusals, `--watch` with probe confirmation, and the background worker definition with stand-ins for `systemctl` and `launchctl` |
| `client.mcp` | framing: forwarding, failure codes, invalid and oversized frames |

Behaviour a replacement keeps that no case measures yet: `watch` waits one second after a failed request and doubles
the wait up to 30 seconds; a request is abandoned after 60 seconds; reading commands print the server's bytes unchanged;
each MCP answer is one compact JSON value ended by a newline; a hook gives the server two seconds; and notices are
spaced at least 60 seconds apart (cases show only that a second one at once is held and a long-past one does not hold);
`onboard --watch` waits a minute between passes and after a failed one, and the probe waits five seconds after a failed
request; `onboard --watch` ends with exit 1 on 401 or 403 (one pass without `--watch` is measured); and
`--install-worker` refuses to run as root.

Not yet covered, and required before a replacement client ships: the delivery lock between concurrent notices, and
the listener, `notify supervise` and `notify serve` restart and handover.
