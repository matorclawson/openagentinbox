"""M02 copy-only comparison. Run exclusively on approved offline, sanitized snapshots."""
from pathlib import Path
import argparse, hashlib
import json
import os
import sqlite3
import subprocess
from contextlib import closing
from urllib.error import HTTPError
from urllib.request import Request, build_opener, ProxyHandler
import tempfile
from fixture_server import launch
from migration_guard import copy_offline, verify_schema, probe
import resource, time

CORE = {'owner', 'agents', 'messages', 'deliveries', 'operations'}

def quote(name):
    return '"' + name.replace('"', '""') + '"'

def ordinary(db, schema):
    # SQLite identifies virtual tables and their shadow tables independently of names.
    return {name for _,name,kind,*_ in db.execute(f'PRAGMA {schema}.table_list')
            if kind == 'table' and not name.lower().startswith('sqlite_')}

def digest(*row):
    import hashlib
    import struct
    h = hashlib.sha256()
    for value in row:
        data = (value if isinstance(value, bytes) else
                struct.pack('>d',value) if isinstance(value, float) else
                str(value).encode())
        h.update(type(value).__name__.encode())
        h.update(len(data).to_bytes(8,'big'))
        h.update(data)
    return h.digest()

def compare_table(db, table):
    from itertools import zip_longest
    name = quote(table)
    def info(schema):
        return list(db.execute(f'PRAGMA {schema}.table_xinfo({name})'))
    source = info('prior')
    target = info('main')
    cols = [r[1] for r in source]
    if not cols or not set(cols).issubset(r[1] for r in target):
        raise RuntimeError(f'column loss in {table}')
    def pk(fields):
        return [quote(r[1]) for r in sorted(fields,key=lambda r:r[5]) if r[5]]
    keys = pk(source)
    if keys != pk(target):
        raise RuntimeError(f'primary key change in {table}')
    fields = ','.join(map(quote,cols))
    def stream(schema):
        return f'SELECT {fields} FROM {schema}.{name} ORDER BY '+','.join(keys)
    schemas = ('prior','main')
    # SQLite allows NULL in some declared primary keys. Such rows can repeat.
    nulls = ' OR '.join(k+' IS NULL' for k in keys)
    ordered = keys and all(
        not db.execute(f'SELECT 1 FROM {schema}.{name} WHERE {nulls} LIMIT 1').fetchone()
        and not any('TEMP B-TREE' in r[3] for r in db.execute('EXPLAIN QUERY PLAN '+stream(schema)))
        for schema in schemas)
    def rows(schema):
        if ordered:
            for row in db.execute(stream(schema)):
                yield tuple((type(v),v) for v in row)
        else:
            # Only fixed-size hashes enter the sorter. Preserve duplicate counts.
            yield from db.execute(f'SELECT row_digest({fields}) AS d FROM {schema}.{name} ORDER BY d')
    for old,new in zip_longest(rows('prior'),rows('main')):
        if old != new:
            raise RuntimeError(f'logical difference in {table}, investigate before cutover')
    return bool(ordered)

def compare(source, dest):
    with sqlite3.connect(dest.as_uri()+'?mode=ro', uri=True) as db:
        db.execute('PRAGMA query_only=ON')
        db.execute('ATTACH DATABASE ? AS prior', (source.as_uri()+'?immutable=1',))
        for schema in ('prior','main'):
            if db.execute(f'PRAGMA {schema}.integrity_check').fetchall()!=[('ok',)]:
                raise RuntimeError(f'{schema} failed integrity')
            if db.execute(f'PRAGMA {schema}.foreign_key_check').fetchone():
                raise RuntimeError(f'{schema} contains inconsistent references')
        before = ordinary(db,'prior')
        missing = (CORE - before) | (before - ordinary(db,'main'))
        if missing:
            raise RuntimeError(f'missing required tables {sorted(missing)}')
        db.create_function('row_digest',-1,digest)
        direct = sum(compare_table(db,t) for t in sorted(before))
        print(f'PASS integrity and original columns across {len(before)} tables, {direct} ordered comparisons')

def snapshot_digest(path):
    h=hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1024*1024),b''):
            h.update(chunk)
    return h.hexdigest()

def authorize(binary,env,dest,home,synthetic):
    """A healthy daemon can still refuse every caller. Sign in on the disposable copy."""
    origin='http://127.0.0.1:'+env['INBOX_PORT']
    client=build_opener(ProxyHandler({}))
    def call(token,path,body=None):
        request=Request(origin+'/api/'+path,data=None if body is None else json.dumps(body).encode(),
                        headers={'Authorization':'Bearer '+token,'Content-Type':'application/json'})
        try:
            with client.open(request,timeout=30) as reply:
                return json.load(reply)
        except HTTPError as error:
            # Keep response bodies and names out of the log.
            raise RuntimeError(f'upgraded store refused {path}: HTTP {error.code}') from None
    with closing(sqlite3.connect(dest.as_uri()+'?mode=ro',uri=True)) as db:
        agent=db.execute("SELECT name FROM agents WHERE key IS NOT NULL AND name!='operator' "
                         "AND name NOT IN(SELECT box FROM archived_boxes) "
                         "AND name NOT IN(SELECT seat FROM seat_instances) LIMIT 1").fetchone()
    # The key is captured, never printed.
    operator=subprocess.check_output([binary,'rotate-operator'],cwd=home,env=env,text=True).strip()
    process=launch(binary,env,origin,cwd=home)
    try:
        call(operator,'admin/overview')
        def refused(token):
            try:
                call(token,'agent/inbox')
            except RuntimeError as error:
                return str(error).endswith('HTTP 401')
            return False
        if synthetic:
            # An active 0.16.0 key survives until rotation. A revoked one stays refused.
            active,revoked=(n.ljust(43,'x') for n in ('synthetic-0160-active','synthetic-0160-revoked'))
            call(active,'agent/inbox')
            if not refused(revoked):
                raise RuntimeError('revoked 0.16.0 credential was not refused')
            call(operator,'admin/rotate',{'name':'delta'})
            if not refused(active):
                raise RuntimeError('rotated 0.16.0 credential was not refused')
            print('PASS synthetic 0.16.0 keys: active kept until rotation, revoked and rotated refused')
        if agent:
            token=call(operator,'admin/rotate',{'name':agent[0]})['token']
            call(token,'agent/inbox')
    finally:
        process.terminate()
        process.wait(10)
    print(f'PASS operator authorization after upgrade, agent regrant and inbox checked={bool(agent)}')

def main():
    parser=argparse.ArgumentParser()
    group=parser.add_mutually_exclusive_group(required=True)
    group.add_argument('--synthetic',action='store_true')
    group.add_argument('--approved-sanitized-copy',type=Path)
    args=parser.parse_args()
    if os.geteuid()==0:
        raise SystemExit('non-root test only')
    runner=Path(os.environ['TMPDIR']).resolve(strict=True)
    roots=('/srv/ac.zeo/runners/','/Users/Shared/ac.zeo/','/Volumes/ZeoWorkCS/ac.zeo/')
    if not any(runner.is_relative_to(r) and runner!=Path(r) for r in roots):
        raise SystemExit('isolated runner scratch required')
    with tempfile.TemporaryDirectory(dir=runner) as d:
        home=Path(d)
        source=home/'before.sqlite'
        if args.synthetic:
            with sqlite3.connect(source) as db:
                db.executescript(Path(__file__).with_name('legacy.sql').read_text())
        else:
            copy_offline(args.approved_sanitized_copy,source,runner)
        source.chmod(0o400)
        snapshot_hash=snapshot_digest(source)
        print("M02", "synthetic" if args.synthetic else "operator-supplied",
              f"input_sha256={snapshot_hash} sqlite={sqlite3.sqlite_version}",flush=True)
        data=home/'db'
        data.mkdir(mode=0o700)
        dest=data/'console.sqlite'
        with sqlite3.connect(source.as_uri()+'?immutable=1',uri=True) as old, sqlite3.connect(dest) as new:
            old.backup(new)
        env=dict(HOME=d,TMPDIR=d,PATH=os.environ['PATH'],INBOX_DATA=str(data))
        import socket
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0))
            env['INBOX_PORT']=str(sock.getsockname()[1])
        binary=Path(os.environ['CARGO_TARGET_DIR'])/'release/openagentinbox'
        for attempt in range(1,3):
            started=time.monotonic()
            process=launch(binary,env,'http://127.0.0.1:'+env['INBOX_PORT'],cwd=home)
            process.terminate()
            process.wait(10)
            verify_schema(source,dest)
            probe(dest)
            compare(source,dest)
            occupied=sum(p.stat().st_size for p in home.rglob('*') if p.is_file())
            print(f'open={attempt} elapsed_s={time.monotonic()-started:.3f} files_bytes={occupied} '
                  f'child_ru_maxrss={resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss} '
                  f'checker_ru_maxrss={resource.getrusage(resource.RUSAGE_SELF).ru_maxrss}')
        authorize(binary,env,dest,home,args.synthetic)
        if snapshot_digest(source)!=snapshot_hash:
            raise RuntimeError("reference snapshot changed during rehearsal")
        print('PASS M02 copy and reopen', 'synthetic only' if args.synthetic else 'operator-supplied sanitized fixture')
if __name__=='__main__':
    main()
