"""Exercise only a temporary HOME, loopback and the isolated-fixtures build."""
import json, os, socket, subprocess, sys, tempfile, time, uuid
from pathlib import Path
from urllib.request import urlopen

binary = Path(os.environ['CARGO_TARGET_DIR'])/'release/openagentinbox'
os.umask(0o077)
# Where src/policy.rs puts the command and the state on each platform.
command_path, state_path = (
    ('Library/Application Support/ac.zeo/bin/openagentinbox', 'Library/Application Support/ac.zeo.openagentinbox')
    if sys.platform == 'darwin' else
    ('.local/share/ac.zeo/bin/openagentinbox', '.local/share/ac.zeo.openagentinbox'))
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp).resolve()
    env = dict(HOME=str(home), PATH=tmp+':'+os.environ['PATH'])
    def run(*args, stdin='', fail=False):
        proc = subprocess.run([binary,*args], env=env, cwd=home, text=True,
                              input=stdin, capture_output=True, timeout=10)
        assert bool(proc.returncode) == fail, (args, proc.returncode,proc.stderr)
        return (proc.stderr or proc.stdout) if fail else proc.stdout
    def call(*args, **kwargs):
        return json.loads(run(*args, **kwargs))
    plan=call('install','--dry-run')
    assert not plan['activation'] and not list(home.iterdir())
    assert Path(plan['command'])==home/command_path
    for args in [('install',),('service','install'),('notify','serve','install'),('upgrade','apply','1.2.3'),('upgrade','rollback'),('release','apply')]:
        run(*args,fail=True)
    assert not list(home.iterdir())
    print('PASS no host changes, no self-install or upgrade')
    assert call('schema')['version']==call('--json','version')['version']
    token=home/'operator'
    token.write_text(run('init'))
    env['INBOX_OPERATOR_FILE']=str(token)
    root=home/state_path
    old=home/'.local/share/ac.zeo.openagentinbox.server'
    old.parent.mkdir(parents=True, exist_ok=True)
    (root/'server').rename(old)
    run('serve',fail=True)
    assert call('migrate-paths')['databaseMoved']
    assert not call('migrate-paths')['databaseMoved']
    assert old.is_symlink() and list((root/'backups').glob('migration-*/console.sqlite'))
    print('PASS checked database migration, backup and second run')
    with socket.socket() as s:
        s.bind(('127.0.0.1',0))
        env['INBOX_PORT']=str(s.getsockname()[1])
    origin='http://127.0.0.1:'+env['INBOX_PORT']
    env['INBOX_DEPLOY_INSTANCE']=instance=str(uuid.uuid4())
    p=subprocess.Popen([binary,'serve'],env=env,cwd=home)
    try:
        for _ in range(100):
            assert p.poll() is None, 'server exited during startup'
            try:
                health=json.load(urlopen(origin+'/api/health',timeout=1))
            except OSError:
                time.sleep(.05)
                continue
            assert health['instance']==instance, 'another server holds the port'
            break
        else:
            raise RuntimeError('server startup')
        for seat in ['alpha','beta']:
            key=call('operator','create',stdin=json.dumps(dict(name=seat)))['token']
            run('--seat',seat,'bind',origin,'--token-stdin',stdin=key+'\n')
        msg=dict(to='beta',subject='Reviews',body='confirm paragraphs',key='unique')
        def submit(**kwargs):
            return call('--json','--seat','alpha','submit',stdin=json.dumps(msg),**kwargs)
        mid=submit()['id']
        assert submit()['id']==mid
        msg['body']='different'
        err=submit(fail=True)
        assert '409' in str(err),err
        assert 'confirm paragraphs' in str(call('--seat','beta','peek',str(mid)))
        assert 'Reviews' in str(call('--seat','beta','search','paragraphs'))
        call('--seat','beta','events')
        assert call('operator','lease',stdin=json.dumps(dict(seat='beta',runtime='test',scopes=1)))['token']
        print('PASS operator, enrollment, submit replay and conflict, peek, search, events, lease')
        snapshot=Path(call('backup')['backup'])
        assert snapshot.parent==root/'backups' and snapshot.is_file()
        for path in ['/clients/linux-amd64','/install-client.sh','/setup-mail-edge.sh','/roster-apply.sh']:
            from urllib.error import HTTPError
            try:urlopen(origin+path)
            except HTTPError as e:assert e.code==410
            else:raise AssertionError(path)
        print('PASS canonical backup and withdrawn distribution endpoints')
    finally:
        p.terminate()
        p.wait(timeout=10)

    canonical=home/'.config/ac.zeo/openagentinbox'
    old=home/'.config/ac.zeo.openagentinbox.cli'
    canonical.rename(old)
    assert Path(call('doctor')['selectedProfiles'])==old
    assert 'read-only' in run('--seat','alpha','bind',origin,'--token-stdin',fail=True)
    assert not canonical.exists()
    call('migrate-paths')
    call('migrate-paths')
    assert old.resolve()==canonical and (canonical/'seats/alpha.json').is_file()
    print('PASS legacy read-only fallback, profile migration and repeat run')
