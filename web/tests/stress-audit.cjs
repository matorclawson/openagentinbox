// ADR-002 audit of a seeded daemon. Seed first with scripts/seed-stress-fixtures.mjs.
// Usage: node web/tests/stress-audit.cjs DAEMON SEEDED-DATA-DIR OUTPUT-DIR
const {chromium} = require("playwright-core");
const fs = require("node:fs"), child = require("node:child_process"), path = require("node:path");
const {setTimeout: delay} = require("node:timers/promises");

(async () => {
  const [daemon, data, out] = process.argv.slice(2).map(v => path.resolve(v));
  fs.mkdirSync(out, {recursive: true});
  const receipt = JSON.parse(fs.readFileSync(path.join(data, "fixture-receipt.json"), "utf8"));
  const port = 21000 + (process.pid % 20000), url = "http://127.0.0.1:" + port;
  const env = {PATH: "/usr/bin:/bin", HOME: data, TMPDIR: data, INBOX_DATA: data,
    INBOX_LISTEN: "127.0.0.1", INBOX_ORIGIN: url, INBOX_PORT: String(port), INBOX_UI: path.resolve(__dirname, "../out")};
  const serve = extra => child.spawn(daemon, ["serve"], {stdio: "ignore", env: {...env, ...extra}});
  const up = async () => { for (let i = 0; !(await fetch(url + "/api/health").catch(() => null))?.ok; i++) { if (i > 100) throw Error("no daemon"); await delay(100); } };
  let server = serve();
  let browser;
  const report = {timings: {}, shifts: [], overflow: [], wrapped: [], contrast: [], errors: []};
  try {
    await up();
    const chrome = process.env.CHROME_PATH || "/Applications/Google Chrome.app";
    browser = await chromium.launch({executablePath: chrome.endsWith(".app") ? chrome + "/Contents/MacOS/Google Chrome" : chrome});
    const context = await browser.newContext({viewport: {width: 1440, height: 900}});
    const page = await context.newPage();
    page.setDefaultTimeout(20000);
    page.on("pageerror", e => report.errors.push(e.message));
    await page.goto(url);
    await page.getByLabel("Username").fill(receipt.owner.username);
    await page.getByLabel("Password", {exact: false}).fill(receipt.owner.password);
    await page.getByRole("button", {name: "Sign in", exact: true}).click();
    await page.locator(".topbar").waitFor();
    const settle = async () => { await page.waitForLoadState("networkidle").catch(() => {}); await delay(300); };
    // Time until the page's own content is on screen, then let late data arrive before shooting.
    const go = async (route, ready = ".topbar") => { const from = Date.now(); await page.goto(url + route); await page.locator(ready.startsWith("main ") ? ready + ":visible" : ready).first().waitFor(); const ms = Date.now() - from; await settle(); return ms; };
    const ready = {inbox: ".post-row", "needs-reply": ".post-row", sent: ".post-row", "thread-40": ".thread-message", message: ".letter-body", attachment: ".letter-body", compose: "main textarea",
      seats: "tbody tr", enrollment: "main textarea", "seat-settings": "main select", settings: "main input[type=radio]", about: "main h2", mail: "main input", activity: ".requests-table tbody tr"};
    // A button broken into one letter a line is taller than it is wide; so is nothing else with words.
    const wrapped = () => page.evaluate(() => [...document.querySelectorAll("button")].filter(b => b.checkVisibility() && b.textContent.trim().length > 3 && b.offsetHeight > b.offsetWidth).map(b => b.textContent.trim()));
    const contrast = () => page.evaluate(() => {
      const canvas = document.createElement("canvas"); canvas.width = canvas.height = 1; const x = canvas.getContext("2d", {willReadFrequently: true});
      const rgb = c => { x.clearRect(0, 0, 1, 1); x.fillStyle = c; x.fillRect(0, 0, 1, 1); const d = x.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255]; };
      const lum = v => v.map(n => (n /= 255) <= 0.04045 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4).reduce((a, n, i) => a + n * [0.2126, 0.7152, 0.0722][i], 0);
      const over = (top, under) => top.slice(0, 3).map((n, i) => n * top[3] + under[i] * (1 - top[3]));
      const low = {};
      for (const e of document.querySelectorAll("body *")) {
        if (![...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim()) || !e.checkVisibility({opacityProperty: true, visibilityProperty: true}) || e.closest("[disabled], option")) continue;
        const layers = [];
        for (let p = e; p; p = p.parentElement) { const c = rgb(getComputedStyle(p).backgroundColor); if (c[3] > 0) layers.push(c); if (c[3] === 1) break; }
        const bg = layers.reverse().reduce((u, t) => over(t, u), [255, 255, 255]);
        const s = getComputedStyle(e), [a, b] = [lum(over(rgb(s.color), bg)), lum(bg)].sort((m, n) => n - m), ratio = (a + 0.05) / (b + 0.05);
        if (ratio < (parseFloat(s.fontSize) >= 24 || parseFloat(s.fontSize) >= 18.66 && +s.fontWeight >= 700 ? 3 : 4.5)) low[e.tagName + "." + e.className] = ratio.toFixed(2) + " " + e.textContent.trim().slice(0, 30);
      }
      return Object.entries(low);
    });
    const thread = "/inboxes/operator/threads/" + receipt.ids.longThread;
    let routes = [["inbox", "/inboxes/operator"], ["needs-reply", "/inboxes/operator?view=requests"], ["sent", "/inboxes/operator/sent"],
      ["thread-40", thread], ["message", "/messages/" + receipt.ids.siblings[0]], ["attachment", "/messages/" + receipt.ids.attachments[1]], ["compose", "/compose"], ["seats", "/agents"],
      ["enrollment", "/agents?tab=add"], ["seat-settings", "/agents?tab=settings"], ["settings", "/settings"], ["about", "/settings?tab=about"],
      ["mail", "/settings?tab=mail"], ["activity", "/activity"]];
    // A console that manages each agent from its row has no separate settings tab to audit.
    await go("/agents", "tbody tr");
    const seatSettings = await page.locator('a[href="/agents?tab=settings"]').count() > 0;
    if (!seatSettings) routes = routes.filter(([name]) => name !== "seat-settings");
    for (const [width, height] of [[1440, 900], [1024, 768], [390, 844]]) for (const scheme of ["light", "dark"]) {
      await page.setViewportSize({width, height});
      await page.emulateMedia({colorScheme: scheme});
      for (const [name, route] of routes) {
        const ms = await go(route, ready[name]);
        for (const label of await wrapped()) report.wrapped.push({name, width, scheme, label});
        if (width === 1440) for (const [element, detail] of await contrast()) report.contrast.push({name, scheme, element, detail});
        const size = await page.evaluate(() => ({over: document.documentElement.scrollWidth - innerWidth, height: document.documentElement.scrollHeight,
          rows: document.querySelectorAll(".post-row, .thread-message, tbody tr").length, buttons: document.querySelectorAll("main button").length,
          selects: document.querySelectorAll("main select").length, inputs: document.querySelectorAll("main input, main textarea").length}));
        if (width === 1440 && scheme === "light") report.timings[name] = {ms, ...size, url: page.url().replace(url, "")};
        if (size.over > 0) report.overflow.push({name, width, scheme, over: size.over});
        await page.screenshot({path: path.join(out, `${name}-${width}-${scheme}.png`)});
        if (width === 1440 && scheme === "light") await page.screenshot({path: path.join(out, `full-${name}.png`), fullPage: true});
      }
    }
    // Sibling transitions: the rail and the content column must not move.
    const boxes = () => page.evaluate(() => Object.fromEntries([["rail", ".shell>aside"], ["topbar", ".topbar"], ["column", ".post-list, .letter, article, .card, main>section"]]
      .map(([key, selector]) => { const e = document.querySelector(selector); if (!e) return [key, null]; const b = e.getBoundingClientRect(); return [key, [Math.round(b.x * 10) / 10, Math.round(b.width * 10) / 10]]; })));
    const unclicked = new Set();
    for (const scheme of ["light", "dark"]) for (const [width, height] of [[1440, 900], [1024, 768]]) {
      await page.emulateMedia({colorScheme: scheme});
      await page.setViewportSize({width, height});
      // Message addresses have no links between them; clicks to messages are the "opened from Inbox" group below.
      for (const [group, list] of [["seat tabs", ["/agents", "/agents?tab=add", ...(seatSettings ? ["/agents?tab=settings"] : [])]], ["settings tabs", ["/settings", "/settings?tab=about", "/settings?tab=mail"]],
        ["mailboxes", ["/inboxes/operator", "/inboxes/qa", "/inboxes/operator", "/inboxes/operator/sent"]]]) {
        const seen = [];
        // Arrive the way a person does: load the first screen, then click to each sibling.
        await go(list[0]);
        for (const [step, route] of list.entries()) {
          if (step) {
            const link = page.locator(`a[href="${route}"]:visible`).first();
            // Sent is a rail button, and a mailbox outside the recent list is reached through Find an inbox.
            const found = await link.count() > 0, mailbox = /^\/inboxes\/([^/]+)$/.exec(route);
            if (found) await link.click();
            else if (route.endsWith("/sent")) await page.getByRole("button", {name: "Sent", exact: true}).first().click();
            else if (mailbox) {
              await page.keyboard.press("Control+k");
              await page.locator("dialog[open] input").fill(decodeURIComponent(mailbox[1]));
              await page.locator(`dialog[open] a[href="${route}"]`).click();
            }
            if (found || route.endsWith("/sent") || mailbox) { await page.waitForURL(url + route); await settle(); }
            else { unclicked.add(route); await go(route); }
          }
          seen.push({route, ...(await boxes())});
        }
        const moved = key => Math.max(...[0, 1].map(i => Math.max(...seen.map(s => s[key]?.[i] ?? 0)) - Math.min(...seen.map(s => s[key]?.[i] ?? 0))));
        report.shifts.push({group, width, scheme, rail: moved("rail"), topbar: moved("topbar"), column: moved("column"), seen});
      }
    }
    // Each of the first conversations or messages in the Inbox, opened by its row and left with Back.
    for (const scheme of ["light", "dark"]) for (const [width, height] of [[1440, 900], [1024, 768]]) {
      await page.emulateMedia({colorScheme: scheme});
      await page.setViewportSize({width, height});
      await go("/inboxes/operator", ".post-row");
      const seen = [];
      for (let i = 0; i < 4; i++) {
        await page.locator("a.post-row:visible").nth(i).click();
        await page.locator(".thread-message:visible, .letter-body:visible").first().waitFor();
        await settle();
        seen.push({route: page.url().replace(url, ""), ...(await boxes())});
        await page.goBack();
        await page.locator(".post-row").first().waitFor();
      }
      const moved = key => Math.max(...[0, 1].map(i => Math.max(...seen.map(s => s[key]?.[i] ?? 0)) - Math.min(...seen.map(s => s[key]?.[i] ?? 0))));
      report.shifts.push({group: "opened from Inbox", width, scheme, rail: moved("rail"), topbar: moved("topbar"), column: moved("column"), seen});
    }
    report.unclicked = [...unclicked];
    await page.setViewportSize({width: 1440, height: 900});
    await go("/inboxes/operator");
    const search = page.getByLabel("Search messages");
    if (await search.count()) {
      await search.fill("Münster");
      const from = Date.now();
      const [response] = await Promise.all([page.waitForResponse(r => r.url().includes("/api/desk/threads?") && r.url().includes("q=M")), search.press("Enter")]);
      await response.finished();
      report.timings.search = {ms: Date.now() - from};
      await settle();
      report.timings.search.rows = await page.locator(".post-row").count();
      await page.screenshot({path: path.join(out, "search-1440-light.png")});
    }
    await go("/inboxes/operator");
    await page.keyboard.press("Control+k");
    await delay(200);
    await page.screenshot({path: path.join(out, "switcher-1440-light.png")});
    // Mail setup again once a domain is saved, which is the state most owners stay in.
    await go("/settings?tab=mail", "main input");
    await page.getByLabel("Email domain").fill("agents.example.test");
    await page.getByLabel("Public IP of your mail server").fill("203.0.113.7");
    await page.getByRole("button", {name: "Save domain"}).click();
    await page.getByText("Domain settings saved.").waitFor();
    await settle();
    await page.screenshot({path: path.join(out, "full-mail-configured.png"), fullPage: true});
    // Mail setup with the transport connected: the socket is real, the relay is a loopback address nothing
    // listens on, so no mail leaves. Activating a domain needs public DNS and is not exercised here.
    const stopped = new Promise(done => server.once("exit", done));
    server.kill("SIGTERM");
    await stopped;
    server = serve({INBOX_EMAIL_DOMAIN: "agents.example.test", INBOX_EMAIL_SOCKET: path.join(data, "mail.sock"), INBOX_EMAIL_RELAY: "127.0.0.1:9"});
    await up();
    for (const [width, height] of [[1440, 900], [1024, 768], [390, 844]]) for (const scheme of ["light", "dark"]) {
      await page.setViewportSize({width, height});
      await page.emulateMedia({colorScheme: scheme});
      await go("/settings?tab=mail", "main input");
      await page.getByText("local receiving socket is running").waitFor();
      const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      if (over > 0) report.overflow.push({name: "mail-connected", width, scheme, over});
      for (const label of await wrapped()) report.wrapped.push({name: "mail-connected", width, scheme, label});
      if (width === 1440) for (const [element, detail] of await contrast()) report.contrast.push({name: "mail-connected", scheme, element, detail});
      await page.screenshot({path: path.join(out, `mail-connected-${width}-${scheme}.png`), fullPage: true});
    }
    const sender = page.getByLabel("Allow this inbox to send Internet email");
    await sender.click();
    await page.locator(".mail-sender-toggle input:checked:enabled").waitFor();
    await settle();
    await page.screenshot({path: path.join(out, "mail-connected-sending.png"), fullPage: true});
    // The activated domain. Activation asks public DNS for the ownership record, so this fixture marks the
    // saved domain active in the disposable database while the daemon is stopped. Only the screen is shown.
    const gone = new Promise(done => server.once("exit", done));
    server.kill("SIGTERM");
    await gone;
    const {DatabaseSync} = require("node:sqlite");
    const db = new DatabaseSync(path.join(data, "console.sqlite"));
    const marked = db.prepare("UPDATE mail_domains SET active=1 WHERE domain=?").run("agents.example.test");
    db.close();
    if (Number(marked.changes) !== 1) throw Error("no saved domain to mark active");
    server = serve({INBOX_EMAIL_DOMAIN: "agents.example.test", INBOX_EMAIL_SOCKET: path.join(data, "mail.sock"), INBOX_EMAIL_RELAY: "127.0.0.1:9"});
    await up();
    for (const [width, height] of [[1440, 900], [1024, 768], [390, 844]]) for (const scheme of ["light", "dark"]) {
      await page.setViewportSize({width, height});
      await page.emulateMedia({colorScheme: scheme});
      await go("/settings?tab=mail", "main input");
      await page.getByRole("button", {name: "Domain active"}).waitFor();
      const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      if (over > 0) report.overflow.push({name: "mail-active", width, scheme, over});
      for (const label of await wrapped()) report.wrapped.push({name: "mail-active", width, scheme, label});
      if (width === 1440) for (const [element, detail] of await contrast()) report.contrast.push({name: "mail-active", scheme, element, detail});
      await page.screenshot({path: path.join(out, `mail-active-${width}-${scheme}.png`), fullPage: true});
    }
    // Contact sheets, one per width and theme.
    const sheet = await context.newPage();
    for (const [width, scale] of [[1440, 460], [1024, 420], [390, 240]]) for (const scheme of ["light", "dark"]) {
      const cells = routes.map(([name]) => `<figure><img src="data:image/png;base64,${fs.readFileSync(path.join(out, `${name}-${width}-${scheme}.png`)).toString("base64")}"><figcaption>${name}</figcaption></figure>`).join("");
      await sheet.setViewportSize({width: scale * (width === 390 ? 5 : 3) + 60, height: 800});
      await sheet.setContent(`<style>body{margin:10px;display:flex;flex-wrap:wrap;gap:10px;background:#888;font:14px sans-serif}figure{margin:0}img{width:${scale}px;display:block}figcaption{background:#fff;padding:2px 6px}</style>${cells}`);
      await sheet.screenshot({path: path.join(out, `sheet-${width}-${scheme}.png`), fullPage: true});
    }
  } finally {
    fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 1));
    await browser?.close(); server.kill("SIGTERM");
  }
  // Sibling views share one shell: any movement fails the audit, and so does a transition that could not be
  // clicked, after the report is written.
  const moved = report.shifts.filter(s => s.rail || s.topbar || s.column);
  if (moved.length || report.unclicked.length) process.exitCode = 1;
  console.log(JSON.stringify({moved: moved.map(({seen, ...s}) => s), timings: report.timings, shifts: report.shifts.map(({seen, ...s}) => s), overflow: report.overflow, wrapped: report.wrapped, contrast: report.contrast, errors: report.errors, unclicked: report.unclicked}));
})().catch(e => { console.error(e); process.exit(1); });
