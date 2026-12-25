import {useEffect,useState,type MouseEvent} from "react";
import {MailSetup} from "./mail-setup";
import {Workspace,type Live} from "./live";
import {Monitor,Sun,Moon,Server} from "lucide-react";

const choices=[["system","System",Monitor],["light","Light",Sun],["dark","Dark",Moon]] as const;
function Appearance(){
  const [theme,setTheme]=useState("system");
  useEffect(()=>{
    const root=document.documentElement;
    const sync=()=>setTheme(root.dataset.appearance || "system");
    sync();
    const observer=new MutationObserver(sync);
    observer.observe(root,{attributes:true,attributeFilter:["data-appearance"]});
    return ()=>observer.disconnect();
  },[]);
  return <div className="card"><fieldset><legend>Appearance</legend><p>Choose a theme for this browser. System follows your device.</p>
      <div className="theme-choices">{choices.map(([value,label,Icon])=><label key={value}>
        <input type="radio" name="appearance" value={value} checked={theme===value}
          onChange={()=>window.dispatchEvent(new CustomEvent("inbox-appearance",{detail:value}))}/>
        <Icon size={18}/>{label}</label>)}</div>
    </fieldset></div>;
}

function Updates(){
  const [version,setVersion]=useState("");
  const [attempt,retry]=useState(0);
  const [failed,fail]=useState(false);
  useEffect(()=>{
    const abort=new AbortController();
    fail(false);setVersion("");
    fetch("/api/health",{cache:"no-store",signal:abort.signal})
      .then(async res=>{
        if(!res.ok)throw Error();
        const data=await res.json();
        if(data.product!=="openagentinbox" || typeof data.version!=="string" || !data.version)throw Error();
        if(!abort.signal.aborted)setVersion(data.version);
      }).catch(()=>{if(!abort.signal.aborted)fail(true)});
    return ()=>abort.abort();
  },[attempt]);
  return <div className="card installation"><h2><Server size={18}/>Installation</h2>
      <div><span>Installed server version</span><output aria-live="polite">{version || (failed?"Unavailable":"Checking…")}</output></div>
      {failed && <button onClick={()=>retry(n=>n+1)}>Check again</button>}
    </div>;
}


const tabs = [["general", "General"], ["about", "About"], ["mail", "Mail & Domains"], ["activity", "Activity & Overdue Requests"]] as const;
export function SettingsPage({tab, follow, boxes, onChange, data, connection, review, openBox}: {
  tab: string; follow: (event: MouseEvent<HTMLAnchorElement>) => void;
  boxes: string[]; onChange: () => Promise<void>; data: Live | null;
  connection: string; review: () => void; openBox: (name: string) => void;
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
    {active === "activity" && <Workspace data={data} connection={connection} review={review} openBox={openBox}/>}
  </section>;
}
