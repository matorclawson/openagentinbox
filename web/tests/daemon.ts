import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { resolve } from 'node:path';

type Request = {url:string;method?:string;payload?:object;headers?:Record<string,string>};
type Config = {dir:string;origin:string;op?:{origin:string;app:string;audience:string}};
const randomPort=()=>30000+Math.floor(Math.random()*25000);
// A chosen port can already be taken. The daemon then exits, or another server answers
// there, so readiness is this daemon naming its own instance, and a taken port means another try.
async function start(cfg:Config,pick=randomPort){
 for(let attempt=1;;attempt++){
  const port=String(pick()),base='http://127.0.0.1:'+port,instance=randomUUID();
  const child=spawn(process.env.INBOX_DAEMON||resolve('../dist/'+process.platform+'-'+(process.arch==='x64'?'amd64':process.arch)+'/openagentinboxd'),['serve'],{env:{...process.env,INBOX_ORIGIN:cfg.origin,INBOX_PORT:port,INBOX_UI:resolve('out'),INBOX_DATA:cfg.dir,INBOX_DEPLOY_INSTANCE:instance,OPENPASSWORD_ORIGIN:cfg.op?.origin||'',OPENPASSWORD_APP:cfg.op?.app||''},stdio:'inherit'});
  const exited=()=>child.exitCode!==null||child.signalCode!==null;
  async function close(){if(!exited()){const done=once(child,'exit');child.kill();await done}}
  const until=Date.now()+20000;
  while(!exited()&&Date.now()<until){
   try{const health=await fetch(base+'/api/health',{signal:AbortSignal.timeout(2000)});if(health.ok&&(await health.json() as {instance?:string}).instance===instance)return {base,close}}catch{}
   await new Promise(r=>setTimeout(r,40));
  }
  const gone=exited();await close();
  if(!gone||attempt===5)throw Error('daemon failed to start');
 }
}
export async function service(cfg:Config,pick?:()=>number){
 const {base,close}=await start(cfg,pick);
 return {base,close, async inject(arg:string|Request){const q=typeof arg==='string'?{url:arg}:arg;const res=await fetch(base+q.url,{method:q.method,headers:{...q.headers,...(q.payload?{'content-type':'application/json'}:{})},body:q.payload?JSON.stringify(q.payload):undefined,redirect:'manual'});const body=await res.text();return {statusCode:res.status,headers:Object.fromEntries(res.headers),body,json:()=>JSON.parse(body)}}}
}
