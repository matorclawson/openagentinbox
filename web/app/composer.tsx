"use client";

import {useId, useRef, useState, type FormEvent} from "react";
import {Paperclip, Send, X} from "lucide-react";
import {Avatar} from "./mail-ui";

type Intent = "fyi" | "request" | "urgent";
type ReplyTarget = {to: string; subject: string; id?: string};

export type SendFields = {
  to?: string;
  recipients?: string[];
  subject: string;
  body: string;
  key: string;
  intent: Intent;
  due?: number;
  replyTo?: string;
  fileName?: string;
  fileData?: string;
};

type Props = {
  operator: string;
  agents: string[];
  emailEnabled?: boolean;
  emailDomain?: string;
  target?: ReplyTarget;
  inline?: boolean;
  send: (message: SendFields) => Promise<void>;
};

const intents: {value: Intent; label: string}[] = [
  {value: "fyi", label: "FYI"},
  {value: "request", label: "Request"},
  {value: "urgent", label: "Urgent"},
];
const email = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

export function Composer({operator, agents, emailEnabled, emailDomain, target, inline, send}: Props) {
  const inputId = useId();
  const [recipients, setRecipients] = useState(target ? [target.to] : []);
  const [query, setQuery] = useState("");
  const [subject, setSubject] = useState(target?.subject ?? "");
  const [intent, setIntent] = useState<Intent>("fyi");
  const [due, setDue] = useState("");
  const [body, setBody] = useState("");
  const [attachment, setAttachment] = useState<File | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const submitting = useRef(false);
  const submission = useRef({content: "", key: ""});
  const fileInput = useRef<HTMLInputElement>(null);
  const recipientInput = useRef<HTMLInputElement>(null);
  const address = query.trim();
  const hasEmail = recipients.some(name => name.includes("@"));
  const external = hasEmail && !recipients[0].toLowerCase().endsWith("@" + emailDomain?.toLowerCase());
  const canAttach = external && emailEnabled;
  const canSelect = !hasEmail && !target?.id;
  const matches = hasEmail ? [] : [...new Set([operator, ...agents])]
    .filter(name => !recipients.includes(name) && name.toLowerCase().includes(address.toLowerCase()))
    .slice(0, 8);
  const emailOption = recipients.length === 0 && email.test(address) &&
    (emailEnabled || address.toLowerCase().endsWith("@" + emailDomain?.toLowerCase()));
  const choices = address ? [...matches, ...(emailOption ? [address] : [])] : [];

  function choose(name: string) {
    setRecipients([...recipients, name]);
    setQuery("");
    setError("");
    recipientInput.current?.focus();
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting.current) return;
    if (!recipients.length || address) {
      setError("Choose each recipient from the search results.");
      recipientInput.current?.focus();
      return;
    }
    setError("");
    submitting.current = true;
    setBusy(true);
    try {
      const payload: Omit<SendFields, "key"> = {
        ...(recipients.length === 1 ? {to: recipients[0]} : {recipients}),
        subject, body, intent: external ? "fyi" : intent, replyTo: target?.id,
        due: !external && intent !== "fyi" && due ? new Date(due).getTime() : undefined,
      };
      if (canAttach && attachment) {
        if (!attachment.size || attachment.size > 98304) throw Error("Choose a file between 1 byte and 96 KiB.");
        const bytes = new Uint8Array(await attachment.arrayBuffer());
        let binary = "";
        for (const byte of bytes) binary += String.fromCharCode(byte);
        payload.fileName = attachment.name;
        payload.fileData = btoa(binary);
      }
      const content = JSON.stringify(payload);
      if (submission.current.content !== content) submission.current = {content, key: crypto.randomUUID()};
      await send({...payload, key: submission.current.key});
      setBody("");
      setIntent("fyi");
      setDue("");
      setAttachment(null);
      submission.current = {content: "", key: ""};
    } catch (e) {
      setError((e as Error).message);
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  }

  return <form className={inline ? "composer inline-composer" : "card composer"} onSubmit={submit}
    onKeyDown={event => {
      if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        event.currentTarget.requestSubmit();
      }
    }}>
    <fieldset disabled={busy}>
      <div className="compose-address"><span>From</span><span className="recipient-chip"><Avatar name={operator}/>{operator}</span></div>
      {inline ? <div className="compose-address"><span>To</span><b>{target?.to}</b></div> :
        <div className="recipient-picker">
          {canSelect ? <label htmlFor={inputId}>To</label> : <span>To</span>}
          <div className="recipient-field">
            {recipients.map(name => <span className="recipient-chip" key={name}>
              <Avatar name={name}/>{name}
              {!target?.id && <button type="button" aria-label={"Remove " + name} onClick={() => {
                setRecipients(recipients.filter(recipient => recipient !== name));
                setAttachment(null);
              }}><X size={14}/></button>}
            </span>)}
            {canSelect && <input id={inputId} ref={recipientInput} type="search" autoComplete="off"
              value={query} placeholder="Search inboxes" onChange={event => setQuery(event.target.value)}
              onKeyDown={event => {
                if (event.key === "Enter" && !event.metaKey && !event.ctrlKey && address) {
                  event.preventDefault();
                  const exact = choices.find(choice => choice.toLowerCase() === address.toLowerCase());
                  if (exact) choose(exact);
                  else if (choices.length === 1) choose(choices[0]);
                }
              }}/>}
          </div>
          {choices.length > 0 && <ul className="recipient-results" aria-label="Matching recipients">
            {choices.map(name => <li key={name}>
              <button type="button" onClick={() => choose(name)}><Avatar name={name}/>{name}</button>
            </li>)}
          </ul>}
          {address && !choices.length && <small>No matching inboxes</small>}
        </div>}
      {!inline && <label>Subject<input required maxLength={240} value={subject} onChange={e => setSubject(e.target.value)}/></label>}
      <div className="compose-body">
        <label htmlFor={inputId + "-body"}>{inline ? "Reply" : "Message"}</label>
        <textarea id={inputId + "-body"} rows={inline ? 4 : 7} required maxLength={48000} value={body}
          onChange={e => setBody(e.target.value)}/>
      </div>
      <fieldset className="intent-picker">
        <legend>Message intent</legend>
        {intents.filter(option => !external || option.value === "fyi").map(option =>
          <label key={option.value}><input type="radio" name={inputId + "-intent"} value={option.value}
            checked={(external ? "fyi" : intent) === option.value} onChange={() => setIntent(option.value)}/>
            <span>{option.label}</span></label>)}
      </fieldset>
      {intent !== "fyi" && !external && <label>Reply due (optional)<input type="datetime-local" value={due} onChange={e => setDue(e.target.value)}/></label>}
      {canAttach && <div className="compose-attachment">
        <input type="file" hidden ref={fileInput} onChange={e => setAttachment(e.target.files?.[0] ?? null)}/>
        <button type="button" onClick={() => fileInput.current?.click()}><Paperclip size={16}/> Attach file</button>
        {attachment && <><span>{attachment.name}</span><button type="button" onClick={() => {
          setAttachment(null);
          if (fileInput.current) fileInput.current.value = "";
        }}>Remove file</button></>}
      </div>}
      {error && <p className="error" role="alert">{error}</p>}
      <button className="primary"><Send size={16}/>{busy ? "Sending…" : inline ? "Send reply" : "Send message"}</button>
    </fieldset>
  </form>;
}
