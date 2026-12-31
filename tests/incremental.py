"""Runs only against disposable databases and loopback listeners."""
import os,subprocess as sp,sqlite3,tempfile,time,json,socket,threading,sys,base64
from pathlib import Path
from urllib.request import Request,urlopen
from urllib.error import HTTPError
from concurrent.futures import ThreadPoolExecutor
root=Path(__file__).resolve().parents[1]
profile=os.environ.get('TEST_PROFILE','debug')
binary=Path(os.environ['CARGO_TARGET_DIR'])/profile/'openagentinbox'
client=Path(os.environ['CARGO_TARGET_DIR'])/profile/'openagentinbox'
tmp=tempfile.TemporaryDirectory()
home=Path(tmp.name)
with socket.socket() as s:
 s.bind(('127.0.0.1',0));port=s.getsockname()[1]
origin=f'http://127.0.0.1:{port}'
env=dict(os.environ,HOME=str(home),INBOX_DATA=str(home/'db'),INBOX_PORT=str(port))
def cmd(*args,**kwargs):
 return sp.check_output([binary,*args],env={**env,**kwargs},text=True).strip()
op=cmd('init')
def start():
 global proc
 from fixture_server import launch
 proc=launch(binary,env,origin)
def stop():proc.terminate();proc.wait()
def api(token,path,data=None,status=200):
 req=Request(origin+'/api/'+path,data=json.dumps(data).encode() if data!=None else None,headers={'Authorization':'Bearer '+token,'Content-Type':'application/json'})
 try:r=urlopen(req)
 except HTTPError as e:r=e
 raw=r.read()
 assert r.status==status,(path,r.status,status,raw)
 return json.loads(raw)
def admin(p,**v):return api(op,'admin/'+p,v)
def seat(name):return admin('create',name=name)['token']
def bind(kind,address):return admin('bind',kind=kind,seat='alpha',address=address)
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding,PublicFormat
import hashlib,fcntl,uuid
def backup(*args,data=b'',ok=True):
 result=sp.run([binary,'backup',*args],env=env,input=data,capture_output=True)
 assert (result.returncode==0)==ok,(args,result.stderr[:350],result.stdout[:350])
 if ok:return json.loads(result.stdout)
env['INBOX_TEST_STALL_ONCE']='1'
if sys.platform.startswith('linux') and not os.getenv('OAI_SKIP_NOTIFY_FIXTURE'):
 wd=socket.socket(socket.AF_UNIX,socket.SOCK_DGRAM)
 name='oai-'+uuid.uuid4().hex
 wd.bind(chr(0)+name);wd.settimeout(3)
 env.update(NOTIFY_SOCKET='@'+name,WATCHDOG_USEC='6000000')
start()
try:
 if sys.platform.startswith('linux') and not os.getenv('OAI_SKIP_NOTIFY_FIXTURE'):
  assert wd.recv(256)==b'READY=1'
  assert wd.recv(256)==b'WATCHDOG=1'
  env.pop('NOTIFY_SOCKET');env.pop('WATCHDOG_USEC')
  print("PASS Linux supervisor readiness and heartbeat datagrams")
 a,b=seat('left'),seat('right')
 def send(body,key):
  return api(a,'agent/send',dict(to='right',body=body,key=key,subject='Backup fixture'))['id']
 mid=send("A"*23000+"🌍"*15000,'first')
 for _ in range(130):
  status=api(op,'admin/overview')['projector']
  if status['stalled']:break
  time.sleep(.05)
 assert status['stalled'],status
 api(b,'agent/events',status=503)
 try:urlopen(origin+'/api/health/ready');raise AssertionError('false readiness')
 except HTTPError as e:assert e.code==503 and e.headers['Retry-After']=='5'

 assert api(b,'agent/inbox')['rows'][0]['id']==mid
 for _ in range(90):
  if not api(op,'admin/overview')['projector']['stalled']:break
  time.sleep(.05)
 assert api(op,'admin/overview')['projector']['slowCalls']>=1
 for _ in range(60):
  if api(b,'agent/events')['events']:break
  time.sleep(.05)
 assert api(b,'agent/events')['events']
 print('PASS stalled projection yields 503, overview reports degraded, inbox reads continue, projector recovers')
 assert api(op,'health/ready')['ready']
 first=backup()
 second=backup()
 assert first['added']==1 and second['addedBytes']==0
 assert second['sqlAddedBytes']==0,second
 body='🌏'*20000
 second_id=send(body,'second')
 delta=backup()
 assert delta['added']==1 and delta['addedBytes']==80000 and delta['objects']==2,delta
 manifest=Path(delta['backup'])
 ident=delta['id']
 assert not backup('scrub',ident)['signed']
 backup('export',ident,ok=False)
 key=Ed25519PrivateKey.generate()
 anchor=home/'.config/ac.zeo/openagentinbox/backup-trust.pub'
 anchor.parent.mkdir(parents=True,mode=0o700,exist_ok=True)
 anchor.write_bytes(key.public_key().public_bytes(Encoding.Raw,PublicFormat.Raw))
 backup('seal',ident,data=b'0'*64,ok=False)
 assert backup('seal',ident,data=key.sign(manifest.read_bytes()))['signed']
 assert backup('scrub',ident)['scrubbed']
 standalone=Path(backup('export',ident)['backup'])
 raw=manifest.read_bytes()
 manifest.write_bytes(raw+b' ')
 backup('export',ident,ok=False)
 manifest.write_bytes(raw)
 sha=hashlib.sha256(body.encode()).hexdigest()
 obj=manifest.parent/'blobs'/sha[:2]/sha
 obj.write_bytes(b'_'*80000)
 backup('scrub',ident,ok=False)
 backup('export',ident,ok=False)
 assert api(b,'agent/peek/'+second_id)['body']==body
 repo=manifest.parent
 chunks=json.loads(raw)['sqlChunks']
 block=chunks[0][0]
 chunk=repo/'blobs'/block[:2]/block
 chunk.write_bytes(b'X'*chunks[0][1])
 backup('scrub',ident,ok=False)
 for step in range(16):
  result=backup()
  if step==0:assert result['sqlRepaired']>0,result
  if result['repaired']:break
 assert obj.read_bytes()==body.encode()
 assert backup('scrub',ident)['scrubbed']
 assert not manifest.with_suffix('.sqlite').exists()
 legacy=repo/(str(uuid.uuid4())+'.manifest')
 legacy.with_suffix('.sqlite').write_bytes(b''.join((repo/'blobs'/k[:2]/k).read_bytes() for k,n in chunks))
 record=json.loads(raw);del record['sqlChunks']
 record.update(snapshot=legacy.stem,format='ac.zeo.openagentinbox.backup/v1')
 legacy.write_text(json.dumps(record))
 assert backup('scrub',legacy.stem)['scrubbed']
 dead=obj.with_name(sha[:2]+'0'*62)
 dead.write_bytes(b'x');os.utime(dead,(1,1));os.utime(obj,(1,1))
 assert json.loads(cmd('prune-backups'))['eligible']==1 and dead.exists()
 bad=repo/(str(uuid.uuid4())+'.manifest')
 bad.write_text('{}')
 assert sp.run([binary,'prune-backups','--apply'],env=env,capture_output=True).returncode and dead.exists()
 bad.unlink()
 assert json.loads(cmd('prune-backups','--apply'))['removed']==1 and not dead.exists() and obj.exists()
 print('PASS v1/v2 scrub, SQL deduplication, chunk and payload repair, guarded backup GC')
 assert Path(backup('--standalone')['backup']).is_file()
 print('PASS incremental payload bytes 83000 / 0 / 80000, detached signature, corruption and independent export')
 stop()
 pins=home/'db/gc_pins'
 orphan=home/'db/blobs'/sha[:2]/(sha[:2]+'0'*62)
 orphan.write_bytes(b'x')
 os.utime(orphan,(1,1))
 with (pins/str(uuid.uuid4())).open('w') as f:
  json.dump([[orphan.name,80000]],f);f.flush()
  fcntl.flock(f,fcntl.LOCK_EX)
  cmd('prune-blobs')
  assert orphan.exists()
 cmd('prune-blobs')
 assert not orphan.exists()
 restored=home/'restore';restored.mkdir(mode=0o700)
 standalone.rename(restored/'console.sqlite')
 env['INBOX_DATA']=str(restored);env.pop('INBOX_TEST_STALL_ONCE')
 start()
 assert api(b,'agent/peek/'+second_id)['body']==body
 print('PASS active pin protection, abandoned pin recovery and restore from sealed increment')
finally:
 if proc.poll() is None:stop()

# Build historical deliveries offline so the index migration and >8k case
# are exercised against an actual HTTP reader. Keep this test independent
# of the speed of replaying nine thousand unrelated log obligations.
with sqlite3.connect(restored/'console.sqlite') as c:
 c.executescript("""
 WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<9001)
 INSERT INTO messages(id,sender,conversation_id,subject,body,created_at,bytes)
 SELECT 'noise-'||i,'left',CASE WHEN i=1 THEN 'incident' ELSE 'noise' END,'deploy',x'61',1,1 FROM n;
 INSERT INTO deliveries(seat,seq,accepted_at) SELECT 'right',seq,1 FROM messages WHERE subject='deploy';
 INSERT INTO mail_receipts(id,seat,state) VALUES('noise-4','right','pending');
 INSERT INTO system_notices VALUES('noise-6');
 INSERT INTO messages(seq,id,sender,subject,body,created_at,bytes)
 SELECT max(seq)+1,'old-visible','right','needlealpha ubiquitous',x'61',1,1 FROM messages;
 INSERT INTO messages(seq,id,sender,subject,body,created_at,bytes)
 SELECT max(seq)+50000,'new-anchor','right','anchor',x'61',2,1 FROM messages;
 INSERT INTO deliveries(seat,seq,accepted_at) SELECT 'left',seq,1 FROM messages WHERE id IN ('old-visible','new-anchor');
 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<40960)
 INSERT INTO messages(seq,id,sender,conversation_id,subject,body,created_at,bytes)
 SELECT (SELECT seq FROM messages WHERE id='new-anchor')-i,'foreign-'||i,'unrelated','foreign-root','ubiquitous',x'61',2,1 FROM n;
 INSERT INTO projection_fences VALUES('right',1,'fixture',1);
 """)
 for name, in c.execute("SELECT name FROM sqlite_master WHERE type='trigger' AND name LIKE 'triage_%'").fetchall():
  c.execute('DROP TRIGGER '+name)
 c.execute('DROP TABLE triage')
start()
try:
 def mcp_search(term,before=None):
  args={'q':term}
  if before is not None:args['before']=before
  envelope=dict(jsonrpc='2.0',id=1,method='tools/call',params=dict(name='threads',arguments=args))
  req=Request(origin+'/mcp',data=json.dumps(envelope).encode(),headers={'Authorization':'Bearer '+a,'Content-Type':'application/json'})
  with urlopen(req) as response:
   result=json.load(response)['result']
  assert not result['isError']
  return json.loads(result['content'][0]['text'])
 rare=api(a,'agent/threads?q=needlealpha')
 assert rare==mcp_search('needlealpha') and [r['id'] for r in rare['rows']]==['old-visible']
 assert rare['next'] is None and not rare['scanIncomplete']
 print('PASS HTTP and MCP cross a 50,000-ID gap without an empty page')
 empty=api(a,'agent/threads?q=ubiquitous')
 assert empty==mcp_search('ubiquitous') and empty['rows']==[] and empty['scanIncomplete']
 assert empty['next']==empty['resumeScanBeforeSeq']
 resumed=api(a,'agent/threads?q=ubiquitous&before='+empty['next'])
 assert resumed==mcp_search('ubiquitous',empty['next']) and [row['id'] for row in resumed['rows']]==['old-visible']
 assert not resumed['scanIncomplete'] and resumed['next'] is None
 print('PASS HTTP and MCP agree on noisy budget stop and resumed result')
 first_page=api(b,'agent/threads?q=deploy')
 assert first_page['scanIncomplete'] and first_page['next']==first_page['resumeScanBeforeSeq']
 assert [r['id'] for r in first_page['rows']]==['noise-9001']
 last=api(b,'agent/threads?q=deploy&before='+first_page['next'])
 assert [r['id'] for r in last['rows']]==['noise-1'] and last['next'] is None
 assert not api(a,'agent/threads?q=deploy')['rows']
 profile_path=home/'.config/ac.zeo/openagentinbox/seats/right.json'
 profile_path.parent.mkdir(parents=True,mode=0o700,exist_ok=True)
 profile_path.write_text(json.dumps(dict(name='right',origin=origin,token=b)))
 profile_path.chmod(0o600)
 args=('--seat','right','threads','inbox','--search','deploy')
 assert json.loads(cmd(*args))['next']==first_page['next']
 assert json.loads(cmd(*args,first_page['next']))['rows'][0]['id']=='noise-1'
 print("PASS single CLI resumes the HTTP search cursor")
 for view,expected in [('requests','noise-4'),('system','noise-6')]:
  assert [r['id'] for r in api(b,'agent/threads?view='+view)['rows']]==[expected]
 with sqlite3.connect(restored/'console.sqlite') as c:
  plan=c.execute("EXPLAIN QUERY PLAN SELECT seq FROM triage WHERE seat='right' AND folder='inbox' AND kind='requests' AND seq<99999 AND seq>0 ORDER BY seq DESC LIMIT 41").fetchall()
  assert 'SEARCH' in str(plan) and 'PRIMARY KEY' in str(plan),plan
 print('PASS HTTP 9,001 matching messages, two unique heads across slices, sparse triage backfill and index seek')
finally:stop()
