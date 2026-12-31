import { Fragment, useLayoutEffect, useEffect, useState } from "react";
import {splitMail} from "./mail-text";
import { MessagesSquare, CheckCheck, MailOpen, Mail, Send } from "lucide-react";

export type DeliveryReceipt = {recipient: string; opened: number; replied: number; state: string; due: number};

export function RecipientReceipts({receipts}: {receipts: DeliveryReceipt[]}) {
  return <ul aria-label="Recipient receipts">{receipts.map(receipt => <li key={receipt.recipient}>
    <strong>{receipt.recipient}</strong><br/>
    Opened · {receipt.opened ? new Date(receipt.opened).toLocaleString() : "No recorded open"}<br/>
    First linked reply · {receipt.replied ? new Date(receipt.replied).toLocaleString() : "No recorded reply"}
    {receipt.state !== "fyi" && <><br/>Request · {receipt.state}
      {receipt.due ? " · Due " + new Date(receipt.due).toLocaleString() : ""}</>}
  </li>)}</ul>;
}

export type Envelope = {
  id:string; src:string; dst:string; subject:string; at:string; thread?:string;
  channel?:string; address?:string; delivery?:string; state?:string; intent?:string;
  sent_ms?:number; excerpt?:string; thread_title?:string; position?:string; due?:number; display?:string; count?:number; conversation?:boolean; received?:number; opened?:number; replied?:number;
};
export function useMailClock() {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = () => { if (!document.hidden) setNow(Date.now()); };
    const timer = setInterval(tick, 30000);
    document.addEventListener("visibilitychange", tick);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", tick); };
  }, []);
  return now;
}
const dateFormat = new Intl.DateTimeFormat(undefined,{month:"short",day:"numeric",year:"numeric"});
function day(value:string|number, now:number) {
  const date = new Date(value);
  if (!Number.isFinite(+date)) return "Date unavailable";
  if (date.toDateString() === new Date(now).toDateString()) return "Today";
  return dateFormat.format(date);
}
export function MailTime({value,now,label}:{value:string|number;now:number;label:string}) {
  const date = new Date(value);
  if (!Number.isFinite(+date)) return <span>Time unavailable</span>;
  const minutes = Math.floor((now - +date)/60000);
  const text = day(value,now) !== "Today" ? dateFormat.format(date) : minutes < 0 ? date.toLocaleTimeString([], {hour:"numeric",minute:"2-digit"}) : minutes === 0 ? "Just now" : minutes < 60 ? minutes+" min ago" : Math.floor(minutes/60)+" hr ago";
  const exact = label+" "+date.toLocaleString();
  return <time dateTime={date.toISOString()} title={exact} aria-label={exact}>{text}</time>;
}
export function Avatar({name}:{name:string}) {
  // Symmetric 5×5 sender stamps. Geometry remains recognizable without colour.
  const hash=Array.from(name.toLowerCase()).reduce((h,ch)=>Math.imul(h^ch.charCodeAt(0),16777619)>>>0,2166136261);
  const colors=["#285854","#79422e","#34466c","#584472","#70465a","#3f593b","#3c586e","#74551f"];
  const tiles:string[]=[];
  for(let y=0;y<5;y++){
    for(let x=0;x<5;x++){
      if((hash >>> (3*y+Math.min(x,4-x)))&1) tiles.push(`M${4+x*4} ${4+y*4}h4v4h-4z`);
    }
  }
  return <svg className="sender-stamp" viewBox="0 0 28 28" aria-hidden="true">
    <rect width="28" height="28" rx={6} fill={colors[hash>>>29]}/>
    <path d={tiles.join("") || "M8 12h12v4H8z"} fill="#fff4dc"/>
  </svg>;
}
export function Receipt({row}:{row:Envelope}) {
  if (row.delivery) {
    const labels:Record<string,string>={queued:"Queued",sending:"Sending",sent:row.channel==="email"?"Relay accepted":"Provider accepted",failed:"Failed",uncertain:"Check delivery"};
    return <span className="mail-status route-state" data-state={row.delivery}><Send size={13}/>{labels[row.delivery] ?? "Status unknown"}</span>;
  }
  const external = row.dst.includes("@"), multiple = row.dst.includes(", ");
  const state = external || multiple ? "Sent" : row.replied ? "Replied" : row.opened ? "Opened" : "Delivered";
  const Icon = state==="Replied"?CheckCheck:state==="Opened"?MailOpen:state==="Sent"?Send:Mail;
  return <span className={"mail-status status-"+state.toLowerCase()} title={state+" · latest message"}><Icon size={13}/>{state}</span>;
}
export function mailTitle(row:Envelope,text=row.display??"") {
  const mail=splitMail(text);
  return row.subject.trim()||mail.subject||mail.lead||"(No subject)";
}
export function BodyText({body,external=false}:{body:string;external?:boolean}) {
  const mail=splitMail(body);
  if (external||!mail.headers||!mail.body.trim()) return <pre className="letter-body">{body}</pre>;
  return <><pre className="letter-body">{mail.body}</pre><details className="envelope-fields">
    <summary>Message headers</summary><pre>{mail.headers.trimEnd()}</pre></details></>;
}
function MatchExcerpt({text}:{text:string}) {
  return <span className="match-excerpt">{text.split("\x02").map((part,i)=>{
    if(!i)return part;
    const end=part.indexOf("\x03");
    return end<0?part:<Fragment key={i}><mark>{part.slice(0,end)}</mark>{part.slice(end+1)}</Fragment>;
  })}</span>
}
function deadline(due:number, now:number) {
  const mins=Math.ceil(Math.abs(due-now)/60000);
  if (mins<60) return due<now ? mins+" min overdue" : "Due in "+mins+" min";
  const stamp=new Intl.DateTimeFormat(undefined,{hour:"numeric",minute:"2-digit",timeZoneName:"short",...(day(due,now)==="Today"?{}:{month:"short",day:"numeric"})}).format(due);
  return (due<now?"Overdue":"Due")+" · "+stamp;
}
export function MailList({rows,box,sent,inThread,query,now,follow}:{query:string;rows:Envelope[];box:string;sent:boolean;inThread:boolean;now:number;follow:React.MouseEventHandler<HTMLAnchorElement>}) {
  useLayoutEffect(()=>{
    function move(e:KeyboardEvent){
      if(!["j","k"].includes(e.key) || e.defaultPrevented || e.isComposing || e.metaKey || e.altKey || e.ctrlKey || e.shiftKey || document.querySelector("dialog[open]")) return;
      if(e.target instanceof HTMLElement){
        if(e.target.isContentEditable || e.target.closest("textarea,input,select,[role=menu]"))return;
        // A pointer click can leave focus on the selected navigation button.
        // Preserve the switcher's keyboard ownership and allow j/k on that button.
        if(e.target.closest("aside") && !e.target.closest('nav[aria-label="Main navigation"] button[aria-current="page"]'))return;
      }
      const links=Array.from(document.querySelectorAll<HTMLAnchorElement>(".post-list a.post-row"));
      if(!links.length)return;
      const index=links.findIndex(link=>link===document.activeElement);
      const next=e.key==="j"?Math.min(index+1,links.length-1):index<0?links.length-1:Math.max(index-1,0);
      e.preventDefault();
      links[next].focus({preventScroll:true});
      links[next].scrollIntoView({block:"nearest"});
    }
    window.addEventListener("keydown",move);
    return ()=>window.removeEventListener("keydown",move);
  },[]);
  let previous = "";
  return <div className="post-list">{rows.map(row=>{
    const outgoing = inThread ? row.src===box : sent;
    const who = outgoing ? row.dst : row.src;
    const stamp = (!outgoing && row.received) || row.at;
    const group = row.sent_ms!==undefined ? new Intl.DateTimeFormat(undefined,{timeZone:"UTC",dateStyle:"long"}).format(row.sent_ms)+" UTC" : day(stamp,now), showDay = group!==previous;
    previous=group;
    const grouped = row.conversation;
    const via = row.channel && row.channel!=="internal" ? row.channel : who.startsWith("external:") ? "external" : "";
    const pending = ["pending","accepted","deferred"].includes(row.state ?? "");
    const href = grouped ? "/inboxes/"+encodeURIComponent(box)+"/threads/"+encodeURIComponent(row.thread||row.id) : "/messages/"+encodeURIComponent(row.id);
    const parsed=splitMail(row.display??"");
    const title=mailTitle(row);
    const recipients=outgoing?who.split(", "):[who];
    const snippet=parsed.lead && parsed.lead!==title ? parsed.lead : "";
    const content = <>
        <Avatar name={who}/>
        <div className="post-main"><span className="correspondent">{outgoing?"To ":""}{recipients[0].replace(/^external:/,"")}{recipients.length>1 && <span className="more-recipients" title={who}> +{recipients.length-1} more</span>}</span>
        <strong>{via && <span className="via-channel">{via}</span>}{(parsed.priority==="p0" || row.intent==="urgent") && <span className="urgent-mail">P0</span>}{title}</strong>
        {query && row.thread_title && <small className="thread-origin">In {splitMail(row.thread_title).subject||splitMail(row.thread_title).lead||"Conversation"}</small>}
        {query && row.excerpt && <MatchExcerpt text={row.excerpt}/>}
        {snippet && (!query || !row.excerpt) && <span className="mail-snippet">{snippet}</span>}
        {grouped && <span className="conversation-cue"><MessagesSquare size={13}/>Conversation{(row.count??0)>1?" · "+row.count+" messages":""}</span>}</div>
        <div className="post-meta">{row.sent_ms!==undefined?<time dateTime={new Date(row.sent_ms).toISOString()} title={new Date(row.sent_ms).toISOString()}>{new Date(row.sent_ms).toISOString().slice(11,16)} UTC</time>:<MailTime value={stamp} now={now} label={outgoing?"Sent":"Received"}/>}{row.due && !row.replied && pending ? <span className={"request-due"+(row.due<now?" overdue":"")} title={new Date(row.due).toLocaleString()}>{deadline(row.due,now)}</span> : <Receipt row={row}/>}</div>
      </>;
    const messageLink=<a id={"row-"+row.id} data-message={row.id} className="post-row" href={href} onClick={follow}>{content}</a>;
    return <Fragment key={row.id}>{showDay && <h2 className="post-day">{group}</h2>}
      {messageLink}
      {query && row.position && row.thread && <a className="context-link" href={"/inboxes/"+encodeURIComponent(box)+"/threads/"+encodeURIComponent(row.thread)+"?atSeq="+row.position} onClick={follow}>View surrounding replies →</a>}</Fragment>;
  })}</div>;
}
