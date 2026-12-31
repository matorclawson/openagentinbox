"use client";

import {useEffect, useId, useRef, useState, type FormEvent} from "react";
import {Paperclip, Send, X, ArrowUpRight, Check, Clock3} from "lucide-react";
import {Avatar} from "./mail-ui";
import {openDraft, loadFile, saveFile} from "./drafts";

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
  endpoint?: string;
  fileName?: string;
  fileData?: string;
};

type Props = {
  operator: string;
  agents: string[];
  emailEnabled?: boolean;
  senderEmail?: string;
  senderEndpoint?: string;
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

export function Composer({operator, agents, emailEnabled, senderEmail, senderEndpoint, target, inline, send, draftKey}: Props) {
  const inputId = useId();
  const [slot] = useState(() => openDraft(draftKey));
  const saved=slot.initial;
  const [conflict,setConflict]=useState(false);
  useEffect(()=>slot.listen(()=>{review.current?.close();setConflict(true);setStored(false)}),[slot]);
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
  const review = useRef<HTMLDialogElement>(null);
  const [highlight, setHighlight] = useState("");
  const [stored, setStored] = useState(false);
  const address = query.trim();
  const hasEmail = recipients.some(name => name.includes("@"));
  const external = hasEmail;
  const canAttach = external && emailEnabled;
  const limit = 48000;
  const remaining = limit - body.length;

  const canSelect = !hasEmail && !aim?.id;
  const matches = hasEmail ? [] : [...new Set([operator, ...agents])]
    .filter(name => !recipients.includes(name) && name.toLowerCase().includes(address.toLowerCase()))
    .slice(0, 8);
  const emailOption = recipients.length === 0 && email.test(address) &&
    emailEnabled;
  const choices = address ? [...matches, ...(emailOption ? [address] : [])] : [];

  // The prefilled addressee and subject of a reply are not a draft on their own.
  const dirty = !!(body || due || attachment || intent !== "fyi" || subject !== (aim?.subject ?? "") ||
    (!target && recipients.length));
  useEffect(() => {
    if(conflict)return;
    setStored(false);
    slot.schedule(dirty ? draft() : null,report);
    // With nothing left to keep, the reply follows the newest message again.
    if (!dirty) setHeld(undefined);
    saveFile(draftKey, attachment);
  }, [conflict, draftKey, dirty, chosen, subject, body, intent, due, inline, aim, attachment]);
  useEffect(() => {
    if (!attachment) return;
    const warn = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [attachment]);

  function draft(){return {recipients,subject,body,intent,due,target:inline ? aim : undefined}}
  function report(outcome:string){
    setStored(outcome==="saved");
    setConflict(outcome==="conflict");
  }
  function discard() {
    setRecipients(target ? [target.to] : []);
    setQuery("");
    setHighlight("");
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
    setHighlight("");
    setError("");
    recipientInput.current?.focus();
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting.current) return;
    if (conflict || !slot.current()){review.current?.close();setConflict(true);return}
    if (!recipients.length || address) {
      setError("Choose each recipient from the search results.");
      recipientInput.current?.focus();
      return;
    }
    if (!body.trim() || !subject.trim()) {
      setError("Include a subject and a message.");
      return;
    }
    if (!external && intent !== "fyi" && due && !(new Date(due).getTime() > Date.now())) {
      setError("Choose a future deadline or clear it to use the default.");
      return;
    }
    if (external && (!emailEnabled || !senderEndpoint || !senderEmail)) {
      setError("Email sending is unavailable. Check the operator address in settings.");
      return;
    }
    if (external && (!review.current?.open || (event.nativeEvent as SubmitEvent).submitter !== review.current.querySelector("[data-confirm]"))) {
      review.current?.showModal();
      return;
    }
    review.current?.close();
    setError("");
    submitting.current = true;
    setBusy(true);
    try {
      const payload: Omit<SendFields, "key"> = {
        ...(recipients.length === 1 ? {to: recipients[0]} : {recipients}),
        // Pin the reviewed route. Replies inherit the original endpoint on the server.
        endpoint: external && !aim?.id ? senderEndpoint : undefined,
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
      if(!await slot.send(draft(),()=>send({...payload,key:submission.current.key}))){
        setConflict(true);
        return;
      }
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
      if (event.key === "Enter" && !event.nativeEvent.isComposing && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        if (!review.current?.open) event.currentTarget.requestSubmit();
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
              value={query} placeholder={emailEnabled ? "Find an inbox or enter an email" : "Search inboxes"}
              aria-describedby={choices.length ? inputId+"-guide" : undefined}
              onChange={event => {setQuery(event.target.value);setHighlight("")}}
              onKeyDown={event => {
                if(event.nativeEvent.isComposing) return;
                if(choices.length && (event.key==="ArrowDown" || event.key==="ArrowUp")){
                  event.preventDefault();
                  const i=choices.indexOf(highlight);
                  setHighlight(choices[event.key==="ArrowDown" ? (i+1)%choices.length : i<=0 ? choices.length-1 : i-1]);
                  return;
                }
                if(event.key==="Escape"){setQuery("");setHighlight("");return}
                if (event.key === "Enter" && !event.metaKey && !event.ctrlKey && address) {
                  event.preventDefault();
                  const exact = choices.find(choice => choice.toLowerCase() === address.toLowerCase());
                  if (choices.includes(highlight)) choose(highlight);
                  else if (exact) choose(exact);
                  else if (choices.length === 1) choose(choices[0]);
                }
              }}/>}
          </div>
          {choices.length > 0 && <ul className="recipient-results" aria-label="Matching recipients">
            {choices.map(name => <li key={name}>
              <button type="button" data-highlight={highlight===name} onClick={() => choose(name)}><Avatar name={name}/>{name}</button>
            </li>)}
          </ul>}
          {choices.length>0 && <small id={inputId+"-guide"} role="status">{highlight || "↑ ↓ to choose"} · Enter to add</small>}
          {address && !choices.length && <small role="status">{email.test(address) && !emailEnabled ? "No operator email address is enabled for sending." : "No matching inboxes"}</small>}
        </div>}
      {!inline && <label>Subject<input required maxLength={240} value={subject} onChange={e => setSubject(e.target.value)}/></label>}
      <div className="compose-body">
        <div className="writing-status">
          <label htmlFor={inputId + "-body"}>{inline ? "Reply" : "Message"}</label>
          {dirty && <small role="status">{stored && <Check size={14}/>}{stored ? "Draft saved on this device · 7 days" : "Unsaved draft"}{attachment && " · File clears on reload"}</small>}
        </div>
        <textarea id={inputId + "-body"} rows={inline ? 4 : 7} required maxLength={limit} value={body}
          onChange={e => setBody(e.target.value)}/>
        {remaining<1000 && <small role="status">{remaining.toLocaleString()} characters remaining</small>}
      </div>
      <fieldset className="intent-picker">
        <legend>Message intent</legend>
        {intents.filter(option => !external || option.value === "fyi").map(option =>
          <label key={option.value}><input type="radio" name={inputId + "-intent"} value={option.value}
            checked={(external ? "fyi" : intent) === option.value} onChange={() => setIntent(option.value)}/>
            <span>{option.label}</span></label>)}
      </fieldset>
      {intent !== "fyi" && !external && <label>Reply due (optional)<input type="datetime-local" value={due} onChange={e => setDue(e.target.value)}/></label>}
      {intent !== "fyi" && !external && <small className="deadline-summary"><Clock3 size={15}/>{due ? "Due "+new Date(due).toLocaleString()+" local time" : "Default deadline · "+(intent==="urgent" ? "2 minutes" : "15 minutes")+" after sending"}</small>}
      {external && <p className="route-warning"><ArrowUpRight size={17}/>External email · {senderEmail ?? operator}</p>}
      {canAttach && <div className="compose-attachment">
        <input type="file" hidden ref={fileInput} onChange={e => setAttachment(e.target.files?.[0] ?? null)}/>
        <button type="button" onClick={() => fileInput.current?.click()}><Paperclip size={16}/> Attach file</button>
        {attachment && <><span>{attachment.name}</span><button type="button" onClick={() => {
          setAttachment(null);
          if (fileInput.current) fileInput.current.value = "";
        }}>Remove file</button></>}
      </div>}
      {conflict && <div role="alert" className="draft-conflict">
        <p>This draft changed in another tab or expired. Your text is still here.</p>
        <button type="button" onClick={()=>location.reload()}>Load saved version</button>
        <button type="button" onClick={()=>void slot.replace(dirty?draft():null).then(report)}>Keep my version</button>
      </div>}
      {error && <p className="error" role="alert">{error}</p>}
      <div className="compose-actions">
        <button disabled={conflict} className="primary"><Send size={16}/>{busy ? "Sending…" : external ? "Review email" : inline ? "Send reply" : "Send message"}</button>
        {dirty && <button type="button" onClick={discard}>Discard draft</button>}
      </div>
    </fieldset>
    {external && <dialog ref={review} className="inbox-dialog outbound-review" aria-labelledby={inputId+"-review"}>
      <h2 id={inputId+"-review"}>Send outside this workspace?</h2>
      <dl><dt>From</dt><dd>{senderEmail ?? operator}</dd><dt>To</dt><dd>{recipients[0]}</dd>
        <dt>Subject</dt><dd>{subject}</dd>
        {attachment && <><dt>File</dt><dd>{attachment.name} · {attachment.size.toLocaleString()} bytes</dd></>}
      </dl>
      <div className="review-body">{body}</div>
      <div className="compose-actions">
        <button type="button" autoFocus onClick={()=>review.current?.close()}>Keep editing</button>
        <button type="submit" data-confirm className="primary" disabled={busy}><Send size={16}/>Queue email</button>
      </div>
    </dialog>}
  </form>;
}
