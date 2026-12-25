// The ZEO shared shell: the topbar breadcrumbs and the signed-in identity chip.
import {Fragment, useEffect, useState, type MouseEvent} from "react";
import {ChevronRight, Ellipsis, KeyRound, LogOut, Moon, PenLine, RefreshCw, Search, Sun} from "lucide-react";

export type Crumb = [label: string, href?: string];
type Follow = (event: MouseEvent<HTMLAnchorElement>) => void;

export function Topbar({crumbs, compose, refresh, busy}: {
  crumbs: Crumb[]; compose?: () => void; refresh?: () => void; busy: boolean;
}) {
  const [dark, setDark] = useState(false);
  useEffect(() => {
    const root = document.documentElement;
    const sync = () => setDark(root.dataset.zeoTheme === "dark");
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(root, {attributes: true, attributeFilter: ["data-zeo-theme"]});
    return () => observer.disconnect();
  }, []);
  const theme = dark ? "light" : "dark";
  return <header className="topbar">
    <nav className="crumbs" aria-label="Breadcrumb">
      {crumbs.map(([label, href], index) => <Fragment key={index}>
        {index > 0 && <ChevronRight size={13} aria-hidden="true"/>}
        {/* A full load keeps the breadcrumb and the address in step without a second router. */}
        {href && index < crumbs.length - 1 ? <a href={href}>{label}</a> : <span aria-current="page">{label}</span>}
      </Fragment>)}
    </nav>
    {refresh && <button type="button" className="square" aria-label="Refresh messages" title="Refresh messages" disabled={busy} onClick={refresh}><RefreshCw size={15}/></button>}
    <button type="button" className="square topbar-search" aria-label="Search pages and inboxes" title="Search (⌘K or Ctrl+K)"
      onClick={() => window.dispatchEvent(new Event("inbox-search"))}><Search size={15}/></button>
    <button type="button" className="square" aria-label={"Use " + theme + " theme"} title={"Use " + theme + " theme"}
      onClick={() => window.dispatchEvent(new CustomEvent("inbox-appearance", {detail: theme}))}>
      {dark ? <Sun size={15}/> : <Moon size={15}/>}
    </button>
    {compose && <button type="button" className="primary" onClick={compose}><PenLine size={15}/>Compose</button>}
  </header>;
}

export function IdentityChip({name, link, follow, signOut}: {
  name: string; link?: () => void; follow: Follow; signOut: () => void;
}) {
  return <footer className="account-footer">
    <details onKeyDown={event => {
      const menu = event.currentTarget;
      if (event.key !== "Escape" || !menu.open) return;
      event.stopPropagation();
      menu.open = false;
      menu.querySelector("summary")?.focus();
    }}>
      <summary aria-label={"Account menu for " + name}>
        <span className="monogram" aria-hidden="true">{name.slice(0, 2).toUpperCase()}</span>
        <span className="identity"><strong>{name}</strong><small>Workspace owner</small></span>
        <Ellipsis size={16} aria-hidden="true"/>
      </summary>
      <div className="account-menu">
        <a href="/settings" onClick={follow}>Settings</a>
        <a href="/settings?tab=about" onClick={follow}>Version and about</a>
        {link && <button type="button" onClick={link}><KeyRound size={14}/>Link OpenPassword</button>}
        <button type="button" onClick={signOut}><LogOut size={14}/>Sign out</button>
      </div>
    </details>
  </footer>;
}
