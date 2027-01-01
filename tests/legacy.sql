CREATE TABLE IF NOT EXISTS messages (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  sender TEXT NOT NULL,
  conversation_id TEXT,
  parent_id TEXT,
  subject TEXT NOT NULL DEFAULT '',
  priority INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL,
  bytes INTEGER NOT NULL,
  preview TEXT NOT NULL DEFAULT '',
  payload_sha256 TEXT,recipients TEXT,record_json TEXT NOT NULL DEFAULT '{}',display_body TEXT NOT NULL DEFAULT '',
  body BLOB NOT NULL,
  final INTEGER NOT NULL DEFAULT 0,
  created_text TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS deliveries (
  seat TEXT NOT NULL,
  seq INTEGER NOT NULL REFERENCES messages(seq),
  priority INTEGER NOT NULL DEFAULT 1,created_at INTEGER NOT NULL DEFAULT 0,created_text TEXT NOT NULL DEFAULT '',created_milli INTEGER,answer_id TEXT,record_json TEXT NOT NULL DEFAULT '{}',
  accepted_at INTEGER NOT NULL,
  delivered_at INTEGER,
  noticed_at INTEGER,
  owed INTEGER NOT NULL DEFAULT 0,
  answered_at INTEGER,
  PRIMARY KEY (seat, seq)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS deliveries_unread ON deliveries (seat, seq) WHERE noticed_at IS NULL;
CREATE TABLE IF NOT EXISTS operations (
  op_key TEXT PRIMARY KEY,
  digest BLOB NOT NULL,
  message_id TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS wake_requests (
  assignment_id TEXT PRIMARY KEY REFERENCES operations(op_key),
  seat TEXT NOT NULL,
  requested_at INTEGER NOT NULL,
  requests INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS cursors (
  seat TEXT PRIMARY KEY,
  page_seq INTEGER NOT NULL DEFAULT 0,
  sync_seq INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS owner(id INTEGER PRIMARY KEY CHECK(id=1),username TEXT NOT NULL,salt TEXT,password TEXT,principal TEXT);
CREATE TABLE IF NOT EXISTS sessions(key TEXT PRIMARY KEY,expires INTEGER NOT NULL,delegation TEXT);
CREATE TABLE IF NOT EXISTS attempts(state TEXT PRIMARY KEY,browser TEXT,verifier TEXT,expires INTEGER,intent TEXT);
CREATE TABLE IF NOT EXISTS agents(name TEXT PRIMARY KEY,key TEXT UNIQUE);
CREATE TABLE IF NOT EXISTS enrollments(code TEXT PRIMARY KEY,key TEXT UNIQUE NOT NULL,name TEXT NOT NULL,expires INTEGER NOT NULL,peer TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS enrollment_expiry ON enrollments(expires);
CREATE TABLE IF NOT EXISTS message_readers(id TEXT NOT NULL,seat TEXT NOT NULL,PRIMARY KEY(id,seat)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS messages_sender_seq ON messages(sender,seq);;

CREATE TABLE IF NOT EXISTS mailbox_ids(box TEXT PRIMARY KEY,id TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS addresses(address TEXT PRIMARY KEY,box TEXT NOT NULL,current INTEGER NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS current_address ON addresses(box) WHERE current=1;
CREATE TRIGGER IF NOT EXISTS reserve_alias BEFORE INSERT ON agents WHEN EXISTS(SELECT 1 FROM addresses WHERE address=NEW.name AND box<>NEW.name) BEGIN SELECT RAISE(ABORT,'Reserved mailbox address'); END;
CREATE TRIGGER IF NOT EXISTS mailbox_identity AFTER INSERT ON agents BEGIN
 INSERT INTO mailbox_ids VALUES(NEW.name,lower(hex(randomblob(16))));
 INSERT INTO addresses VALUES(NEW.name,NEW.name,1);
END;
INSERT OR IGNORE INTO mailbox_ids SELECT name,lower(hex(randomblob(16))) FROM agents WHERE name NOT IN(SELECT box FROM mailbox_ids);
INSERT OR IGNORE INTO addresses SELECT name,name,1 FROM agents WHERE name NOT IN(SELECT address FROM addresses);
CREATE TABLE IF NOT EXISTS archived_boxes(box TEXT PRIMARY KEY,mailbox_id TEXT NOT NULL,at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS archive_log(id INTEGER PRIMARY KEY AUTOINCREMENT,action TEXT NOT NULL,box TEXT NOT NULL,mailbox_id TEXT NOT NULL,had_credential INTEGER NOT NULL,at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS admin_calls(id INTEGER PRIMARY KEY AUTOINCREMENT,at INTEGER NOT NULL,route TEXT NOT NULL,principal TEXT NOT NULL,outcome TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS count_readers(box TEXT PRIMARY KEY,granted INTEGER NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS end_count_reader AFTER UPDATE OF key ON agents WHEN NEW.key IS NOT OLD.key BEGIN DELETE FROM count_readers WHERE box=OLD.name; END;
CREATE TRIGGER IF NOT EXISTS forget_count_reader AFTER DELETE ON agents BEGIN DELETE FROM count_readers WHERE box=OLD.name; END;;
CREATE TABLE IF NOT EXISTS mail_receipts(id TEXT NOT NULL,seat TEXT NOT NULL,opened INTEGER,replied INTEGER,state TEXT NOT NULL DEFAULT 'fyi',due INTEGER,relayed INTEGER NOT NULL DEFAULT 0,escalated INTEGER,PRIMARY KEY(id,seat)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS email_original(id TEXT PRIMARY KEY, envelope TEXT NOT NULL, wire_id TEXT NOT NULL, raw BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS email_files(id TEXT PRIMARY KEY,name TEXT NOT NULL,data BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS email_outbox(id TEXT PRIMARY KEY,box TEXT NOT NULL,origin TEXT NOT NULL,bounce TEXT NOT NULL UNIQUE,remote_action TEXT NOT NULL DEFAULT '',remote_status TEXT NOT NULL DEFAULT '',destination TEXT NOT NULL,state TEXT NOT NULL,due INTEGER NOT NULL,attempts INTEGER NOT NULL DEFAULT 0,code INTEGER NOT NULL DEFAULT 0,created INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS thread_members(seq INTEGER PRIMARY KEY,root TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS delivery_by_message ON deliveries(seq,seat);
CREATE INDEX IF NOT EXISTS thread_order ON thread_members(root,seq);
CREATE TABLE IF NOT EXISTS thread_heads(box TEXT,folder TEXT,root TEXT,latest INTEGER NOT NULL,n INTEGER NOT NULL,PRIMARY KEY(box,folder,root)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS thread_page ON thread_heads(box,folder,latest DESC);
CREATE INDEX IF NOT EXISTS thread_parent ON messages(parent_id);
CREATE INDEX IF NOT EXISTS email_wire_id ON email_original(wire_id) WHERE wire_id<>'';

CREATE TRIGGER IF NOT EXISTS thread_message AFTER INSERT ON messages BEGIN
 INSERT INTO thread_members VALUES(new.seq,coalesce((SELECT t.root FROM messages p JOIN thread_members t USING(seq) WHERE p.id=new.parent_id),nullif(new.conversation_id,''),new.id));
 INSERT INTO thread_heads SELECT new.sender,'sent',root,new.seq,1 FROM thread_members WHERE seq=new.seq
 ON CONFLICT(box,folder,root) DO UPDATE SET latest=max(latest,excluded.latest),n=n+1;
END;
CREATE TRIGGER IF NOT EXISTS thread_delivery AFTER INSERT ON deliveries BEGIN
 INSERT INTO thread_heads SELECT new.seat,'inbox',root,new.seq,1 FROM thread_members WHERE seq=new.seq
 ON CONFLICT(box,folder,root) DO UPDATE SET latest=max(latest,excluded.latest),n=n+1;
END;
CREATE TRIGGER IF NOT EXISTS thread_remove_delivery AFTER DELETE ON deliveries BEGIN
 DELETE FROM thread_heads WHERE box=old.seat AND folder='inbox' AND root=(SELECT root FROM thread_members WHERE seq=old.seq) AND n=1;
 UPDATE thread_heads SET n=n-1,latest=CASE WHEN latest=old.seq THEN (SELECT max(t.seq) FROM thread_members t JOIN deliveries d USING(seq) WHERE t.root=thread_heads.root AND d.seat=old.seat) ELSE latest END WHERE box=old.seat AND folder='inbox' AND root=(SELECT root FROM thread_members WHERE seq=old.seq);
END;

CREATE VIRTUAL TABLE IF NOT EXISTS inbox_search USING fts5(subject,sender,body,content=messages,content_rowid=seq);

CREATE TRIGGER IF NOT EXISTS index_mail_insert AFTER INSERT ON messages BEGIN
 INSERT INTO inbox_search(rowid,subject,sender,body) VALUES(new.seq,new.subject,new.sender,new.body);
END;
CREATE TRIGGER IF NOT EXISTS index_mail_delete AFTER DELETE ON messages BEGIN
 INSERT INTO inbox_search(inbox_search,rowid,subject,sender,body) VALUES('delete',old.seq,old.subject,old.sender,old.body);
END;
CREATE TRIGGER IF NOT EXISTS index_mail_update AFTER UPDATE OF subject,sender,body ON messages BEGIN
 INSERT INTO inbox_search(inbox_search,rowid,subject,sender,body) VALUES('delete',old.seq,old.subject,old.sender,old.body);
 INSERT INTO inbox_search(rowid,subject,sender,body) VALUES(new.seq,new.subject,new.sender,new.body);
END;
CREATE INDEX IF NOT EXISTS receipt_open_requests ON mail_receipts(seat,id) WHERE state IN ('pending','accepted','deferred');

INSERT INTO agents VALUES('alpha','x'),('gamma',NULL);
UPDATE mailbox_ids SET id='permanent' WHERE box='alpha';
UPDATE addresses SET current=0 WHERE address='alpha';
INSERT INTO addresses VALUES('renamed','alpha',1);
INSERT INTO archived_boxes SELECT 'gamma',id,123 FROM mailbox_ids WHERE box='gamma';
INSERT INTO messages(seq,id,sender,subject,bytes,body,created_at,created_text)
VALUES(7,'m','operator','hi',3,x'616263',100,'2025-01-01'),(8,'e','external:a@example.com','email',2,x'6869',120,'2025-01-01');
INSERT INTO deliveries(seat,seq,accepted_at) VALUES('alpha',7,101),('alpha',8,121);

INSERT INTO mail_receipts(id,seat,state,due) VALUES('m','alpha','accepted',345);
INSERT INTO email_original VALUES('e','a@example.com','id',x'6869');

-- v0.16.0 kept its own seats and meta tables. The upgrade must leave them in place and still authorize.
CREATE TABLE IF NOT EXISTS seats (
  seat TEXT PRIMARY KEY,
  generation INTEGER NOT NULL DEFAULT 1,
  seat_type TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT '',
  record BLOB NOT NULL DEFAULT '{}'
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
INSERT INTO seats(seat,seat_type,status) VALUES('alpha','agent','active');
-- Known synthetic credentials (43 characters, like issued ones), stored as SHA-256 hex. delta stays active.
-- retired is revoked the way 0.16.0 revokes, by clearing the key.
INSERT INTO agents VALUES('delta','ad3fc6208480475cc00fadba15a8f7c324e5e34840e30b6cf1676171f74b57bc'),('retired','be03e28501d8aaf2d6ae023f2f5a8a0a75fe78218ca5cc65ff7366b6b406fb1c');
UPDATE agents SET key=NULL WHERE name='retired';
