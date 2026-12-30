"""In-memory invalid and valid archive fixtures. No executable is built."""
from io import BytesIO
from pathlib import Path
import sys,tarfile
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'scripts'))
from check_payload import inspect

def test(names,mode=0o555,kind=tarfile.REGTYPE):
    buf=BytesIO()
    with tarfile.open(fileobj=buf,mode='w:gz') as tar:
        for name in names:
            item=tarfile.TarInfo(name)
            item.size=1
            item.mode=mode
            item.type=kind
            tar.addfile(item,BytesIO(b'x'))
    buf.seek(0)
    try:inspect(buf)
    except ValueError:return False
    return True
one=['openagentinbox']
assert test(one)
assert not test([])
assert not test(one+one)
assert not test(one+['oai'])
assert not test(['../openagentinbox'])
assert not test(one,0o755)
assert not test(one,kind=tarfile.SYMTYPE)
assert not test(one,kind=tarfile.LNKTYPE)
print('PASS one regular 0555 executable, no duplicates, aliases, traversal, writable files or links')
