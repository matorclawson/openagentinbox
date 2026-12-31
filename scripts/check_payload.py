"""Review tar structure without extraction or execution. Signatures are verified separately."""
import json,tarfile,sys,hashlib
from pathlib import Path

def inspect(stream):
    with tarfile.open(fileobj=stream,mode='r|gz') as tar:
        item=tar.next()
        if (item is None or item.name!='openagentinbox' or item.type not in (tarfile.REGTYPE,tarfile.AREGTYPE)
            or item.linkname or item.mode!=0o555 or item.sparse is not None or not 0<item.size<=512*1024*1024):
            raise ValueError('expected one read-only executable named openagentinbox')
        if tar.next() is not None:raise ValueError('additional content in payload')
if __name__=='__main__':
    if len(sys.argv)!=3:sys.exit('expected verified JSON report and artifact directory')
    report=json.loads(Path(sys.argv[1]).read_text())
    if report.get('product')!='openagentinbox' or not report.get('verifiedArtifacts'):sys.exit('missing verification report')
    for obj in report['verifiedArtifacts'].values():
        name=obj['file']
        if Path(name).name!=name:sys.exit('unexpected path')
        path=Path(sys.argv[2])/name
        if path.is_symlink() or not path.is_file():sys.exit('unexpected file')
        with path.open('rb') as f:
            if hashlib.file_digest(f,'sha256').hexdigest()!=obj['sha256']:sys.exit('payload changed')
            f.seek(0)
            inspect(f)
    print('PASS archive structure only. Activation remains blocked.')
