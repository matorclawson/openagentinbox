"use client";
import { useState } from "react";

// id, seat, due, state, subject, created (Unix ms)
export type OverdueRequest = [string, string, number, string, string, number];

const HOUR = 3600000, DAY = 24 * HOUR;
function age(ms: number) {
  const span = Math.max(0, Date.now() - ms);
  return span >= DAY ? Math.floor(span / DAY) + " d" : Math.max(1, Math.floor(span / HOUR)) + " h";
}
async function post(path: string, body: object) {
  const r = await fetch("/api/desk/" + path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const v = await r.json();
  if (!r.ok) throw Error(v.error || "Request failed");
  return v;
}

// What needs the owner, first; overdue requests by seat with their age, collapsed; one click to close them.
// The page updates by itself: closing a request changes the live data and the lists redraw.
export function RequestsPanel({ overdue, total, open, stale, batch }: { overdue: OverdueRequest[]; total: number; open: [string, number][]; stale: number; batch: number }) {
  const [busy, setBusy] = useState(false), [message, setMessage] = useState(""), [confirm, setConfirm] = useState(false);
  const [confirmSeat, setConfirmSeat] = useState("");
  // One run closes at most a batch of the stale requests.
  const closing = batch > 0 ? Math.min(stale, batch) : stale;
  async function act(fn: () => Promise<unknown>) {
    setBusy(true);
    setMessage("");
    try {
      await fn();
    } catch (e) {
      setMessage((e as Error).message);
    } finally {
      setBusy(false);
      setConfirm(false);
      setConfirmSeat("");
    }
  }
  const bySeat = new Map<string, OverdueRequest[]>();
  for (const row of overdue) bySeat.set(row[1], [...(bySeat.get(row[1]) ?? []), row]);
  const totals = open.map(([state, n]) => n + " " + state).join(", ");
  return (
    <section aria-label="Requests" className="requests-panel">
      <p role="status">
        <strong>{total} overdue</strong> · {stale} stale
        {totals ? " · Open: " + totals : " · No open requests"}
      </p>
      {stale > 0 && !confirm && (
        <button disabled={busy} onClick={() => setConfirm(true)}>Expire {closing < stale ? closing + " of " + stale : stale} stale requests</button>
      )}
      {confirm && (
        <p>
          This closes {closing} requests that are open more than 72 hours or addressed to a retired seat, and tells their senders and recipients.{closing < stale ? " The other " + (stale - closing) + " stay until you run it again." : ""}{" "}
          <button disabled={busy} onClick={() => void act(() => post("expire-requests", { apply: true }))}>Confirm</button>{" "}
          <button disabled={busy} onClick={() => setConfirm(false)}>Cancel</button>
        </p>
      )}
      {message && <p role="alert">{message}</p>}
      {overdue.length === 0 && <p>No overdue requests.</p>}
      {total > overdue.length && <p>Listing {overdue.length} of {total} overdue requests.</p>}
      {[...bySeat.entries()].map(([seat, rows]) => (
        <details key={seat}>
          <summary>
            <strong>{seat}</strong> · {rows.length} overdue · oldest {age(Math.min(...rows.map((r) => r[5])))}
          </summary>
          <p>
            {confirmSeat !== seat && (
              <button disabled={busy} onClick={() => setConfirmSeat(seat)}>
                Expire all {rows.length} for {seat}
              </button>
            )}
            {confirmSeat === seat && (
              <>
                This closes the {rows.length} overdue requests listed here for {seat}. Other open requests stay open.{" "}
                <button disabled={busy} onClick={() => void act(() => post("close-request", { seat, ids: rows.map((r) => r[0]), action: "expire" }))}>Confirm</button>{" "}
                <button disabled={busy} onClick={() => setConfirmSeat("")}>Cancel</button>
              </>
            )}
          </p>
          {rows.map(([id, , due, state, subject, created]) => (
            <p key={id}>
              <a href={"/messages/" + encodeURIComponent(id)}>{subject || id}</a> · {state} · {age(created)} old · was due{" "}
              {new Date(due).toLocaleDateString()}{" "}
              <button aria-label={"Resolve " + subject} disabled={busy} onClick={() => void act(() => post("close-request", { seat, ids: [id], action: "resolve" }))}>Resolve</button>{" "}
              <button aria-label={"Expire " + subject} disabled={busy} onClick={() => void act(() => post("close-request", { seat, ids: [id], action: "expire" }))}>Expire</button>
            </p>
          ))}
        </details>
      ))}
    </section>
  );
}
