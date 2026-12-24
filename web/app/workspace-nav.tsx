import {useEffect, useRef, useState, type FormEvent, type MouseEvent} from "react";
import {createPortal} from "react-dom";
import {Building2, ChevronDown, Search, X} from "lucide-react";

export type InboxEntry = [name: string, state: "active" | "inactive" | "archived", unread: number, lastMail: number];
type Follow = (event: MouseEvent<HTMLAnchorElement>) => void;

function workspaceOrigin(value: string) {
  try {
    const url = new URL(value);
    if (url.protocol === "https:" && !url.username && !url.password &&
        url.pathname === "/" && !url.search && !url.hash) return url.origin;
  } catch {}
  return "";
}

const workspaceKey = "openagentinbox-workspaces";
function savedWorkspaces() {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(workspaceKey) ?? "[]");
    if (Array.isArray(list)) return [...new Set(list.flatMap(value =>
      typeof value === "string" ? [workspaceOrigin(value)].filter(Boolean) : []))];
  } catch {}
  return [];
}

export function WorkspaceSwitcher() {
  const [origins, setOrigins] = useState<string[]>([]);
  const [value, setValue] = useState("");
  const [error, setError] = useState("");
  useEffect(() => setOrigins(savedWorkspaces()), []);
  const current = window.location.origin;
  function save(next: string[]) {
    try {
      localStorage.setItem(workspaceKey, JSON.stringify(next));
      setOrigins(next);
      setError("");
      return true;
    } catch {
      setError("This browser could not save your workspaces.");
      return false;
    }
  }
  function add(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const url = workspaceOrigin(value.trim());
    if (!url) {
      setError("Enter an HTTPS workspace URL without a path.");
      return;
    }
    if (url === current || origins.includes(url)) {
      setError("This workspace is already listed.");
      return;
    }
    if (save([...origins, url])) setValue("");
  }
  return <details className="workspace workspace-switcher">
    <summary aria-label={"Switch workspace, current workspace " + window.location.host}>
      <Building2 size={18}/><span><small>Workspace</small><strong>{window.location.host}</strong></span><ChevronDown size={15}/>
    </summary>
    <div className="workspace-options">
      <a href="/" aria-current="true">{window.location.host}</a>
      {origins.filter(origin => origin !== current).map(origin => <div className="workspace-option" key={origin}>
        <a href={origin + "/"}>{new URL(origin).host}</a>
        <button type="button" aria-label={"Remove " + new URL(origin).host} onClick={() => save(origins.filter(item => item !== origin))}><X size={14}/></button>
      </div>)}
      <form onSubmit={add}>
        <label>Workspace URL<input type="url" required value={value} placeholder="https://inbox.example.org" onChange={event => {setValue(event.target.value); setError("");}}/></label>
        <button>Add workspace</button>
      </form>
      {error && <p role="alert">{error}</p>}
    </div>
  </details>;
}

export function InboxSwitcher({entries, operator, current, sent, follow}: {
  entries: InboxEntry[]; operator: string; current: string; sent: boolean; follow: Follow;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [query, setQuery] = useState("");
  function open() {
    if (dialog.current?.open) return;
    setQuery("");
    dialog.current?.showModal();
    input.current?.focus();
  }
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        open();
      }
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, []);
  const active = entries.filter(([name, state]) => name === operator || state === "active");
  const pinned = active.find(([name]) => name === operator);
  const recent = active.filter(([name]) => name !== operator)
    .sort((a, b) => b[3] - a[3] || b[2] - a[2] || a[0].localeCompare(b[0])).slice(0, pinned ? 8 : 9);
  const inactive = entries.filter(([name, state]) => name !== operator && state !== "active");
  const matches = entries.filter(([name]) => name.toLowerCase().includes(query.trim().toLowerCase()));

  function link([name, state, unread]: InboxEntry, inDialog = false) {
    return <a key={name} href={"/inboxes/" + encodeURIComponent(name) + (sent ? "/sent" : "")}
      onClick={event => {
        follow(event);
        if (inDialog && event.defaultPrevented) dialog.current?.close();
      }} aria-current={current === name ? "page" : undefined}>
      <span>{name}</span>
      {state !== "active" && name !== operator && <small>{state}</small>}
      {unread > 0 && <small className="inbox-unread" aria-label={unread + " unread"}>{unread.toLocaleString()}</small>}
    </a>;
  }

  return <section className="inbox-switcher" aria-label="Inbox directory">
    <button className="inbox-search" type="button" ref={trigger} onClick={open}><Search size={16}/> Find an inbox <kbd>{/Mac|iPhone|iPad/.test(navigator.platform) ? "⌘K" : "Ctrl+K"}</kbd></button>
    {pinned && <><h2>Pinned</h2><div className="inbox-links">{link(pinned)}</div></>}
    {recent.length > 0 && <><h2>Recently active</h2><div className="inbox-links">{recent.map(entry => link(entry))}</div></>}
    {inactive.length > 0 && <details className="inactive-inboxes">
      <summary>Inactive / archived <small>{inactive.length}</small></summary>
      <div className="inbox-links">{inactive.map(entry => link(entry))}</div>
    </details>}
    {createPortal(<dialog className="inbox-dialog" ref={dialog} aria-labelledby="inbox-dialog-title"
      onClose={() => {if (trigger.current?.getClientRects().length) trigger.current.focus();}}>
      <div className="inbox-dialog-heading"><h2 id="inbox-dialog-title">Switch inbox</h2>
        <button type="button" aria-label="Close inbox switcher" onClick={() => dialog.current?.close()}><X size={18}/></button></div>
      <label>Find an inbox<input type="search" ref={input} value={query} onChange={event => setQuery(event.target.value)}
        onKeyDown={event => {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            dialog.current?.querySelector("a")?.focus();
          }
          if (event.key === "Enter") {
            event.preventDefault();
            dialog.current?.querySelector("a")?.click();
          }
        }} placeholder="Search by name"/></label>
      <div className="inbox-links inbox-results">
        {matches.map(entry => link(entry, true))}
        {matches.length === 0 && <p role="status">No matching inboxes.</p>}
      </div>
    </dialog>, document.body)}
  </section>;
}
