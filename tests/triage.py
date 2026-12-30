"""Measure materialized view writes for one receipt in a large group."""
from pathlib import Path
import sqlite3

db=sqlite3.connect(':memory:')
db.executescript((Path(__file__).resolve().parents[1]/'src/schema.sql').read_text())
db.executescript("""
INSERT INTO messages(id,sender,created_at,bytes,body) VALUES('a','author',1,1,x'61');
WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<200)
INSERT INTO deliveries(seat,seq,accepted_at) SELECT 'r'||i,1,1 FROM n;
INSERT INTO mail_receipts(id,seat,state) SELECT 'a',seat,'pending' FROM deliveries;
INSERT INTO system_notices VALUES('a');
INSERT INTO route_meta(id,endpoint) VALUES('a','phone');
CREATE TEMP TABLE audit(seat,kind);
CREATE TEMP TRIGGER ins AFTER INSERT ON triage BEGIN INSERT INTO audit VALUES(new.seat,new.kind); END;
CREATE TEMP TRIGGER del AFTER DELETE ON triage BEGIN INSERT INTO audit VALUES(old.seat,old.kind); END;
""")
def check(sql):
    db.execute('DELETE FROM audit')
    db.execute(sql)
    for a,b in [('triage','triage_source'),('triage_source','triage')]:
        assert not db.execute(f'SELECT * FROM {a} EXCEPT SELECT * FROM {b}').fetchall()
    return db.execute('SELECT * FROM audit').fetchall()
assert check("UPDATE mail_receipts SET state='accepted' WHERE seat='r2'")==[]
assert check("UPDATE mail_receipts SET state='closed' WHERE seat='r2'")==[('r2','requests')]
assert check("UPDATE mail_receipts SET state='pending' WHERE seat='r2'")==[('r2','requests')]
assert len(check("UPDATE mail_receipts SET state='closed'"))==200
assert {k for s,k in check('DELETE FROM system_notices')}=={'system'}
assert {k for s,k in check('DELETE FROM route_meta')}=={'external'}
print("PASS 200 recipients, 0 writes on active state change, 1 per close/reopen, 200 bulk, exact view parity")
