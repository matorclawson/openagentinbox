import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { resolve } from 'node:path';

type Request = {url:string;method?:string;payload?:object;headers?:Record<string,string>};
type Config = {dir:string;origin:string;op?:{origin:string;app:string;audience:string}};
export const randomPort=()=>30000+Math.floor(Math.random()*25000);
type Launch={pick?:()=>number;binary?:string;startMs?:number;stopMs?:number};
// A chosen port can already be taken. The daemon then exits, or another server answers
// there, so readiness is this daemon naming its own instance, and a taken port means another try.
// Every wait is bounded: a daemon that cannot be started or stopped fails the test, not the run.
async function start(cfg:Config,{pick=randomPort,binary,startMs=20000,stopMs=5000}:Launch){
 const program=binary||process.env.INBOX_DAEMON||resolve('../dist/'+process.platform+'-'+(process.arch==='x64'?'amd64':process.arch)+'/openagentinboxd');
 for(let attempt=1;;attempt++){
  const port=String(pick()),base='http://127.0.0.1:'+port,instance=randomUUID();
  const child=spawn(program,['serve'],{env:{...process.env,INBOX_ORIGIN:cfg.origin,INBOX_PORT:port,INBOX_UI:resolve('out'),INBOX_DATA:cfg.dir,INBOX_DEPLOY_INSTANCE:instance,OPENPASSWORD_ORIGIN:cfg.op?.origin||'',OPENPASSWORD_APP:cfg.op?.app||''},stdio:'inherit'});
  // A program that cannot be run reports an error and never exits.
  let failure:Error|undefined;
  const ended=new Promise<void>(done=>{child.once('exit',()=>done());child.on('error',error=>{if(child.pid===undefined){failure=error;done()}})});
  const exited=()=>failure!==undefined||child.exitCode!==null||child.signalCode!==null;
  async function stopped(){let timer:NodeJS.Timeout|undefined;const late=new Promise<false>(done=>{timer=setTimeout(done,stopMs,false)});try{return await Promise.race([ended.then(()=>true),late])}finally{clearTimeout(timer)}}
  async function close(){
   if(exited())return;
   child.kill();if(await stopped())return;
   child.kill('SIGKILL');if(!await stopped())throw Error('daemon did not stop');
  }
  const until=Date.now()+startMs;
  while(!exited()&&Date.now()<until){
   try{const health=await fetch(base+'/api/health',{signal:AbortSignal.timeout(Math.min(2000,startMs))});if(health.ok&&(await health.json() as {instance?:string}).instance===instance)return {base,close}}catch{}
   await new Promise(r=>setTimeout(r,40));
  }
  const gone=exited();await close();
  if(failure||!gone||attempt===5)throw Error('daemon failed to start',{cause:failure});
 }
}
export async function service(cfg:Config,launch:Launch={}){
 const {base,close}=await start(cfg,launch);
 return {base,close, async inject(arg:string|Request){const q=typeof arg==='string'?{url:arg}:arg;const res=await fetch(base+q.url,{method:q.method,headers:{...q.headers,...(q.payload?{'content-type':'application/json'}:{})},body:q.payload?JSON.stringify(q.payload):undefined,redirect:'manual'});const body=await res.text();return {statusCode:res.status,headers:Object.fromEntries(res.headers),body,json:()=>JSON.parse(body)}}}
}
