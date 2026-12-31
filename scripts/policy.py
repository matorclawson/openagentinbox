"""Read-only review check. Profile writers also enforce Rust capability types."""
import json,os,re,subprocess,sys
from pathlib import Path
base=Path(__file__).resolve().parents[1]
os.chdir(base)
if os.geteuid()==0:sys.exit("non-root required")
metadata=json.loads(subprocess.check_output(["cargo","metadata","--no-deps","--locked","--offline","--format-version","1"]))
version=Path("VERSION").read_text().strip()
web=json.loads(Path("web/package.json").read_text())
lock=json.loads(Path("web/package-lock.json").read_text())
if any(p["version"]!=version for p in metadata["packages"] if p["name"].startswith("openagentinbox")) or any(x["version"]!=version for x in (web,lock,lock["packages"][""])):
    sys.exit("product, CLI, console and lock versions must agree")
bins=[t['name'] for p in metadata['packages'] for t in p['targets'] if 'bin' in t['kind']]
if bins!=['openagentinbox']:sys.exit(f"unexpected command targets {bins}")
bad=[]
forbidden=re.compile(r'org\.zeroemployee\.|ac\.zeo\.zeocouncil|org\.openpassword\.|ZeoRuntime|/Users/Shared/zeo/|\.local/bin\b|/usr/local/bin\b|/tmp(?:/|["\x27])|\.config/(?!ac\.zeo/)|\.local/(?:state|share)/(?!ac\.zeo[/.])|(?:/opt/|/etc/|/var/lib/|/var/log/|Library/Logs/|Library/Application Support/)(?!ac\.zeo[/.])|\b(?:launchctl|systemctl|apt-get|sudo|cargo run|go run)\b')
for folder,dirs,names in os.walk('.'):
    dirs[:]=[d for d in dirs if d not in {'.git','node_modules','target','dist','.next','__pycache__','out'}]
    for name in names:
        p=Path(folder,name)
        if p.suffix=='.go' or ('bin' in p.parts and re.search(r'\.(bak|old|before-.*|debug)$',name)):
            bad.append(str(p))
        if p.parts[0] in {'tests','contracts','evidence','vendor'} or 'tests' in p.parts:continue
        if p.suffix in {'.plist','.service','.sh'} or (p.parts[:2]==('web','public') and p.stat().st_mode&0o111):
            bad.append(f"host helper or unit in product: {p}")
        if p.suffix not in {'.rs','.tsx','.ts','.mjs','.toml','.yml','.yaml','.py'} and p.name!='Makefile' and p.parts[:2]!=('web','public'):continue
        if p.name=='policy.py' or p.suffix in {'.woff2','.png','.ico','.svg'}:continue
        try:s=p.read_text()
        except UnicodeDecodeError:continue
        tests_at=s.partition("#[cfg(test)]\nmod tests {")[0].count("\n")+1
        for n,line in enumerate(s.splitlines(),1):
            # Restrict exceptions to specific literals in their owning modules.
            literals={
                'client/src/paths.rs':['.config/openagentinbox','.config/ac.zeo.openagentinbox.cli','Library/Logs/openagentinbox-wake','/tmp'],
                'src/policy.rs':['.local/bin','.config/systemd/user','/etc/systemd/system/ac.zeo.openagentinbox.server.service'],
                'client/src/seat.rs':['/opt/homebrew/bin','/usr/local/bin'],
                'client/src/tmux.rs':['/opt/homebrew/bin/tmux','/usr/local/bin/tmux'],
                'connectors/pomar/src/lib.rs':['/etc/x','/work/../etc/x','/tmp'],
            }
            if str(p)=='scripts/namespace_contracts.py':
                line=line.replace('.config/openagentinbox','').replace('.config/ac.zeo.openagentinbox.cli','').replace('systemctl --user enable','').replace('systemctl --user start','')
            if p.parent==Path('client/src') and n>tests_at:
                for fixture in ['Library/Logs/shared.log','.config/shared-serve.json','/tmp/s','.config/openagentinbox/seats/a.json','.config/openagentinbox','~/.local/bin/zmsg']:
                    line=line.replace(fixture,'')
            for literal in literals.get(str(p),[]):
                line=line.replace('"'+literal+'"','""')
            if forbidden.search(line):bad.append(f"{p}:{n} {line.strip()[:110]}")
for f in ['web/public/install-client.sh','web/public/roster-apply.sh','web/public/setup-mail-edge.sh','client/src/service.rs','updater/src/upgrade.rs']:
    if Path(f).exists():bad.append(f"retired component {f}")
if bad:sys.exit('\n'.join(bad))
print("PASS single Cargo binary, host boundary, installation path and Go checks")
