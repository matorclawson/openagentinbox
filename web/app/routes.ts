// The console's own pages: each permalink, the view that draws it and the earlier links it
// replaces. The links and settings tabs use these, the build writes a page at each of
// `staticPages`, and ROUTES.md is generated from them.

export const settingsSections = [
  { id: "about", label: "About", href: "/settings/about" },
  { id: "updates", label: "Updates", href: "/settings/updates" },
  { id: "security", label: "Security", href: "/settings/security" },
  { id: "general", label: "General", href: "/settings/general" },
  { id: "mail", label: "Mail & Domains", href: "/settings/mail" },
] as const;

// `api` names requests another file makes for the page, and `also` a file whose requests it shares.
export const pages: { path: string; view: string; from?: string[]; also?: string[]; api?: string[] }[] = [
  { path: "/login/reset", view: "page.tsx" },
  { path: "/settings/security", view: "settings.tsx" },
  { path: "/activity", view: "live.tsx", from: ["/", "/settings?tab=activity"] },
  { path: "/inboxes/{seat}", view: "page.tsx" },
  { path: "/inboxes/{seat}/sent", view: "page.tsx" },
  { path: "/inboxes/{seat}/threads/{root}", view: "conversation.tsx", also: ["page.tsx"] },
  { path: "/inboxes/{seat}/threads/{root}/timeline", view: "conversation.tsx", also: ["page.tsx"] },
  { path: "/messages/{id}", view: "page.tsx" },
  { path: "/compose", view: "composer.tsx", api: ["/api/desk/send"] },
  { path: "/agents", view: "agents.tsx", from: ["/agents?tab=settings"] },
  { path: "/agents/new", view: "agents.tsx", from: ["/agents?tab=add"] },
  { path: "/settings/about", view: "settings.tsx", from: ["/settings", "/settings?tab=about"] },
  { path: "/settings/updates", view: "settings.tsx", from: ["/settings?tab=updates"] },
  { path: "/settings/general", view: "settings.tsx", from: ["/settings?tab=general"] },
  { path: "/settings/mail", view: "mail-setup.tsx", from: ["/settings?tab=mail", "/mail-setup"] },
];

/** Paths below the root that are loaded directly, each served as a copy of the console's page. */
export const staticPages = ["/login/reset","/settings", ...settingsSections.map(section => section.href), "/agents", "/agents/new"];

/** The permalink for `path` (with any query and fragment): earlier links keep working. */
export function canonical(path: string): string {
  const url = new URL(path, "http://console.invalid");
  let page = url.pathname;
  if (/^\/(activity|settings|agents|mail-setup)(\/[^/]*)?\/+$/.test(page)) page = page.replace(/\/+$/, "");
  const tab = url.searchParams.get("tab");
  if (page === "/") page = "/activity";
  else if (page === "/mail-setup") page = "/settings/mail";
  else if (page === "/settings")
    page = tab === "activity" ? "/activity" : settingsSections.find(section => section.id === tab)?.href ?? "/settings/about";
  else if (page === "/agents" && tab === "add") page = "/agents/new";
  let search = url.search;
  // No page is chosen by `tab`, so it never stays in an address.
  if (tab !== null) {
    url.searchParams.delete("tab");
    search = url.searchParams.size ? "?" + url.searchParams : "";
  }
  return page + search + url.hash;
}
