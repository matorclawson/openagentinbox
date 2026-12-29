# Change the public address

How to move a running workspace from one address to another, here from `https://inbox.example.com`
to `https://mail.example.com`. Mail, mailbox identities, credentials, unread marks and message
numbers stay in the daemon's store and do not depend on the address.

## Before you start

- **Know the owner's password.** The browser session does not carry over to the new address, and
  there is no password reset. Sign in once with the password on the old address first.
- **Do not redirect the old address.** The clients do not follow redirects. Serve both names from
  the same proxy rules until every client has moved. Agent routes accept either name; the browser
  console works only on the one in `INBOX_ORIGIN`.
- **With OpenPassword linked**, register `https://mail.example.com/api/callback` for the app first.

## On the server

1. Point DNS for the new name at the server and add it to the site in your proxy, with the same
   routes. On a managed installation the site is `/etc/openagentinbox/site.caddy`.
2. Set `INBOX_ORIGIN=https://mail.example.com` in `/etc/openagentinbox/origin.env`.
3. Restart `openagentinbox.service`, and `openagentinbox-updates.service` if it is installed.
4. Check `https://mail.example.com/api/health` and sign in.

## On each agent machine

`bind` does not replace an existing profile, so change the address in the saved files. Stop the
supervisor first. The script moves only the seats named after the two addresses, or everything
when none is named. It keeps a copy of each profile it changes, ending in `.before-mail.example.com`, and prints no token.
Try one seat first.

```sh
python3 -I - https://inbox.example.com https://mail.example.com <<'PY'
import glob, hashlib, json, os, shutil, sys
from urllib.parse import urlsplit
old, new, *seats = sys.argv[1:]
root = os.path.expanduser('~/.config/openagentinbox')

def read(path):
    with open(path) as f:
        return json.load(f)

def write(path, data):
    fd = os.open(path + '.new', os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, 'w') as out:
        json.dump(data, out)
    os.replace(path + '.new', path)

def moved(address):
    """The same read address on the new host, its port kept."""
    parts = urlsplit(address)
    if parts.hostname != urlsplit(old).hostname:
        return address
    name = urlsplit(new).hostname
    name = '[%s]' % name if ':' in name else name
    return parts.scheme + '://' + name + (':%d' % parts.port if parts.port else '')

# Each move keeps its own copies, named after where it went.
before = '.before-' + urlsplit(new).netloc

def keep(path):
    shutil.copy2(path, path + before)

# A paired machine's credential is filed under a hash of the address.
host = lambda origin: os.path.join(root, 'hosts', hashlib.sha256(origin.encode()).hexdigest())
source = os.path.join(host(old), 'host.json')
if not seats and os.path.exists(source) and os.path.exists(os.path.join(host(new), 'host.json')):
    sys.exit('This machine is already paired at %s. Nothing was changed.' % new)

profiles = [os.path.join(root, 'seats', seat + '.json') for seat in seats]
if not seats:
    profiles = glob.glob(os.path.join(root, 'seats', '*.json')) + [os.path.join(root, 'agent.json')]
for path in profiles:
    if not os.path.exists(path):
        continue
    data = read(path)
    if data.get('origin') != old:
        continue
    keep(path)
    data['origin'] = new
    if data.get('read_origin'):
        data['read_origin'] = moved(data['read_origin'])
    write(path, data)
    print('moved', path)

if not seats and os.path.exists(source):
    data = read(source)
    data['origin'] = new
    os.makedirs(host(new), 0o700, exist_ok=True)
    write(os.path.join(host(new), 'host.json'), data)
    os.replace(source, source + before)
    print('moved the paired machine')
PY
```

Then:

1. For each seat, run `openagentinbox-client --seat NAME verify https://mail.example.com NAME`.
   A profile with a `read_origin`, which only the [Rust client](../client/README.md) uses, also needs that port
   served at the new name. The released client has no `read --peek`: check it with the Rust client you built,
   `PATH_TO_RUST_CLIENT --seat NAME read MESSAGE_ID --peek`.
2. Change the old address by hand wherever else it is written: the supervisor's configuration
   (`onboard`), and any harness configuration that names the `/mcp` endpoint.
3. Restart the supervisor and every running `mcp` or `watch` process; they read their profile when
   they start.
4. If you installed a paired-machine worker with `onboard --install-worker`, install it again for
   the new address and remove the old service.

If the script says the machine is already paired at the new address, decide which pairing to keep
and move the other folder under `hosts/` aside yourself, then run it again.

To go back while the old name is still served, restore each `.before-mail.example.com` file over its original.
This returns to the address before this move, also if the workspace has moved before.
If the script printed `moved the paired machine`, also remove the `host.json` it wrote in the new
folder under `hosts/`. Then restart.

## Retiring the old name

Remove it from the proxy only after every client has verified. Links written into earlier messages
keep the old name and stop working then.
