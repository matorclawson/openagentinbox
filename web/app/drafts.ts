export type Draft = {
  recipients: string[]; subject: string; body: string; intent: "fyi" | "request" | "urgent"; due: string;
  target?: {to: string; subject: string; id?: string};
};

// Web Storage already partitions by origin. Use one local namespace per
// authenticated workspace owner. Attachments deliberately stay in this tab.
const prefix="ac.zeo.openagentinbox.draft.";
const marker="ac.zeo.openagentinbox.owner";
const legacy="openagentinbox.draft.";
const ttl=7*86400000;
const files=new Map<string,File>();
let owner="";
function slot(key:string){return prefix+JSON.stringify([owner,key])}
function active(){return !!owner && localStorage.getItem(marker)===owner}
function decode(raw:string|null): Draft|null {
  if(!raw)return null;
  try {
    const v=JSON.parse(raw);
    if(!v || !Array.isArray(v.recipients) || v.recipients.length>64 ||
       !v.recipients.every((s:unknown)=>typeof s==="string") ||
       typeof v.subject!=="string" || typeof v.body!=="string" || typeof v.due!=="string" ||
       !["fyi","request","urgent"].includes(v.intent))return null;
    if(v.target && (typeof v.target.to!=="string" || typeof v.target.subject!=="string" ||
       (v.target.id!==undefined && typeof v.target.id!=="string")))return null;
    return v;
  }catch{return null}
}
function read(k:string){
  const raw=localStorage.getItem(k);
  if(!raw)return null;
  try{
    const record=JSON.parse(raw);
    if(Number.isFinite(record.expires) && record.expires>Date.now() && record.expires<=Date.now()+ttl && (record.deleted===true || decode(raw)))return raw;
  }catch{}
  return null;
}
type Outcome="saved"|"conflict"|"unavailable";
const journal="ac.zeo.openagentinbox.pending.";
function revision(raw:string|null):number{
  if(!raw)return 0;
  const n=JSON.parse(raw).rev;
  return Number.isSafeInteger(n) && n>=0 ? n : 0;
}
export function openDraft(key:string){
  const k=slot(key), emergency=journal+k;
  let version:string|null=null;
  let initial:Draft|null=null;
  try{
    if(navigator.locks && active()){
      version=read(k);
      initial=decode(version);
      // A page being discarded can die before an asynchronous lock is granted.
      const pending=JSON.parse(sessionStorage.getItem(emergency)??"null");
      if(pending && pending.base===version && pending.expires>Date.now())
        initial=decode(pending.payload);
    }
  }catch{}
  let timer:number|undefined;
  let pending:{draft:Draft|null; report:(outcome:Outcome)=>void}|undefined;
  let saving:typeof pending;
  let generation=0;
  function cancel(){
    window.clearTimeout(timer);
    pending=undefined;
    generation++;
  }
  function commit(draft:Draft|null,force=false):Outcome{
    try{
      if(!active())return "unavailable";
      const prior=read(k);
      if(!force && prior!==version)return "conflict";
      const existing=decode(prior);
      const fields=existing && {recipients:existing.recipients,subject:existing.subject,body:existing.body,intent:existing.intent,due:existing.due,target:existing.target};
      if(JSON.stringify(draft)!==JSON.stringify(fields)){
        const next=JSON.stringify({...draft,deleted:!draft,rev:revision(prior)+1,expires:Date.now()+ttl});
        localStorage.setItem(k,next);
        version=next;
      }else version=prior;
      sessionStorage.removeItem(emergency);
      return "saved";
    }catch{return "unavailable"}
  }
  async function write(draft:Draft|null,force=false):Promise<Outcome>{
    if(!navigator.locks)return "unavailable";
    try{return await navigator.locks.request(k,()=>commit(draft,force))}
    catch{return "unavailable"}
  }
  async function flush(){
    const work=pending;
    if(!work)return;
    pending=undefined;
    saving=work;
    const seq=generation;
    const outcome=await write(work.draft);
    if(saving===work)saving=undefined;
    if(seq===generation)work.report(outcome);
  }
  function hidden(){
    const last=pending??saving;
    if(last)try{
      if(active() && read(k)===version)
        sessionStorage.setItem(emergency,JSON.stringify({base:version,payload:JSON.stringify(last.draft),expires:Date.now()+ttl}));
    }catch{}
    void flush();
  }
  return {
    initial,
    schedule(draft:Draft|null,report:(outcome:Outcome)=>void){
      cancel();
      pending={draft,report};
      if(draft)timer=window.setTimeout(flush,300);
      else void flush();
    },
    async replace(draft:Draft|null){cancel();return write(draft,true)},
    current(){
      try{return !navigator.locks || !owner || (active() && read(k)===version)}catch{return true}
    },
    async send(draft:Draft,deliver:()=>Promise<void>){
      cancel();
      if(!navigator.locks){if(!active())return false;await deliver();return true;}
      return navigator.locks.request(k,async()=>{
        if(commit(draft)==="conflict")return false;
        if(!active() || read(k)!==version) return false;
        await deliver();
        commit(null);
        return true;
      });
    },
    listen(change:()=>void){
      const update=(e:StorageEvent)=>{
        if(e.storageArea!==localStorage)return;
        if(e.key===marker || e.key===null){cancel();files.clear();location.reload();return}
        if(navigator.locks && e.key===k && localStorage.getItem(k)!==version){cancel();files.delete(key);change()}
      };
      const visibility=()=>{if(document.hidden)hidden()};
      window.addEventListener("storage",update);
      window.addEventListener("pagehide",hidden);
      document.addEventListener("visibilitychange",visibility);
      return ()=>{
        window.removeEventListener("storage",update);
        window.removeEventListener("pagehide",hidden);
        document.removeEventListener("visibilitychange",visibility);
        void flush();
      };
    }
  }
}
export const loadFile=(key:string)=>files.get(key)??null;
export function saveFile(key:string,file:File|null){
  if(file)files.set(key,file);else files.delete(key);
}
export function claimDrafts(name:string){
  try {
    const prior=sessionStorage.getItem("openagentinbox.draft-owner");
    const previous=localStorage.getItem(marker);
    if((previous && previous!==name) || (prior && prior!==name)){
      files.clear();
      for(const k of Object.keys(sessionStorage))if(k.startsWith(journal))sessionStorage.removeItem(k);
      for(const k of Object.keys(localStorage))if(k.startsWith(prefix))localStorage.removeItem(k);
    }
    owner=name;
    localStorage.setItem(marker,name);
    for(const k of Object.keys(localStorage))if(k.startsWith(prefix) && navigator.locks && !read(k)){
      void navigator.locks.request(k,()=>{if(!read(k))localStorage.removeItem(k)});
    }
    for(const k of Object.keys(sessionStorage))if(k.startsWith(legacy)){
      const key=k.slice(legacy.length);
      const old=decode(sessionStorage.getItem(k));
      if(prior===name && old && navigator.locks){
        const k=slot(key);
        void navigator.locks.request(k,()=>{
          if(active() && owner===name && !read(k))localStorage.setItem(k,JSON.stringify({...old,rev:1,expires:Date.now()+ttl}));
        });
      }
      if(!old || prior!==name || navigator.locks)sessionStorage.removeItem(k);
    }
    sessionStorage.setItem("openagentinbox.draft-owner",name);
  }catch{ /* The composer reports unavailable persistence. */ }
}
export function clearDrafts(){
  files.clear();
  owner="";
  try{
    localStorage.removeItem(marker);
    for(const k of Object.keys(localStorage))if(k.startsWith(prefix))localStorage.removeItem(k);
    for(const k of Object.keys(sessionStorage))if(k.startsWith(legacy)||k.startsWith(journal))sessionStorage.removeItem(k);
    sessionStorage.removeItem("openagentinbox.draft-owner");
  }catch{}
}
