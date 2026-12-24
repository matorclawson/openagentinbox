"use client";

import {Fragment, useEffect, useState, type MouseEventHandler} from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {ChevronRight} from "lucide-react";
import {Avatar, MailTime, Receipt, RecipientReceipts, mailTitle, type DeliveryReceipt, type Envelope} from "./mail-ui";
import {splitMail} from "./mail-text";

type Message = Envelope & {body: string; audience?: string[]; receipts?: DeliveryReceipt[]; trust?: string; state?: string};
type AgentList = {agents: string[]; operator: string};

function Delivery({message, agents, operator}: AgentList & {message: Message}) {
  const [seat, setSeat] = useState("");
  const [feedback, setFeedback] = useState("");
  const [saving, setSaving] = useState(false);
  return <details className="thread-delivery">
    <summary>Delivery &amp; share</summary>
    <p>To {(message.audience ?? [message.dst]).join(", ")}</p>
    {message.receipts && <RecipientReceipts receipts={message.receipts}/>}
    {!message.audience && <p>Opened {message.opened ? new Date(message.opened).toLocaleString() : "· Awaiting first open"}
      <br/>First reply {message.replied ? new Date(message.replied).toLocaleString() : "· Awaiting first reply"}</p>}
    {!message.receipts && message.state && message.state !== "fyi" && <p>Request · {message.state}
      {message.due ? " · Due " + new Date(message.due).toLocaleString() : ""}</p>}
    {agents.length > 0 && <form onSubmit={async event => {
      event.preventDefault();
      setSaving(true);
      setFeedback("");
      try {
        const result = await fetch("/api/desk/message/" + encodeURIComponent(message.id) + "/share", {
          method: "POST",
          headers: {"Content-Type": "application/json"},
          body: JSON.stringify({seat}),
        });
        if (!result.ok) throw Error((await result.json().catch(() => ({}))).error ?? "Could not share this message.");
        setFeedback(seat + " can now read this message.");
        setSeat("");
      } catch (error) {
        setFeedback((error as Error).message);
      } finally {
        setSaving(false);
      }
    }}>
      <label>Share with an agent<select required value={seat} onChange={event => setSeat(event.target.value)}>
        <option value="">Select an inbox</option>
        {agents.filter(name => name !== operator).map(name => <option key={name}>{name}</option>)}
      </select></label>
      <button disabled={!seat || saving}>Grant access</button>
    </form>}
    {feedback && <p role="status">{feedback}</p>}
  </details>;
}

function ConversationMessage({row, defaultOpen, anchored, now, agents, operator, follow}: AgentList & {
  row: Envelope;
  defaultOpen: boolean;
  anchored: boolean;
  now: number;
  follow: MouseEventHandler<HTMLAnchorElement>;
}) {
  const [expanded, setExpanded] = useState<boolean>();
  const [message, setMessage] = useState<Message>();
  const [error, setError] = useState("");
  const open = expanded ?? defaultOpen;

  useEffect(() => {
    if (!open) return;
    let active = true;
    setError("");
    void fetch("/api/desk/message/" + encodeURIComponent(row.id), {cache: "no-store"})
      .then(async result => {
        const data = await result.json();
        if (!result.ok) throw Error(data.error ?? "Could not open this message.");
        if (active) setMessage(data);
      }).catch(e => { if (active) setError(e.message); });
    return () => { active = false; };
  }, [open, row.id, row.replied, row.due]);

  const sender = row.src.replace(/^external:/, "");
  const parsed = message && splitMail(message.body);
  const mail = parsed?.headers && parsed.body.trim() ? parsed.body : message?.body;
  const panel = "conversation-message-" + row.id;
  return <article className={"thread-message" + (anchored ? " anchored" : "")}>
    <button type="button" className="thread-message-toggle" aria-expanded={open} aria-controls={panel}
      onClick={() => setExpanded(!open)}>
      <Avatar name={sender}/>
      <span className="thread-message-sender"><b>{sender}</b><span>{mailTitle(row)}</span></span>
      <MailTime value={row.sent_ms ?? row.at} now={now} label="Sent"/>
      <ChevronRight size={16} aria-hidden="true"/>
    </button>
    <div className="thread-message-body" id={panel} hidden={!open}>
      {error ? <p role="alert">{error}</p> : message ? <>
        {message.trust === "external" && <p className="external-mail-label">Internet email</p>}
        <div className="message-markdown"><Markdown skipHtml remarkPlugins={[remarkGfm]}
          components={{
            img: ({alt}) => alt ? <span>{alt}</span> : null,
            a: ({href, children}) => href ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a> : <span>{children}</span>,
          }}>{mail}</Markdown></div>
        {parsed?.headers && mail !== message.body && <details className="envelope-fields">
          <summary>Message headers</summary><pre>{parsed.headers.trimEnd()}</pre>
        </details>}
        <div className="thread-message-links">
          <Receipt row={message.audience ? {...message, dst: message.audience.join(", ")} : message}/>
          <a href={"/messages/" + encodeURIComponent(row.id)} onClick={follow}>Open message page</a>
        </div>
        <Delivery message={message} agents={agents} operator={operator}/>
      </> : open && <p role="status">Opening message…</p>}
    </div>
  </article>;
}

const dateFormat = new Intl.DateTimeFormat(undefined, {dateStyle: "long"});
export function Conversation({rows, anchor, now, agents, operator, follow}: AgentList & {
  rows: Envelope[];
  anchor: string;
  now: number;
  follow: MouseEventHandler<HTMLAnchorElement>;
}) {
  let previous = "";
  const chronological = [...rows].reverse().sort((a, b) =>
    +new Date(a.sent_ms ?? a.at) - +new Date(b.sent_ms ?? b.at));
  return <div className="conversation-messages">{chronological.map((row, index) => {
    const stamp = new Date(row.sent_ms ?? row.at);
    const date = Number.isFinite(+stamp) ? dateFormat.format(stamp) : "Date unavailable";
    const divider = previous !== date;
    previous = date;
    const anchored = !!anchor && row.position === anchor;
    return <Fragment key={row.id}>
      {divider && <h2 className="post-day">{date}</h2>}
      <ConversationMessage row={row} defaultOpen={anchored || index === rows.length - 1} anchored={anchored}
        now={now} agents={agents} operator={operator} follow={follow}/>
    </Fragment>;
  })}</div>;
}
