"""Managed native checks only. Run Darwin inside the controller host lease."""
import argparse,resource,time,fcntl,os,pwd,secrets,shutil,subprocess,sys,tempfile
from pathlib import Path
parser=argparse.ArgumentParser()
parser.add_argument('--repeat',action='store_true')
parser.add_argument('--darwin',action='store_true')
parser.add_argument('--approved-sanitized-copy',type=Path)
args=parser.parse_args()
mac=sys.platform=="darwin"
if not mac and sys.platform!="linux":
    sys.exit("managed Linux or Darwin host required")
if args.darwin and not mac:
    sys.exit("Darwin gate requires a native Mac")
runner=Path("/Users/Shared/ac.zeo" if mac else "/srv/ac.zeo/runners")
# The Mac runner root is root-owned: the gate account writes in gate-work.
scratch=runner/"gate-work" if mac else runner
account="ac-zeo-gate" if mac else "ac-zeo-runner"
source=Path(__file__).resolve().parents[1]
if os.geteuid()==0 or pwd.getpwuid(os.geteuid()).pw_name!=account:
    sys.exit("managed gate requires "+account)
if not source.is_relative_to(runner) or runner.resolve()!=runner or source==runner:
    sys.exit("checkout must be under the runner root")
if mac:
    import plistlib
    device=subprocess.check_output(["df","-P",str(runner)],text=True).splitlines()[-1].split()[0]
    volume=plistlib.loads(subprocess.check_output(["/usr/sbin/diskutil","info","-plist",device]))
    if volume.get("FilesystemType")!="apfs":
        sys.exit("approved APFS runner required")
else:
    if subprocess.check_output(["findmnt","-n","-o","FSTYPE","-T",str(runner)],text=True).strip() in ("tmpfs","ramfs"):
        sys.exit("on-disk runner required")
for tool in ("cargo","rustc","node","npm"):
    if not Path(shutil.which(tool) or ".").resolve().is_relative_to("/opt/ac.zeo/toolchains"):
        sys.exit(f"expected pinned {tool}")
if not shutil.which("tmux"):
    sys.exit("native tmux required for the seat integration test")
if not Path(os.environ.get("CHROME_PATH","")).is_file():
    sys.exit("CHROME_PATH must point to the browser executable")
os.umask(0o077)
with os.fdopen(os.open(runner/'host.lock',os.O_RDWR|os.O_CREAT|os.O_NOFOLLOW,0o600),'r+') as lock:
    fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
    # A short name keeps test sockets inside the portable path budget.
    root=scratch/('o'+secrets.token_hex(2))
    root.mkdir(mode=0o700)
    try:
        work=str(root)
        env={'PATH':os.environ['PATH'],'HOME':work,'LANG':'C.UTF-8','NEXT_TELEMETRY_DISABLED':'1',
             'CHROME_PATH':os.environ['CHROME_PATH'],'CARGO_BUILD_JOBS':'1','TEST_PROFILE':'release','INBOX_PRECHECKED':'1'}
        for var in ['TMPDIR','CARGO_TARGET_DIR','CARGO_HOME','npm_config_cache','XDG_CACHE_HOME','TMUX_TMPDIR']:
            d=root/{"TMPDIR":"t","TMUX_TMPDIR":"s"}.get(var,var)
            d.mkdir(mode=0o700)
            env[var]=str(d)
        if len(os.fsencode(env['TMPDIR']))+64>103:
            sys.exit("socket directory exceeds the portable path budget")
        exe=root/'CARGO_TARGET_DIR/release/openagentinbox'
        env['INBOX_DAEMON']=str(exe)
        env['INBOX_BROWSER_FAILURE_SCREENSHOT']=str(root/'browser-failure.png')
        def run(*cmd,web=False):
            start=time.monotonic()
            try:
                subprocess.run(cmd,cwd=source/'web' if web else source,env=env,check=True)
            finally:
                peak=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
                mib=peak/(1048576 if mac else 1024)
                print(f"{' '.join(cmd[:2])} elapsed={time.monotonic()-start:.1f}s cumulative_child_maxrss={mib:.1f}MiB",flush=True)
        run('python3','-B','scripts/policy.py')
        run('python3','-B','tests/packaging.py')
        run("python3","-B","tests/migration_checks.py")
        run("python3","-B","tests/search_budget.py")
        run("python3","-B","tests/search_probe.py")
        run('npm','ci',web=True)
        run('npm','run','typecheck',web=True)
        run('npm','run','build',web=True)
        run('node','web/scripts/routes-table.mjs','--check')
        run('cargo','check','--locked','--workspace')
        run('cargo','build','--release','--locked','--bin','openagentinbox')
        run('python3','tests/activation.py')
        # Preserve the default binary separately. No output of this gate is a release.
        (root/'default').mkdir()
        exe.rename(root/'default'/'openagentinbox')
        options=['--release','--locked','--features','isolated-fixtures']
        run('cargo','build',*options,'--bin','openagentinbox')
        run('cargo','test',*options,'--workspace','--','--test-threads=1')
        # Capture only the synthetic search counters, never unrelated test output.
        run('cargo','test',*options,'-p','openagentinboxd','--bin','openagentinbox',
            'mail::search_streams_first_page_across_density_boundary','--','--exact','--nocapture')
        run('npm','test',web=True)
        run('python3','tests/unified.py')
        run("python3","tests/resilience.py")
        run("python3","tests/triage.py")
        run("python3","tests/migration_rehearsal.py","--synthetic")
        if args.approved_sanitized_copy is not None:
            # The rehearsal only accepts input inside its private, random
            # TMPDIR. Stage offline from the same managed runner root.
            sys.path.insert(0,str(source/'tests'))
            from migration_guard import copy_offline
            with tempfile.TemporaryDirectory(dir=env["TMPDIR"]) as staging:
                snapshot=Path(staging)/'approved.sqlite'
                copy_offline(args.approved_sanitized_copy,snapshot,runner)
                snapshot.chmod(0o400)
                run("python3","-B","tests/migration_rehearsal.py",
                    "--approved-sanitized-copy",str(snapshot))
        else:
            print("M02 pending. No approved sanitized snapshot supplied.",flush=True)
        run("python3","tests/incremental.py")
        # Force both pending requests and reverse their responses once per gate.
        run('node','web/tests/browser.cjs',str(exe),'--sent-only')
        # Always run both once. The native repeat lane targets each reported failure.
        repeats=20 if args.repeat else 1
        for i in range(repeats):
            print(f"native browser repetition {i+1}/{repeats}",flush=True)
            if mac or i==0:
                run('python3','tests/journey.py','--browser')
            if not mac or i==0:
                run('node','web/tests/browser.cjs',str(exe))
        for suite in ['v3/cases','v1/read-service']:
            run('python3','scripts/conformance.py','--client','rust='+str(exe),'--daemon',str(exe),'--read-service',str(exe),'--case-directory','contracts/'+suite)
    finally:
        shutil.rmtree(root)
