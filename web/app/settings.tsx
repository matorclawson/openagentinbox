import {useCallback,useEffect,useState,type MouseEvent} from "react";
import {MailSetup} from "./mail-setup";
import {parse,releaseDate,shortCommit,updater,upgrade,type Updater} from "./updates";
import {Monitor,Sun,Moon,Server} from "lucide-react";

const choices=[["system","System",Monitor],["light","Light",Sun],["dark","Dark",Moon]] as const;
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
  const [built,setBuilt]=useState({commit:"",releasedAt:""});
  const [state,setState]=useState<Updater|null>(null);
  const [checking,setChecking]=useState(false);
  const [target,setTarget]=useState("");
  const [refusal,setRefusal]=useState("");

  const check=useCallback(async()=>{
    setChecking(true);
    const installed=await health();
    setVersion(installed);
    // /health carries the commit and date of what is installed; a server without the updater has none.
    const about=parse((await ask("/health")).body);
    setBuilt({commit:about.version===installed && typeof about.commit==="string" ? about.commit : "",
      releasedAt:about.version===installed && typeof about.released_at==="string" ? about.released_at : ""});
    const res=await ask("/api/updates");
    const next=updater(res.status,res.body);
    setState(next);
    // An upgrade asked for before this page was opened is followed too.
    if(next.kind==="answer" && next.pending && next.attempt)setTarget(next.attempt.version);
    setChecking(false);
  },[]);
  useEffect(()=>{void check()},[check]);

  const running=target!=="" && upgrade(target,version??"",state??{kind:"unreachable"}).step==="working";
  useEffect(()=>{
    if(!running)return;
    const timer=setInterval(async()=>{
      const installed=await health();
      const res=await ask("/api/updates");
      setVersion(installed);
      setState(updater(res.status,res.body));
    },3000);
    return ()=>clearInterval(timer);
  },[running]);

  async function start(next:string){
    setRefusal("");
    const res=await ask("/api/updates",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({version:next})});
    if(res.status===202 || res.status===409){ setTarget(next); setState(s=>s?.kind==="answer" ? {...s,pending:true} : s); }
    else setRefusal(res.status===401 ? "Sign in again to upgrade." : "The upgrade could not be requested. Try again.");
  }

  const offer=state?.kind==="answer" ? state.offer : null;
  const progress=target ? upgrade(target,version??"",state??{kind:"unreachable"}) : null;
  return <div className="card installation"><h2><Server size={18}/>Installation</h2>
      <div><span>Installed server version</span><output aria-live="polite">{version===null ? "Checking…" : version || "Unavailable"}</output></div>
      {shortCommit(built.commit) && <div><span>Commit</span><output>{shortCommit(built.commit)}</output></div>}
      {releaseDate(built.releasedAt) && <div><span>Released</span><output>{releaseDate(built.releasedAt)}</output></div>}
      {offer && <div><span>Latest release</span><output>{offer.latest}{releaseDate(offer.releasedAt) && " · "+releaseDate(offer.releasedAt)}</output></div>}
      {state?.kind==="absent" && <p>Upgrading from here is not set up on this server.</p>}
      <div role="status">
        {progress?.step==="working" ? <p>{state?.kind==="unreachable" || !version ? "Restarting. Reconnecting…" : "Upgrading to "+target+"…"}</p>
          : progress?.step==="done" ? <p>Upgraded to {target}. <button onClick={()=>location.reload()}>Reload</button></p>
          : progress?.step==="failed" ? <p>The upgrade to {target} failed: {progress.why}</p>
          : state?.kind==="unreachable" ? <p>The update service is not answering.</p>
          : state?.kind==="answer" && !offer ? <p>{state.problem}</p>
          : offer && !offer.available ? <p>You have the latest release.</p> : null}
        {refusal && <p>{refusal}</p>}
      </div>
      {state?.kind!=="absent" && progress?.step!=="working" && <p className="installation-actions">
        <button onClick={()=>{setTarget("");void check()}} disabled={checking}>{checking ? "Checking…" : "Check for updates"}</button>
        {offer?.available && progress?.step!=="done" && <button onClick={()=>void start(offer.latest)}>Upgrade to {offer.latest}</button>}
      </p>}
    </div>;
}


const tabs = [["general", "General"], ["about", "About"], ["mail", "Mail & Domains"]] as const;
export function SettingsPage({tab, follow, boxes, onChange}: {
  tab: string; follow: (event: MouseEvent<HTMLAnchorElement>) => void;
  boxes: string[]; onChange: () => Promise<void>;
}) {
  const active = tabs.find(([id]) => id === (tab === "updates" ? "about" : tab))?.[0] ?? "general";
  return <section className="preferences settings-page">
    <h1>Settings</h1>
    <nav className="settings-tabs" aria-label="Settings sections">
      {tabs.map(([id, label]) => <a key={id} href={id === "general" ? "/settings" : "/settings?tab=" + id}
        onClick={follow} aria-current={active === id ? "page" : undefined}>{label}</a>)}
    </nav>
    {active === "general" && <Appearance/>}
    {active === "about" && <Updates/>}
    {active === "mail" && <MailSetup boxes={boxes} onChange={onChange}/>}
  </section>;
}
