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
CREATE TABLE IF NOT EXISTS enrollment_requesters(code TEXT PRIMARY KEY, machine TEXT NOT NULL, paired TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_enrollment_requester AFTER DELETE ON enrollments BEGIN
 DELETE FROM enrollment_requesters WHERE code=OLD.code; END;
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
CREATE TABLE IF NOT EXISTS endpoints(id TEXT PRIMARY KEY,seat TEXT ,kind TEXT NOT NULL,address TEXT NOT NULL,secret TEXT UNIQUE,enabled INTEGER DEFAULT 0,UNIQUE(kind,address));
CREATE TABLE IF NOT EXISTS queue(id TEXT PRIMARY KEY REFERENCES messages(id),endpoint TEXT REFERENCES endpoints(id),status TEXT DEFAULT 'queued',attempt TEXT,started INTEGER,evidence TEXT,tries INTEGER DEFAULT 0,due INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS ready ON queue(endpoint,status);
CREATE TABLE IF NOT EXISTS audit(seq INTEGER PRIMARY KEY,at INTEGER DEFAULT(unixepoch()),actor TEXT,action TEXT,object TEXT);
CREATE TABLE IF NOT EXISTS offsets(endpoint TEXT PRIMARY KEY,cursor INTEGER);
CREATE TABLE IF NOT EXISTS operator_key(secret TEXT UNIQUE);
-- v0.16.0 owns a table named seats. This view needs its own name or an upgraded store skips it.
CREATE VIEW IF NOT EXISTS mail_seats AS SELECT name,id,key secret FROM agents JOIN mailbox_ids ON name=box WHERE name!='operator' UNION ALL SELECT 'operator','operator',secret FROM operator_key;
CREATE VIEW IF NOT EXISTS aliases AS SELECT address,box seat FROM addresses UNION ALL SELECT 'operator','operator';
CREATE VIEW IF NOT EXISTS archived AS SELECT box name FROM archived_boxes;
CREATE TRIGGER IF NOT EXISTS block_archived BEFORE UPDATE OF key ON agents WHEN new.key IS NOT NULL AND EXISTS(SELECT 1 FROM archived_boxes WHERE box=new.name) BEGIN SELECT RAISE(ABORT,'archived'); END;
CREATE TABLE IF NOT EXISTS route_meta(id TEXT PRIMARY KEY REFERENCES messages(id),intent TEXT,endpoint TEXT,peer TEXT,scope TEXT,k TEXT,digest TEXT,UNIQUE(scope,k));
CREATE VIEW IF NOT EXISTS mail_rows AS SELECT m.seq,m.id,m.sender src,coalesce(t.root,m.id) root,m.parent_id parent,m.subject,CAST(m.body AS TEXT) body,m.created_text at,coalesce(x.intent,CASE WHEN m.priority=0 THEN 'urgent' ELSE 'fyi' END) intent,x.endpoint,x.peer,x.scope,x.k,x.digest FROM messages m LEFT JOIN thread_members t USING(seq) LEFT JOIN route_meta x USING(id);
CREATE VIEW IF NOT EXISTS recipients AS SELECT d.seq,d.seat dst,coalesce(r.opened,0) opened,coalesce(r.replied,0) replied,coalesce(r.state,'fyi') state,coalesce(r.due,0) due FROM deliveries d JOIN messages m USING(seq) LEFT JOIN mail_receipts r ON r.id=m.id AND r.seat=d.seat;
CREATE TRIGGER IF NOT EXISTS update_receipts INSTEAD OF UPDATE ON recipients BEGIN
 INSERT INTO mail_receipts(id,seat,opened,replied,state,due) VALUES((SELECT id FROM messages WHERE seq=new.seq),new.dst,nullif(new.opened,0),nullif(new.replied,0),new.state,nullif(new.due,0))
 ON CONFLICT(id,seat) DO UPDATE SET opened=excluded.opened,replied=excluded.replied,state=excluded.state,due=excluded.due;
 UPDATE deliveries SET noticed_at=coalesce(noticed_at,nullif(new.opened,0),nullif(new.replied,0)),answered_at=coalesce(answered_at,nullif(new.replied,0)) WHERE seq=new.seq AND seat=new.dst;
END;
CREATE TABLE IF NOT EXISTS channel_quarantine(endpoint TEXT,event INTEGER,reason TEXT,payload TEXT,PRIMARY KEY(endpoint,event));
CREATE TABLE IF NOT EXISTS seat_instances(id TEXT PRIMARY KEY,seat TEXT NOT NULL,secret TEXT UNIQUE,runtime TEXT,epoch INTEGER,scopes INTEGER,expires INTEGER,UNIQUE(seat,epoch));
CREATE TRIGGER IF NOT EXISTS expire_instances AFTER UPDATE OF key ON agents BEGIN UPDATE seat_instances SET secret=NULL WHERE seat=new.name; END;
CREATE TABLE IF NOT EXISTS thread_consultations(internal_root TEXT PRIMARY KEY,parent_id TEXT,seat TEXT);
CREATE TABLE IF NOT EXISTS ownership(id TEXT,seat TEXT,assignee TEXT,revision INTEGER DEFAULT 1,PRIMARY KEY(id,seat));
CREATE TABLE IF NOT EXISTS projection(seq INTEGER PRIMARY KEY,event TEXT UNIQUE NOT NULL DEFAULT(lower(hex(randomblob(16)))),seat TEXT NOT NULL,mid TEXT NOT NULL,kind TEXT NOT NULL,offset INTEGER);
CREATE INDEX IF NOT EXISTS projection_pending ON projection(seq) WHERE offset IS NULL;
CREATE INDEX IF NOT EXISTS projection_inbox ON projection(seat,seq);
CREATE TRIGGER IF NOT EXISTS project_mail AFTER INSERT ON deliveries BEGIN
 INSERT INTO projection(seat,mid,kind) SELECT new.seat,id,'delivered' FROM messages WHERE seq=new.seq AND instr(new.seat,':')=0;
END;
CREATE TRIGGER IF NOT EXISTS project_receipt AFTER UPDATE ON mail_receipts BEGIN
 INSERT INTO projection(seat,mid,kind) VALUES(new.seat,new.id,CASE WHEN new.state!=old.state THEN new.state WHEN new.replied IS NOT old.replied THEN 'replied' ELSE 'opened' END);
END;
CREATE TABLE IF NOT EXISTS center_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),revision INTEGER DEFAULT 1);
INSERT OR IGNORE INTO center_state VALUES(1,1);
CREATE TRIGGER IF NOT EXISTS live_agents AFTER INSERT ON agents BEGIN UPDATE center_state SET revision=revision+1; END;
CREATE TRIGGER IF NOT EXISTS live_projection AFTER INSERT ON projection BEGIN UPDATE center_state SET revision=revision+1; END;
CREATE TRIGGER IF NOT EXISTS live_audit AFTER INSERT ON audit BEGIN UPDATE center_state SET revision=revision+1; END;
CREATE TABLE IF NOT EXISTS roster(name TEXT PRIMARY KEY,ticket TEXT UNIQUE NOT NULL,host TEXT NOT NULL,expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS ticket_joins(mailbox TEXT PRIMARY KEY,joined INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS paired_cli(
 id TEXT PRIMARY KEY, label TEXT NOT NULL, code_hash TEXT UNIQUE, deadline INTEGER NOT NULL,
 credential_hash TEXT UNIQUE, paired_at INTEGER);
CREATE TRIGGER IF NOT EXISTS remove_cli_roster AFTER DELETE ON paired_cli
 BEGIN DELETE FROM roster WHERE host=OLD.id; END;

CREATE TABLE IF NOT EXISTS onboarding(
 id TEXT PRIMARY KEY, host TEXT NOT NULL, name TEXT NOT NULL, mailbox TEXT NOT NULL,
 owner TEXT NOT NULL, issued INTEGER NOT NULL, expires INTEGER NOT NULL, verified INTEGER NOT NULL DEFAULT 0,problem TEXT NOT NULL DEFAULT '',
 UNIQUE(host,name));
CREATE TRIGGER IF NOT EXISTS remove_onboarding AFTER DELETE ON paired_cli BEGIN
 DELETE FROM onboarding WHERE host=OLD.id; END;
CREATE TRIGGER IF NOT EXISTS invalidate_onboarding AFTER UPDATE OF key ON agents WHEN NEW.key IS NOT OLD.key BEGIN
 UPDATE onboarding SET verified=0 WHERE mailbox=(SELECT id FROM mailbox_ids WHERE box=NEW.name); END;


CREATE TABLE IF NOT EXISTS mail_domains(domain TEXT PRIMARY KEY,mx TEXT NOT NULL,ip TEXT NOT NULL,selector TEXT NOT NULL,proof TEXT NOT NULL,active INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS mail_defaults(singleton INTEGER PRIMARY KEY CHECK(singleton=1),domain TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS mail_sender_policy(box TEXT PRIMARY KEY,enabled INTEGER NOT NULL);


CREATE INDEX IF NOT EXISTS queue_due ON queue(endpoint,status,due);
CREATE TRIGGER IF NOT EXISTS live_key AFTER UPDATE OF key ON agents BEGIN UPDATE center_state SET revision=revision+1; END;
CREATE TRIGGER IF NOT EXISTS live_address AFTER INSERT ON addresses BEGIN UPDATE center_state SET revision=revision+1; END;
CREATE TABLE IF NOT EXISTS host_probes(host TEXT PRIMARY KEY,marker TEXT NOT NULL,issued INTEGER NOT NULL,started INTEGER NOT NULL,confirmed INTEGER NOT NULL DEFAULT 0,incident INTEGER NOT NULL DEFAULT 0);
CREATE TRIGGER IF NOT EXISTS forget_host_probe AFTER DELETE ON paired_cli BEGIN DELETE FROM host_probes WHERE host=OLD.id; END;
CREATE TABLE IF NOT EXISTS listener_checks(seat TEXT PRIMARY KEY,at INTEGER NOT NULL,mode TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS local_grants(id TEXT PRIMARY KEY,host TEXT UNIQUE,ip TEXT,secret TEXT UNIQUE,expires INTEGER);
CREATE TRIGGER IF NOT EXISTS grant_cleanup AFTER DELETE ON local_grants BEGIN DELETE FROM roster WHERE host=old.id; END;
CREATE TRIGGER IF NOT EXISTS live_grants AFTER INSERT ON local_grants BEGIN UPDATE center_state SET revision=revision+1; END;
CREATE TRIGGER IF NOT EXISTS live_checks AFTER INSERT ON listener_checks BEGIN UPDATE center_state SET revision=revision+1; END;

CREATE TABLE IF NOT EXISTS projection_fences(seat TEXT PRIMARY KEY,seq INTEGER NOT NULL,reason TEXT NOT NULL,since INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS projection_pending_seat ON projection(seat,seq) WHERE offset IS NULL;
CREATE TABLE IF NOT EXISTS desk_versions(seat TEXT PRIMARY KEY,seq INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS desk_affected AFTER INSERT ON projection BEGIN
 INSERT INTO desk_versions VALUES(new.seat,new.seq) ON CONFLICT(seat) DO UPDATE SET seq=excluded.seq;
 INSERT INTO desk_versions SELECT sender,new.seq FROM messages WHERE id=new.mid ON CONFLICT(seat) DO UPDATE SET seq=excluded.seq;
END;
CREATE TABLE IF NOT EXISTS payload_refs(mid TEXT NOT NULL,kind TEXT NOT NULL,digest TEXT NOT NULL CHECK(length(digest)=64),size INTEGER NOT NULL CHECK(size>65536 AND size<=524288),PRIMARY KEY(mid,kind)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS payload_digest ON payload_refs(digest);
CREATE VIRTUAL TABLE IF NOT EXISTS overflow_search USING fts5(subject,sender,body,content='');
CREATE TABLE IF NOT EXISTS system_notices(id TEXT PRIMARY KEY) WITHOUT ROWID;

-- Sparse queues span several tables. Store only qualifying memberships.
CREATE TABLE IF NOT EXISTS triage(
 seat TEXT NOT NULL,folder TEXT NOT NULL,kind TEXT NOT NULL,seq INTEGER NOT NULL,
 PRIMARY KEY(seat,folder,kind,seq DESC)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS triage_by_seq ON triage(seq);
CREATE VIEW IF NOT EXISTS triage_source AS
 SELECT d.seat seat,'inbox' folder,'requests' kind,m.seq seq FROM messages m JOIN deliveries d USING(seq)
 JOIN mail_receipts r ON r.id=m.id AND r.seat=d.seat WHERE r.state IN ('pending','accepted','deferred')
 UNION ALL SELECT d.seat,'inbox','system',m.seq FROM messages m JOIN deliveries d USING(seq) JOIN system_notices sn ON sn.id=m.id
 UNION ALL SELECT d.seat,'inbox','external',m.seq FROM messages m JOIN deliveries d USING(seq)
 LEFT JOIN route_meta x ON m.id=x.id WHERE x.endpoint IS NOT NULL OR m.sender LIKE 'external:%'
 UNION ALL SELECT m.sender,'sent','external',m.seq FROM messages m LEFT JOIN route_meta x ON m.id=x.id
 WHERE x.endpoint IS NOT NULL OR EXISTS(SELECT 1 FROM deliveries d WHERE d.seq=m.seq AND d.seat LIKE 'external:%');
-- Replace alpha.7 triggers transactionally, including on upgraded stores.
DROP TRIGGER IF EXISTS triage_deliveries_INSERT;
DROP TRIGGER IF EXISTS triage_deliveries_DELETE;
DROP TRIGGER IF EXISTS triage_route_meta_INSERT;
DROP TRIGGER IF EXISTS triage_route_meta_DELETE;
DROP TRIGGER IF EXISTS triage_route_meta_UPDATE;
DROP TRIGGER IF EXISTS triage_system_notices_INSERT;
DROP TRIGGER IF EXISTS triage_system_notices_DELETE;
DROP TRIGGER IF EXISTS triage_mail_receipts_INSERT;
DROP TRIGGER IF EXISTS triage_mail_receipts_DELETE;
DROP TRIGGER IF EXISTS triage_mail_receipts_UPDATE;
CREATE INDEX IF NOT EXISTS triage_kind_seq ON triage(seq,kind);
CREATE TRIGGER triage_deliveries_INSERT AFTER INSERT ON deliveries BEGIN
 INSERT OR IGNORE INTO triage SELECT * FROM triage_source WHERE seq=new.seq AND seat=new.seat AND folder='inbox';
 INSERT OR IGNORE INTO triage SELECT sender,'sent','external',new.seq FROM messages WHERE seq=new.seq AND new.seat LIKE 'external:%';
END;
CREATE TRIGGER triage_deliveries_DELETE AFTER DELETE ON deliveries BEGIN
 DELETE FROM triage WHERE seat=old.seat AND folder='inbox' AND kind IN ('requests','system','external') AND seq=old.seq;
 DELETE FROM triage WHERE seq=old.seq AND kind='external' AND folder='sent' AND old.seat LIKE 'external:%'
 AND NOT EXISTS(SELECT 1 FROM triage_source WHERE seq=old.seq AND folder='sent' AND kind='external');
END;
CREATE TRIGGER triage_mail_receipts_INSERT AFTER INSERT ON mail_receipts
WHEN new.state IN ('pending','accepted','deferred') BEGIN
 INSERT OR IGNORE INTO triage SELECT new.seat,'inbox','requests',m.seq FROM messages m JOIN deliveries d USING(seq) WHERE m.id=new.id AND d.seat=new.seat;
END;
CREATE TRIGGER triage_mail_receipts_DELETE AFTER DELETE ON mail_receipts BEGIN
 DELETE FROM triage WHERE seat=old.seat AND folder='inbox' AND kind='requests' AND seq=(SELECT seq FROM messages WHERE id=old.id);
END;
CREATE TRIGGER triage_mail_receipts_UPDATE AFTER UPDATE OF state ON mail_receipts
WHEN (old.state IN ('pending','accepted','deferred')) != (new.state IN ('pending','accepted','deferred')) BEGIN
 DELETE FROM triage WHERE seat=new.seat AND folder='inbox' AND kind='requests' AND seq=(SELECT seq FROM messages WHERE id=new.id);
 INSERT OR IGNORE INTO triage SELECT new.seat,'inbox','requests',m.seq FROM messages m JOIN deliveries d USING(seq)
 WHERE m.id=new.id AND d.seat=new.seat AND new.state IN ('pending','accepted','deferred');
END;
CREATE TRIGGER triage_route_meta_INSERT AFTER INSERT ON route_meta WHEN new.endpoint IS NOT NULL BEGIN
 DELETE FROM triage WHERE seq=(SELECT seq FROM messages WHERE id=new.id) AND kind='external';
 INSERT OR IGNORE INTO triage SELECT * FROM triage_source WHERE seq=(SELECT seq FROM messages WHERE id=new.id) AND kind='external';
END;
CREATE TRIGGER triage_route_meta_DELETE AFTER DELETE ON route_meta WHEN old.endpoint IS NOT NULL BEGIN
 DELETE FROM triage WHERE seq=(SELECT seq FROM messages WHERE id=old.id) AND kind='external';
 INSERT OR IGNORE INTO triage SELECT * FROM triage_source WHERE seq=(SELECT seq FROM messages WHERE id=old.id) AND kind='external';
END;
CREATE TRIGGER triage_route_meta_UPDATE AFTER UPDATE OF endpoint ON route_meta WHEN old.endpoint IS NOT new.endpoint BEGIN
 DELETE FROM triage WHERE seq=(SELECT seq FROM messages WHERE id=new.id) AND kind='external';
 INSERT OR IGNORE INTO triage SELECT * FROM triage_source WHERE seq=(SELECT seq FROM messages WHERE id=new.id) AND kind='external';
END;
CREATE TRIGGER triage_system_notices_INSERT AFTER INSERT ON system_notices BEGIN
 DELETE FROM triage WHERE seq=(SELECT seq FROM messages WHERE id=new.id) AND kind='system';
 INSERT OR IGNORE INTO triage SELECT * FROM triage_source WHERE seq=(SELECT seq FROM messages WHERE id=new.id) AND kind='system';
END;
CREATE TRIGGER triage_system_notices_DELETE AFTER DELETE ON system_notices BEGIN
 DELETE FROM triage WHERE seq=(SELECT seq FROM messages WHERE id=old.id) AND kind='system';
 INSERT OR IGNORE INTO triage SELECT * FROM triage_source WHERE seq=(SELECT seq FROM messages WHERE id=old.id) AND kind='system';
END;
