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

type Release = {latest: string; changelog?: string; packageAvailable: boolean; upgradesEnabled: boolean};
type UpgradeRecord = {from: string; to: string; at: number; rolledBack: boolean};
const stableVersion = /^v?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/;
function compareVersions(left: string, right: string) {
  const first = stableVersion.exec(left)?.slice(1);
  const second = stableVersion.exec(right)?.slice(1);
  if (!first || !second) return null;
  for (const [index, component] of first.entries()) {
    const a = BigInt(component);
    const b = BigInt(second[index]);
    if (a !== b) return a > b ? 1 : -1;
  }
  return 0;
}
type UpgradeState = "idle" | "submitting" | "staged" | "accepted" | "unknown";

function Updates({upgradeState, setUpgradeState}: {
  upgradeState: UpgradeState;
  setUpgradeState: (state: UpgradeState) => void;
}) {
  const [version,setVersion]=useState("");
  const [attempt,retry]=useState(0);
  const [failed,fail]=useState(false);
  const [release,setRelease]=useState<Release | null>(null);
  const [releaseFailed,failRelease]=useState(false);
  const [history,setHistory]=useState<UpgradeRecord | null>();
  const [historyFailed,failHistory]=useState(false);
  const [confirm,setConfirm]=useState(false);
  const latest = release?.latest ?? "";
  const comparison = compareVersions(latest, version);
  const packageMissing = comparison === 1 && !release?.packageAvailable;
  const updateAvailable = comparison === 1 && release?.packageAvailable === true && release.upgradesEnabled;
  const updatesDisabled = comparison === 1 && release?.packageAvailable === true && !release.upgradesEnabled;
  async function upgrade(){
    if(!updateAvailable || upgradeState!=="idle")return;
    setUpgradeState("submitting");setConfirm(false);
    try{
      const response=await fetch("/api/desk/upgrade",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({version:latest})});
      // An intermediary can fail after the server has accepted the request.
      if(!response.ok){setUpgradeState("unknown");return}
      const data=await response.json();
      if((data.state!=="staged" && data.state!=="accepted") ||
        typeof data.attempt!=="string" || !data.attempt){setUpgradeState("unknown");return}
      setUpgradeState(data.state);
    }catch{setUpgradeState("unknown")}
  }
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
  useEffect(()=>{
    const abort=new AbortController();
    failHistory(false);setHistory(undefined);
    fetch("/api/desk/upgrade-history",{cache:"no-store",signal:abort.signal})
      .then(async response=>{
        if(!response.ok)throw Error();
        const {last} = await response.json();
        if(last!==null && (!last || typeof last.from!=="string" || typeof last.to!=="string" ||
          !Number.isInteger(last.at) || last.at<=0 || last.at>253402300799 || typeof last.rolledBack!=="boolean"))throw Error();
        if(!abort.signal.aborted)setHistory(last);
      }).catch(()=>{if(!abort.signal.aborted)failHistory(true)});
    return ()=>abort.abort();
  },[attempt]);
  useEffect(()=>{
    const abort=new AbortController();
    failRelease(false);setRelease(null);setConfirm(false);
    fetch("/api/desk/release",{cache:"no-store",signal:abort.signal})
      .then(async res=>{if(!res.ok)throw Error();const data=await res.json();
        if(typeof data.latest!=="string" || !data.latest)throw Error();
        if(!abort.signal.aborted)setRelease({
          latest:data.latest,
          changelog:typeof data.changelog==="string" ? data.changelog.trim() : undefined,
          packageAvailable:data.packageAvailable===true,
          upgradesEnabled:data.upgradesEnabled===true,
        });
      }).catch(()=>{if(!abort.signal.aborted)failRelease(true)});
    return ()=>abort.abort();
  },[attempt]);
  return <div className="card installation"><h2><Server size={18}/>Installation</h2>
      <div><span>Installed server version</span><output aria-live="polite">{version || (failed?"Unavailable":"Checking…")}</output></div>
      <div><span>Latest published release</span><output aria-live="polite">{latest || (releaseFailed?"Unavailable":"Checking…")}</output></div>
      <div><span>Last upgrade</span><output aria-live="polite">{history ? <>
        {history.rolledBack ? "Rolled back from " + history.to + " to " + history.from : history.from + " → " + history.to}
        {" · "}<time dateTime={new Date(history.at*1000).toISOString()}>{new Date(history.at*1000).toLocaleString()}</time>
      </> : historyFailed ? "Unavailable" : history===null ? "No upgrade recorded" : "Checking…"}</output></div>
      {comparison===0 && <p>Up to date.</p>}
      {comparison===-1 && <p>The installed version is newer than the latest published release.</p>}
      {packageMissing && <p>The signed upgrade package for {latest} is unavailable.</p>}
      {updatesDisabled && <p>One-click upgrades are disabled on this installation.</p>}
      {release?.changelog && <details className="release-notes">
        <summary>Release notes</summary>
        <p>{release.changelog}</p>
      </details>}
      {(failed || releaseFailed || historyFailed || packageMissing || updatesDisabled || upgradeState==="staged" || upgradeState==="unknown") && <button onClick={()=>retry(n=>n+1)}>Check again</button>}
      {updateAvailable && upgradeState==="idle" && !confirm && <button onClick={()=>setConfirm(true)}>Upgrade to {latest}</button>}
      {updateAvailable && confirm && <div><p>Prepare {latest} for upgrade?</p><button onClick={()=>void upgrade()}>Confirm upgrade</button> <button onClick={()=>setConfirm(false)}>Cancel</button></div>}
      {upgradeState==="submitting" && <p role="status">Starting upgrade…</p>}
      {upgradeState==="staged" && <p role="status">Release downloaded. The installation service will verify the signature before applying it.</p>}
      {upgradeState==="accepted" && <p role="status">Upgrade accepted. The service may briefly disconnect.</p>}
      {upgradeState==="unknown" && <p role="alert">The upgrade outcome is unknown. Check the installation before trying again.</p>}
    </div>;
}

const tabs = [["general", "General"], ["updates", "Updates"], ["mail", "Mail & Domains"], ["activity", "Activity & Overdue Requests"]] as const;
export function SettingsPage({tab, follow, boxes, onChange, data, connection, review, openBox}: {
  tab: string; follow: (event: MouseEvent<HTMLAnchorElement>) => void;
  boxes: string[]; onChange: () => Promise<void>; data: Live | null;
  connection: string; review: () => void; openBox: (name: string) => void;
}) {
  const [upgradeState, setUpgradeState] = useState<UpgradeState>("idle");
  const active = tabs.find(([id]) => id === tab)?.[0] ?? "general";
  return <section className="preferences settings-page">
    <h1>Settings</h1>
    <nav className="settings-tabs" aria-label="Settings sections">
      {tabs.map(([id, label]) => <a key={id} href={id === "general" ? "/settings" : "/settings?tab=" + id}
        onClick={follow} aria-current={active === id ? "page" : undefined}>{label}</a>)}
    </nav>
    {active === "general" && <Appearance/>}
    {active === "updates" && <Updates upgradeState={upgradeState} setUpgradeState={setUpgradeState}/>}
    {active === "mail" && <MailSetup boxes={boxes} onChange={onChange}/>}
    {active === "activity" && <Workspace data={data} connection={connection} review={review} openBox={openBox}/>}
  </section>;
}
