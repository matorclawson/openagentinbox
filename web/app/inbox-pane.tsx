"use client";
// The box's newest conversations, kept beside an opened message or conversation on a wide screen, so
// that moving between them neither leaves the list nor moves it.
import { useEffect, useState, type MouseEventHandler } from "react";
import { Avatar, MailTime, mailTitle, type Envelope } from "./mail-ui";

const WIDE = "(min-width: 1000px)";
export function useWide() {
  const [wide, set] = useState(false);
  useEffect(() => {
    const query = window.matchMedia(WIDE), tell = () => set(query.matches);
    tell();
    query.addEventListener("change", tell);
    return () => query.removeEventListener("change", tell);
  }, []);
  return wide;
}

export function InboxPane({ box, sent, current, thread, newest, now, follow }: {
  box: string; sent: boolean; current: string; thread?: string; newest?: string; now: number; follow: MouseEventHandler<HTMLAnchorElement>;
}) {
  const [rows, set] = useState<Envelope[] | null>(null), [failed, fail] = useState(false);
  useEffect(() => {
    let active = true;
    fetch("/api/desk/threads?" + new URLSearchParams({ box, folder: sent ? "sent" : "inbox" }), { cache: "no-store" })
      .then(response => { if (!response.ok) throw Error(); return response.json() })
      .then(data => { if (active) { set(data.rows ?? []); fail(false) } })
      .catch(() => { if (active) fail(true) });
    return () => { active = false };
  }, [box, sent, newest]);
  const home = "/inboxes/" + encodeURIComponent(box) + (sent ? "/sent" : "");
  return <section className="inbox-pane" aria-label={(sent ? "Sent by " : "Inbox of ") + box}>
    <h2><a href={home} onClick={follow}>{sent ? "Sent" : "Inbox"}</a> <small>{box}</small></h2>
    {failed && <p role="alert">The list could not be loaded.</p>}
    {rows && !rows.length && <p>No messages yet.</p>}
    <ul>{rows?.map(row => {
      const who = (sent ? row.dst : row.src).split(", ")[0].replace(/^external:/, "");
      const id = row.thread || row.id;
      const href = row.conversation ? "/inboxes/" + encodeURIComponent(box) + "/threads/" + encodeURIComponent(id) : "/messages/" + encodeURIComponent(row.id);
      const open = encodeURIComponent(row.id) === current || (Boolean(thread) && id === thread);
      return <li key={row.id}><a className="pane-row" href={href} onClick={follow} aria-current={open ? "true" : undefined}>
        <Avatar name={who} />
        <span><span className="pane-who">{sent ? "To " : ""}{who}</span><strong>{mailTitle(row)}</strong></span>
        <MailTime value={(!sent && row.received) || row.at} now={now} label={sent ? "Sent" : "Received"} />
      </a></li>;
    })}</ul>
  </section>;
}
