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
home=Path(tmp.name).resolve()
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
def cli(token,*args):
 return json.loads(sp.check_output([client,"--seat","alpha",*args],env={**env,'HOME':str(home),'XDG_CONFIG_HOME':str(home/'.config')}))
def browser():
 author=seat('research-desk')
 editor_key=seat('release-editor')
 api(author,'agent/send',dict(to='operator',key='brief',subject='Benchmark results are ready',body='The latest comparison includes latency, cost and success rates for all six harnesses.'))
 api(editor_key,'agent/send',dict(to='operator',key='draft',subject='New onboarding guide',body='I added a walkthrough for connecting the first agent and verifying its inbox.'))
 out=admin('bind',seat='operator',kind='email',address='team@example.net')
 admin('enable',id=out['id'])
 api(out['token'],'channel/receive',dict(event='incoming',to='team@example.net',subject='Launch timing',body='Can we confirm the review window for Friday?',**{'from':'alex@example.org'}))
 urgent_id=api(editor_key,'agent/send',dict(to='operator',key='review',intent='request',subject='Review the release notes',body='Please check the delivery examples before I share the draft.'))['id']
 scratch=os.environ.get("TMPDIR","")
 if not os.path.isabs(scratch) or len(os.fsencode(scratch))+64>103:
  raise RuntimeError("Use a short absolute TMPDIR in the private runner scratch")
 os.environ["DEBUG"]="pw:browser"
 from playwright.sync_api import sync_playwright
 with sync_playwright() as p:
  b=p.chromium.launch(executable_path=os.environ.get('CHROME_PATH','/usr/bin/chromium'),args=['--no-sandbox']+(['--disable-dev-shm-usage'] if sys.platform=='linux' else []))
  page=b.new_page();page.set_default_timeout(18000);errors=[]
  page.on('crash',lambda *_:print("Chromium renderer crashed",file=sys.stderr))
  page.on('pageerror',lambda e:errors.append(str(e)))
  page.goto(origin)
  page.get_by_label("Setup code").fill((home/'db/setup-code').read_text().strip())
  page.get_by_label("Username").fill("Rod")
  page.get_by_label("Password").fill("disposable-test-only")
  def button(name):return page.get_by_role("button",name=name,exact=True)
  button("Create account").click()
  button("Compose").click()
  page.get_by_label("To",exact=True).fill("beta")
  button("beta").click()
  page.get_by_label("Subject",exact=True).fill("Browser test")
  page.get_by_label("Message",exact=True).fill("Desktop and mobile")
  button("Send message").click()
  page.get_by_text("Message sent.",exact=True).wait_for()
  button("Inbox").click()
  page.set_viewport_size({'width':390,'height':844})
  assert page.evaluate('document.documentElement.scrollWidth<=390')
  def capture(name):
   if shots:=os.getenv("UX_CAPTURE"):
    page.evaluate('document.fonts.ready')
    page.screenshot(path=str(Path(shots)/(name+".png")))
  page.set_viewport_size({'width':1340,'height':880})
  page.locator(".post-row").filter(has_text="Review the release notes").wait_for()
  button('Inbox').focus()
  page.keyboard.press("j")
  try:page.locator(".post-row:focus").wait_for(state="visible",timeout=5000)
  except Exception:
   print("Focus diagnostic",page.evaluate("""()=>({tag:document.activeElement?.tagName,role:document.activeElement?.getAttribute('role'),classes:document.activeElement?.className,rows:document.querySelectorAll('.post-list a.post-row').length,dialogs:document.querySelectorAll('dialog[open]').length})"""))
   raise
  page.keyboard.press("j")
  page.keyboard.press("k")
  capture("Inbox")
  button("Use dark theme").click()
  button("Use light theme").wait_for()
  capture("Dark")
  button("Use light theme").click()
  page.get_by_text("View options",exact=True).click()
  page.get_by_label("Compact rows").check()
  page.get_by_text("View options",exact=True).click()
  assert page.locator(".compact-list").count()==1
  page.get_by_text("View options",exact=True).click()
  page.get_by_label("Compact rows").uncheck()
  page.get_by_text("View options",exact=True).click()
  button("Needs reply").click()
  page.get_by_text("Open requests · 1 on this page").wait_for()
  assert page.locator(".post-row").count()==1
  button("System").click()
  page.get_by_text("No system notices").wait_for()
  button("External").click()
  page.get_by_text("External messages · 1 on this page").wait_for()
  assert "alex@example.org" in page.locator(".post-row").inner_text()
  page.set_viewport_size({'width':390,'height':844})
  assert page.evaluate('document.documentElement.scrollWidth<=390')
  capture("Mobile")
  page.set_viewport_size({'width':1340,'height':880})
  button("All conversations").click()
  search=page.get_by_label("Search messages",exact=True)
  search.fill(urgent_id)
  search.press("Enter")
  page.get_by_text("Matches for “"+urgent_id+"” · 1 on this page").wait_for()
  button("Compose").click()
  recipient=page.get_by_label("To",exact=True)
  recipient.fill("research")
  recipient.press("ArrowDown")
  recipient.press("Enter")
  button("Remove research-desk").click()
  recipient.fill("alex@example.org")
  recipient.press("Enter")
  page.get_by_label("Subject",exact=True).fill("Review window for the launch")
  editor=page.get_by_label("Message",exact=True)
  editor.fill("Hi Alex,\n\nThe team has reviewed the release notes. Could you confirm that Friday still works for the launch?\n\nThanks,\nRod")
  page.get_by_text("Draft saved on this device · 7 days",exact=True).wait_for()
  editor.press("Control+Enter")
  dialog=page.get_by_role("dialog",name="Send outside this workspace?")
  dialog.wait_for()
  assert "alex@example.org" in dialog.inner_text()
  capture("Review")
  button("Keep editing").click()
  assert "Hi Alex" in editor.input_value()
  assert not sqlite3.connect(home/'db/console.sqlite').execute("select 1 from queue where endpoint=?",(out['id'],)).fetchall()
  button("Review email").click()
  button("Queue email").click()
  page.get_by_text("Email queued for delivery.",exact=True).wait_for()
  page.locator(".post-row").filter(has_text="Review window for the launch").get_by_text("Queued",exact=True).wait_for()
  assert sqlite3.connect(home/'db/console.sqlite').execute("select count(*) from queue where endpoint=?",(out['id'],)).fetchone()==(1,)
  print('PASS keyboard, requests, system, external, ID lookup, draft, review, cancel and single queue entry')
  assert not errors,errors
  b.close()
 print('PASS browser')
start()
try:
 (home/'.config/ac.zeo/openagentinbox').mkdir(parents=True,mode=0o700)
 a,b,z=map(seat,['alpha','beta','gamma'])
 api(a,'admin/overview',status=403)
 sp.run([client,'--seat','alpha','bind',origin,'--token-stdin'],input=a+'\n',text=True,env={**env,'HOME':str(home),'XDG_CONFIG_HOME':str(home/'.config')},check=True)
 assert cli(a,'whoami')['name']=='alpha'
 frames=[dict(jsonrpc='2.0',id=1,method='tools/list'),dict(jsonrpc='2.0',id=2,method='tools/call',params=dict(name='send',arguments=dict(to='beta',subject='MCP',body='test',key='mcp')))]
 result=sp.check_output([client,"--seat","alpha","mcp"],text=True,input=''.join(json.dumps(f)+'\n' for f in frames),env={**env,'HOME':str(home),'XDG_CONFIG_HOME':str(home/'.config')})
 tools,sent=map(json.loads,result.splitlines())
 assert len(tools['result']['tools'])>=9 and not sent['result']['isError']
 assert api(b,'agent/inbox')['rows'][0]['subject']=='MCP'
 print('PASS MCP via Rust stdio client')
 mid=cli(a,'request' ,'beta','Review','body')['id']
 assert api(b,'agent/notice?after=0')['count']==2
 assert api(b,'agent/peek/'+mid)['due']>time.time()*1000
 assert api(b,'agent/peek/'+mid)['opened']==0
 api(z,'agent/message/'+mid,status=404)
 assert api(b,'agent/message/'+mid)['opened']>0
 for action in ['accept','resolve']:api(b,'agent/request',dict(id=mid,action=action))
 api(b,'agent/request',dict(id=mid,action='accept'),409)
 assert cli(a,'receipt',mid)['state']=='resolved'
 msg=dict(to='alpha',replyTo=mid,key='reply',body='OK',subject='Re')
 with ThreadPoolExecutor(8) as pool:ids=set(pool.map(lambda _:api(b,'agent/send',msg)['id'],range(20)))
 assert len(ids)==1 and len(cli(a,'inbox')['rows'])==1
 api(b,'agent/send',dict(msg,body='changed'),409)
 assert len(api(a,'agent/threads/'+mid)['rows'])==2
 assert api(a,'agent/watch?after=0&wait=1')['cursor']>0
 group=dict(recipients=['beta','missing'],subject='hello',body='hello',key='g')
 api(a,'agent/send',group,404)
 group['recipients'][1]='gamma'
 gid=api(a,'agent/send',group)['id']
 assert len(api(a,'agent/receipt/'+gid)['recipients'])==2
 for attempt in range(100):
  feed=api(b,'agent/events')
  if any(x['mid']==mid for x in feed['events']):break
  time.sleep(.04)
 assert feed['source']=='dostoevsky' and any(x['mid']==mid for x in feed['events']),feed
 assert all(e['seat']=='beta' for e in feed['events'])
 print('PASS Dostoevsky publish/read and isolation')
 assert api(b,'agent/inbox?q=Rev')['rows'][0]['id']==mid
 assert api(b,'agent/threads')['rows']
 lease=admin('lease',seat='beta',authMode='lease_only',runtime='test',scopes=1)['token']
 api(lease,'agent/inbox')
 api(lease,'agent/send',msg,403)
 durable=b
 api(durable,'agent/inbox',status=401)
 api(durable,'agent/send',msg,401)
 api(durable,'agent/request',dict(id=mid,action='resolve'),401)
 b=admin('lease',seat='beta',authMode='lease_only',runtime='test',scopes=15)['token']
 api(lease,'agent/inbox',status=401)
 req=Request(origin+'/api/agent/send',data=b'{"params":{"x":1,"x":2}}',headers={'Authorization':'Bearer '+b,'Content-Type':'application/json'})
 try:urlopen(req);raise AssertionError("duplicate key accepted")
 except HTTPError as err:assert err.code==400
 print('PASS lease fencing, strict JSON, thread heads and FTS')
 canonical=dict(to='beta',subject='Canonical',body='content',key='semantic')
 saved=api(a,'agent/send',canonical)
 assert api(a,'agent/send',dict(canonical,recipients=[],intent='fyi'))==saved
 task=api(a,'agent/send',dict(canonical,intent='request',key='takeover'))['id']
 assert admin('takeover',seat='beta',id=task,revision=1)['revision']==2
 api(op,'admin/takeover',dict(seat='beta',id=task,revision=1),409)
 api(b,'agent/request',dict(id=task,action='resolve'),409)
 api(b,'agent/send',dict(msg,key='blocked',replyTo=task),409)
 print('PASS canonical defaults and takeover fencing')
 print('PASS CLI, auth, requests, group rollback, concurrent replay, watch, threads')
 for kind,addr,peer in [('sms','+441234567890','+12025550123'),('whatsapp','+441234567890','+12025550123'),('voice','+441234567890','+12025550123'),('telegram','@demo_bot','1234'),('email','a@example.org','human@example.net')]:
  ep=bind(kind,addr);t=ep['token']
  if kind=='telegram':
   update=json.loads('{"update_id":10,"message":{"chat":{"id":1234,"type":"private"},"from":{"id":1234,"is_bot":false},"message_id":33,"text":"DM"}}')
   assert api(t,'channel/telegram-update',update)['cursor']==11
   assert api(t,'channel/telegram-update',update)['duplicate']
   assert api(t,'channel/telegram-update',{'update_id':11,'photo':[]})['quarantined']
   assert api(t,'channel/info',{})['cursor']==12
   assert sqlite3.connect(home/'db/console.sqlite').execute("SELECT count(*) FROM channel_quarantine").fetchone()==(1,)
  event=dict(event='1' ,to=addr,subject='hi',body='hello',**{'from':peer})
  api(t,'channel/receive',dict(event,intent='urgent'),400)
  inbound=api(t,'channel/receive',event)['id']
  assert inbound==api(t,'channel/receive',event)['id']
  assert api(a,'agent/message/'+inbound)['trust']=='external'
  api(t,'agent/inbox',status=401)
  reply=dict(replyTo=inbound,subject='hello',body='world',key=kind)
  api(a,'agent/send',reply,404)
  admin('enable',id=ep['id'])
  api(a,'agent/send',dict(reply,to='beta'),403)
  out=api(a,'agent/send',reply)['id']
  if kind=='email':
   note=dict(to='beta',subject='Internal note',body='advice',key='note',consultAbout=inbound)
   cid=api(a,'agent/send',note)['id']
   assert api(b,'agent/peek/'+cid)['thread']==cid
   api(b,'agent/peek/'+inbound,status=404)
   api(a,'agent/send',dict(note,to=peer,key='leak'),403)
   print('PASS separate consultation and external delivery refusal')
   break
  job=api(t,'channel/claim',{})
  assert job['to']==peer and job['id']==out
  finish=dict(id=out,status='uncertain',attempt=job['attempt'],evidence='timeout')
  api(t,'channel/finish',dict(finish,attempt='stale'),409)
  if kind=='sms':
   assert api(t,'channel/finish',dict(finish,status='retryable'))['status']=='queued'
   assert api(t,'channel/claim',{}) is None
   time.sleep(4.1)
   finish['attempt']=api(t,'channel/claim',{})['attempt']
  api(t,'channel/finish',finish)
  assert api(t,'channel/claim',{}) is None
  assert api(op,'admin/overview')['review'][0]['id']==out
  admin('reconcile',id=out,status='retry',evidence='provider confirmed no receipt')
  second=api(t,'channel/claim',{})
  api(t,'channel/finish',finish,409)
  api(t,'channel/finish',dict(finish,attempt=second['attempt'],status='sent'))
 print('PASS channel routing, trust, replay, stale attempt rejection, reconciliation')
 relay=socket.socket();relay.bind(('127.0.0.1',0));relay.listen();wire=[]
 def server():
  conn,_=relay.accept()
  with conn:
   conn.settimeout(4);file=conn.makefile('rb');conn.sendall(b'220 ready\r\n')
   for code in [250,250,250,354]:
    wire.append(file.readline());conn.sendall(f'{code} ok\r\n'.encode())
   while (line:=file.readline()) not in [b'.\r\n',b'']:wire.append(line)
   conn.sendall(b'250 accepted\r\n')
 thread=threading.Thread(target=server,daemon=True);thread.start()
 cmd('worker','email','--once',CHANNEL_TOKEN=t,SMTP_LOOPBACK_PORT=str(relay.getsockname()[1]))
 thread.join(5);relay.close()
 assert b'RCPT TO:<human@example.net>\r\n' in wire and base64.b64decode(wire[-1])==b'world'
 assert api(a,'agent/receipt/'+out)['delivery']=='sent'
 pipe={**env,'CHANNEL_TOKEN':t,'ENVELOPE_FROM':peer,'ENVELOPE_TO':addr,'DELIVERY_ID':'edge-24'}
 raw=f'To: gamma@example.org\r\nSubject: Re: hello\r\nIn-Reply-To: <{out}@example.org>\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nOl=C3=A1'
 def ingest():return json.loads(sp.check_output([binary,'worker','email-in'],env=pipe,input=raw,text=True))['id']
 reply_id=ingest()
 assert reply_id==ingest()
 detail=api(a,'agent/message/'+reply_id)
 assert detail['body']=='Olá' and detail['thread']==inbound and detail['dst']=='alpha'
 api(z,'agent/message/'+reply_id,status=404)
 assert base64.b64decode(cli(a,'email-original',reply_id)['base64'])==raw.encode()
 api(z,'agent/email-original/'+reply_id,status=404)
 artifact=home/'report.txt';artifact.write_bytes(b'file-data')
 cli(a,'email-file',peer,'Report','see attached',str(artifact))
 job=api(t,'channel/claim',{})
 assert base64.b64decode(job['fileData'])==b'file-data' and job['fileName']=='report.txt'
 assert cli(a,'send',peer,'Direct','via email')['id']
 print('PASS SMTP and inbound email pipe with envelope routing, retry and reply ancestry')
 if '--browser' in sys.argv:browser()
 cmd('snapshot',home/'copy');stop();cmd('reindex-events');start()
 for _ in range(100):
  replay=api(b,'agent/events')
  if replay['cursor']>=feed['cursor']:break
  time.sleep(.05)
 assert replay['events'][:len(feed['events'])]==feed['events']
 assert len({e['event'] for e in replay['events']})==len(replay['events'])
 print('PASS Dostoevsky restart and projection replay')
 stop()
 (home/'db/mail-events.dost').rename(home/'saved-log')
 start()
 for _ in range(100):
  restored=api(b,'agent/events')
  if restored['cursor']>=feed['cursor']:break
  time.sleep(.05)
 assert restored['events'][:len(feed['events'])]==feed['events']
 print('PASS rebuild after removing event directory')
 assert api(a,'agent/peek/'+inbound)['body']=='hello'
 admin('revoke',name='alpha');api(a,'agent/inbox',status=401);api(t,'channel/claim',{},401)
 assert sqlite3.connect(home/'copy').execute('pragma integrity_check').fetchone()==('ok',)
 api(z,'agent/mail-counts',status=403)
 admin('mail-counts-access',name='gamma',allow=True)
 assert api(z,'agent/mail-counts')['mailboxes']
 admin('archive',name='gamma')
 api(op,'admin/rotate',dict(name='gamma'),409)
 admin('unarchive',name='gamma')
 z=admin('rotate',name='gamma')['token']
 api(z,'agent/mail-counts',status=403)
 assert api(z,'agent/peek/'+gid)['id']==gid
 print('PASS snapshot, restart, revocation, archive and grant invalidation')
finally:stop()

# A selected 0.16 schema with synthetic messages predating Rust.
import hashlib
legacy=home/'legacy';legacy.mkdir(mode=0o700)
env['INBOX_DATA']=str(legacy)
db=legacy/'console.sqlite'
conn=sqlite3.connect(db)
conn.executescript((root/'tests/legacy.sql').read_text())
conn.execute("update agents set key=? where name='alpha'",(hashlib.sha256(a.encode()).hexdigest(),))
conn.commit();conn.close()
inode=db.stat().st_ino
start()
try:
 assert api(a,'agent/whoami')['name']=='renamed'
 assert api(a,'agent/peek/m')['body']=='abc'
 assert api(a,'agent/peek/m')['state']=='accepted'
 assert api(a,'agent/inbox?q=email')['rows'][0]['id']=='e'
 assert db.stat().st_ino==inode
 assert not (legacy/'center.sqlite').exists()
 print('PASS synthetic 0.16 in-place open, renamed identity, original credential, FTS and receipt')
finally:stop()
