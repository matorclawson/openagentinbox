"use client";
import {useEffect, useState} from "react";

// id, seat, due, state, subject, created (Unix ms)
type OverdueRequest = [string, string, number, string, string, number];

type OverdueBatch = {
  rows: OverdueRequest[];
  seats: string[];
  total: number;
  filtered: number;
  batch: number;
  batchSize: number;
};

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

export function RequestsPanel({cursor, open, stale, batch}: {
  cursor?: string; open: [string, number][]; stale: number; batch: number;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [failedRow, setFailedRow] = useState("");
  const [loadError, setLoadError] = useState("");
  const [confirm, setConfirm] = useState<"stale" | string[] | null>(null);
  const [seat, setSeat] = useState("");
  const [page, setPage] = useState(0);
  const [refresh, setRefresh] = useState(0);
  const [result, setResult] = useState<{seat: string; data: OverdueBatch} | null>(null);
  // A server batch contains whole table pages and fits one per-inbox expiry call.
  const batchSize = result?.data.batchSize ?? pageSize;
  const requestedBatch = Math.floor(page * pageSize / batchSize);

  useEffect(() => {
    if (!cursor) return;
    const controller = new AbortController();
    const query = new URLSearchParams({seat, batch: String(requestedBatch)});
    async function load() {
      setLoadError("");
      try {
        const response = await fetch("/api/desk/overdue-requests?" + query, {
          cache: "no-store", signal: controller.signal,
        });
        if (!response.ok) throw Error();
        const data: OverdueBatch = await response.json();
        if (controller.signal.aborted) return;
        setResult({seat, data});
        setPage(current => Math.min(current, Math.max(0, Math.ceil(data.filtered / pageSize) - 1)));
      } catch {
        if (!controller.signal.aborted) setLoadError("Could not load overdue requests.");
      }
    }
    void load();
    return () => controller.abort();
  }, [cursor, refresh, requestedBatch, seat]);

  const seats = result?.data.seats ?? [];
  const filtered = cursor && result?.seat === seat ? result.data : null;
  const current = filtered?.batch === requestedBatch ? filtered : null;
  const pageCount = Math.max(1, Math.ceil((filtered?.filtered ?? 0) / pageSize));
  const index = Math.min(page, pageCount - 1);
  const offset = index * pageSize - requestedBatch * batchSize;
  const visible = current?.rows.slice(offset, offset + pageSize) ?? [];
  const closing = batch > 0 ? Math.min(stale, batch) : stale;
  const totals = open.map(([state, n]) => n + " " + state).join(", ");

  async function act(path: string, body: object) {
    setBusy(true);
    setError("");
    setFailedRow("");
    try {
      await post(path, body);
    } catch (error) {
      setError((error as Error).message);
      const {seat, ids} = body as {seat?: string; ids?: string[]};
      if (ids?.length === 1) setFailedRow(seat + "/" + ids[0]);
    } finally {
      // Reload after a failure too: the close may have committed before the answer was lost.
      setRefresh(value => value + 1);
      setBusy(false);
      setConfirm(null);
    }
  }

  return <section aria-label="Requests" className="requests-panel">
    <p role="status"><strong>{result ? result.data.total : "—"} overdue</strong> · {stale} stale{totals ? " · Open: " + totals : " · No open requests"}</p>
    <div className="requests-toolbar">
      {(seats.length > 0 || seat) && <label>Inbox
        <select disabled={busy || !!confirm} value={seat} onChange={event => {setSeat(event.target.value); setPage(0); setConfirm(null);}}>
          <option value="">All inboxes</option>
          {seat && !seats.includes(seat) && <option>{seat}</option>}
          {seats.map(name => <option key={name}>{name}</option>)}
        </select>
      </label>}
      {stale > 0 && <button disabled={busy || !!confirm} onClick={() => setConfirm("stale")}>Bulk expire stale requests</button>}
      {seat && current && current.rows.length > 0 && <button disabled={busy || !!confirm}
        onClick={() => setConfirm(current.rows.map(row => row[0]))}>
        Expire {current.rows.length} {current.rows.length === 1 ? "request" : "requests"} for {seat}{current.filtered > current.rows.length ? " in this batch" : ""}
      </button>}
    </div>
    {confirm && <div className="request-confirmation">
      <p>{confirm === "stale"
        ? "This closes " + closing + " requests open more than 72 hours or addressed to a retired seat, and notifies the senders and recipients." + (closing < stale ? " There will be " + (stale - closing) + " stale requests left." : "")
        : "This closes the " + confirm.length + (confirm.length === 1 ? " overdue request for " : " overdue requests for ") + seat + "."}</p>
      <button disabled={busy || (confirm === "stale" && closing === 0)}
        onClick={() => void (confirm === "stale" ? act("expire-requests", {apply: true})
          : act("close-request", {seat, ids: confirm, action: "expire"}))}>Confirm</button>{" "}
      <button disabled={busy} onClick={() => setConfirm(null)}>Cancel</button>
    </div>}
    {error && !visible.some(row => row[1] + "/" + row[0] === failedRow) && <p role="alert" className="error">{error}. The result is unconfirmed; check the list before trying again.</p>}
    {loadError && <p role="alert">{loadError} <button onClick={() => setRefresh(value => value + 1)}>Retry</button></p>}
    {!current ? (!loadError && <p>Loading overdue requests…</p>) :
      visible.length === 0 ? <p>{seat ? "No overdue requests for this inbox." : "No overdue requests."}</p> :
      <div className="requests-table">
        <table>
          <thead><tr><th scope="col">Request</th><th scope="col">Inbox</th><th scope="col">Status</th><th scope="col">Due</th><th scope="col">Age</th><th scope="col">Actions</th></tr></thead>
          <tbody>{visible.map(([id, mailbox, due, state, subject, created]) => <tr key={mailbox + "/" + id}>
            <td data-label="Request"><a href={"/messages/" + encodeURIComponent(id)}>{subject || id}</a>
              {failedRow === mailbox + "/" + id && error && <p role="alert" className="error">{error}. The result is unconfirmed; check the list before trying again.</p>}</td>
            <td data-label="Inbox">{mailbox}</td><td data-label="Status">{state}</td><td data-label="Due"><time dateTime={new Date(due).toISOString()}>{new Date(due).toLocaleDateString()}</time></td><td data-label="Age">{age(created)}</td>
            <td data-label="Actions"><div className="request-actions">{(["resolve", "expire"] as const).map(action => {
              const label = action === "resolve" ? "Resolve" : "Expire";
              return <button key={action} aria-label={label + " " + (subject || id)} disabled={busy || !!confirm}
                onClick={() => void act("close-request", {seat: mailbox, ids: [id], action})}>{label}</button>;
            })}</div></td>
          </tr>)}</tbody>
        </table>
      </div>}
    {pageCount > 1 && <nav className="requests-pagination" aria-label="Overdue request pages">
      <button disabled={busy || !!confirm || index === 0} onClick={() => setPage(index - 1)}>Previous</button>
      <span>Page {index + 1} of {pageCount}</span>
      <button disabled={busy || !!confirm || index + 1 === pageCount} onClick={() => setPage(index + 1)}>Next</button>
    </nav>}
  </section>;
}
