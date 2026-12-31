"use client";
import { useEffect, useState, useRef, type FormEvent } from "react";
import {
  Settings, Activity, Menu, ArrowDownLeft, ArrowUpRight, MessageSquare,
  Inbox,
  Send,
  Users,
  PenLine,
  RefreshCw,
  ArrowLeft,
  Mail,
  KeyRound,
  ArrowRight,
  Plus,
} from "lucide-react";
import {BodyText, mailTitle, Avatar, Receipt, RecipientReceipts, type DeliveryReceipt, MailTime, MailList, useMailClock, type Envelope} from "./mail-ui";
import {splitMail} from "./mail-text";
import {Composer} from "./composer";
import {currentAddress, sentContext} from "./pane";
import {InboxPane, useWide} from "./inbox-pane";
import {Conversation} from "./conversation";
import {MailTools} from "./mail-tools";
import {SettingsPage} from "./settings";
import {canonical,settingsSections} from "./routes";
import {Workspace} from "./live";
import {Mator} from "./brand-art";
import {InboxSwitcher, WorkspaceSwitcher, type InboxEntry} from "./workspace-nav";
import {useWorkspace} from "./live";
import { AgentsPage } from "./agents";
import {IdentityChip, Topbar, type Crumb} from "./chrome";
import {ShortcutSheet} from "./shortcuts";
import {claimDrafts, clearDrafts} from "./drafts";
type Session = {
  name: string | null;
  setup: boolean;
  openpassword: boolean;
  issuer?:string|null;
  linked: boolean;
};
type Accounts = { operator: string; agents: string[]; email_domain?: string;operator_email_send?: boolean; operator_address?: string; operator_endpoint?: string };
type Row = Envelope & {
  sentMailbox?: string|null;
 thread?:string; count?:number; audience?:string[]; receipts?:DeliveryReceipt[];
  id: string;
  src: string;
  dst: string;
  subject: string;
  at: string; trust?: string; email?: {remote_action?:string;remote_status?:string}; original_available?: boolean; email_status?: string; opened?: number; replied?: number; state?: string; due?: number;
};
async function api(path: string, body?: object) {
  const r = await fetch("/api/" + path, {
    cache: "no-store",
    method: body ? "POST" : "GET",
    headers: body ? { "Content-Type": "application/json" } : {},
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!r.ok) {
    const msg = await r.json().catch(() => ({}));
    throw Error(msg.error || "Request failed");
  }
  return r.json();
}
function Brand() {
  return (
    <div className="brand">
      <span className="emblem" aria-hidden="true"><Inbox size={17} strokeWidth={1.75}/></span>
      <span className="wordmark">OpenAgentInbox<small>ZEO-OI // DISPATCH</small></span>
    </div>
  );
}
function ConnectHelp() {
  return (
    <details className="connection">
      <summary>Connect an OpenPassword account</summary>
      <p>
        Create the workspace owner first. Ask the operator to register the HTTPS callback at <code>/api/callback</code> with OpenPassword and provision the public client metadata through Nonlinear. Sign in locally to link the account.
      </p>
    </details>
  );
}
export default function Home() {
  const [s, session] = useState<Session | null>(null),
    [acc, accounts] = useState<Accounts | null>(null);
  const now = useMailClock();
  const wide = useWide();
  const [menu, setMenu] = useState(false);
  const menuButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!menu) return;
    // The page behind the drawer is inert, so it must not stay open on a wide window.
    const wide = window.matchMedia("(min-width: 768px)");
    const widen = () => { if (wide.matches) setMenu(false); };
    function escape(event: KeyboardEvent) {
      if (event.key !== "Escape" || document.querySelector("dialog[open]")) return;
      setMenu(false);
      menuButton.current?.focus();
    }
    widen();
    wide.addEventListener("change", widen);
    window.addEventListener("keydown", escape);
    return () => {
      wide.removeEventListener("change", widen);
      window.removeEventListener("keydown", escape);
    };
  }, [menu]);
  const [path, setPath] = useState("/");
  const [shareSeat, setShareSeat] = useState("");
  const [pathname,queryString=""]=path.split("?");
  const params=new URLSearchParams(queryString);
  const term=params.get("q")??"", view=params.get("view")??"", requests=view==="requests", before=params.get("before")??"";
  const [compact,setCompact]=useState(false);
  useEffect(()=>{try{setCompact(localStorage.getItem("inbox-density")==="compact")}catch{}},[]);
  function toggleDensity(){setCompact(!compact);try{localStorage.setItem("inbox-density",compact?"comfortable":"compact")}catch{}}
  const number=params.get("number")??"";
  const after=params.get("after")??"", anchor=params.get("atSeq")??"";
  const start=params.get("start")??"";
  const period=params.get("period")??"";
  const legacyZoom=period==="month"?"calendar-month":period;
  const zoom=params.get("zoom")??legacyZoom;
  const timeWindow=!term && !anchor && !number && /^\d+$/.test(start)
    && ["hour","band","day","week","month","calendar-month"].includes(zoom);
  const [threadInfo,setThreadInfo]=useState({key:"",newer:"",title:"",received:0,sent:0,sentVisible:false});
  function browse(query:string,shown:string,page="",direction="before"){
    const params=new URLSearchParams();
    if(query)params.set("q",query);
    if(shown)params.set("view",shown);
    if(page)params.set(direction,page);
    if (threadId && timeWindow && !query && page) {
      params.set("zoom",zoom);
      params.set("start",start);
    }
    navigate((threadId ? conversationPath : pathname)+(params.size?"?"+params:""));
  }
  const parts = pathname.split("/");
  const box = parts[1] === "inboxes" ? parts[2] : acc?.operator ?? "operator";
  const threadId=parts[3]==="threads"?parts[4]:"";
  const settingsSection = parts[1] === "settings" ? parts[2] || "about" : "about";
  const folder = parts[1] === "activity" ? "activity" : parts[1] === "settings" ? "settings" : parts[1] === "compose" ? "compose" : parts[1] === "agents" ? "agents" : parts[3] === "sent" ? "sent" : "inbox";
  const conversationPath=parts.slice(0,5).join("/");
  const messageId = parts[1] === "messages" ? parts[2] : "";
  const [partial,setPartial]=useState(false);
  const     [rows, list] = useState<Row[]>([]),
    [cursor, next] = useState<string | null>(null);
  const [selected, select] = useState<{ row: Row; body: string } | null>(null),
    [busy, work] = useState(false),
    [error, warn] = useState(""),
    [notice, say] = useState("");
  const [linked, setLinked] = useState("");
  const {data:live,connection}=useWorkspace(s?.name,parts[1]==="inboxes"?box:undefined);
  const agentNames=live?.agents.map(([name])=>name)??acc?.agents??[];
  const newest=live?.cursor;
  const generation = useRef(0);
  // Transient evidence belongs to this in-memory account and destination.
  // A history entry alone can also have come from a list URL.
  const [sibling,setSibling] = useState<{account:Accounts;to:string;box:string}|null>(null);
  async function task(fn: () => Promise<void>) {
    work(true);
    warn("");
    try {
      await fn();
    } catch (e) {
      warn((e as Error).message);
    } finally {
      work(false);
    }
  }
  async function init() {
    if (arrive().split("?")[0] === "/login/reset") setPath("/login/reset");
    const linkedCode = new URLSearchParams(location.search).get("enroll");
    if (linkedCode && /^[A-F0-9]{12}$/.test(linkedCode))
      sessionStorage.setItem("enrollment", linkedCode);
    const info = await api("session");
    session(info);
    if (info.name) {
      claimDrafts(info.name);
      const a = await api("desk/accounts");
      accounts(a);
      setPath(arrive());
      const c = sessionStorage.getItem("enrollment");
      if (c) {
        navigate("/agents/new", true);
        setLinked(c);
      }
    }
  }
  useEffect(() => {
    const restore = () => { setSibling(null); setPath(arrive()); warn(""); say(""); };
    window.addEventListener("popstate", restore);
    void task(init);
    return () => window.removeEventListener("popstate", restore);
  }, []);
  async function load() {
    const gen = ++generation.current;
    const q = new URLSearchParams({
      box,
      folder,
      q:term,view,before,after,atSeq:anchor,number,
    });
    if (threadId && timeWindow) {
      q.set("zoom",zoom);
      q.set("start",start);
    }
    const data = await api("desk/threads"+(threadId?"/"+threadId:"")+"?" + q);
    if (gen === generation.current) {
      list(data.rows??[]);setPartial(data.scanIncomplete===true);
      if(number && data.anchor){
        const permanent=conversationPath+"?atSeq="+encodeURIComponent(data.anchor);
        history.replaceState(history.state,"",permanent);setPath(permanent);
      }
      setThreadInfo(previous=>{
        if (data.title===undefined && previous.key===pathname) return {...previous,newer:data.newer??"",sentVisible:data.sentVisible===true};
        return {key:data.title===undefined?"":pathname,newer:data.newer??"",title:data.title??"",received:data.inbox_count??0,sent:data.sent_count??0,sentVisible:data.sentVisible===true};
      });
      next(data.next);
    }
  }
  useEffect(() => {
    if (!messageId && s?.name && acc && (folder === "inbox" || folder === "sent")) {
      list([]);setPartial(false);
      next(null);
      void task(() => load());
    }
    return () => {
      generation.current++;
    };
  }, [path, box, s?.name, acc]);
  useEffect(()=>{
    if(threadId||before||messageId||!newest||!s?.name||(folder!=="inbox"&&folder!=="sent"))return;
    const stamp=generation.current;
    const q=new URLSearchParams({box,folder,q:term,view});
    let cancelled=false;
    void api("desk/threads"+(threadId?"/"+threadId:"")+"?"+q).then(data=>{
      if(cancelled||stamp!==generation.current)return;
      list(data.rows);setPartial(data.scanIncomplete===true); next(data.next);
    }).catch(()=>{});
    return ()=>{cancelled=true};
  },[newest,path,box,s?.name]);
  useEffect(() => {
    select(null);
    setShareSeat("");
    if (!messageId || !acc || !s?.name) return;
    let active = true;
    api("desk/message/" + messageId).then(row => {
      if (active) select({row, body:row.body});
    }).catch(e => { if (active) warn(e.message); });
    return () => { active = false; };
  }, [messageId, acc, s?.name]);
  useEffect(()=>{
    if (!messageId || !live?.cursor || !s?.name) return;
    let active=true;
    void api("desk/receipt/"+messageId).then(receipt=>{
      if(active)select(old=>{
        if(!old || encodeURIComponent(old.row.id)!==messageId) return old;
        if(old.row.audience) return receipt.receipts ? {...old,row:{...old.row,receipts:receipt.receipts}} : old;
        return {...old,row:{...old.row,...receipt,email_status:receipt.email?.state??old.row.email_status}};
      });
    }).catch(()=>{});
    return ()=>{active=false};
  },[live?.cursor,messageId,s?.name]);
  // The mailbox and folder whose list opened the mail on screen. The address of a message names
  // neither. Keep Sent origin in the address too, including across hydration.
  // A confirmed pane can survive a chain of pending sibling requests.
  // History, another account or an unrelated destination cannot seed it.
  const carriedBox = sibling && sibling.account===acc && sibling.to===path && !error
    ? sibling.box : undefined;
  function paneContext(): {box: string; sent: boolean} | undefined {
    const list = /^\/inboxes\/([^/]+)(\/sent)?\/?$/.exec(location.pathname);
    if (list) return {box: decodeURIComponent(list[1]), sent: Boolean(list[2])};
    if (!messageId && !threadId) return;
    const known = new Set(live?.inboxes?.map(([name])=>name) ?? agentNames);
    if (acc) known.add(acc.operator);
    const row = selected && encodeURIComponent(selected.row.id) === messageId ? selected.row : undefined;
    return sentContext(params.getAll("sentBy"),history.state?.pane,known,row ? row.sentMailbox ?? null : error ? null : undefined,
      threadId ? decodeURIComponent(box) : undefined, threadInfo.key===pathname ? threadInfo.sentVisible : error ? false : undefined,
      carriedBox);
  }
  // The address bar always shows the permalink, also for an earlier link.
  function arrive() {
    const here = canonical(location.pathname+location.search);
    if (here !== location.pathname+location.search) history.replaceState(history.state, "", here+location.hash);
    return here;
  }
  function navigate(target: string, replace = false) {
    const context=paneContext();
    const dest=new URL(canonical(target),location.origin);
    if(!replace && context?.sent && (dest.pathname.startsWith("/messages/") ||
       dest.pathname.startsWith("/inboxes/"+encodeURIComponent(context.box)+"/threads/"))){
      dest.searchParams.set("sentBy",context.box);
    }
    const to=dest.pathname+dest.search+dest.hash;
    const confirmed = messageId
      ? selected && encodeURIComponent(selected.row.id)===messageId && selected.row.sentMailbox===context?.box
      : threadId && threadInfo.key===pathname && threadInfo.sentVisible;
    setSibling(!replace && acc && context?.sent && (confirmed || carriedBox===context.box) && dest.searchParams.get("sentBy")===context.box
      ? {account:acc,to,box:context.box} : null);
    if (replace) history.replaceState(null, "", to);
    else if (location.pathname+location.search !== to) history.pushState({from:location.pathname, pane:paneContext()}, "", to);
    setMenu(false);
    setPath(to);
    warn(""); say("");
  }
  function go(v: typeof folder, seat = box) {
    navigate(v === "settings" || v === "compose" || v === "agents" || v === "activity" ? "/" + v : "/inboxes/" + encodeURIComponent(seat) + (v === "sent" ? "/sent" : ""));
  }
  useEffect(()=>{
    if(!rows.length||!history.state?.mailAnchor)return;
    const id=history.state.mailAnchor;
    const row=document.getElementById("row-"+id);
    if(row){history.replaceState({...history.state,mailAnchor:null},"");row.focus({preventScroll:true});row.scrollIntoView({block:"nearest"})}
  },[rows]);
  function follow(e: React.MouseEvent<HTMLAnchorElement>) {
    if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && e.button === 0) {
      e.preventDefault(); if(e.currentTarget.dataset.message)history.replaceState({...history.state,mailAnchor:e.currentTarget.dataset.message},""); navigate(e.currentTarget.pathname+e.currentTarget.search);
    }
  }
  async function copy(value: string, success: string) {
    await navigator.clipboard.writeText(value);
    say(success);
  }
  function compose(to = "", subject = "", replyTo="") {
    go("compose");
    // The addressee lives in the history entry, so reload and Back keep the reply and its draft.
    if (to) history.replaceState({...history.state, target: {to, subject, id: replyTo || undefined}}, "");
    else history.replaceState({...history.state, target: undefined}, "");
  }
  async function connect(code = "") {
    const r = await api("connect", { code });
    location.assign(r.url);
  }
  function sign(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const f = Object.fromEntries(new FormData(e.currentTarget));
    void task(async () => {
      await api(s?.setup ? "setup" : "login", f);
      await init();
    });
  }
  const composeTarget: {to: string; subject: string; id?: string} | undefined =
    typeof window === "undefined" ? undefined : history.state?.target;
  const composeKey = composeTarget?.id ? "reply." + composeTarget.id : composeTarget ? "to." + composeTarget.to : "new";
  const feedback = (
    <>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {notice && (
        <p role="status" className="notice">
          {notice}
        </p>
      )}
    </>
  );
  if (!s)
    return (
      <main className="gate">
        <Brand />
        <p>{error || "Opening your inbox…"}</p>
        {error && <button onClick={() => void task(init)}>Retry</button>}
      </main>
    );
  if (pathname==="/login/reset") return <main className="gate"><Brand/><section className="card auth">
    <Mator pose="greeting"/><h1>Recover access</h1>
    <p>For a linked workspace, recover the account through OpenPassword. This keeps credentials with your identity provider.</p>
    {s.issuer && <a className="op" href={s.issuer} rel="noreferrer">Open OpenPassword</a>}
    <p>For a local account, contact the workspace operator for a verified recovery. This page cannot change a local password.</p>
    <a href="/">Return to the workspace</a></section></main>;
  if (!s.name)
    return (
      <main className="gate">
        <Brand />
        <section className="card auth">
          <Mator pose="greeting"/>
          <h1>{s.setup ? "Set up your inbox" : "Welcome back"}</h1>
          <p>
            {s.setup
              ? "Create the owner account for this workspace."
              : "Sign in to your workspace."}
          </p>
          <form onSubmit={sign}>
            {s.setup && (
              <label>
                Setup code
                <input
                  name="code"
                  id="setup-code"
                  required
                  autoComplete="off"
                />
                <small>From the private setup-code file created during initialization.</small>
              </label>
            )}
            <label>
              Username
              <input
                name="username"
                autoComplete="username"
                maxLength={64}
                required
              />
            </label>
            <label>
              Password
              <input
                type="password"
                autoComplete={s.setup ? "new-password" : "current-password"}
                required
                minLength={12}
                name="password"
              />
              {s.setup && <small>At least 12 characters.</small>}
            </label>
            <button disabled={busy} className="primary">
              {s.setup ? "Create account" : "Sign in"}
              <ArrowRight size={16} />
            </button>
          </form>
          {!s.setup && <p><a href="/login/reset">Recover access</a></p>}
          {!s.setup && s.openpassword && (
            <button
              className="op"
              disabled={busy}
              onClick={() =>
                void task(() =>
                  connect(
                    (document.getElementById("setup-code") as HTMLInputElement)
                      ?.value,
                  ),
                )
              }
            >
              <KeyRound size={16} />
              Continue with OpenPassword
            </button>
          )}
          {!s.openpassword && s.setup && <ConnectHelp />}
          {feedback}
        </section>
      </main>
    );
  if (!acc)
    return (
      <main className="gate">
        <Brand />
        {feedback}
        <button onClick={() => void task(init)}>Load workspace</button>
      </main>
    );
  const inboxEntries: InboxEntry[] = live?.inboxes?.slice() ?? [...new Set([acc.operator, ...agentNames])]
    .map(name => [name, "active", 0, 0]);
  if (!inboxEntries.some(([name]) => name === acc.operator)) inboxEntries.unshift([acc.operator, "active", 0, 0]);
  const previousPath = typeof window==="undefined" ? "" : String(history.state?.from??"");
  const fromBox = /^\/inboxes\/([^/?]+)/.exec(previousPath)?.[1];
  const pane = typeof window==="undefined" ? undefined : paneContext();
  const row = selected && encodeURIComponent(selected.row.id) === messageId ? selected.row : undefined;
  const readerBox = (messageId && pane?.box) || (!params.has("sentBy") && fromBox) ||
    (row && currentAddress(row.dst.includes("@") || row.src===acc.operator ? row.src : row.dst,live?.agents)) || acc.operator;
  const currentThread=threadInfo.key===pathname?threadInfo:null;
  const titleText=currentThread?.title.trim()??"";
  const title=splitMail(titleText).subject||titleText.split(/\r?\n/).find(line=>line.trim()&&!/^(?:Priority|Final|Kind|Record-Ref|Record-Branch|Probe|Auto): /.test(line))||"Untitled conversation";
  function refreshMail(){void task(()=>load())}
  const boxCrumb = (seat: string): Crumb => [seat, "/inboxes/" + encodeURIComponent(seat)];
  const crumbs: Crumb[] = messageId ? [boxCrumb(readerBox), ["Message"]]
    : folder === "settings" ? [["Settings", "/settings"], [settingsSections.find(section => section.id === settingsSection)?.label ?? "About"]]
    : folder === "activity" ? [["Activity"]]
    : folder === "agents" ? [["Agents", "/agents"], [parts[2] === "new" ? "Add an agent"  : "Agent list"]]
    : folder === "compose" ? [["Compose"]]
    : threadId ? [boxCrumb(box), ["Conversation"]]
    : [boxCrumb(box), [folder === "sent" ? "Sent" : "Inbox"]];
  const parent = threadId && box === acc.operator && !term && !threadInfo.newer
    ? rows.find(row => row.dst === acc.operator && row.src !== acc.operator)
    : undefined;
  const replyTarget = parent && (!parent.src.startsWith("external:") || (parent.channel==="email" && acc.operator_email_send && parent.address===acc.operator_address))
    ? {to: parent.src.replace(/^external:/, ""), subject: /^re:/i.test(parent.subject) ? parent.subject : "Re: " + parent.subject, id: parent.id}
    : undefined;
  const activeAgents = live?.agents.filter(([,active])=>active).map(([name])=>name) ?? agentNames;
  const composerProps = {operator: acc.operator, agents: activeAgents, emailEnabled: acc.operator_email_send, senderEmail: acc.operator_address, senderEndpoint: acc.operator_endpoint, emailDomain: acc.email_domain};
  function answer(action:string,until:number){const at=location.pathname;void task(async()=>{
    await api("desk/request",{id:selected!.row.id,action,until});
    const row=await api("desk/message/"+messageId);
    // Another message may have been opened while this answer was on its way.
    if(location.pathname===at)select({row,body:row.body});
  })}
  function mailRows(){return <>
                {threadId && (cursor||threadInfo.newer) && <nav className="thread-nav" aria-label="Messages in this window">
                  <span>{term?"Search results":"Conversation pages"}</span>
                  <span className="thread-steps"><button disabled={!cursor||busy} onClick={()=>browse(term,"",cursor!)}>← Older</button>
                  <button disabled={!threadInfo.newer||busy} onClick={()=>browse(term,"",threadInfo.newer,"after")}>Newer →</button></span>
                </nav>}
                {(term||view||(!threadId && before)) && <div className="results-line" role="status">{term?"Matches for “"+term+"”":requests?"Open requests":view==="system"?"System notices":view==="external"?"External messages":"Older conversations"} · {rows.length} on this page</div>}
                {threadId && !term
                  ? <Conversation key={path} rows={rows} anchor={anchor} agents={activeAgents} operator={composerProps.operator} follow={follow}/>
                  : <div className={!threadId && compact ? "compact-list" : ""}>
                      <MailList rows={rows} box={box} sent={folder==="sent"} inThread={!!threadId} query={term} now={now} follow={follow}/>
                    </div>}
                {replyTarget && <Composer key={threadId + "/" + replyTarget.id} draftKey={"thread." + threadId} {...composerProps} inline target={replyTarget} send={async message=>{
                  await api("desk/send",message);
                  if (anchor || before || after || timeWindow || pathname !== conversationPath) navigate(conversationPath);
                  else void task(load);
                  say(message.to?.includes("@") ? "Email queued for delivery." : "Reply sent.");
                }}/>}

                {!rows.length && !partial && (
                  <div className="empty">
                    <Mator pose="searching"/>
                    <h2>{busy ? "Loading messages…" : term ? "No matching messages" : timeWindow && threadId ? "No messages in this period" : requests ? "No requests awaiting a reply" : view==="system" ? "No system notices" : view==="external" ? "No external messages" : "No messages yet"}</h2>
                    {!busy && (term || view) && <button onClick={()=>browse("","")}>{threadId?"Show conversation":"Clear filters"}</button>}
                    {!busy && !term && !view && !agentNames.length && (
                      <button onClick={() => navigate("/agents/new")}>
                        Add your first agent
                      </button>
                    )}
                  </div>
                )}
  </>}
  const paneBox = messageId ? readerBox : box;
  const paneSent = Boolean(pane?.sent && (messageId || pane.box === decodeURIComponent(box)));
  const withPane = wide && Boolean(messageId || (folder === "inbox" && threadId));
  return (
    <main className="shell">
      <aside className={menu?"expanded":""}>
        <a className="brand-home" href="/" onClick={follow} aria-label="OpenAgentInbox home"><Brand /></a>
        <button className="mobile-menu" ref={menuButton} aria-expanded={menu} onClick={()=>setMenu(!menu)}><Menu size={17}/> Mailboxes</button>
        <WorkspaceSwitcher/>
        <h2 className="rail-label">Modules</h2>
        <nav aria-label="Main navigation">
          {([["inbox", "Inbox", Inbox], ["sent", "Sent", Send], ["agents", "Agents", Users], ["activity", "Activity", Activity], ["settings", "Settings", Settings]] as const)
            .map(([view, label, Icon]) => <button key={view} aria-current={folder === view ? "page" : undefined}
              onClick={() => go(view)}><Icon strokeWidth={1.75}/>{label}</button>)}
        </nav>
        <InboxSwitcher entries={inboxEntries} operator={acc.operator}
          current={!messageId && (folder === "inbox" || folder === "sent") ? box : ""}
          sent={folder === "sent"} follow={follow}/>
        <IdentityChip name={s.name} link={s.openpassword && !s.linked ? () => void task(() => connect()) : undefined}
          follow={follow} signOut={() => void task(async () => {
            await api("logout", {});
            clearDrafts();
            location.replace("/");
          })}/>
      </aside>
      {menu && <div className="drawer-shade" aria-hidden="true" onClick={()=>setMenu(false)}/>}
      <section className="desk" inert={menu}>
        <Topbar crumbs={crumbs} compose={folder === "compose" ? undefined : () => compose()}
          refresh={threadId ? refreshMail : undefined} busy={busy}/>
        <div className={withPane ? "split-view" : undefined}>
        {withPane && <InboxPane key={paneBox + paneSent} box={paneBox} sent={paneSent} current={messageId}
          thread={threadId ? decodeURIComponent(threadId) : encodeURIComponent(selected?.row.id ?? "") === messageId ? selected?.row.thread : undefined} newest={newest} now={now} follow={follow}/>}
        <div className="canvas">
          {feedback}
          {messageId && encodeURIComponent(selected?.row.id ?? "") !== messageId ? (<p>{error ? "Message unavailable." : "Opening message…"}</p>) : selected && messageId ? (
            <>
              <button onClick={() => history.state?.from ? history.back() : go("inbox",readerBox)}>
                <ArrowLeft size={16} />
                Back
              </button>
              <article className="card detail reader">
                <h1>{mailTitle(selected.row,selected.body)}</h1>
                <div className="byline"><Avatar name={selected.row.src}/><div><b>{selected.row.src.replace(/^external:/,"")}</b><small>To {selected.row.dst}</small>{selected.row.audience && <details><summary>All {selected.row.audience.length} recipients</summary><ul>{selected.row.audience.map(name=><li key={name}>{name}</li>)}</ul></details>}</div><div className="message-meta"><MailTime value={selected.row.at} now={now} label="Sent"/><Receipt row={selected.row.audience?{...selected.row,dst:selected.row.audience.join(", ")}:selected.row}/></div></div>
                {selected.row.trust==="external" && <p>Internet email · Sender supplied by the email header.</p>}
                <BodyText body={selected.body} external={selected.row.trust==="external"}/>
                <div className="reader-actions">{selected.row.thread && <a onClick={follow} href={"/inboxes/"+encodeURIComponent(readerBox)+"/threads/"+encodeURIComponent(selected.row.thread)+(selected.row.position?"?atSeq="+selected.row.position:"")}><MessageSquare size={15}/>View conversation</a>}</div>
                {selected.row.src !== acc.operator && (!selected.row.src.startsWith("external:") || (selected.row.channel==="email" && acc.operator_email_send && selected.row.address===acc.operator_address)) &&
                  <Composer key={messageId} draftKey={"message." + messageId} {...composerProps} inline
                    target={{to: selected.row.src.replace(/^external:/,""), subject: /^re:/i.test(selected.row.subject) ? selected.row.subject : "Re: " + selected.row.subject,
                      id: selected.row.dst===acc.operator ? selected.row.id : undefined}}
                    send={async message=>{await api("desk/send",message);say(message.to?.includes("@") ? "Email queued for delivery." : "Reply sent.");}}/>}
                {selected.row.original_available && <button onClick={()=>void task(async()=>{
                  const data=await api("desk/email-original/"+selected.row.id);
                  const blob=new Blob([Uint8Array.from(atob(data.base64),c=>c.charCodeAt(0))],{type:"application/octet-stream"});
                  const url=URL.createObjectURL(blob);const link=document.createElement("a");
                  link.href=url;link.download=selected.row.id+".eml";link.click();setTimeout(()=>URL.revokeObjectURL(url),1000);
                })}>Download original email (.eml)</button>}
                {selected.row.email_status && <p>Email transport · {selected.row.email_status}{selected.row.email?.remote_action && <> · Destination reported {selected.row.email.remote_action} ({selected.row.email.remote_status})</>}</p>}
                <details className="receipt-details"><summary>Delivery details</summary>{selected.row.receipts ? <RecipientReceipts receipts={selected.row.receipts}/> : <p>Opened by {selected.row.dst} · {selected.row.opened?new Date(selected.row.opened).toLocaleString():"No recorded open"}<br/>First linked reply · {selected.row.replied?new Date(selected.row.replied).toLocaleString():"No recorded reply"}</p>}</details>
                {!selected.row.receipts&&selected.row.state&&selected.row.state!=="fyi"&&<p>Request · {selected.row.state}{selected.row.due?" · Due "+new Date(selected.row.due).toLocaleString():""}</p>}
                {selected.row.dst===acc.operator && ["pending","accepted","deferred"].includes(selected.row.state??"")&&<div className="request-actions" role="group" aria-label="Answer this request">
                  {([["accept","Accept"],["defer","Defer to tomorrow"],["resolve","Done"],["decline","Decline"]] as const).filter(([action])=>action!=="accept"||selected.row.state!=="accepted").map(([action,label])=>
                    <button key={action} type="button" disabled={busy} onClick={()=>{
                      const morning=new Date();morning.setDate(morning.getDate()+1);morning.setHours(9,0,0,0);
                      answer(action,action==="defer"?morning.getTime():0);
                    }}>{label}</button>)}
                  <details><summary>Another time</summary><form onSubmit={e=>{e.preventDefault();answer("defer",new Date(String(new FormData(e.currentTarget).get("until"))).getTime())}}>
                    <label>Next update (local time)<input type="datetime-local" name="until" required/></label><button disabled={busy}>Defer until then</button></form></details>
                </div>}
                <div className="reference"><code>{selected.row.id}</code>
                  <button onClick={()=>void task(()=>copy(selected.row.id,"Message ID copied."))}>Copy message ID</button>
                  <button onClick={()=>void task(()=>copy(location.href,"Message link copied."))}>Copy link</button>
                </div>
                <details className="sharing"><summary>Share access</summary><form onSubmit={e=>{e.preventDefault();void task(async()=>{
                  await api("desk/message/"+messageId+"/share",{seat:shareSeat});
                  say(shareSeat+" can now read this message by ID.");setShareSeat("");
                })}}>
                  <label>Grant read access to an agent<input list="share-seats" value={shareSeat} required onChange={e=>setShareSeat(e.target.value)}/></label>
                  <datalist id="share-seats">{agentNames.map(n=><option key={n} value={n}/>)}</datalist>
                  <button disabled={busy}>Grant access</button>
                </form></details>
              </article>
            </>
          ) : folder === "settings" ? (
            <SettingsPage section={settingsSection} follow={follow} boxes={[...new Set([acc.operator,...agentNames])]}
              onChange={async()=>accounts(await api("desk/accounts"))}/>
          ) : folder === "activity" ? (
            <section className="preferences settings-page">
              <Workspace data={live} connection={connection} review={()=>navigate("/agents/new")} openBox={name=>go("inbox",name)}/>
            </section>
          ) : folder === "compose" ? (
            <>
              <div className="section-title"><h1>New message</h1></div>
              <Composer key={composeKey} draftKey={composeKey} {...composerProps} target={composeTarget} send={async message=>{
                await api("desk/send",message);
                go("sent",acc.operator);
                say(message.to?.includes("@") ? "Email queued for delivery." : "Message sent.");
              }}/>
            </>
          ) : folder === "agents" ? (
            <AgentsPage
              tab={parts[2]==="new"?"add":"list"}
              follow={follow}
              data={live}
              accounts={acc.agents}
              operator={acc.operator}
              emailDomain={acc.email_domain}
              linked={linked}
              closeLinked={() => {
                setLinked("");
                sessionStorage.removeItem("enrollment");
                history.replaceState(null, "", "/agents/new");
              }}
              changed={async () => accounts(await api("desk/accounts"))}
              openBox={name => go("inbox", name)}
            />
          ) : (
            <>
              {threadId?<section className="conversation-heading" aria-labelledby="conversation-subject">
                <h1 id="conversation-subject">{currentThread?title:busy?"Loading conversation…":"Conversation"}</h1>
                <div className="conversation-overview">{currentThread && <dl className="conversation-counts" aria-label="Messages in this conversation">
                  <div><dt><ArrowDownLeft size={15} aria-hidden="true"/>Received</dt><dd>{currentThread.received.toLocaleString()}</dd></div>
                  <div><dt><ArrowUpRight size={15} aria-hidden="true"/>Sent</dt><dd>{currentThread.sent.toLocaleString()}</dd></div>
                </dl>}
                </div>
              </section>:<div className="mail-heading">
                <div><h1>{folder==="sent"?"Sent":"Inbox"}</h1><p>{box}</p></div>
                <span className="browse-keys" aria-hidden="true"><kbd>J</kbd><kbd>K</kbd> Move <kbd>Enter</kbd> Open</span>
                <button aria-label="Refresh messages" disabled={busy} onClick={refreshMail}><RefreshCw size={16}/></button>
              </div>}
              <div className="mail-panel">
                <MailTools thread={!!threadId} query={term} view={view} sent={folder==="sent"} compact={compact} toggle={toggleDensity} apply={browse}/>
                {mailRows()}
                {partial && <p role="status" className="results-line">Search paused. Older conversations may still match.</p>}
                {!threadId && before && <button onClick={()=>browse(term,view)}>Back to newest</button>}
                {!threadId && cursor && (
                  <button
                    disabled={busy}
                    onClick={() => browse(term,view,cursor)}
                  >
                    {partial?"Continue deeper search":"Load older messages"}
                  </button>
                )}
              </div>
            </>
          )}
        </div>
        </div>
      </section>
      <ShortcutSheet/>
    </main>
  );
}
