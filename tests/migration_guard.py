"""M02 checks for a private offline snapshot and a disposable migrated database."""
from contextlib import closing, ExitStack
import os
from pathlib import Path
import secrets
import shutil
import sqlite3
import stat

def copy_offline(src, dest, runner):
    # Open each path component relative to a held directory. Refuse aliases
    # and sidecars including broken links, before and after the byte copy.
    relative = src.relative_to(runner)
    if not relative.parts or '..' in relative.parts:
        raise ValueError('expected a snapshot inside runner scratch')
    with ExitStack() as stack:
        def acquire(name, flags, parent=None):
            fd = os.open(name, flags | os.O_NOFOLLOW | os.O_RDONLY, dir_fd=parent)
            stack.callback(os.close,fd)
            return fd
        parent = acquire(runner,os.O_DIRECTORY)
        for part in relative.parts[:-1]:
            parent = acquire(part,os.O_DIRECTORY,parent)
        def offline():
            for suffix in ('-wal','-shm','-journal'):
                try:
                    os.stat(src.name+suffix,dir_fd=parent,follow_symlinks=False)
                except FileNotFoundError:
                    continue
                raise ValueError('sidecar present, require a standalone offline copy')
        def identity(s):
            return (s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns,s.st_ctime_ns,s.st_nlink)
        offline()
        fd = acquire(src.name,os.O_NONBLOCK,parent)
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1:
            raise ValueError('require a single-link regular snapshot')
        with os.fdopen(fd,'rb',closefd=False) as reader, dest.open('xb') as out:
            shutil.copyfileobj(reader,out,1024*1024)
            out.flush()
            if out.tell()!=st.st_size:
                raise ValueError('snapshot length changed')
        offline()
        if (identity(os.fstat(fd))!=identity(st) or src.resolve(strict=True)!=src
                or identity(src.lstat())!=identity(st)):
            raise ValueError('source changed during copy')

# Compare tokens, never lower-case SQL strings or remove spaces inside them.
# Quoted names stay verbatim for triggers and expression/partial indexes.
import re
_TOKEN = re.compile(
    r"""'(?:''|[^'])*'|"(?:""|[^"])*"|`(?:``|[^`])*`|\[[^\]]*\]"""
    r"|--[^\n]*|/\*.*?(?:\*/|\Z)|[ \t\r\n\f]+"
    r"|[xX]'[0-9a-fA-F]*'|[a-zA-Z_$\x80-\U0010ffff][a-zA-Z0-9_$\x80-\U0010ffff]*"
    r"|0[xX][0-9a-fA-F_]+|(?:[0-9][0-9_]*(?:\.[0-9_]*)?|\.[0-9_]+)(?:[Ee][+-]?[0-9_]+)?"
    r"|->>|->|<>|!=|==|>=|<=|<<|>>|\|\||.", re.S)
_FOLD = str.maketrans('ABCDEFGHIJKLMNOPQRSTUVWXYZ','abcdefghijklmnopqrstuvwxyz')

def tokens(sql):
    for m in _TOKEN.finditer(sql):
        token=m.group()
        if token.startswith(('--','/*')) or token[0] in ' \t\r\n\f':
            continue
        yield token if token[0] in "'\"[`" else token.translate(_FOLD)

def objects(db):
    result={}
    for kind,name,table,sql in db.execute(
            "SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE type IN ('trigger','index') AND sql IS NOT NULL"):
        key=(kind,name.translate(_FOLD))
        definition=tuple(tokens(sql))
        if kind=='index':
            unique,partial=db.execute(
                'SELECT "unique",partial FROM pragma_index_list(?) WHERE name=?',(table,name)).fetchone()
            # Include indexed and auxiliary columns, direction, collation and
            # uniqueness. Column names survive unrelated additive schema edits.
            columns=tuple(db.execute('SELECT name,desc,coll,key,cid=-2 FROM pragma_index_xinfo(?) ORDER BY seqno',(name,)))
            if not columns:
                raise RuntimeError('missing index metadata')
            expression=any(row[-1] for row in columns)
            definition=(unique,partial,columns,definition if partial or expression else None)
        result[key]=(table.translate(_FOLD),definition)
    return result

def verify_schema(source,dest):
    # Product-owned objects must reach the target definition. Preserve any
    # legacy-only extensions. Never accept stale shared logic just by name.
    with closing(sqlite3.connect(':memory:')) as reference, \
         closing(sqlite3.connect(source.as_uri()+'?immutable=1',uri=True)) as prior, \
         closing(sqlite3.connect(dest.as_uri()+'?mode=ro',uri=True)) as current:
        reference.executescript((Path(__file__).resolve().parents[1]/'src/schema.sql').read_text())
        expected = objects(reference)
        old = objects(prior)
        actual = objects(current)
        # CREATE VIEW IF NOT EXISTS silently skips a name an older release gave to a table.
        def kinds(db):
            return {name.translate(_FOLD): kind for kind,name in db.execute('SELECT type,name FROM sqlite_schema')}
        present = kinds(current)
        shadowed = sorted(name for name,kind in kinds(reference).items()
                          if kind=='view' and present.get(name)!='view')
        if shadowed:
            raise RuntimeError(f'views missing or shadowed by an older object: {shadowed}')
        required = old | expected
        mismatch = {key for key in required.keys() | actual.keys()
                    if required.get(key)!=actual.get(key)}
        if mismatch:
            # Classify the hold without logging definitions or user literals.
            missing=sorted(mismatch-actual.keys())
            extra=sorted(mismatch-required.keys())
            changed=sorted(mismatch & actual.keys() & required.keys())
            raise RuntimeError(f'trigger/index definition drift: missing={missing} extra={extra} '
                               f'changed={changed}. Review quoted identifiers and literals offline.')
        print(f'PASS {len(old)} prior and {len(expected)} reference trigger/index definitions')

def probe(dest):
    # Operate only on the stopped, disposable migrated copy. No commit.
    with closing(sqlite3.connect(dest.as_uri()+'?mode=rw',uri=True)) as db:
        db.execute('PRAGMA foreign_keys=ON')
        db.execute('BEGIN IMMEDIATE')
        def require(condition,step):
            if not condition:
                raise RuntimeError('migration probe failed at '+step)
        try:
            seat='probe'+secrets.token_hex(8)
            term='needle'+secrets.token_hex(8)
            db.execute('INSERT INTO agents(name,key) VALUES(?,?)',(seat,'managed:'+seat))
            db.execute('INSERT INTO seat_instances VALUES(?,?,?,?,1,1,1)',(seat,seat,term,'probe'))
            try:
                db.execute("INSERT INTO seat_instances VALUES(?,?,NULL,'probe',1,1,1)",(term,seat))
            except sqlite3.IntegrityError:
                pass
            else:
                raise RuntimeError('duplicate epoch accepted')
            db.execute('UPDATE agents SET key=? WHERE name=?',('managed:'+term,seat))
            require(db.execute('SELECT secret FROM seat_instances WHERE seat=?',(seat,)).fetchall()==[(None,)],'lease fencing')
            seq=db.execute("INSERT INTO messages(id,sender,subject,body,created_at,bytes) VALUES(?,?,?,x'61',1,1)",
                           (term,seat,term)).lastrowid
            def matches(q):
                return db.execute('SELECT rowid FROM inbox_search WHERE inbox_search MATCH ? AND rowid=?',(q,seq)).fetchall()
            require(matches(term)==[(seq,)],'FTS insert')
            db.execute('UPDATE messages SET subject=? WHERE seq=?',(seat+"changed",seq))
            require(not matches(term) and matches(seat+"changed")==[(seq,)],'FTS update')
            require(db.execute("SELECT latest FROM thread_heads WHERE box=? AND folder='sent' AND root=?",(seat,term)).fetchone()==(seq,),'thread head')
            db.execute('DELETE FROM messages WHERE seq=?',(seq,))
            require(not matches(seat+"changed"),'FTS delete')
        finally:
            db.rollback()
        if db.execute('SELECT 1 FROM agents WHERE name=?',(seat,)).fetchone():
            raise RuntimeError('probe rollback failed')
        print('PASS rollback-only lease fencing, duplicate epoch, Sent head and FTS mutations')
