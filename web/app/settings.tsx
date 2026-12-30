import {useCallback,useEffect,useRef,useState,type MouseEvent} from "react";
import {MailSetup} from "./mail-setup";
import {settingsSections} from "./routes";
import {follow as followed,notesLink,parse,releaseDate,shortCommit,updater,upgrade,type Updater} from "./updates";
import {Monitor,Sun,Moon,Server} from "lucide-react";

const choices=[["system","System",Monitor],["light","Light",Sun],["dark","Dark",Moon]] as const;
function Security(){
  const [info,setInfo]=useState<{linked?:boolean;openpassword?:boolean}|null>(null);
  const [error,setError]=useState(false);
  useEffect(()=>{void ask("/api/session").then(r=>{if(r.status===200)setInfo(parse(r.body));else setError(true)})},[]);
  return <><div className="card installation"><h2><Server size={18}/>Workspace identity</h2>
   <div><span>OpenPassword</span><output>{error?"Unavailable":!info?"Checking…":info.openpassword?"Configured":"Awaiting client configuration"}</output></div>
   <div><span>Owner account</span><output>{!info?"—":info.linked?"Linked":"Local"}</output></div>
   <p>Link your account from the identity menu after the operator has configured OpenPassword.</p>
   <p><a href="/login/reset">Recover access</a></p></div>
   <section className="card detail"><h2>Agent access</h2><p>Replace a compromised token or revoke access from the agent’s settings. For routine work, issue a short-lived lease with only the required scopes.</p>
   <a href="/agents">Manage agent credentials</a></section></>;
}
function Appearance(){
  const [theme,setTheme]=useState("system");
  useEffect(()=>{
    const root=document.documentElement;
    const sync=()=>setTheme(root.dataset.zeoChoice || "system");
    sync();
    const observer=new MutationObserver(sync);
    observer.observe(root,{attributes:true,attributeFilter:["data-zeo-choice"]});
    return ()=>observer.disconnect();
  },[]);
  return <div className="card"><fieldset><legend>Appearance</legend><p>Choose a theme for this browser. System follows your device.</p>
      <div className="theme-choices">{choices.map(([value,label,Icon])=><label key={value}>
        <input type="radio" name="appearance" value={value} checked={theme===value}
          onChange={()=>window.dispatchEvent(new CustomEvent("inbox-appearance",{detail:value}))}/>
        <Icon size={18}/>{label}</label>)}</div>
    </fieldset></div>;
}

async function ask(path:string, init?:RequestInit){
  try {
    const res=await fetch(path,{cache:"no-store",signal:AbortSignal.timeout(90000),...init});
    return {status:res.status, body:await res.text()};
  } catch { return {status:0, body:""}; }
}
const health=async()=>{
  const res=await ask("/api/health");
  const data=parse(res.body);
  return res.status===200 && data.product==="openagentinbox" && typeof data.version==="string" ? data.version : "";
};

function Updates(){
  const [version,setVersion]=useState<string|null>(null);
  const [built,setBuilt]=useState({version:"",commit:"",releasedAt:""});
  const [state,setState]=useState<Updater|null>(null);
  const [checking,setChecking]=useState(false);
  const [asking,setAsking]=useState(false);
  // null: no upgrade is being followed. "": one is, but its version is not known yet.
  const [target,setTarget]=useState<string|null>(null);
  const [refusal,setRefusal]=useState("");
  // Only the latest check or request may write what it found.
  const turn=useRef(0);

  const check=useCallback(async()=>{
    const mine=++turn.current;
    setChecking(true); setRefusal(""); setTarget(null);
    const installed=await health();
    const res=await ask("/api/updates");
    if(mine!==turn.current)return;
    const next=updater(res.status,res.body);
    setVersion(installed); setState(next);
    // An upgrade asked for before this page was opened is followed too.
    if(next.kind==="answer" && next.pending)setTarget(followed("",next));
    setChecking(false);
  },[]);
  useEffect(()=>{void check(); return ()=>{turn.current++}},[check]);

  const progress=target===null ? null : upgrade(target,version??"",state??{kind:"unreachable"});
  const running=progress?.step==="working";
  // One poll at a time, so that an older answer never lands on a newer one.
  useEffect(()=>{
    if(!running)return;
    let live=true, timer=0;
    const poll=async()=>{
      const installed=await health();
      const res=await ask("/api/updates");
      if(!live)return;
      const next=updater(res.status,res.body);
      setVersion(installed); setState(next);
      setTarget(t=>t===null ? null : followed(t,next));
      timer=window.setTimeout(poll,3000);
    };
    timer=window.setTimeout(poll,3000);
    return ()=>{live=false; clearTimeout(timer)};
  },[running]);

  // /health carries the commit and date of what is installed; a server without the updater has none.
  // The updater records them after the new release answers, so they are read again when it ends.
  useEffect(()=>{
    if(!version)return;
    let live=true;
    void ask("/health").then(res=>{
      const about=parse(res.body);
      if(live && about.version===version)setBuilt({version,
        commit:typeof about.commit==="string" ? about.commit : "",
        releasedAt:typeof about.released_at==="string" ? about.released_at : ""});
    });
    return ()=>{live=false};
  },[version,running,checking]);

  async function start(next:string){
    const mine=++turn.current;
    setAsking(true); setRefusal("");
    const res=await ask("/api/updates",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({version:next})});
    if(mine!==turn.current)return;
    setAsking(false);
    if(res.status===202 || res.status===409){
      // A conflict says only that something else was asked for: its version is learned by following.
      setTarget(res.status===202 ? next : "");
      if(res.status===409)setRefusal("Another upgrade was already requested.");
      setState(s=>s?.kind==="answer" ? {...s,pending:true} : s);
    }
    else setRefusal(res.status===401 ? "Sign in again to upgrade." : "The upgrade could not be requested. Try again.");
  }

  const offer=state?.kind==="answer" ? state.offer : null;
  const about=built.version===version ? built : {commit:"",releasedAt:""};
  const past=state?.kind==="answer" ? state.history : [];
  return <><div className="card installation"><h2><Server size={18}/>Installation</h2>
      <div><span>Installed server version</span><output aria-live="polite">{version===null ? "Checking…" : version || "Unavailable"}</output></div>
      {shortCommit(about.commit) && <div><span>Commit</span><output>{shortCommit(about.commit)}</output></div>}
      {releaseDate(about.releasedAt) && <div><span>Released</span><output>{releaseDate(about.releasedAt)}</output></div>}
      {offer && <div><span>Latest release</span><output>{offer.latest}{releaseDate(offer.releasedAt) && " · "+releaseDate(offer.releasedAt)}</output></div>}
      {offer?.sha256 && <div className="checksum"><span>Release SHA-256</span><output>{offer.sha256}</output></div>}
      {offer && notesLink(offer.latest) && <p><a href={notesLink(offer.latest)} target="_blank" rel="noopener noreferrer">Release notes for {offer.latest}</a></p>}
      {state?.kind==="absent" && <p>Upgrading from here is not set up on this server.</p>}
      <p>Nonlinear verifies the release and checks host drift before activation. This source candidate cannot deploy to a host.</p>
      <button disabled title="Awaiting signed release history and Nonlinear approval">Roll back to previous verified release</button>
      <div role="status">
        {progress?.step==="working" ? <p>{state?.kind==="unreachable" || !version ? "Restarting. Reconnecting…" : target ? "Upgrading to "+target+"…" : "An upgrade is in progress…"}</p>
          : progress?.step==="done" ? <p>Upgraded to {target}. <button onClick={()=>location.reload()}>Reload</button></p>
          : progress?.step==="failed" ? <p>{progress.why}</p>
          : state?.kind==="unreachable" ? <p>The update service is not answering.</p>
          : state?.kind==="answer" && !offer ? <p>{state.problem}</p>
          : offer && !offer.available ? <p>You have the latest release.</p> : null}
        {refusal && <p>{refusal}</p>}
      </div>
      {(state?.kind!=="absent" || version==="") && <p className="installation-actions">
        <button onClick={()=>void check()} disabled={checking || asking}>{checking ? "Checking…" : "Check for updates"}</button>
        {offer?.available && !running && progress?.step!=="done" && <button onClick={()=>void start(offer.latest)} disabled={checking || asking}>Upgrade to {offer.latest}</button>}
      </p>}
    </div>
    {past.length>0 && <div className="card installation history"><h2>Upgrade history</h2>
      {past.map(run=><div key={run.at+run.from+run.to}><span>{run.from} → {run.to}</span><output>{run.result}{run.at>0 && " · "+new Date(run.at*1000).toLocaleDateString(undefined,{dateStyle:"medium"})}</output></div>)}
    </div>}</>;
}


function About({follow}:{follow:(event: MouseEvent<HTMLAnchorElement>) => void}){
  const [version,setVersion]=useState<string|null>(null);
  const [built,setBuilt]=useState({commit:"",releasedAt:""});
  useEffect(()=>{
    let live=true;
    void (async()=>{
      const installed=await health();
      // /health carries the commit and date; a server without the update service has neither.
      const about=parse((await ask("/health")).body);
      if(!live)return;
      setVersion(installed);
      if(installed && about.version===installed)setBuilt({commit:typeof about.commit==="string" ? about.commit : "",
        releasedAt:typeof about.released_at==="string" ? about.released_at : ""});
    })();
    return ()=>{live=false};
  },[]);
  return <div className="card installation"><h2><Server size={18}/>About</h2>
      <div><span>Installed server version</span><output aria-live="polite">{version===null ? "Checking…" : version || "Unavailable"}</output></div>
      {shortCommit(built.commit) && <div><span>Commit</span><output>{shortCommit(built.commit)}</output></div>}
      {releaseDate(built.releasedAt) && <div><span>Released</span><output>{releaseDate(built.releasedAt)}</output></div>}
      <p><a href="/settings/updates" onClick={follow}>Check for updates</a></p>
    </div>;
}

export function SettingsPage({section, follow, boxes, onChange}: {
  section: string; follow: (event: MouseEvent<HTMLAnchorElement>) => void;
  boxes: string[]; onChange: () => Promise<void>;
}) {
  const active = settingsSections.find(({id}) => id === section)?.id ?? "about";
  return <section className="preferences settings-page">
    <h1>Settings</h1>
    <nav className="settings-tabs" aria-label="Settings sections">
      {settingsSections.map(({id, label, href}) => <a key={id} href={href}
        onClick={follow} aria-current={active === id ? "page" : undefined}>{label}</a>)}
    </nav>
    {active === "security" && <Security/>}
    {active === "general" && <Appearance/>}
    {active === "updates" && <Updates/>}
    {active === "about" && <About follow={follow}/>}
    {active === "mail" && <MailSetup boxes={boxes} onChange={onChange}/>}
  </section>;
}
