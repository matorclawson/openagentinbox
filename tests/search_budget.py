"""Run the production grouped search SQL with a counting visibility predicate."""
from pathlib import Path
import sqlite3
import statistics
import time

template=(Path(__file__).resolve().parents[1]/'src/search_hits.sql').read_text()
query=template.format(visible='allowed(h.seq,?2)',limit=40960)
db=sqlite3.connect(':memory:')
db.executescript("""
CREATE TABLE thread_members(seq INTEGER PRIMARY KEY,root TEXT);
CREATE VIRTUAL TABLE inbox_search USING fts5(body);
CREATE VIRTUAL TABLE overflow_search USING fts5(body);
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<60000)
INSERT INTO inbox_search(rowid,body) SELECT i,'status' FROM n;
INSERT INTO overflow_search(rowid,body) SELECT rowid,body FROM inbox_search;
INSERT INTO thread_members VALUES(1,'oldest');
""")
count=0
def allowed(seq,seat):
    global count
    count+=1
    return int(seq==1 and seat=='sparse')
db.create_function('allowed',2,allowed)
def run(floor,high,term='"sta"*'):
    global count
    count=0
    start=time.perf_counter()
    rows=db.execute(query,(term,'sparse',floor,high)).fetchall()
    return count,rows,(time.perf_counter()-start)*1000

print("SQLite",sqlite3.sqlite_version)
# Python sqlite3 may step one row ahead. Check work before draining the cursor.
for suffix in (" ORDER BY h.seq DESC",""):
    statement=query.rstrip()+suffix
    args=('"sta"*','sparse',1,60000)
    sort=any("TEMP B-TREE" in r[3] for r in db.execute("EXPLAIN QUERY PLAN "+statement,args))
    count=0
    cursor=db.execute(statement,args)
    assert cursor.fetchmany(41)==[(60000-i//2,None) for i in range(41)]
    cursor.close()
    print("outer_order",bool(suffix),"temp_sort",sort,"checks_for_41",count)
    if not suffix:
        assert 41<=count<=42,count
plan=[r[3] for r in db.execute('EXPLAIN QUERY PLAN '+query,('"sta"*','sparse',1,60000))]
assert 'MERGE (UNION ALL)' in plan and not any('TEMP B-TREE' in x for x in plan),plan
for lo in (1,39521):
    samples=[run(lo,60000) for _ in range(4)]
    calls,rows,_=samples[-1]
    assert calls==len(rows)==40960,calls
    assert all(row==(60000-i//2,None) for i,row in enumerate(rows))
    assert all(root is None for _,root in rows)
    print('low',lo,'visibility calls',calls,'median ms',round(statistics.median(x[2] for x in samples[1:]),3))
assert run(1,1)[:2]==(2,[(1,'oldest')]*2)
print('PASS 120,000 overlapping hits, 40,960 checks on full and narrow ranges')
db.execute("UPDATE inbox_search SET body='indemnity' WHERE rowid=1")
db.execute("INSERT INTO inbox_search(rowid,body) VALUES(2048000,'heartbeat')")
assert run(1,2048000,'indemnity')[:2]==(1,[(1,'oldest')])
assert run(1,2048000,'absent')[:2]==(0,[])
print('PASS one SQL execution each for rare and absent terms across 2,048,000 positions')
