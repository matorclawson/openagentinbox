"""Managed Linux checks. No install, publication or service lifecycle actions."""
import fcntl,json,os,pwd,shutil,subprocess,sys,tempfile
from pathlib import Path
runner=Path('/srv/ac.zeo/runners')
source=Path(__file__).resolve().parents[1]
if os.geteuid()==0 or pwd.getpwuid(os.geteuid()).pw_name!='ac-zeo-runner':
    sys.exit('managed gate requires the dedicated non-root runner')
if not source.is_relative_to(runner) or runner.resolve()!=runner or source==runner:
    sys.exit('checkout must be under the runner root')
if subprocess.check_output(['findmnt','-n','-o','FSTYPE','-T',str(runner)],text=True).strip() in ('tmpfs','ramfs'):
    sys.exit('on-disk runner required')
for tool in ['cargo','rustc','node','npm']:
    if not Path(shutil.which(tool) or '.').resolve().is_relative_to('/opt/ac.zeo/toolchains'):
        sys.exit(f'expected pinned {tool}')
with os.fdopen(os.open(runner/'host.lock',os.O_RDWR|os.O_CREAT|os.O_NOFOLLOW,0o600),'r+') as lock:
    fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
    with tempfile.TemporaryDirectory(dir=runner,prefix='ac.zeo.oai-') as work:
        root=Path(work)
        env={'PATH':os.environ['PATH'],'HOME':work,'LANG':'C.UTF-8','NEXT_TELEMETRY_DISABLED':'1',
             'CHROME_PATH':os.environ['CHROME_PATH'],'TEST_PROFILE':'release','INBOX_PRECHECKED':'1'}
        for var in ['TMPDIR','CARGO_TARGET_DIR','CARGO_HOME','npm_config_cache','XDG_CACHE_HOME','TMUX_TMPDIR']:
            # Chromium puts a socket below TMPDIR, and the whole path must stay under 108 bytes.
            d=root/('t' if var=='TMPDIR' else var)
            d.mkdir(mode=0o700)
            env[var]=str(d)
        exe=root/'CARGO_TARGET_DIR/release/openagentinbox'
        env['INBOX_DAEMON']=str(exe)
        env['INBOX_BROWSER_FAILURE_SCREENSHOT']=str(root/'browser-failure.png')
        def run(*cmd,web=False):
            subprocess.run(cmd,cwd=source/'web' if web else source,env=env,check=True)
        run('python3','-B','scripts/policy.py')
        run('python3','-B','tests/packaging.py')
        run('npm','ci',web=True)
        run('npm','run','typecheck',web=True)
        run('npm','run','build',web=True)
        run('node','web/scripts/routes-table.mjs','--check')
        run('cargo','check','--locked','--workspace')
        run('cargo','build','--release','--locked','--bin','openagentinbox')
        run('python3','tests/activation.py')
        options=['--release','--locked','--features','isolated-fixtures']
        run('cargo','build',*options,'--bin','openagentinbox')
        run('cargo','test',*options,'--workspace','--','--test-threads=1')
        run('npm','test',web=True)
        run('python3','tests/unified.py')
        run("python3","tests/resilience.py")
        run("python3","tests/triage.py")
        run("python3","tests/incremental.py")
        run('python3','tests/journey.py','--browser')
        run('node','web/tests/browser.cjs',str(exe))
        for suite in ['v3/cases','v1/read-service']:
            run('python3','scripts/conformance.py','--client','rust='+str(exe),'--daemon',str(exe),'--read-service',str(exe),'--case-directory','contracts/'+suite)
