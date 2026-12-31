"""Frozen SQL from alpha.9, alpha.10 and alpha.12 alongside the current SQL.
Run with Python and SQLite FTS5 on a test runner. Never opens a mailbox.
Each output row gives spacing, seat count, and median milliseconds [alpha.9, alpha.10, alpha.12, current].
"""
import sqlite3 as sql
import time
from pathlib import Path
from itertools import islice
import statistics

small = """SELECT h.seq,(SELECT root FROM thread_members WHERE seq=h.seq) FROM
           (SELECT seq FROM deliveries WHERE seat=?2 AND seq>?3 AND seq<?4) h
           WHERE EXISTS(SELECT 1 FROM inbox_search WHERE rowid=h.seq AND inbox_search MATCH ?1)
              OR EXISTS(SELECT 1 FROM overflow_search WHERE rowid=h.seq AND overflow_search MATCH ?1)
           ORDER BY h.seq DESC"""
old = """WITH hits(seq) AS (SELECT rowid FROM inbox_search WHERE inbox_search MATCH ?1 AND rowid>?3 AND rowid<?4 UNION ALL SELECT rowid FROM overflow_search WHERE overflow_search MATCH ?1 AND rowid>?3 AND rowid<?4)
 SELECT h.seq,(SELECT root FROM thread_members WHERE seq=h.seq) FROM hits h WHERE EXISTS(SELECT 1 FROM deliveries WHERE seq=h.seq AND seat=?2) ORDER BY h.seq DESC LIMIT 40961"""
new = """WITH hits(seq) AS (
        SELECT rowid FROM inbox_search WHERE inbox_search MATCH ?1 AND rowid BETWEEN ?3 AND ?4
        UNION ALL
        SELECT rowid FROM overflow_search WHERE overflow_search MATCH ?1 AND rowid BETWEEN ?3 AND ?4)
        SELECT h.seq,(SELECT root FROM thread_members WHERE seq=h.seq)
        FROM hits h WHERE EXISTS(SELECT 1 FROM deliveries WHERE seq=h.seq AND seat=?2) ORDER BY h.seq DESC LIMIT 40961"""

db=sql.connect(':memory:')
db.executescript("""CREATE TABLE deliveries(seat TEXT,seq INTEGER,PRIMARY KEY(seat,seq));
 CREATE TABLE thread_members(seq INTEGER PRIMARY KEY,root TEXT);
 CREATE VIRTUAL TABLE inbox_search USING fts5(body);
 CREATE VIRTUAL TABLE overflow_search USING fts5(body);
 WITH RECURSIVE n(i) AS(VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<12000)
 INSERT INTO thread_members SELECT i,i FROM n;
 INSERT INTO inbox_search(rowid,body) SELECT seq,'status'||(seq%12) FROM thread_members WHERE seq%3!=0;
 INSERT INTO overflow_search(rowid,body) SELECT seq,'status'||(seq%12) FROM thread_members WHERE seq%3=0;""")
print(sql.sqlite_version)
current=(Path(__file__).resolve().parents[1]/"src/search_hits.sql").read_text().format(
    visible="EXISTS(SELECT 1 FROM deliveries WHERE seq=h.seq AND seat=?2)",limit=40960)
previous=current.rstrip()+" ORDER BY h.seq DESC"
for q in [old,new,previous,current]:
 print([r[3] for r in db.execute('EXPLAIN QUERY PLAN '+q,('sta*','a',1,12000))])
for interval in [1,23]:
 for count in [511,512,513]:
  db.execute('delete from deliveries')
  db.executemany("insert into deliveries values('a',?)",[(i*interval,) for i in range(1,count+1)])
  def run(newer):
   t=time.perf_counter()
   if newer:
    lo,hi=[db.execute("SELECT seq FROM deliveries WHERE seat=?1 AND seq>?2 AND seq<?3 ORDER BY seq "+order+" LIMIT 1",('a',0,12001)).fetchone()[0] for order in ['ASC','DESC']]
    query=(new,previous,current)[newer-1]
   else:
    db.execute('SELECT count(*)<=512 FROM (SELECT seq FROM deliveries WHERE seat=?1 AND seq>?2 AND seq<?3 LIMIT 513)',('a',0,12001)).fetchone()
    lo,hi=0,12001
    query=small if count<=512 else old
   rows=db.execute(query,('"sta"*','a',lo,hi))
   result=list(islice((row for row in rows if row[1] is not None),41))
   assert [r[0] for r in result]==[i*interval for i in range(count,count-41,-1)]
   return 1000*(time.perf_counter()-t)
  samples=[]
  for i in range(13):
   trial=[0]*4
   for offset in range(4):
    k=(i+offset)%4
    trial[k]=run(k)
   samples.append(trial)
  print(interval,count,[round(statistics.median(v),3) for v in zip(*samples[1:])],flush=True)
