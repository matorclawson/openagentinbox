"use client";

import {useEffect, useId, useRef, useState, type FormEvent} from "react";
import {Paperclip, Send, X} from "lucide-react";
import {Avatar} from "./mail-ui";
import {loadDraft, loadFile, saveDraft, saveFile} from "./drafts";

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
  draftKey: string;
};

const intents: {value: Intent; label: string}[] = [
  {value: "fyi", label: "FYI"},
  {value: "request", label: "Request"},
  {value: "urgent", label: "Urgent"},
];
const email = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

export function Composer({operator, agents, emailEnabled, emailDomain, target, inline, send, draftKey}: Props) {
  const inputId = useId();
  const [saved] = useState(() => loadDraft(draftKey));
  // An inline reply keeps the message it was written against while it has a draft.
  const [held, setHeld] = useState(inline ? saved?.target : undefined);
  const aim = held ?? target;
  const [chosen, setRecipients] = useState(target ? [target.to] : saved?.recipients ?? []);
  const recipients = inline && aim ? [aim.to] : chosen;
  const [query, setQuery] = useState("");
  const [typed, setSubject] = useState(saved?.subject || (target?.subject ?? ""));
  const subject = inline && aim ? aim.subject : typed;
  const [intent, setIntent] = useState<Intent>(saved?.intent ?? "fyi");
  const [due, setDue] = useState(saved?.due ?? "");
  const [body, setBody] = useState(saved?.body ?? "");
  const [attachment, setAttachment] = useState<File | null>(() => loadFile(draftKey));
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
  const canSelect = !hasEmail && !aim?.id;
  const matches = hasEmail ? [] : [...new Set([operator, ...agents])]
    .filter(name => !recipients.includes(name) && name.toLowerCase().includes(address.toLowerCase()))
    .slice(0, 8);
  const emailOption = recipients.length === 0 && email.test(address) &&
    (emailEnabled || address.toLowerCase().endsWith("@" + emailDomain?.toLowerCase()));
  const choices = address ? [...matches, ...(emailOption ? [address] : [])] : [];

  // The prefilled addressee and subject of a reply are not a draft on their own.
  const dirty = !!(body || due || attachment || intent !== "fyi" || subject !== (aim?.subject ?? "") ||
    (!target && recipients.length));
  useEffect(() => {
    saveDraft(draftKey, dirty ? {recipients, subject, body, intent, due, target: inline ? aim : undefined} : null);
    // With nothing left to keep, the reply follows the newest message again.
    if (!dirty) setHeld(undefined);
    saveFile(draftKey, attachment);
  }, [draftKey, dirty, chosen, subject, body, intent, due, inline, aim, attachment]);
  useEffect(() => {
    if (!attachment) return;
    const warn = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [attachment]);

  function discard() {
    setRecipients(target ? [target.to] : []);
    setQuery("");
    setSubject(target?.subject ?? "");
    setIntent("fyi");
    setDue("");
    setBody("");
    setAttachment(null);
    setError("");
  }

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
        subject, body, intent: external ? "fyi" : intent, replyTo: aim?.id,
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
      // The form may unmount as soon as the send returns, so clear the store here.
      saveDraft(draftKey, null);
      saveFile(draftKey, null);
      setSubject(target?.subject ?? "");
      if (!target) setRecipients([]);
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
      {inline ? <div className="compose-address"><span>To</span><b>{aim?.to}</b></div> :
        <div className="recipient-picker">
          {canSelect ? <label htmlFor={inputId}>To</label> : <span>To</span>}
          <div className="recipient-field">
            {recipients.map(name => <span className="recipient-chip" key={name}>
              <Avatar name={name}/>{name}
              {!aim?.id && <button type="button" aria-label={"Remove " + name} onClick={() => {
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
      <div className="compose-actions">
        <button className="primary"><Send size={16}/>{busy ? "Sending…" : inline ? "Send reply" : "Send message"}</button>
        {dirty && <button type="button" onClick={discard}>Discard draft</button>}
      </div>
    </fieldset>
  </form>;
}
