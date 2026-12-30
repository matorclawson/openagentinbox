"""Test the default build independently from the fixture build."""
import os,subprocess,tempfile,json
from pathlib import Path
exe=Path(os.environ['CARGO_TARGET_DIR'])/'release/openagentinbox'
with tempfile.TemporaryDirectory() as home:
    env={'HOME':home,'PATH':os.environ['PATH']}
    for command in ['install','init','server','serve','reader serve','service install','upgrade apply 1.2.3','upgrade rollback','migrate-paths','worker telegram','notify serve','release apply','backup','backup --standalone','backup export a','backup scrub a','backup seal a','pomar','prune-blobs','prune-backups','prune-backups --apply','reindex-events']:
        p=subprocess.run([exe,*command.split()],env=env,cwd=home,capture_output=True,timeout=3)
        assert p.returncode and b'activation is blocked' in p.stderr,command
    assert not os.listdir(home)
    assert json.loads(subprocess.check_output([exe,'doctor'],env=env))['activation'] is False
    print('PASS default build blocks all 22 tested operational entry points before side effects')
