"use client";
// Two pages under Agents: the list you work from, where each row manages its own agent; and adding
// an agent, with the requests waiting to join and the paired CLIs. Anything that cuts access asks first.
import { Fragment, useEffect, useState, type MouseEvent } from "react";
import { Plus } from "lucide-react";
import { Confirm } from "./confirm";
import { CopyValue } from "./copy-value";
import { EnrollmentQueue, post, type Live } from "./live";
import { OnboardingStatus, problemLabels } from "./onboarding-status";
import { listenerStatus } from "./listener-status";
import { parseNames } from "./names";

type Client = Live["clients"][number];
// The choice in "Set up on" that creates the inbox here and shows its token, without any CLI.
const HERE = "token";
const REMEMBERED = "inbox-add-target";
const clientName = ([id, label]: Client) => label + " · " + id.slice(-6);
const workerCommand = () => "openagentinbox-client onboard " + window.location.origin + " --install-worker";
const count = (n: number, word: string) => n + " " + word + (n === 1 ? "" : "s");

function useAction() {
  const [busy, setBusy] = useState(false), [message, setMessage] = useState(""), [error, setError] = useState("");
  async function act(fn: () => Promise<void>) {
    setBusy(true); setMessage(""); setError("");
    try { await fn() } catch (e) { setError((e as Error).message) } finally { setBusy(false) }
  }
  const status = <>{message && <p role="status">{message}</p>}{error && <p role="alert" className="error">{error}</p>}</>;
  return { busy, act, setMessage, status };
}

type Added = { name: string; target: string; client: string; token?: string };

/** What was added since the page was opened, one line per mailbox, kept current by the live snapshot, and what the seat runs next. */
function NextSteps({ added, data, known }: { added: Added[]; data: Live | null; known: string[] }) {
  const progress = ({ name, target, client }: Added) => {
    if (target === HERE) return "Mailbox created";
    const receipt = data?.onboarding?.find(r => r[0] === name && r[6] === target);
    if (receipt?.[3]) return "Ready: CLI verified";
    if (receipt?.[7] && receipt?.[8]) return "Ready: ticket verified";
    if (receipt?.[7]) return "Access enabled";
    if (receipt?.[5]) return "Needs attention: " + (problemLabels[receipt[5]] ?? receipt[5]);
    return known.includes(name) ? "Mailbox created, waiting for the check" : "Waiting for " + client + " to create the mailbox";
  };
  const clients = [...new Set(added.filter(a => a.target !== HERE).map(a => a.client))];
  const tokens = added.some(a => a.token);
  return <section className="card detail" aria-labelledby="next-steps">
    <h2 id="next-steps">What happens next</h2>
    {clients.length > 0 && <><p><strong>1.</strong> {clients.join(", ")} creates each mailbox, usually within a minute. If nothing changes, start its onboarding worker, once, on that machine:</p>
      <CopyValue value={workerCommand()} label="Worker command" />
      <p><strong>2.</strong> Each agent then reads its mail with the command under its name.</p></>}
    {tokens && <p role="note">Copy each token now. It is shown once and disappears when you leave this page; to get another, use Replace token under Manage in the agent list. Save it on the agent’s machine as <code>~/.config/openagentinbox/seats/NAME.json</code>, readable only by that account, containing <code>{'{"name":"NAME","origin":"' + window.location.origin + '","token":"TOKEN"}'}</code>. Then run the command under its name.</p>}
    <ul className="added" aria-label="Added agents">{added.map(a => <li key={a.name}>
      <div className="added-head"><strong>{a.name}</strong><span>{progress(a)}</span></div>
      {a.token && <div className="issued-credential" role="group" aria-label={"New token for " + a.name}>
        <CopyValue value={a.token} label={"Token for " + a.name} /></div>}
      <CopyValue value={"openagentinbox-client --seat " + a.name + " inbox"} label={"Command for " + a.name} />
    </li>)}</ul>
  </section>;
}

function AddAgents({ data, known, operator, changed }: { data: Live | null; known: string[]; operator: string; changed: () => Promise<void> }) {
  const [text, setText] = useState(""), [choice, setChoice] = useState<string | null>(null);
  // Only ever added to: a token is shown once, so a later attempt must not take an earlier one off the page.
  const [added, setAdded] = useState<Added[]>([]);
  // A name sent again, say to a CLI after a token was issued for it, updates its line and keeps that token.
  const keep = (more: Added[]) => setAdded(list => [...list.filter(a => !more.some(m => m.name === a.name)), ...more.map(m => ({ ...list.find(a => a.name === m.name), ...m }))]);
  const { busy, act, setMessage, status } = useAction();
  const [remembered] = useState(() => { try { return localStorage.getItem(REMEMBERED) } catch { return null } });
  const paired = data?.clients.filter(v => v[3] > 0) ?? [];
  const offered = (v: string | null): v is string => v === HERE || paired.some(p => p[0] === v);
  // With several CLIs and no earlier choice, nothing is picked: a name reserved for the wrong machine stays taken for a day.
  const target = offered(choice) ? choice : offered(remembered) ? remembered : paired.length === 1 ? paired[0][0] : paired.length ? "" : HERE;
  const { names, invalid } = parseNames(text);
  const taken = target === HERE ? names.filter(n => n === operator || known.includes(n)) : names.filter(n => n === operator);
  const ready = Boolean(data) && Boolean(target) && names.length > 0 && names.length <= 512 && !invalid.length && !taken.length;

  async function add() {
    if (target === HERE) {
      const done: string[] = [];
      try {
        for (const name of names) {
          const made = await post("agents", { name });
          done.push(name);
          keep([{ name, target, client: "", token: made.credential }]);
        }
        setText("");
      } catch (e) {
        // Keep what was not created in the box, so it can be sent again.
        setText(names.slice(done.length).join("\n"));
        // A create can commit and lose its answer, the first one too, so always reload the list.
        const fresh = await changed().then(() => true, () => false);
        throw Error(names[done.length] + ": " + (e as Error).message + (done.length ? ". Created before it: " + done.join(", ") : "") + ". The rest are still in the box; " +
          (fresh ? "check the agent list" : "the agent list could not be refreshed, so reload the page") + " before adding " + names[done.length] + " again.");
      }
      await changed();
      setMessage("Created " + done.join(", ") + ".");
    } else {
      try {
        await post("onboarding", { id: target, names });
      } catch (e) {
        const fresh = await changed().then(() => true, () => false);
        throw fresh ? e : Error((e as Error).message + ". The agent list could not be refreshed; reload the page before trying again.");
      }
      const client = paired.find(p => p[0] === target)![1];
      keep(names.map(name => ({ name, target, client })));
      setMessage("Added " + names.join(", ") + " to " + client + ".");
      setText("");
    }
    try { localStorage.setItem(REMEMBERED, target) } catch {}
  }

  return <>
    <section className="card detail add-agents" aria-labelledby="add-agents">
      <h2 id="add-agents">Add an agent</h2>
      <form onSubmit={e => { e.preventDefault(); if (ready) void act(add) }}>
        <label>Agent names
          <textarea aria-label="Agent names" rows={3} value={text} onChange={e => setText(e.target.value)} placeholder={"research-assistant, reviewer"}
            aria-describedby="name-format" autoCapitalize="none" autoCorrect="off" spellCheck={false} />
        </label>
        <p id="name-format" className="hint">One or many, separated by commas, spaces or new lines. Each name: lowercase letters, digits, <code>.</code> <code>_</code> <code>-</code>, starting with a letter or digit, up to 64 characters.</p>
        {invalid.length > 0 && <p role="alert" className="error">Not a valid name: {invalid.join(", ")}</p>}
        {taken.length > 0 && <p role="alert" className="error">Already taken: {taken.join(", ")}</p>}
        {names.length > 512 && <p role="alert" className="error">Add at most 512 names at a time.</p>}
        {names.length > 0 && <p className="hint" aria-live="polite">{count(names.length, "name")}: {names.slice(0, 20).join(", ")}{names.length > 20 ? " …" : ""}</p>}
        <label>Where {names.length > 1 ? "they run" : "it runs"}
          <select aria-label={names.length > 1 ? "Where they run" : "Where it runs"} value={target} onChange={e => setChoice(e.target.value)}>
            {!target && <option value="" disabled>Choose a machine</option>}
            {paired.map(c => <option key={c[0]} value={c[0]}>On {clientName(c)}</option>)}
            <option value={HERE}>Somewhere without a paired CLI: give me a token</option>
          </select>
        </label>
        <button className="primary" disabled={busy || !ready}><Plus size={16} />{names.length > 1 ? "Add " + names.length + " agents" : "Add agent"}</button>
      </form>
      {status}
    </section>
    {added.length > 0 && <NextSteps added={added} data={data} known={known} />}
  </>;
}

function PairCLI({ data }: { data: Live }) {
  const [pair, setPair] = useState<{ id: string; code: string; expires: number } | null>(null);
  const { busy, act, setMessage, status } = useAction();
  const none = !data.clients.some(v => v[3] > 0);
  // Open for a workspace that has no CLI yet; otherwise folded away, since it is done once per machine.
  const [open, setOpen] = useState(none);
  useEffect(() => {
    if (!pair) return;
    if (data.clients.some(v => v[0] === pair.id && v[3])) { setPair(null); setMessage("CLI paired."); return }
    const timer = setTimeout(() => { setPair(null); setMessage("Pairing token expired.") }, Math.max(0, pair.expires - Date.now()));
    return () => clearTimeout(timer);
  }, [pair, data.clients]);
  return <details className="card detail" open={open} onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>Pair a CLI on a new machine <span className="hint">not needed to add an agent to a machine already paired</span></summary>
    <p>Pairing connects the command-line client on a machine, so agents you add can be set up there. It adds no agent by itself. <a className="underline" href="/host-guide.md">Install the CLI</a></p>
    <button disabled={busy || Boolean(pair)} onClick={() => void act(async () => setPair(await post("pair", { names: [] })))}>Generate pairing token</button>
    {pair && <div className="pair-code"><strong>Paste this token at the CLI prompt</strong>
      <CopyValue value={"openagentinbox-client login " + window.location.origin} label="Login command" />
      <label>Pairing token<input readOnly value={pair.code} onFocus={e => e.target.select()} /></label>
      <button onClick={() => void act(async () => { await navigator.clipboard.writeText(pair.code); setMessage("Token copied.") })}>Copy token</button>
      <small>Single use · expires at {new Date(pair.expires).toLocaleTimeString()}</small></div>}
    {data.clients.filter(v => !v[3]).map(([id, , expires]) => <div className="agentrow" key={id}><strong>Awaiting CLI login</strong><small>Expires {new Date(expires).toLocaleTimeString()}</small>
      <button disabled={busy} onClick={() => void act(async () => { await post("pair/revoke", { id }); if (pair?.id === id) setPair(null); setMessage("Pairing canceled.") })}>Cancel pairing</button></div>)}
    {status}
  </details>;
}

function ago(ms: number) {
  const min = Math.floor(ms / 60000);
  return min < 1 ? "just now" : min < 60 ? min + " min ago" : min < 1440 ? Math.floor(min / 60) + " h ago" : Math.floor(min / 1440) + " d ago";
}
const states = { listening: "Listening", idle: "Idle", offline: "Not listening", revoked: "Access revoked" } as const;

/** The list worked from every day: who is there, whether they are listening, their inbox, and behind Manage their access. */
function AgentList({ data, known, openBox }: { data: Live | null; known: string[]; openBox: (name: string) => void }) {
  const [query, search] = useState(""), [wanted, want] = useState("active"), [managed, manage] = useState("");
  // Held above the table: a token is shown once, so a filter that drops its row must not take it along.
  const [fresh, setFresh] = useState<{ name: string; token: string } | null>(null);
  const { busy, act, setMessage, status } = useAction();
  const rows = known.map(name => {
    const agent = data?.agents.find(a => a[0] === name);
    const check = data?.listeners?.find(l => l[0] === (agent?.[2] ?? name));
    const seen = check?.[1] ?? 0;
    const recent = Boolean(seen) && !["Offline", "No listener check recorded"].includes(listenerStatus(seen, check![2], data!.now));
    const times = data?.agent_mail_times?.find(t => t[0] === (agent?.[2] ?? name));
    const sent = times?.[1] ?? 0, received = times?.[2] ?? 0;
    const activity = Math.max(sent, received);
    const state: keyof typeof states = agent?.[1] === 0 ? "revoked" : data?.watching[agent?.[2] ?? name] || recent ? "listening" : activity && data && data.now - activity <= 86400000 ? "idle" : "offline";
    return { name, state, seen, sent, received, activity };
  });
  const rank = { listening: 0, idle: 1, offline: 2, revoked: 3 };
  const found = rows.filter(r => (wanted === "all" || (wanted === "active" ? r.state !== "revoked" : r.state === wanted)) && r.name.includes(query.trim().toLowerCase()))
    .sort((a, b) => rank[a.state] - rank[b.state] || b.activity - a.activity || a.name.localeCompare(b.name));
  return <section aria-label="Agent list">
    <h2 className="visually-hidden">Agent list</h2>
    <p className="agent-counts" aria-label="Agent status counts">{Object.entries(states).map(([key, label]) => <span key={key}><strong>{rows.filter(r => r.state === key).length}</strong> {label}</span>)}</p>
    <p className="hint">Idle means mail was sent or received in the last 24 hours, but no listener is currently recorded.</p>
    <div className="list-controls">
      <label>Find an agent<input type="search" value={query} onChange={e => search(e.target.value)} /></label>
      <label>Status<select aria-label="Status" value={wanted} onChange={e => want(e.target.value)}>
        <option value="active">Active access ({rows.filter(r => r.state !== "revoked").length})</option>
        <option value="all">All ({rows.length})</option>
        {Object.entries(states).map(([key, text]) => <option key={key} value={key}>{text} ({rows.filter(r => r.state === key).length})</option>)}
      </select></label>
    </div>
    {fresh && <div className="issued-credential" role="group" aria-label={"New token for " + fresh.name}>
      <p>Copy this token to the harness of {fresh.name} now. It is shown once.</p><CopyValue value={fresh.token} label={"Token for " + fresh.name} /></div>}
    {status}
    {!known.length ? <p>No agents yet.</p> : !found.length ? <p>No matching agents.</p> :
      <table className="agent-table"><thead><tr><th scope="col">Agent</th><th scope="col">Status</th><th scope="col">Last check-in</th><th scope="col">Last sent</th><th scope="col">Last received</th><th scope="col"><span className="visually-hidden">Actions</span></th></tr></thead>
        <tbody>{found.map(r => <Fragment key={r.name}><tr>
          <th scope="row">{r.name}</th>
          <td className={"state-" + r.state}>{states[r.state]}{r.state === "offline" && <small className="agent-reason">{r.seen ? "Listener check expired" : "No listener check recorded"}</small>}{r.state === "revoked" && <small className="agent-reason">Credential revoked</small>}</td>
          <td>{r.seen && data ? <time dateTime={new Date(r.seen).toISOString()} title={new Date(r.seen).toLocaleString()}>{ago(data.now - r.seen)}</time> : "—"}</td>
          <td>{r.sent && data ? <time dateTime={new Date(r.sent).toISOString()} title={new Date(r.sent).toLocaleString()}>{ago(data.now - r.sent)}</time> : "—"}</td>
          <td>{r.received && data ? <time dateTime={new Date(r.received).toISOString()} title={new Date(r.received).toLocaleString()}>{ago(data.now - r.received)}</time> : "—"}</td>
          <td><button aria-label={"Open inbox of " + r.name} onClick={() => openBox(r.name)}>Open inbox</button>
            <button aria-label={"Manage " + r.name} aria-expanded={managed === r.name} onClick={() => manage(managed === r.name ? "" : r.name)}>Manage</button></td>
        </tr>
        {managed === r.name && <tr className="agent-actions"><td colSpan={6}>
          <div className="revoke-row" role="group" aria-label={"Access of " + r.name}>
            <strong data-home tabIndex={-1}>{r.name}</strong>
            <Confirm label="Replace token…" disabled={busy} yes="Yes, replace token"
              question={<>Issue a new token for <strong>{r.name}</strong>? Any token it has now stops working at once.{fresh && fresh.name !== r.name && <> The new token shown for {fresh.name} leaves this page, so copy it first.</>}</>}
              run={() => void act(async () => { const made = await post("rotate", { name: r.name }); setFresh({ name: r.name, token: made.credential }) })} />
            {r.state !== "revoked" && <button disabled={busy} onClick={() => void act(async () => {
              const counts = data?.counters?.some(([name]) => name === r.name);
              await post("mail-counts-access", { name: r.name, allow: !counts });
              setMessage(counts ? r.name + " may no longer read mail counts" : r.name + " may now read mail counts");
            })}>{data?.counters?.some(([name]) => name === r.name) ? "Stop mail counts" : "Allow mail counts"}</button>}
            {r.state !== "revoked" && <Confirm label="Revoke agent…" removesRow={wanted !== "all"} disabled={busy} yes={"Yes, revoke " + r.name}
              question={<><strong>{r.name}</strong> loses access now. Its inbox and mail stay; Replace token lets it back in.</>}
              run={() => void act(async () => { await post("revoke", { name: r.name }); setMessage("Token revoked for " + r.name) })} />}
          </div>
        </td></tr>}</Fragment>)}</tbody></table>}
  </section>;
}

function ClientList({ data }: { data: Live }) {
  const paired = data.clients.filter(v => v[3] > 0);
  const { busy, act, setMessage, status } = useAction();
  return <section className="card detail" aria-labelledby="your-clis">
    <h2 id="your-clis">Paired CLIs <small>{paired.length}</small></h2>
    {!paired.length && <p>No CLI paired.</p>}
    <ul className="plain">{paired.map(c => <li className="revoke-row" key={c[0]}><span><strong>{c[1]}</strong> <small>{c[0].slice(-6)} · {c[4]} unclaimed</small></span>
      <Confirm label="Revoke CLI…" name={"Revoke CLI " + clientName(c)} removesRow disabled={busy} yes="Yes, revoke CLI"
        question={<><strong>{clientName(c)}</strong> is disconnected and its unclaimed names are dropped. Agents already set up keep their own access.</>}
        run={() => void act(async () => { await post("pair/revoke", { id: c[0] }); setMessage("CLI revoked.") })} />
    </li>)}</ul>
    {data.roster.map(([label, remaining, expires, id]) => <div className="revoke-row" key={id}>
      <p>Earlier roster · {label} · {remaining} remaining · expires {new Date(expires).toLocaleString()}</p>
      <Confirm label="Cancel remaining tickets" removesRow disabled={busy} yes="Yes, cancel tickets" question="The unclaimed tickets in this roster stop working."
        run={() => void act(async () => { await post("roster/cancel", { id }); setMessage("Unclaimed tickets canceled.") })} />
    </div>)}
    {status}
    {paired.length > 0 && <details><summary>Start a CLI’s onboarding worker</summary><p>Run this once on the machine, under the account that owns its agents:</p><CopyValue value={workerCommand()} label="Worker command" /></details>}
  </section>;
}

type MappingResult = { applied: boolean; conflicts: number; rows: { from: string; to: string; status: string; mailbox_id: string }[] };
function AddressEditor() {
  const [text, edit] = useState("");
  const [result, show] = useState<MappingResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function submit(apply: boolean) {
    setBusy(true); setError("");
    try {
      const moves = text.trim().split(/\r?\n/).filter(line => line.trim()).map(line => {
        const parts = line.trim().split(/\s+/);
        if (parts.length !== 2) throw Error("Use two names on each line.");
        return { from: parts[0], to: parts[1] };
      });
      show(await post("addresses", { moves, apply }));
    } catch (e) { setError((e as Error).message); show(null) } finally { setBusy(false) }
  }
  return <details className="card detail"><summary>Rename inboxes from a roster</summary>
    <label>Existing address and current seat name<textarea aria-label="Existing address and current seat name" disabled={busy} rows={4} placeholder={"support support-maintainer"} value={text} onChange={e => { edit(e.target.value); show(null) }} /></label>
    <p>Paste two columns. Old addresses keep receiving mail. Occupied names require review.</p>
    <button disabled={!text.trim() || busy} onClick={() => void submit(false)}>Preview mappings</button>
    {error && <p role="alert">{error}</p>}
    {result && <><p role="status">{result.applied ? "Mappings applied." : result.conflicts ? result.conflicts + " conflicts. No changes saved." : "Ready to apply."}</p>
      <ul>{result.rows.map((r, i) => <li key={i}>{r.from} → {r.to} · {r.status} <code>{r.mailbox_id}</code></li>)}</ul>
      {!result.applied && !result.conflicts && <button disabled={busy} onClick={() => void submit(true)}>Apply mappings</button>}</>}
  </details>;
}

type RevokePreview = { rows: { name: string; mailbox_id: string; current: string; status: string }[]; preview: string; count: number; conflicts: number; applied: boolean };
function RevokeList() {
  const [names, edit] = useState(""), [review, show] = useState<RevokePreview | null>(null);
  const [error, fail] = useState(""), [busy, wait] = useState(false);
  async function submit(preview = "") {
    wait(true); fail("");
    try { show(await post("revoke-batch", { names: names.split(/[\s,]+/).filter(Boolean), preview })) }
    catch (e) { fail((e as Error).message); show(null) } finally { wait(false) }
  }
  return <details className="card detail"><summary>Revoke inbox access from a list</summary>
    <label>Current addresses to revoke<textarea aria-label="Current addresses to revoke" value={names} disabled={busy} onChange={e => { edit(e.target.value); show(null); fail("") }} rows={4} /></label>
    <p>Current addresses, separated by commas, spaces or new lines. Nothing changes until you confirm the preview. Messages and mailbox IDs are retained.</p>
    <button disabled={busy || !names.trim()} onClick={() => void submit()}>Preview revocation</button>
    {error && <p role="alert">{error}</p>}
    {review && <><p role="status">{review.applied ? review.count + " credentials revoked." : review.conflicts ? review.conflicts + " conflicts. Edit the list." : review.count + " credentials selected."}</p>
      <ul>{review.rows.map(row => <li key={row.name}>{row.name} · <code>{row.mailbox_id}</code> · {review.applied && row.status === "will revoke" ? "revoked" : row.status}{row.current && row.current !== row.name ? " (current: " + row.current + ")" : ""}</li>)}</ul>
      {!review.applied && !review.conflicts && review.count > 0 && <button className="destructive" disabled={busy} onClick={() => void submit(review.preview)}>Revoke {review.count} credentials</button>}</>}
  </details>;
}

export type AgentsTab = "list" | "add";
const tabs: [AgentsTab, string, string][] = [["list", "Agent list", "/agents"], ["add", "Add an agent", "/agents?tab=add"]];

export function AgentsPage({ tab, follow, data, accounts, operator, emailDomain, linked, closeLinked, changed, openBox }: {
  tab: AgentsTab; follow: (e: MouseEvent<HTMLAnchorElement>) => void;
  data: Live | null; accounts: string[]; operator: string; emailDomain?: string; linked: string;
  closeLinked: () => void; changed: () => Promise<void>; openBox: (name: string) => void;
}) {
  const known = data?.agents.map(([name]) => name) ?? accounts;
  const waiting = data?.pending.length ?? 0;
  return <div className="agents-page">
    <div className="section-title"><h1>Agents</h1></div>
    <nav className="agent-tabs" aria-label="Agent pages">{tabs.map(([id, text, href]) =>
      <a key={id} href={href} onClick={follow} aria-current={id === tab ? "page" : undefined}>{text}{id === "add" && waiting > 0 && <span className="badge"> · {waiting} waiting</span>}</a>)}</nav>
    {tab === "list" && <>
      <AgentList data={data} known={known} openBox={openBox} />
      <AddressEditor />
      <RevokeList />
    </>}
    {tab === "add" && <>
      <AddAgents data={data} known={known} operator={operator} changed={changed} />
      {data && <EnrollmentQueue data={data} linked={linked} closeLinked={closeLinked} changed={changed} />}
      {data && data.onboarding?.length > 0 && <OnboardingStatus rows={data.onboarding} />}
      {data && <PairCLI data={data} />}
      {data && <ClientList data={data} />}
      {emailDomain && <p>Internet email addresses use <code>inbox-name@{emailDomain}</code>.</p>}
      <p className="hint">An agent can also ask to join by itself with the <a className="underline" href="/agent-guide.md">self-enrollment guide</a>. You approve it in the enrollment queue on this page.</p>
    </>}
  </div>;
}
