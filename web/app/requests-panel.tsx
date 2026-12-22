"use client";
import {useState} from "react";

// id, seat, due, state, subject, created (Unix ms)
export type OverdueRequest = [string, string, number, string, string, number];

const pageSize = 20;
const hour = 3600000, day = 24 * hour;
function age(ms: number) {
  const span = Math.max(0, Date.now() - ms);
  return span >= day ? Math.floor(span / day) + " d" : Math.max(1, Math.floor(span / hour)) + " h";
}
async function post(path: string, body: object) {
  const response = await fetch("/api/desk/" + path, {method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify(body)});
  const result = await response.json();
  if (!response.ok) throw Error(result.error || "Request failed");
  return result;
}

export function RequestsPanel({overdue, total, open, stale, batch}: {
  overdue: OverdueRequest[]; total: number; open: [string, number][]; stale: number; batch: number;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState<"stale" | "seat" | "">("");
  const [seat, setSeat] = useState("");
  const [page, setPage] = useState(0);
  const seats = [...new Set(overdue.map(row => row[1]))];
  const filtered = seat ? overdue.filter(row => row[1] === seat) : overdue;
  const pageCount = Math.max(1, Math.ceil(filtered.length / pageSize));
  const index = Math.min(page, pageCount - 1);
  const visible = filtered.slice(index * pageSize, (index + 1) * pageSize);
  const closing = batch > 0 ? Math.min(stale, batch) : stale;
  const totals = open.map(([state, n]) => n + " " + state).join(", ");

  async function act(path: string, body: object) {
    setBusy(true);
    setError("");
    try {
      await post(path, body);
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setBusy(false);
      setConfirm("");
    }
  }

  return <section aria-label="Requests" className="requests-panel">
    <p role="status"><strong>{total} overdue</strong> · {stale} stale{totals ? " · Open: " + totals : " · No open requests"}</p>
    <div className="requests-toolbar">
      {(seats.length > 0 || seat) && <label>Inbox
        <select value={seat} onChange={event => {setSeat(event.target.value); setPage(0); setConfirm("");}}>
          <option value="">All inboxes</option>
          {seat && !seats.includes(seat) && <option>{seat}</option>}
          {seats.map(name => <option key={name}>{name}</option>)}
        </select>
      </label>}
      {stale > 0 && <button disabled={busy || !!confirm} onClick={() => setConfirm("stale")}>Bulk expire stale requests</button>}
      {seat && filtered.length > 0 && <button disabled={busy || !!confirm} onClick={() => setConfirm("seat")}>
        Expire all {filtered.length} listed for {seat}
      </button>}
    </div>
    {confirm && <div className="request-confirmation">
      <p>{confirm === "stale"
        ? "This closes " + closing + " requests open more than 72 hours or addressed to a retired seat, and notifies the senders and recipients." + (closing < stale ? " There will be " + (stale - closing) + " stale requests left." : "")
        : "This closes the " + filtered.length + " overdue requests listed for " + seat + "."}</p>
      <button disabled={busy || (confirm === "stale" ? closing === 0 : filtered.length === 0)}
        onClick={() => void (confirm === "stale" ? act("expire-requests", {apply: true})
          : act("close-request", {seat, ids: filtered.map(row => row[0]), action: "expire"}))}>Confirm</button>{" "}
      <button disabled={busy} onClick={() => setConfirm("")}>Cancel</button>
    </div>}
    {error && <p role="alert">{error}</p>}
    {total > overdue.length && <p>Listing the first {overdue.length} of {total} overdue requests.</p>}
    {visible.length === 0 ? <p>{seat && overdue.length ? "No overdue requests for this inbox." : "No overdue requests."}</p> :
      <div className="requests-table">
        <table>
          <thead><tr><th scope="col">Request</th><th scope="col">Inbox</th><th scope="col">Status</th><th scope="col">Due</th><th scope="col">Age</th><th scope="col">Actions</th></tr></thead>
          <tbody>{visible.map(([id, mailbox, due, state, subject, created]) => <tr key={mailbox + "/" + id}>
            <td><a href={"/messages/" + encodeURIComponent(id)}>{subject || id}</a></td>
            <td>{mailbox}</td><td>{state}</td><td><time dateTime={new Date(due).toISOString()}>{new Date(due).toLocaleDateString()}</time></td><td>{age(created)}</td>
            <td><div className="request-actions">{(["resolve", "expire"] as const).map(action => {
              const label = action === "resolve" ? "Resolve" : "Expire";
              return <button key={action} aria-label={label + " " + (subject || id)} disabled={busy || !!confirm}
                onClick={() => void act("close-request", {seat: mailbox, ids: [id], action})}>{label}</button>;
            })}</div></td>
          </tr>)}</tbody>
        </table>
      </div>}
    {pageCount > 1 && <nav className="requests-pagination" aria-label="Overdue request pages">
      <button disabled={index === 0} onClick={() => setPage(index - 1)}>Previous</button>
      <span>Page {index + 1} of {pageCount}</span>
      <button disabled={index + 1 === pageCount} onClick={() => setPage(index + 1)}>Next</button>
    </nav>}
  </section>;
}
