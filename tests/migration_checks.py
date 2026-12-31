"""No service or credentials required. Test comparison independently of startup."""
from migration_rehearsal import compare, ordinary, snapshot_digest
from pathlib import Path
import sqlite3, tempfile

with tempfile.TemporaryDirectory() as tmp:
    old,new = (Path(tmp)/name for name in ('legacy.db','target.db'))
    with sqlite3.connect(old) as db:
        db.executescript(Path(__file__).with_name('legacy.sql').read_text())
        assert {'owner','thread_members','thread_heads'} <= ordinary(db,'main')
        db.executescript("""
            DROP TABLE email_files;
            CREATE TABLE "odd_fts""name"(v);
            INSERT INTO "odd_fts""name" VALUES (1),(1),(NULL);
            INSERT INTO owner(id,username) VALUES(1,'fixture');
            INSERT INTO email_original VALUES('large','','',zeroblob(1048576));
        """)
        with sqlite3.connect(new) as target:
            db.backup(target)
    compare(old,new)
    for sql in ['DELETE FROM owner','UPDATE thread_members SET root=\'wrong\'',
                'UPDATE email_original SET raw=x\'01\' WHERE id=\'large\'',
                'DELETE FROM "odd_fts""name" WHERE rowid=1',
                'UPDATE "odd_fts""name" SET v=1.0 WHERE v=1',
                'DROP TABLE operations']:
        with sqlite3.connect(new) as target:
            target.execute(sql)
        try:
            compare(old,new)
        except RuntimeError:
            pass
        else:
            raise AssertionError(sql)
        with sqlite3.connect(old) as db, sqlite3.connect(new) as target:
            db.backup(target)
print('PASS missing optional table, missing core, owner, ancestry, BLOB, duplicates and storage class')

from migration_guard import copy_offline, verify_schema, probe
from unittest.mock import patch
import shutil

def reject(action):
    try:
        action()
    except (OSError,ValueError,RuntimeError):
        return
    raise AssertionError('unsafe snapshot or schema drift accepted')

with tempfile.TemporaryDirectory() as d:
    root=Path(d).resolve()
    inbox=root/'incoming'
    inbox.mkdir()
    src=inbox/'old.db'
    with sqlite3.connect(src) as db:
        db.executescript(Path(__file__).with_name('legacy.sql').read_text())
    (root/'alias').symlink_to(inbox,target_is_directory=True)
    (root/'link').symlink_to(src)
    for i,bad in enumerate([root/'link',root/'alias'/src.name,inbox/'..'/'incoming'/src.name]):
        reject(lambda: copy_offline(bad,root/f'bad{i}',root))
    for ext in ('-wal','-shm','-journal'):
        extra=Path(str(src)+ext)
        extra.symlink_to(root/'missing')
        reject(lambda: copy_offline(src,root/('bad'+ext),root))
        extra.unlink()
    original=shutil.copyfileobj
    wal=Path(str(src)+'-wal')
    def drift(*args):
        original(*args)
        wal.touch()
    with patch('migration_guard.shutil.copyfileobj',drift):
        reject(lambda: copy_offline(src,root/'drift',root))
    wal.unlink()
    migrated=root/'new.db'
    with tempfile.TemporaryDirectory(dir=root) as private:
        staged=Path(private)/'approved.sqlite'
        copy_offline(src,staged,root)
        staged.chmod(0o400)
        copy_offline(staged,migrated,Path(private))
        assert snapshot_digest(src)==snapshot_digest(staged)==snapshot_digest(migrated)
    assert not staged.exists()
    print('PASS managed staging pattern preserves fixture digest and removes private copy')
    schema=(Path(__file__).resolve().parents[1]/'src/schema.sql').read_text()
    with sqlite3.connect(migrated) as db:
        db.executescript(schema)
    for _ in range(2):
        verify_schema(src,migrated)
        probe(migrated)
        compare(src,migrated)
    with sqlite3.connect(migrated) as db:
        db.executescript("DROP TRIGGER expire_instances; CREATE TRIGGER expire_instances AFTER UPDATE OF key ON agents BEGIN SELECT 1; END;")
    reject(lambda: verify_schema(src,migrated))
    reject(lambda: probe(migrated))
    with sqlite3.connect(migrated) as db:
        db.executescript('DROP TRIGGER expire_instances;'+schema)
        db.executescript('DROP INDEX thread_order; CREATE INDEX thread_order ON thread_members(seq,root);')
    reject(lambda: verify_schema(src,migrated))
print("PASS parent and leaf links, traversal, WAL drift, dangling sidecars, changed lease trigger and swapped index columns")

from migration_guard import tokens
assert tuple(tokens("SELECT /* x */ 'A -- B', 'a''  b'")) == tuple(tokens("select 'A -- B', -- x\n'a''  b'"))
for a,b in [("'A'","'a'"),("'a  b'","'a b'"),("a b","ab"),("1.2","1 .2"),("x'12'","x '12'")]:
    assert tuple(tokens(a))!=tuple(tokens(b))
with tempfile.TemporaryDirectory() as d:
    old,target=(Path(d)/n for n in ('legacy.db','target.db'))
    with sqlite3.connect(old) as db, sqlite3.connect(target) as newer:
        db.executescript(Path(__file__).with_name('legacy.sql').read_text()
          .replace('thread_members(root,seq)','thread_members("root" ASC, seq)')
          .replace('AFTER INSERT ON messages BEGIN','after /* preserved */ insert ON messages\nBEGIN'))
        db.executescript("CREATE INDEX extension ON messages(subject) WHERE subject='A  B';")
        db.backup(newer)
        newer.executescript(schema)
    verify_schema(old,target)
    with sqlite3.connect(old) as db, sqlite3.connect(target) as newer:
        db.executescript("DROP TRIGGER index_mail_insert; CREATE TRIGGER index_mail_insert AFTER INSERT ON messages BEGIN SELECT 1; END;")
        db.backup(newer)
        newer.executescript(schema)
    reject(lambda: verify_schema(old,target))
    with sqlite3.connect(target) as db:
        db.executescript('DROP TRIGGER index_mail_insert;'+schema)
    verify_schema(old,target)
    with sqlite3.connect(target) as db:
        db.executescript("""DROP INDEX extension;
            CREATE INDEX extension ON messages(subject) WHERE "Subject"='A  B';""")
    try:
        verify_schema(old,target)
    except RuntimeError as e:
        assert "changed=[('index', 'extension')]" in str(e) and "A  B" not in str(e)
    else:
        raise AssertionError("quoted predicate bypassed manual review")
    print("PASS quoted partial predicate held for review without printing literal")
    with sqlite3.connect(target) as db:
        db.executescript("DROP INDEX extension; CREATE INDEX extension ON messages(subject) WHERE subject='a  b';")
    reject(lambda: verify_schema(old,target))
    with sqlite3.connect(target) as db:
        db.executescript("DROP INDEX extension; CREATE INDEX extension ON messages(subject) WHERE subject='A  B'; DROP INDEX thread_order; CREATE INDEX thread_order ON thread_members(root,seq DESC);")
    reject(lambda: verify_schema(old,target))
print("PASS formatting, shared trigger upgrade, stale trigger rejection, extension literal and sort drift")
