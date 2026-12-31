// The owner's Activity page with stale and overdue requests, in a real browser against a disposable server:
// Summary, inbox filter, paging and expiry against live requests.
// Screenshots (before the cleanup and after it) go to INBOX_SCREENSHOT_DIR when it is set.
const { chromium } = require("playwright-core");
const fs = require("node:fs"),
  os = require("node:os"),
  child = require("node:child_process"),
  path = require("node:path");
const { randomUUID } = require("node:crypto");
const { once } = require("node:events");
const { createServer } = require("node:net");
const { setTimeout: delay } = require("node:timers/promises");
const { DatabaseSync } = require("node:sqlite");

const host = "127.0.0.1";
async function freePort() {
  const socket = createServer();
  const listening = once(socket, "listening");
  socket.listen(0, host);
  await listening;
  const { port } = socket.address();
  await new Promise((resolve, reject) => socket.close(error => error ? reject(error) : resolve()));
  return port;
}

(async () => {
  const daemon = process.argv[2];
  if (!daemon || !path.isAbsolute(daemon)) throw Error("Supply the absolute path of the built fixture daemon");
  const shots = process.env.INBOX_SCREENSHOT_DIR;
  if (shots) fs.mkdirSync(shots, { recursive: true });
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oai-requests-"));
  const env = { HOME: dir, TMPDIR: dir, PATH: "/usr/bin:/bin" };
  const data = path.join(dir, "data");
  let proc, exited, browser;
  try {
    const port = await freePort(), url = "http://" + host + ":" + port, instance = randomUUID();
    proc = child.spawn(daemon, ["serve"], {
      env: { ...env, INBOX_LISTEN: host, INBOX_ORIGIN: url, INBOX_PORT: String(port),
        INBOX_UI: path.resolve(__dirname, "../out"), INBOX_DATA: data, INBOX_DEPLOY_INSTANCE: instance },
      stdio: ["ignore", "inherit", "inherit"],
    });
    exited = once(proc, "exit");
    exited.catch(() => {});
    for (let i = 0; ; i++) {
      const health = await fetch(url + "/api/health").then(r => r.json()).catch(() => null);
      if (health) {
        if (health.instance !== instance) throw Error("another server holds the port");
        break;
      }
      if (i > 200 || proc.exitCode !== null) throw Error("the fixture daemon did not start");
      await delay(100);
    }
    const chrome = process.env.CHROME_PATH || "/Applications/Google Chrome.app";
    browser = await chromium.launch({
      executablePath: chrome.endsWith(".app") ? path.join(chrome, "Contents", "MacOS", "Google Chrome") : chrome,
      env,
      ...(process.platform === "linux" ? { args: ["--no-sandbox", "--disable-dev-shm-usage", "--no-zygote"] } : {}),
    });
    const page = await (await browser.newContext({ viewport: { width: 1200, height: 900 } })).newPage();
    page.setDefaultTimeout(10000);
    page.on("pageerror", console.error);
    await page.goto(url);
    await page.getByLabel("Setup code").fill(fs.readFileSync(path.join(data, "setup-code"), "utf8"));
    await page.getByLabel("Username").fill("owner");
    await page.getByLabel("Password", { exact: false }).fill("disposable-test-only");
    await page.getByRole("button", { name: "Create account" }).click();
    await page.getByRole("button", { name: "Add your first agent" }).waitFor();

    // Seats and requests through the product's own API, then aged in the store the way weeks of silence would.
    const api = (route, body) => page.evaluate(async ([route, body]) => {
      const r = await fetch("/api/desk/" + route, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
      return { status: r.status, body: await r.json() };
    }, [route, body]);
    const tokens = {};
    for (const name of ["worker", "gone", "fresh", "zz-overdue"]) {
      const made = await api("agents", { name });
      if (made.status !== 200) throw Error("could not create " + name + ": " + JSON.stringify(made));
      tokens[name] = made.body.credential;
    }
    const ids = [];
    for (const [seat, subject] of [["worker", "Review the plan"], ["worker", "Approve the spec"], ["gone", "Old question"], ["fresh", "Recent question"]]) {
      const sent = await api("send", { to: seat, subject, body: "please", intent: "request", key: randomUUID() });
      if (sent.status !== 200) throw Error("could not send to " + seat + ": " + JSON.stringify(sent));
      ids.push([sent.body.id, seat]);
    }
    const revoked = await api("revoke", { name: "gone" });
    if (revoked.status !== 200) throw Error("could not revoke gone: " + JSON.stringify(revoked));
    const store = new DatabaseSync(path.join(data, "console.sqlite"));
    const day = 86400000, nowMs = Date.now();
    for (const [i, [id]] of ids.entries()) {
      const age = i === 3 ? 3600000 : (4 + i) * day;
      store.prepare("UPDATE messages SET created_at=? WHERE id=?").run(nowMs - age, id);
      store.prepare("UPDATE mail_receipts SET due=?,escalated=? WHERE id=?").run(nowMs - age + 900000, nowMs - age + 900000, id);
    }
    store.close();
    // A request open but not overdue, of the agent whose button is used below: that button must leave it alone.
    const later = await api("send", { to: "fresh", subject: "Not yet due", body: "please", intent: "request", key: randomUUID() });
    if (later.status !== 200) throw Error("could not send the later request: " + JSON.stringify(later));

    await page.goto(url + "/settings?tab=activity");
    const panel = page.getByRole("region", { name: "Requests" });
    await panel.waitFor();
    // The summary comes first and says what needs the owner and how many requests are stale.
    const summary = panel.getByRole("status");
    await summary.getByText(/4 overdue/).waitFor();
    await summary.getByText(/3 stale/).waitFor();
    const order = await panel.evaluate(el => [...el.children].map(c => c.tagName + ":" + (c.getAttribute("role") || "")));
    if (order[0] !== "P:status") throw Error("the summary is not first: " + order.join(","));
    const table = panel.getByRole("table");
    await table.getByRole("link", {name: "Review the plan"}).waitFor();
    await panel.getByLabel("Inbox").selectOption("worker");
    await table.getByRole("link", {name: "Recent question"}).waitFor({state: "detached"});
    await table.getByRole("link", {name: "Approve the spec"}).waitFor();
    if (await table.getByRole("row").count() !== 3) throw Error("The inbox filter did not isolate the worker requests");
    if (shots) await page.screenshot({ path: path.join(shots, "activity-before-cleanup.png"), fullPage: true });
    // Refused before anything changed: the row says the result is unconfirmed and stays.
    const close = "**/api/desk/close-request";
    const refuse = route => route.fulfill({status: 503, contentType: "application/json", body: JSON.stringify({error: "lost for the test"})});
    await page.route(close, refuse);
    await table.getByRole("button", {name: "Resolve Review the plan"}).click();
    await table.getByRole("alert").filter({hasText: "unconfirmed"}).waitFor();
    await page.unroute(close);
    // Committed, then the answer is lost: the reloaded list must show the truth.
    await page.route(close, async route => { await route.fetch(); await refuse(route); });
    await table.getByRole("button", {name: "Resolve Review the plan"}).click();
    await panel.getByRole("alert").filter({hasText: "unconfirmed"}).waitFor();
    await table.getByRole("button", {name: "Resolve Review the plan"}).waitFor({state: "detached"});
    await page.unroute(close);
    await panel.getByLabel("Inbox").selectOption("");
    await summary.getByText(/3 overdue/).waitFor();
    await summary.getByText(/2 stale/).waitFor();
    // The cleanup: expire every stale request, with a confirmation that says how many.
    await panel.getByRole("button", { name: "Bulk expire stale requests" }).click();
    await panel.getByText(/This closes 2 requests/).waitFor();
    await panel.getByRole("button", { name: "Confirm", exact: true }).click();
    await summary.getByText(/1 overdue/).waitFor();
    await summary.getByText(/0 stale/).waitFor();
    await page.getByRole("link", { name: "Old question" }).waitFor({ state: "detached" });
    if (shots) await page.screenshot({ path: path.join(shots, "activity-after-cleanup.png"), fullPage: true });
    // The agent's button closes exactly the overdue requests it lists, after saying so.
    await panel.getByLabel("Inbox").selectOption("fresh");
    await panel.getByRole("button", {name: "Expire 1 request for fresh"}).click();
    await panel.getByText(/This closes the 1 overdue request for fresh/).waitFor();
    await panel.getByRole("button", {name: "Confirm", exact: true}).click();
    await summary.getByText(/0 overdue/).waitFor();
    await summary.getByText(/1 pending/).waitFor();
    const check = new DatabaseSync(path.join(data, "console.sqlite"));
    const kept = check.prepare("SELECT state FROM mail_receipts WHERE id=?").get(later.body.id);
    check.close();
    if (kept.state !== "pending") throw Error("the request that was not overdue is " + kept.state);
    const paginationIds = [];
    for (let i = 0; i < 21; i++) {
      const sent = await api("send", {to: "worker", subject: "Pagination fixture " + i, body: "please", intent: "request", key: randomUUID()});
      if (sent.status !== 200) throw Error("Could not create pagination fixture");
      paginationIds.push(sent.body.id);
    }
    const pagingStore = new DatabaseSync(path.join(data, "console.sqlite"));
    const markOverdue = pagingStore.prepare("UPDATE mail_receipts SET due=?,escalated=? WHERE id=?");
    paginationIds.forEach((id, index) => markOverdue.run(nowMs - day + index, nowMs - day + index, id));
    // Put a second inbox beyond the old 500-row cutoff. Seed the extra rows in one transaction.
    const addMessage = pagingStore.prepare("INSERT INTO messages(id,sender,subject,created_at,bytes,body) VALUES(?,'owner',?,?,0,x'')");
    const addReceipt = pagingStore.prepare("INSERT INTO mail_receipts(id,seat,state,due,escalated) VALUES(?,?,'pending',?,?)");
    pagingStore.exec("BEGIN");
    for (let i = 21; i <= 500; i++) {
      const id = randomUUID(), due = nowMs - day + i;
      addMessage.run(id, "Pagination fixture " + i, nowMs);
      addReceipt.run(id, i === 500 ? "zz-overdue" : "worker", due, due);
    }
    pagingStore.exec("COMMIT");
    pagingStore.close();
    await page.reload();
    const pages = panel.getByRole("navigation", {name: "Overdue request pages"});
    await pages.getByText("Page 1 of 26").waitFor();
    await panel.getByLabel("Inbox").selectOption("zz-overdue");
    await table.getByRole("link", {name: "Pagination fixture 500", exact: true}).waitFor();
    if (await table.getByRole("row").count() !== 2) throw Error("The filter did not find the inbox beyond the first batch");
    await panel.getByLabel("Inbox").selectOption("");
    await pages.getByText("Page 1 of 26").waitFor();
    await pages.getByRole("button", {name: "Next"}).click();
    await table.getByRole("link", {name: "Pagination fixture 20"}).waitFor();
    // Hold back the server's final batch, wherever its size puts the first page of it.
    const batchSize = await page.evaluate(async () => (await (await fetch("/api/desk/overdue-requests?seat=&batch=0")).json()).batchSize);
    const lastBatch = Math.floor(500 / batchSize), boundary = lastBatch * batchSize / 20 + 1;
    const next = async number => {
      await pages.getByRole("button", {name: "Next"}).click();
      await pages.getByText("Page " + number + " of 26", {exact: true}).waitFor();
    };
    for (let number = 3; number < boundary; number++) await next(number);
    // Keep the pager available while the browser fetches the final batch.
    const releaseBatch = Promise.withResolvers();
    await page.route(new RegExp("/api/desk/overdue-requests\\?seat=&batch=" + lastBatch + "$"), async route => {
      await releaseBatch.promise;
      await route.continue();
    });
    try {
      await pages.getByRole("button", {name: "Next"}).click();
      await panel.getByText("Loading overdue requests…", {exact: true}).waitFor();
      await pages.getByText("Page " + boundary + " of 26", {exact: true}).waitFor();
      if (!await pages.getByRole("button", {name: "Previous"}).isEnabled()) throw Error("Could not page back while the final batch loads");
    } finally {
      releaseBatch.resolve();
    }
    for (let number = boundary + 1; number <= 26; number++) await next(number);
    await table.getByRole("link", {name: "Pagination fixture 500", exact: true}).waitFor();
    if (await table.getByRole("row").count() !== 2) throw Error("The final page should contain one request");
    await table.getByRole("button", {name: "Resolve Pagination fixture 500", exact: true}).click();
    await pages.getByText("Page 25 of 25", {exact: true}).waitFor();
    await table.getByRole("link", {name: "Pagination fixture 499", exact: true}).waitFor();
    // Listener check-ins reach the open page without a reload, and a seat that stopped checking in turns Offline.
    const report = async (name, mode) => {
      const r = await fetch(url + "/api/agent/listener", { method: "POST", body: JSON.stringify({ mode }),
        headers: { "Content-Type": "application/json", Origin: url, Authorization: "Bearer " + tokens[name] } });
      if (r.status !== 200) throw Error("listener report for " + name + ": " + r.status);
    };
    // The browser's clock runs ten minutes ahead from here: a check's age must come from the server's.
    await page.evaluate(() => { const real = Date.now; Date.now = () => real() + 600000; });
    await report("worker", "available");
    await report("fresh", "available");
    await page.getByText("Seat listener checks").click();
    const slow = { timeout: 70000 };
    await page.getByText(/^worker · available · /).waitFor(slow);
    await page.getByText(/^fresh · available · /).waitFor(slow);
    await report("fresh", "busy");
    const aged = new DatabaseSync(path.join(data, "console.sqlite"));
    aged.prepare("UPDATE listener_checks SET at=? WHERE seat='worker'").run(Date.now() - 600000);
    aged.close();
    await page.getByText(/^fresh · busy · /).waitFor(slow);
    await page.getByText(/^worker · Offline · /).waitFor(slow);
    if (shots) await page.screenshot({ path: path.join(shots, "activity-listener-checks.png"), fullPage: true });
    // The listener-and-delivery lines stay on the page, and a mobile width does not overflow.
    await page.setViewportSize({ width: 390, height: 844 });
    if (await page.evaluate(() => document.documentElement.scrollWidth > innerWidth)) throw Error("the activity page overflows at 390 px");
    console.log("PASS: Activity settings summary, filtered and paginated overdue requests, resolve, expire with confirmation, live listener status");
  } finally {
    try {
      if (browser) await browser.close();
    } finally {
      let forced;
      try {
        if (proc) {
          if (proc.exitCode === null && proc.signalCode === null) proc.kill();
          forced = setTimeout(() => proc.kill("SIGKILL"), 10000);
          await exited;
        }
      } finally {
        clearTimeout(forced);
        fs.rmSync(dir, { recursive: true, force: true });
      }
    }
  }
})().catch(error => { console.error(error); process.exit(1); });
