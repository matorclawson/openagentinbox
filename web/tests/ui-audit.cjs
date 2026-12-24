// Run on ENG-UK against the built fixture used by make verify-web:
// INBOX_AUDIT_DIR=/absolute/new/output node web/tests/ui-audit.cjs /absolute/path/to/build/openagentinboxd
// Uses disposable data and masks pairing tokens. Some service states are deliberately mocked.
const { chromium } = require("playwright-core");
const { auditOpenPassword } = require("./ui-audit-openpassword.cjs");
const fs = require("node:fs"),
  child = require("node:child_process"),
  path = require("node:path"),
  os = require("node:os");
const { randomUUID } = require("node:crypto");
const { once } = require("node:events");
const { createServer } = require("node:net");
const { setTimeout: delay } = require("node:timers/promises");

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

async function waitForFixture(url, instance, processError) {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const startError = processError();
    if (startError) throw startError;
    const response = await fetch(url + "/api/health", {
      redirect: "error",
      signal: AbortSignal.timeout(500),
    }).catch(() => null);
    if (response) {
      if (!response.ok) throw Error("Browser fixture health returned HTTP " + response.status);
      const health = await response.json();
      if (health.product !== "openagentinbox" || health.instance !== instance || health.setup !== true) {
        throw Error("Browser fixture listener identity or fresh setup state did not match");
      }
      const exitError = processError();
      if (exitError) throw exitError;
      return;
    }
    await delay(100);
  }
  throw Error("Timed out waiting for the browser fixture daemon");
}

async function auditPaging(page, url, output) {
  await page.goto(url + "/agents?tab=add");
  await page.getByLabel("Agent names", { exact: true }).fill("paging-fixture");
  await page.getByLabel("Where it runs", { exact: true }).selectOption({
    label: "Somewhere without a paired CLI: give me a token",
  });
  await page.getByRole("button", { name: "Add agent", exact: true }).click();
  const token = (await page.getByLabel("Token for paging-fixture", { exact: true }).textContent()).trim();
  const send = async (subject, replyTo) => {
    const response = await page.request.post(url + "/api/agent/send", {
      headers: { Authorization: "Bearer " + token },
      data: { to: "operator", subject, body: "Disposable pagination fixture.", replyTo, key: randomUUID() },
    });
    if (!response.ok()) throw Error("Could not seed pagination fixture: HTTP " + response.status());
    return (await response.json()).id;
  };
  const start = String(Date.now() - 60000);
  const rootResponse = await page.request.post(url + "/api/desk/send", {
    headers: { Origin: url },
    data: { to: "paging-fixture", subject: "Dispatch timeline root", body: "Disposable pagination fixture.", key: randomUUID() },
  });
  if (!rootResponse.ok()) throw Error("Could not seed the timeline root: HTTP " + rootResponse.status());
  const { id: root } = await rootResponse.json();
  for (let number = 1; number <= 41; number++) {
    await send("Cursor sample " + number);
    if (number <= 40) await send("Dispatch timeline reply " + number, root);
  }

  for (let number = 1; number <= 41; number++) {
    const incoming = await page.request.post(url + "/api/agent/send", {
      headers: { Authorization: "Bearer " + token },
      data: { to: "operator", subject: "Pending sample " + number, body: "Disposable request.",
        intent: "request", key: randomUUID() },
    });
    if (!incoming.ok()) throw Error("Could not seed request pagination: HTTP " + incoming.status());
    const outgoing = await page.request.post(url + "/api/desk/send", {
      headers: { Origin: url },
      data: { to: "paging-fixture", subject: "Sent sample " + number, body: "Disposable sent mail.", key: randomUUID() },
    });
    if (!outgoing.ok()) throw Error("Could not seed sent pagination: HTTP " + outgoing.status());
  }

  const searchURL = url + "/inboxes/operator?q=Cursor+sample";
  const conversationPath = "/inboxes/operator/threads/" + root;
  const timelineURL = (zoom, from = start, cursor) => url + conversationPath + "/timeline?" +
    new URLSearchParams({ zoom, start: from, ...cursor });
  const mailboxSubjects = page.locator(".post-list .post-main strong");
  const oldestMail = mailboxSubjects.filter({ hasText: /^Cursor sample 1$/ });
  const newestMail = mailboxSubjects.filter({ hasText: /^Cursor sample 41$/ });
  const oldestPost = page.getByRole("button", { name: /Dispatch timeline root/ });
  const newestPost = page.getByRole("button", { name: /Dispatch timeline reply 40/ });
  const older = page.getByRole("button", { name: "← Older", exact: true });
  const newer = page.getByRole("button", { name: "Newer →", exact: true });
  const postBody = page.locator(".message-markdown").getByText("Disposable pagination fixture.", { exact: true });

  async function verifySavedPage(target, present, absent, expected) {
    async function checkTimelineResponse() {
      const query = new URL(target).searchParams;
      const response = await page.waitForResponse(candidate => {
        const requested = new URL(candidate.url());
        return requested.pathname === "/api/desk/threads/" + root &&
          ["zoom", "start", "before", "after"].every(key =>
            (requested.searchParams.get(key) || "") === (query.get(key) || ""));
      });
      if (!response.ok()) throw Error("Timeline request failed: HTTP " + response.status());
      const { rows, buckets } = await response.json();
      if (JSON.stringify(rows.map(row => row.id)) !== JSON.stringify(expected.ids) ||
          buckets.length !== expected.buckets) {
        throw Error("Unexpected timeline rows at the window boundary: " + target);
      }
    }
    await page.evaluate(() => fetch("/api/logout", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" }));
    await page.goto(target);
    await page.getByRole("heading", { name: "Welcome back" }).waitFor();
    await page.getByLabel("Username").fill("Rod");
    await page.getByLabel("Password", { exact: false }).fill("disposable-test-only");
    for (const stage of ["sign-in", "reload"]) {
      const checked = expected && checkTimelineResponse();
      await Promise.all([
        checked,
        stage === "sign-in"
          ? page.getByRole("button", { name: "Sign in", exact: true }).click()
          : page.reload(),
      ]);
      await present.waitFor();
      if (page.url() !== target || await absent.isVisible()) {
        throw Error("Incorrect pagination destination or rows after " + stage + ": " + target);
      }
    }
  }

  for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: color });
    const capture = name => page.screenshot({ path: path.join(output, `${name}-${width}-${color}.png`), fullPage: true });

    await page.goto(searchURL);
    await newestMail.waitFor();
    await page.getByRole("button", { name: "Load older messages", exact: true }).press("Enter");
    await oldestMail.waitFor();
    const olderSearch = new URL(page.url());
    if (!/^\d+$/.test(olderSearch.searchParams.get("before")) || olderSearch.searchParams.get("q") !== "Cursor sample") {
      throw Error("Older mailbox search lost its sequence cursor or query");
    }
    await verifySavedPage(olderSearch.href, oldestMail, newestMail);
    await capture("110-mailbox-search-older");
    await page.getByRole("button", { name: "Back to newest", exact: true }).press("Enter");
    await newestMail.waitFor();
    if (page.url() !== searchURL || await oldestMail.isVisible()) throw Error("Back to newest did not restore the first search page");

    for (const fixture of [
      { route: "/inboxes/operator?view=requests&q=Pending+sample", prefix: "Pending sample", filter: "requests" },
      { route: "/inboxes/operator/sent?q=Sent+sample", prefix: "Sent sample", filter: null },
    ]) {
      const first = mailboxSubjects.filter({ hasText: new RegExp("^" + fixture.prefix + " 1$") });
      const last = mailboxSubjects.filter({ hasText: new RegExp("^" + fixture.prefix + " 41$") });
      await page.goto(url + fixture.route);
      await last.waitFor();
      await page.getByRole("button", { name: "Load older messages", exact: true }).press("Enter");
      await first.waitFor();
      const saved = new URL(page.url());
      if (!/^\d+$/.test(saved.searchParams.get("before")) ||
          saved.searchParams.get("q") !== fixture.prefix ||
          saved.searchParams.get("view") !== fixture.filter) {
        throw Error("Filtered pagination lost its query, cursor, or request filter");
      }
      await verifySavedPage(saved.href, first, last);
      await page.getByRole("button", { name: "Back to newest", exact: true }).press("Enter");
      await last.waitFor();
      const newest = new URL(page.url());
      const expected = new URL(url + fixture.route);
      if (newest.pathname !== expected.pathname || newest.searchParams.get("q") !== fixture.prefix ||
          newest.searchParams.get("view") !== fixture.filter || newest.searchParams.has("before") ||
          await first.isVisible()) {
        throw Error("Filtered pagination did not restore the newest page");
      }
      console.log("Filtered pagination preserved rows across sign-in and reload", fixture.route, width, color);
    }

    await page.goto(timelineURL("hour"));
    await newestPost.waitFor();
    await older.press("Enter");
    await oldestPost.waitFor();
    const olderTimeline = new URL(page.url());
    if (!/^\d+\.\d+$/.test(olderTimeline.searchParams.get("before")) ||
        olderTimeline.searchParams.get("zoom") !== "hour" || olderTimeline.searchParams.get("start") !== start) {
      throw Error("Older timeline lost its time cursor or window");
    }
    await verifySavedPage(olderTimeline.href, oldestPost, newestPost);
    const oldestQuery = new URLSearchParams(olderTimeline.search);
    oldestQuery.set("box", "operator");
    const oldestResponse = await page.request.get(url + "/api/desk/threads/" + root + "?" + oldestQuery);
    if (!oldestResponse.ok()) throw Error("Could not read the oldest timeline row");
    const { rows } = await oldestResponse.json();
    const rootRow = rows.find(row => row.id === root);
    if (!rootRow || !Number.isSafeInteger(rootRow.sent_ms) || !/^\d+$/.test(rootRow.position)) {
      throw Error("Missing timeline root time or position");
    }
    await postBody.waitFor();
    await capture("111-hour-timeline-older");
    await newer.press("Enter");
    await newestPost.waitFor();
    const newerTimeline = new URL(page.url());
    if (!/^\d+\.\d+$/.test(newerTimeline.searchParams.get("after")) ||
        newerTimeline.searchParams.get("zoom") !== "hour" || newerTimeline.searchParams.get("start") !== start ||
        await oldestPost.isVisible()) {
      throw Error("Newer timeline did not restore the newest rows within the hour window");
    }

    for (const zoom of ["hour", "band", "day", "week", "calendar-month"]) {
      await verifySavedPage(timelineURL(zoom), newestPost, oldestPost);
      await postBody.waitFor();
      console.log("Timeline window retained rows across sign-in and reload", zoom, width, color);
    }
    await verifySavedPage(timelineURL("month"), newestPost, oldestPost);
    await postBody.waitFor();
    await capture("112-month-timeline");

    const ms = rootRow.sent_ms;
    const emptyPeriod = page.getByRole("heading", { name: "No messages in this period", exact: true });
    const justAfterRoot = ms + "." + (BigInt(rootRow.position) + 1n);
    await verifySavedPage(timelineURL("hour", ms, { before: justAfterRoot }), oldestPost, newestPost, { ids: [root], buckets: 12 });
    await postBody.waitFor();
    await capture("115-hour-timeline-includes-start");
    await verifySavedPage(timelineURL("hour", ms - 3600000), emptyPeriod, oldestPost, { ids: [], buckets: 12 });
    await capture("116-hour-timeline-excludes-end");
    const rootDate = new Date(ms);
    const monthStart = Date.UTC(rootDate.getUTCFullYear(), rootDate.getUTCMonth(), 1);
    for (const zoom of ["week", "calendar-month"]) {
      await verifySavedPage(timelineURL(zoom, monthStart - 1), emptyPeriod, oldestPost, { ids: [], buckets: 1 });
    }
    console.log("Saved hour included its exact start and excluded its exact end; week and calendar month ended at UTC rollover", width, color);
    console.log("Mailbox and timeline pagination retained rows and URLs after sign-in and reload", width, color,
      "window path", olderTimeline.pathname, "breadcrumb", JSON.stringify(await page.locator(".desk > header").innerText()));
  }
}

(async () => {
  const daemon = process.argv[2];
  if (!daemon || !path.isAbsolute(daemon)) throw Error("Supply the absolute path of the built fixture daemon");
  const arch = process.arch === "x64" ? "amd64" : process.arch;
  const native = path.resolve(__dirname, "../../dist/ui/clients", process.platform + "-" + arch);
  fs.accessSync(daemon, fs.constants.X_OK);
  fs.accessSync(native, fs.constants.X_OK);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oai-browser-"));
  const fixtureEnv = { HOME: dir, TMPDIR: dir, PATH: "/usr/bin:/bin" };
  let proc, closed, spawnError, browser, context;
  try {
    const port = await freePort();
    const url = "http://" + host + ":" + port;
    // The reservation is released before spawning. A fresh instance ID rejects a
    // different listener if another process acquires the port in that interval.
    const instance = randomUUID();
    proc = child.spawn(daemon, ["serve"], {
      env: {
        ...fixtureEnv,
        INBOX_LISTEN: host,
        INBOX_ORIGIN: url,
        INBOX_PORT: String(port),
        INBOX_UI: path.resolve(__dirname, "../out"),
        INBOX_DATA: dir,
        INBOX_DEPLOY_INSTANCE: instance,
      },
      stdio: ["ignore", "inherit", "inherit"],
    });
    closed = new Promise(resolve => proc.once("close", resolve));
    proc.once("error", error => { spawnError = error; });
    await waitForFixture(url, instance, () => {
      if (spawnError) return spawnError;
      if (proc.exitCode !== null || proc.signalCode !== null) {
        return Error("Browser fixture daemon exited: " + (proc.exitCode ?? proc.signalCode));
      }
    });
    const chromePath = process.env.CHROME_PATH || "/Applications/Google Chrome.app";
    const executablePath = chromePath?.endsWith(".app")
      ? path.join(chromePath, "Contents", "MacOS", "Google Chrome")
      : chromePath;
    const launchOptions = {
      executablePath,
      env: fixtureEnv,
      ...(process.platform === "linux" ? {
        args: ["--no-sandbox", "--disable-dev-shm-usage", "--no-zygote", "--single-process"],
      } : {}),
    };
    browser = await chromium.launch(launchOptions);
    context = await browser.newContext({
      viewport: { width: 1200, height: 800 },
    });
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    page.on("pageerror", console.error);
    const output = process.env.INBOX_AUDIT_DIR;
    if (!output) throw Error("Set INBOX_AUDIT_DIR");
    fs.mkdirSync(output);
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900});
      await page.emulateMedia({colorScheme:color});
      await page.goto(url);
      await page.getByLabel("Setup code").waitFor();
      await page.screenshot({path:path.join(output,`12-setup-${width}-${color}.png`),fullPage:true});
      await page.getByText("Connect an OpenPassword account",{exact:true}).click();
      await page.screenshot({path:path.join(output,`31-openpassword-setup-${width}-${color}.png`),fullPage:true});
    }
    await page.goto(url);
    await page
      .getByLabel("Setup code")
      .fill(fs.readFileSync(path.join(dir, "setup-code"), "utf8"));
    await page.getByLabel("Username").fill("Rod");
    await page
      .getByLabel("Password", { exact: false })
      .fill("disposable-test-only");
    await page.getByRole("button", { name: "Create account" }).click();
    await page.getByRole("button", { name: "Add your first agent" }).waitFor();
    const routes = [
      ["01-inbox-empty", "/inboxes/operator"], ["02-sent-empty", "/inboxes/operator/sent"],
      ["03-compose", "/compose"], ["04-agents", "/agents"],
      ["05-add-agent", "/agents?tab=add"], ["06-agent-settings", "/agents?tab=settings"],
      ["07-settings-general", "/settings"], ["08-settings-updates", "/settings?tab=updates"],
      ["09-settings-mail", "/settings?tab=mail"], ["10-settings-activity", "/settings?tab=activity"],
    ];
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900});
      await page.emulateMedia({colorScheme:color});
      for (const [name, route] of routes) {
        await page.goto(url+route);
        await page.waitForLoadState("networkidle");
        await page.screenshot({path:path.join(output,`${name}-${width}-${color}.png`),fullPage:true});
      }
      if (width === 390) continue; // Narrow navigation requires a separate capture.
      await page.goto(url+"/inboxes/operator");
      await page.getByRole("button",{name:/Find an inbox/}).click();
      await page.getByRole("dialog",{name:"Switch inbox"}).waitFor();
      await page.screenshot({path:path.join(output,`11-inbox-switcher-${width}-${color}.png`),fullPage:true});
      await page.keyboard.press("Escape");
    }
    await page.goto(url+"/agents?tab=add");
    await page.getByLabel("Agent names",{exact:true}).fill("research");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    await page.getByText("Created research.",{exact:true}).waitFor();
    const token=(await page.getByLabel("Token for research",{exact:true}).textContent()).trim();

    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.goto(url + "/agents?tab=add");
      await page.getByLabel("Agent names", { exact: true }).fill("research");
      await page.getByRole("alert").getByText("Already taken: research", { exact: true }).waitFor();
      if (await page.getByRole("button", { name: "Add agent", exact: true }).isEnabled()) {
        throw Error("Already-taken agent name did not disable creation");
      }
      await page.screenshot({ path: path.join(output, `100-agent-name-taken-${width}-${color}.png`), fullPage: true });
    }

    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.goto(url + "/agents?tab=add");
      const first = `partial-${width}-${color}-first`;
      const second = `partial-${width}-${color}-second`;
      const failSecond = async route => {
        if (route.request().method() === "POST" && route.request().postDataJSON().name === second) {
          await route.fulfill({ status: 503, json: { error: "Creation unavailable (fixture)" } });
        } else {
          await route.continue();
        }
      };
      await page.route("**/api/desk/agents", failSecond);
      await page.getByLabel("Agent names", { exact: true }).fill(first + ", " + second);
      await page.getByRole("button", { name: "Add 2 agents", exact: true }).click();
      await page.getByRole("alert").getByText(second + ": Creation unavailable (fixture) (1 agent before it created)", { exact: true }).waitFor();
      await page.getByRole("group", { name: "New token for " + first }).waitFor();
      if (await page.getByLabel("Agent names", { exact: true }).inputValue() !== second) {
        throw Error("Uncreated name was not retained after partial creation");
      }
      await page.screenshot({
        path: path.join(output, `101-partial-agent-creation-${width}-${color}.png`),
        fullPage: true,
        mask: [page.locator(".issued-credential pre")],
      });
      await page.unroute("**/api/desk/agents", failSecond);
      await page.getByRole("button", { name: "Add agent", exact: true }).click();
      await page.getByText("Created " + second + ".", { exact: true }).waitFor();
      console.log("Partial agent creation retained token and remaining name; retry succeeded", width, color);
    }
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900});
      await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/compose");
      await page.getByLabel("To",{exact:true}).fill("rese");
      await page.getByRole("list",{name:"Matching recipients"}).getByRole("button",{name:"research",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`94-compose-recipient-match-${width}-${color}.png`),fullPage:true});
      await page.getByLabel("To",{exact:true}).fill("no-such-fixture-recipient");
      await page.getByText("No matching inboxes",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`95-compose-recipient-no-match-${width}-${color}.png`),fullPage:true});
    }
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      for (const query of ["research", "rese"]) {
        await page.goto(url + "/compose");
        const recipient = page.getByLabel("To", { exact: true });
        await recipient.fill(query);
        await recipient.press("Enter");
        await page.getByRole("button", { name: "Remove research", exact: true }).waitFor();
        if (await recipient.inputValue() !== "") throw Error("Selected recipient left search text");
        console.log("Recipient Enter selected research", width, query);
      }
      await page.goto(url + "/compose");
      const recipient = page.getByLabel("To", { exact: true });
      await recipient.fill("partial-");
      const results = page.getByRole("list", { name: "Matching recipients" }).getByRole("button");
      const count = await results.count();
      if (count < 2) throw Error("Ambiguous recipient fixture has fewer than two matches");
      await recipient.press("Enter");
      const selected = await page.getByRole("button", { name: /^Remove / }).count();
      const afterEnter = await recipient.inputValue();
      await recipient.press("Escape");
      console.log("Ambiguous recipient", width, "matches", count, "selected", selected,
        "after Enter", JSON.stringify(afterEnter), "after Escape", JSON.stringify(await recipient.inputValue()));
    }
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto(url + "/compose");
      await page.getByLabel("To", { exact: true }).fill("research");
      await page.getByRole("button", { name: "research", exact: true }).click();
      await page.getByLabel("Subject", { exact: true }).fill("Keyboard send " + width);
      const messageInput = page.getByLabel("Message", { exact: true });
      await messageInput.fill("");
      await messageInput.pressSequentially("Where / why?");
      if (await messageInput.inputValue() !== "Where / why?" || await page.getByRole("dialog").count()) {
        throw Error("Compose input shortcuts interrupted text entry");
      }
      const response = page.waitForResponse(result =>
        new URL(result.url()).pathname === "/api/desk/send" && result.request().method() === "POST"
      );
      await messageInput.press("ControlOrMeta+Enter");
      if (!(await response).ok()) throw Error("Keyboard send failed");
      await page.getByText("Message sent.", { exact: true }).waitFor();
      console.log("Compose slash and question entered as text; keyboard send succeeded", width);
    }
    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.goto(url + "/compose");
      await page.getByLabel("To", { exact: true }).fill("research");
      await page.getByRole("button", { name: "research", exact: true }).click();
      const subject = `Retry fixture ${width} ${color}`;
      const body = "Retain this draft after the injected send failure.";
      await page.getByLabel("Subject", { exact: true }).fill(subject);
      await page.getByLabel("Message", { exact: true }).fill(body);
      let firstKey;
      const rejectSend = async route => {
        firstKey = route.request().postDataJSON().key;
        await route.fulfill({ status: 503, json: { error: "Send unavailable (fixture)" } });
      };
      await page.route("**/api/desk/send", rejectSend);
      await page.getByRole("button", { name: "Send message", exact: true }).click();
      await page.getByRole("alert").getByText("Send unavailable (fixture)", { exact: true }).waitFor();
      if (await page.getByLabel("Subject", { exact: true }).inputValue() !== subject ||
          await page.getByLabel("Message", { exact: true }).inputValue() !== body) {
        throw Error("Compose draft was lost after the injected send failure");
      }
      await page.screenshot({ path: path.join(output, `99-compose-send-failed-${width}-${color}.png`), fullPage: true });
      await page.unroute("**/api/desk/send", rejectSend);
      const retry = page.waitForResponse(response =>
        new URL(response.url()).pathname === "/api/desk/send" && response.request().method() === "POST"
      );
      await page.getByRole("button", { name: "Send message", exact: true }).click();
      const response = await retry;
      if (!response.ok() || !firstKey || response.request().postDataJSON().key !== firstKey) {
        throw Error("Compose retry failed or changed its submission key");
      }
      await page.getByText("Message sent.", { exact: true }).waitFor();
      console.log("Compose send failure retained draft and retry succeeded", width, color);
    }
    await page.goto(url+"/compose");
    await page.getByLabel("To",{exact:true}).fill("research");
    await page.getByRole("button",{name:"research",exact:true}).click();
    await page.getByText("Request",{exact:true}).click();
    await page.getByLabel("Subject",{exact:true}).fill("Weekly reading list");
    await page.getByLabel("Message",{exact:true}).fill("Please share the three papers you recommend.");
    await page.getByRole("button",{name:"Send message",exact:true}).click();
    await page.getByText("Message sent.",{exact:true}).waitFor();
    await page.goto(url+"/inboxes/research");
    await page.getByText("Weekly reading list",{exact:true}).first().click();
    await page.getByRole("heading",{name:"Weekly reading list",exact:true}).waitFor();
    const message=page.url();
    const messageId=new URL(message).pathname.split("/").pop();
    const sentReply=await page.evaluate(async ({token,messageId,key})=>{
      const r=await fetch("/api/agent/send",{method:"POST",headers:{"Content-Type":"application/json",Authorization:"Bearer "+token},body:JSON.stringify({to:"operator",subject:"Reading list reply",body:"Here are the papers I recommend.",replyTo:messageId,key})});
      if(!r.ok) throw Error("Agent reply failed: "+r.status);
      return r.json();
    },{token,messageId,key:randomUUID()});
    if(!sentReply.id) throw Error("No reply ID");
    await page.getByRole("link",{name:"View conversation",exact:true}).click();
    await page.getByRole("heading",{name:"Weekly reading list",exact:true}).waitFor();
    const conversation=page.url();
    await page.goto(url+"/settings?tab=mail");
    await page.getByLabel("Email domain",{exact:true}).fill("agents.example.com");
    await page.getByLabel("Public IP of your mail server",{exact:true}).fill("192.0.2.1");
    await page.getByRole("button",{name:"Save domain",exact:true}).click();
    await page.getByText("Domain settings saved.",{exact:true}).waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900});
      await page.emulateMedia({colorScheme:color});
      await page.goto(message);
      await page.getByRole("heading",{name:"Weekly reading list",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`13-message-${width}-${color}.png`),fullPage:true});
      await page.getByText("Delivery details",{exact:true}).click();
      await page.screenshot({path:path.join(output,`15-message-delivery-${width}-${color}.png`),fullPage:true});
      await page.goto(conversation);
      await page.getByRole("heading",{name:"Weekly reading list",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`14-conversation-${width}-${color}.png`),fullPage:true});
      await page.getByText("Delivery & share",{exact:true}).click();
      await page.screenshot({path:path.join(output,`16-conversation-delivery-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/agents?tab=settings");
      await page.getByLabel("Agent to revoke",{exact:true}).selectOption("research");
      await page.getByRole("button",{name:"Revoke agent…",exact:true}).click();
      await page.getByRole("group",{name:"Confirm: Revoke agent…"}).waitFor();
      await page.screenshot({path:path.join(output,`17-revoke-confirm-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/agents?tab=add");
      await page.getByLabel("Agent names",{exact:true}).fill("Invalid_Name");
      await page.getByText("Not a valid name: Invalid_Name",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`18-agent-validation-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/inboxes/operator");
      await page.getByText("Reading list reply",{exact:true}).first().click();
      await page.getByLabel("Reply",{exact:true}).waitFor();
      await page.getByRole("heading",{name:"Weekly reading list",exact:true}).waitFor();
      await page.getByText("Here are the papers I recommend.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`27-conversation-reply-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/compose");
      await page.getByLabel("Subject",{exact:true}).fill("Test subject");
      await page.getByLabel("Message",{exact:true}).fill("Test body");
      await page.getByRole("button",{name:"Send message",exact:true}).click();
      await page.getByText("Choose each recipient from the search results.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`32-compose-validation-${width}-${color}.png`),fullPage:true});
      await page.getByRole("radio",{name:"Request",exact:true}).check();
      await page.getByLabel("Reply due (optional)").waitFor();
      await page.screenshot({path:path.join(output,`21-compose-request-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/inboxes/operator");
      await page.getByRole("button",{name:"Needs reply",exact:true}).click();
      await page.getByRole("heading",{name:"No requests awaiting a reply",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`33-requests-empty-${width}-${color}.png`),fullPage:true});
      await page.getByText("View options",{exact:true}).click();
      await page.screenshot({path:path.join(output,`34-view-options-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/settings?tab=mail");
      await page.getByText("Custom mail hostname and DKIM selector",{exact:true}).click();
      await page.screenshot({path:path.join(output,`22-mail-advanced-${width}-${color}.png`),fullPage:true});
      await page.getByRole("heading",{name:"2. Connect your mail server"}).waitFor();
      await page.screenshot({path:path.join(output,`38-mail-domain-plan-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/agents?tab=add");
      const pair=page.locator("details").filter({has:page.getByText("Pair a CLI on a new machine",{exact:false})});
      if(await pair.getAttribute("open")===null) await pair.locator("summary").click();
      await page.screenshot({path:path.join(output,`28-cli-pairing-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/agents?tab=settings");
      await page.getByText("Rename inboxes from a roster",{exact:true}).click();
      await page.getByText("Revoke inbox access from a list",{exact:true}).click();
      await page.screenshot({path:path.join(output,`29-roster-tools-${width}-${color}.png`),fullPage:true});
      await page.getByLabel("Existing address and current seat name").fill("research research-renamed");
      await page.getByRole("button",{name:"Preview mappings"}).click();
      await page.getByText("Ready to apply.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`35-roster-preview-${width}-${color}.png`),fullPage:true});
      await page.getByLabel("Current addresses to revoke").fill("research");
      await page.getByRole("button",{name:"Preview revocation"}).click();
      await page.getByText("1 credentials selected.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`36-revoke-preview-${width}-${color}.png`),fullPage:true});
      await page.getByLabel("Agent",{exact:true}).selectOption("research");
      await page.getByRole("button",{name:"Replace token…",exact:true}).click();
      await page.getByRole("group",{name:"Confirm: Replace token…"}).waitFor();
      await page.screenshot({path:path.join(output,`23-replace-confirm-${width}-${color}.png`),fullPage:true});
      const replaceConfirm = page.getByRole("group", { name: "Confirm: Replace token…" });
      const focusAfterOpen = await page.evaluate(() => ({
        tag: document.activeElement?.tagName,
        text: document.activeElement?.textContent?.trim().slice(0, 60),
      }));
      await page.keyboard.press("Escape");
      const replaceAfterEscape = await replaceConfirm.isVisible();
      const cancelReplace = replaceConfirm.getByRole("button", { name: "Cancel", exact: true });
      await cancelReplace.focus();
      await page.keyboard.press("Enter");
      await replaceConfirm.waitFor({ state: "hidden" });
      await page.getByRole("button", { name: "Replace token…", exact: true }).waitFor();
      console.log("Replace confirmation", width, color, "focus after open", JSON.stringify(focusAfterOpen),
        "visible after Escape", replaceAfterEscape, "keyboard Cancel closed");

      for (const [selectName, buttonName] of [
        ["Agent", "Replace token…"],
        ["Agent to revoke", "Revoke agent…"],
      ]) {
        const select = page.getByLabel(selectName, { exact: true });
        await select.selectOption("research");
        await select.focus();
        await page.keyboard.press("Tab");
        const trigger = page.getByRole("button", { name: buttonName, exact: true });
        if (!await trigger.evaluate(element => element === document.activeElement)) {
          throw Error("Tab did not focus " + buttonName);
        }
        await page.keyboard.press("Enter");
        const confirm = page.getByRole("group", { name: "Confirm: " + buttonName });
        await confirm.waitFor();
        const openedFocus = await page.evaluate(() => ({
          tag: document.activeElement?.tagName,
          inside: !!document.activeElement?.closest('[role="group"]'),
        }));
        await page.keyboard.press("Tab");
        const tabFocus = await page.evaluate(() => ({
          tag: document.activeElement?.tagName,
          text: document.activeElement?.textContent?.trim().slice(0, 60),
          inside: !!document.activeElement?.closest('[role="group"]'),
        }));
        await confirm.getByRole("button", { name: "Cancel", exact: true }).focus();
        await page.keyboard.press("Enter");
        await confirm.waitFor({ state: "hidden" });
        console.log("Keyboard confirmation", width, color, buttonName,
          "focus after open", JSON.stringify(openedFocus), "after Tab", JSON.stringify(tabFocus));
      }

      const revokeList = page.locator("details").filter({
        has: page.getByText("Revoke inbox access from a list", { exact: true }),
      });
      await revokeList.locator("summary").focus();
      await page.keyboard.press("Escape");
      const previewAfterEscape = await page.getByText("1 credentials selected.", { exact: true }).isVisible();
      await page.keyboard.press("Enter");
      const previewAfterClose = await page.getByText("1 credentials selected.", { exact: true }).isVisible();
      await page.keyboard.press("Enter");
      const previewAfterReopen = await page.getByText("1 credentials selected.", { exact: true }).isVisible();
      console.log("Roster preview", width, color, "visible after Escape", previewAfterEscape,
        "after close", previewAfterClose, "after reopen", previewAfterReopen);
      await page.goto(url+"/inboxes/operator");
      await page.getByLabel("Search messages",{exact:true}).fill("unlikelyauditphrase");
      await page.getByRole("button",{name:"Search",exact:true}).click();
      await page.getByRole("heading",{name:"No matching messages",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`24-search-empty-${width}-${color}.png`),fullPage:true});
      if (width === 390) {
        await page.getByRole("button",{name:"Mailboxes",exact:true}).click();
        await page.screenshot({path:path.join(output,`19-mobile-nav-${width}-${color}.png`),fullPage:true});
        await page.keyboard.press("ControlOrMeta+k");
        await page.getByRole("dialog",{name:"Switch inbox"}).waitFor();
        await page.screenshot({path:path.join(output,`20-mobile-inbox-switcher-${width}-${color}.png`),fullPage:true});
        await page.keyboard.press("Escape");
        await page.getByRole("dialog",{name:"Switch inbox"}).waitFor({state:"hidden"});
      }
    }
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900});
      await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/inboxes/operator");
      await page.getByLabel("Search messages",{exact:true}).waitFor();
      await page.keyboard.press("ControlOrMeta+k");
      const switcher=page.getByRole("dialog",{name:"Switch inbox"});
      await switcher.getByLabel("Find an inbox").fill("no-such-fixture-inbox");
      await switcher.getByText("No matching inboxes.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`93-inbox-switcher-no-match-${width}-${color}.png`),fullPage:true});
      await page.keyboard.press("Escape");
      console.log("Switcher Escape with search text:",width,color,"open="+await switcher.isVisible(),"query="+JSON.stringify(await switcher.getByLabel("Find an inbox").inputValue()));
      if(await switcher.isVisible()) {
        await switcher.getByLabel("Find an inbox").fill("");
        await page.keyboard.press("Escape");
      }
      await switcher.waitFor({state:"hidden"});
    }
    await page.goto(url+"/agents?tab=add");
    await page.getByRole("button",{name:"Generate pairing token"}).click();
    const pairCode=await page.getByLabel("Pairing token",{exact:true}).inputValue();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.evaluate(()=>window.scrollTo(0,0));
      await delay(300);
      await page.screenshot({path:path.join(output,`39-cli-pair-token-${width}-${color}.png`),fullPage:true,animations:"disabled",mask:[page.getByLabel("Pairing token",{exact:true})]});
    }
    const login=child.spawnSync(native,["login",url],{env:fixtureEnv,input:pairCode+"\n",encoding:"utf8"});
    if(login.status!==0 || JSON.parse(login.stdout).status!=="paired")throw Error("CLI login failed");
    await page.getByText("CLI paired.",{exact:true}).waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/agents?tab=settings");
      await page.getByRole("heading",{name:/Paired CLIs/}).waitFor();
      await page.screenshot({path:path.join(output,`40-paired-cli-${width}-${color}.png`),fullPage:true});
    }
    await page.goto(url+"/agents?tab=add");
    await page.getByLabel("Where it runs",{exact:true}).selectOption({index:0});
    await page.getByLabel("Agent names",{exact:true}).fill("onboarding-demo");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    await page.getByText(/^Added onboarding-demo to /).waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.screenshot({path:path.join(output,`41-agent-onboarding-pending-${width}-${color}.png`),fullPage:true});
    }
    const onboard=child.spawnSync(native,["onboard",url],{env:fixtureEnv,encoding:"utf8"});
    if(onboard.status!==0||JSON.parse(onboard.stdout).status!=="verified")throw Error("CLI onboarding failed");
    await page.getByText(/CLI verified/).first().waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.evaluate(()=>window.scrollTo(0,0));
      await delay(300);
      await page.screenshot({path:path.join(output,`42-agent-onboarding-verified-${width}-${color}.png`),fullPage:true,animations:"disabled"});
    }
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/agents?tab=settings");
      await page.getByLabel("CLI to revoke",{exact:true}).selectOption({index:1});
      await page.getByRole("button",{name:"Revoke CLI…",exact:true}).click();
      await page.screenshot({path:path.join(output,`43-revoke-cli-confirm-${width}-${color}.png`),fullPage:true});
      const cliConfirm = page.getByRole("group", { name: "Confirm: Revoke CLI…" });
      await cliConfirm.waitFor();
      await page.keyboard.press("Escape");
      const afterEscape = await cliConfirm.isVisible();
      await cliConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await page.keyboard.press("Enter");
      await cliConfirm.waitFor({ state: "hidden" });
      const cliSelect = page.getByLabel("CLI to revoke", { exact: true });
      await cliSelect.focus();
      await page.keyboard.press("Tab");
      const trigger = page.getByRole("button", { name: "Revoke CLI…", exact: true });
      if (!await trigger.evaluate(element => element === document.activeElement)) {
        throw Error("Tab did not focus CLI revocation");
      }
      await page.keyboard.press("Enter");
      await cliConfirm.waitFor();
      const openedFocus = await page.evaluate(() => document.activeElement?.tagName);
      await page.keyboard.press("Tab");
      const nextFocus = await page.evaluate(() => ({
        text: document.activeElement?.textContent?.trim().slice(0, 60),
        inside: !!document.activeElement?.closest('[role="group"]'),
      }));
      await cliConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await page.keyboard.press("Enter");
      await cliConfirm.waitFor({ state: "hidden" });
      console.log("CLI confirmation", width, color, "visible after Escape", afterEscape,
        "keyboard opening focus", openedFocus, "next Tab", JSON.stringify(nextFocus), "Cancel closed");
    }
    const enrollToken=require("node:crypto").randomBytes(32).toString("base64url");
    const enrollment=await page.evaluate(async token=>{
      const r=await fetch("/api/agent/enroll",{method:"POST",headers:{"Content-Type":"application/json",Authorization:"Bearer "+token},body:JSON.stringify({name:"visiting-agent"})});
      if(!r.ok)throw Error("Enrollment failed: "+r.status);
      return r.json();
    },enrollToken);
    if(enrollment.status!=="pending")throw Error("Expected pending enrollment");
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/agents?tab=add");
      await page.getByLabel("Request from visiting-agent").waitFor();
      await page.screenshot({path:path.join(output,`44-enrollment-pending-${width}-${color}.png`),fullPage:true});
      await page.getByRole("button",{name:"Review all 1 requests",exact:true}).click();
      await page.getByRole("button",{name:"Approve 1",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`45-enrollment-review-${width}-${color}.png`),fullPage:true});
      await page.route("**/api/desk/email/setup", route=>route.fulfill({status:503,json:{error:"Mail setup unavailable (fixture)"}}));
      await page.goto(url+"/settings?tab=mail");
      await page.getByText("Mail setup unavailable (fixture)",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`46-mail-service-error-${width}-${color}.png`),fullPage:true});
      await page.unroute("**/api/desk/email/setup");
    }
    const secondToken=require("node:crypto").randomBytes(32).toString("base64url");
    await page.evaluate(async token=>{
      const r=await fetch("/api/agent/enroll",{method:"POST",headers:{"Content-Type":"application/json",Authorization:"Bearer "+token},body:JSON.stringify({name:"second-visitor"})});
      if(!r.ok)throw Error("Second enrollment failed: "+r.status);
    },secondToken);
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/agents?tab=add");
      await page.getByRole("button",{name:"Review all 2 requests",exact:true}).waitFor();
      await page.getByRole("button",{name:"Review all 2 requests",exact:true}).click();
      await page.screenshot({path:path.join(output,`47-enrollment-batch-${width}-${color}.png`),fullPage:true});
      await page.getByRole("button",{name:"Browse receipts",exact:true}).click();
      await page.getByLabel("Find a seat").waitFor();
      await page.screenshot({path:path.join(output,`48-onboarding-receipts-${width}-${color}.png`),fullPage:true});
      await page.route("**/api/desk/email/domains/agents.example.com/check", route=>route.fulfill({json:{records:[{Type:"TXT",Name:"_openagentinbox.agents.example.com",Value:"fixture-proof",Help:"Add this ownership record.",OK:false,Error:"Not found"},{Type:"A",Name:"mx.agents.example.com",Value:"192.0.2.1",Help:"Point this name to the server.",OK:true}]}}));
      await page.goto(url+"/settings?tab=mail");
      await page.getByRole("button",{name:"Check DNS",exact:true}).click();
      await page.getByText("DNS checked.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`49-dns-results-${width}-${color}.png`),fullPage:true});
      await page.unroute("**/api/desk/email/domains/agents.example.com/check");
    }
    await page.route("**/api/desk/accounts",async route=>{
      const response=await route.fetch(); const data=await response.json();
      await route.fulfill({response,json:{...data,operator_email_send:true,email_domain:"agents.example.com"}});
    });
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/compose");
      await page.getByLabel("To",{exact:true}).fill("reader@example.net");
      await page.getByLabel("To",{exact:true}).press("Enter");
      await page.getByRole("button",{name:"Attach file",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`50-external-compose-${width}-${color}.png`),fullPage:true});
      await page.locator('input[type="file"]').setInputFiles({name:"example.txt",mimeType:"text/plain",buffer:Buffer.from("Disposable attachment fixture")});
      await page.getByText("example.txt",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`51-external-attachment-${width}-${color}.png`),fullPage:true});
      await page.getByLabel("Subject", { exact: true }).fill("Attachment validation");
      await page.getByLabel("Message", { exact: true }).fill("Disposable draft");
      for (const [number, filename, size] of [
        ["104", "empty.txt", 0],
        ["105", "oversize.txt", 98305],
      ]) {
        await page.locator('input[type="file"]').setInputFiles({
          name: filename, mimeType: "text/plain", buffer: Buffer.alloc(size),
        });
        await page.getByRole("button", { name: "Send message", exact: true }).click();
        await page.getByRole("alert").getByText("Choose a file between 1 byte and 96 KiB.", { exact: true }).waitFor();
        if (await page.getByLabel("Message", { exact: true }).inputValue() !== "Disposable draft") {
          throw Error("Attachment validation lost the draft");
        }
        await page.screenshot({ path: path.join(output, `${number}-attachment-invalid-${width}-${color}.png`), fullPage: true });
      }

    }
    await page.unroute("**/api/desk/accounts");
    await page.goto(url+"/compose");
    for (const recipient of ["research","onboarding-demo"]) {
      await page.getByLabel("To",{exact:true}).fill(recipient);
      await page.getByLabel("To",{exact:true}).press("Enter");
      await page.getByRole("button",{name:"Remove "+recipient,exact:true}).waitFor();
    }
    await page.getByRole("radio",{name:"Request",exact:true}).check();
    await page.getByLabel("Subject",{exact:true}).fill("Group review");
    await page.getByLabel("Message",{exact:true}).fill("Please review the draft.");
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.screenshot({path:path.join(output,`52-multi-recipient-compose-${width}-${color}.png`),fullPage:true});
    }
    const delivered=page.waitForResponse(response=>response.url().includes("/api/desk/send") && response.request().method()==="POST");
    await page.getByRole("button",{name:"Send message",exact:true}).click();
    const deliveredResponse=await delivered;
    if(!deliveredResponse.ok())throw Error("Group send failed");
    const group=await deliveredResponse.json();
    if(!group.id)throw Error("Group send returned no ID");
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/messages/"+group.id);
      await page.getByText("Delivery details",{exact:true}).click();
      await page.getByRole("list",{name:"Recipient receipts",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`53-multi-recipient-receipts-${width}-${color}.png`),fullPage:true});
      await page.getByText("All 2 recipients",{exact:true}).click();
      await page.screenshot({path:path.join(output,`66-recipient-audience-${width}-${color}.png`),fullPage:true});
      await page.getByText("Share access",{exact:true}).click();
      await page.getByLabel("Grant read access to an agent").waitFor();
      await page.screenshot({path:path.join(output,`67-message-sharing-${width}-${color}.png`),fullPage:true});
    }
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      const timeline=new URL(conversation); timeline.pathname+="/timeline";
      timeline.search=new URLSearchParams({period:"day",start:String(Date.UTC(2024,1,1))});
      await page.goto(timeline.href);
      await page.getByRole("heading",{name:"No messages in this period",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`63-empty-timeline-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/messages/00000000-0000-4000-8000-000000000000");
      await page.getByText("Message unavailable.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`64-message-unavailable-${width}-${color}.png`),fullPage:true});
      await page.goto(url+"/inboxes/missing-fixture");
      await page.getByText("Unknown record",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`65-inbox-unavailable-${width}-${color}.png`),fullPage:true});
    }
    const incoming=await page.evaluate(async ({token,key})=>{
      const r=await fetch("/api/agent/send",{method:"POST",headers:{"Content-Type":"application/json",Authorization:"Bearer "+token},body:JSON.stringify({to:"operator",subject:"Please review",body:"Review requested.",intent:"request",key})});
      if(!r.ok)throw Error("Incoming request failed: "+r.status);
      return r.json();
    },{token,key:randomUUID()});
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/messages/"+incoming.id);
      await page.locator('select[name="action"]').waitFor();
      await page.screenshot({path:path.join(output,`72-incoming-request-${width}-${color}.png`),fullPage:true});
      await page.locator('select[name="action"]').selectOption("defer");
      await page.screenshot({path:path.join(output,`73-request-defer-${width}-${color}.png`),fullPage:true});
      await page.route("**/api/desk/message/"+incoming.id,async route=>{
        const response=await route.fetch(); const data=await response.json();
        await route.fulfill({response,json:{...data,trust:"external",src:"external:reader@example.net",body:"External email fixture.",original_available:true,email_status:"delivered"}});
      });
      await page.reload();
      await page.getByText("Internet email · Sender supplied by the email header.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`74-external-message-${width}-${color}.png`),fullPage:true});
      await page.unroute("**/api/desk/message/"+incoming.id);
      await page.route("**/api/desk/message/"+incoming.id,async route=>{
        const response=await route.fetch(); const data=await response.json();
        await route.fulfill({response,json:{...data,body:"Subject: Example\nPriority: p1\n\nMessage body fixture."}});
      });
      await page.reload();
      await page.getByText("Message headers",{exact:true}).click();
      await page.screenshot({path:path.join(output,`80-message-headers-${width}-${color}.png`),fullPage:true});
      await page.unroute("**/api/desk/message/"+incoming.id);
    }
    const requestOutcomes=[];
    for (const [action,state] of [["accept","accepted"],["defer","deferred"],["resolve","resolved"],["decline","declined"]]) {
      const item=await page.evaluate(async ({token,action,key})=>{
        const send=await fetch("/api/agent/send",{method:"POST",headers:{"Content-Type":"application/json",Authorization:"Bearer "+token},body:JSON.stringify({to:"operator",subject:"Request "+action,body:"Please review this request.",intent:"request",key})});
        if(!send.ok)throw Error("Request fixture send failed"); const item=await send.json();
        const changed=await fetch("/api/desk/request",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({id:item.id,action,until:action==="defer"?Date.now()+7200000:0})});
        if(!changed.ok)throw Error("Request fixture action failed: "+action); return item;
      },{token,action,key:randomUUID()});
      requestOutcomes.push({id:item.id,state});
    }
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      for (const [index,{id,state}] of requestOutcomes.entries()) {
        await page.goto(url+"/messages/"+id);
        await page.getByText(new RegExp("Request · "+state)).waitFor();
        await page.screenshot({path:path.join(output,`${String(81+index).padStart(2,"0")}-request-${state}-${width}-${color}.png`),fullPage:true});
      }
    }
    await page.goto(url+"/agents?tab=settings");
    await page.getByLabel("Agent to revoke",{exact:true}).selectOption("research");
    await page.getByRole("button",{name:"Revoke agent…",exact:true}).click();
    await page.getByRole("button",{name:"Yes, revoke research",exact:true}).click();
    await page.getByText("Token revoked for research",{exact:true}).waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color}); await delay(200);
      await page.screenshot({path:path.join(output,`75-revocation-success-${width}-${color}.png`),fullPage:true});
    }
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/agents");
      await page.getByLabel("Status",{exact:true}).selectOption("revoked");
      await page.getByRole("button",{name:"Open inbox of research",exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`76-revoked-agent-list-${width}-${color}.png`),fullPage:true});
    }
    await page.goto(url+"/agents?tab=settings");
    await page.getByLabel("Agent",{exact:true}).selectOption("research");
    await page.getByRole("button",{name:"Replace token…",exact:true}).click();
    await page.getByRole("button",{name:"Yes, replace token",exact:true}).click();
    await page.getByLabel("Token for research",{exact:true}).waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.evaluate(()=>window.scrollTo(0,0)); await delay(300);
      await page.screenshot({path:path.join(output,`77-replaced-token-${width}-${color}.png`),fullPage:true,animations:"disabled",mask:[page.getByLabel("Token for research",{exact:true})]});
    }
    const snapshot=await page.evaluate(async()=>await (await fetch("/api/desk/live")).json());
    const names=Array.from({length:30},(_,i)=>"fleet-agent-"+String(i).padStart(2,"0"));
    const now=Date.now();
    const roster={...snapshot,roster:[["Disposable roster",2,now+3600000,"fixture-roster"]],now,agents:names.map(name=>[name,1,name]),watching:{},listeners:[["fleet-agent-00",now,"available"]],inboxes:[["operator","active",0,now],["archived-agent","archived",0,0]],agent_mail_times:[],pending:[],probes:[["fixture-host",0,1,0,"fixture-cli"]],requests:[["pending",2]],stale:1,staleBatch:1,onboarding:names.map((name,i)=>[name,"fixture-host","owner",i<26?now-i*1000:0,i===27?now-60000:now+600000,i===26?"profile-conflict":"","fixture-cli"])};
    const fleet=await context.newPage();
    await fleet.route("**/api/desk/live**",route=>route.fulfill({json:roster}));
    let fixtureResolved = false;
    await fleet.route("**/api/desk/overdue-requests?**", route => route.fulfill({
      json: {
        rows: fixtureResolved ? [] : [["fixture-message", "fleet-agent-00", now - 3600000, "pending", "Review draft", now - 86400000]],
        seats: ["fleet-agent-00"], total: fixtureResolved ? 0 : 1,
        filtered: fixtureResolved ? 0 : 1, batch: 0, batchSize: 20,
      },
    }));
    await fleet.route("**/api/desk/performance",route=>route.fulfill({json:{successful_sends:{count:20,p95_upper_ms:42},successful_body_reads:{count:10,p95_upper_ms:16},estimated_recipient_mailboxes:30}}));
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      fixtureResolved = false;
      await fleet.setViewportSize({width,height:900}); await fleet.emulateMedia({colorScheme:color});
      await fleet.goto(url+"/agents?tab=settings");
      const cancelTickets = fleet.getByRole("button", { name: "Cancel remaining tickets", exact: true });
      await cancelTickets.click();
      const ticketConfirm = fleet.getByRole("group", { name: "Confirm: Cancel remaining tickets" });
      await ticketConfirm.waitFor();
      await fleet.screenshot({ path: path.join(output, `114-cancel-tickets-confirm-${width}-${color}.png`), fullPage: true });
      await fleet.keyboard.press("Escape");
      const visibleAfterEscape = await ticketConfirm.isVisible();
      await ticketConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await fleet.keyboard.press("Enter");
      await ticketConfirm.waitFor({ state: "hidden" });
      console.log("Roster ticket confirmation", width, color, "visible after Escape", visibleAfterEscape, "keyboard Cancel closed");
      await fleet.goto(url+"/agents");
      await fleet.getByRole("button",{name:"Open inbox of fleet-agent-00"}).waitFor();
      await fleet.screenshot({path:path.join(output,`54-fleet-agent-list-${width}-${color}.png`),fullPage:true});
      await fleet.getByLabel("Status",{exact:true}).selectOption("listening");
      await fleet.getByRole("button",{name:"Open inbox of fleet-agent-00"}).waitFor();
      await fleet.getByRole("button",{name:"Open inbox of fleet-agent-01"}).waitFor({state:"hidden"});
      await fleet.screenshot({path:path.join(output,`91-fleet-listening-filter-${width}-${color}.png`),fullPage:true});
      await fleet.getByLabel("Status",{exact:true}).selectOption("offline");
      await fleet.getByRole("button",{name:"Open inbox of fleet-agent-00"}).waitFor({state:"hidden"});
      await fleet.getByRole("button",{name:"Open inbox of fleet-agent-01"}).waitFor();
      await fleet.screenshot({path:path.join(output,`92-fleet-offline-filter-${width}-${color}.png`),fullPage:true});
      if(width===390) await fleet.getByRole("button",{name:"Mailboxes",exact:true}).click();
      await fleet.getByText("Inactive / archived",{exact:false}).click();
      await fleet.getByRole("link",{name:/archived-agent/}).waitFor();
      await fleet.screenshot({path:path.join(output,`78-inactive-inboxes-${width}-${color}.png`),fullPage:true});
      await fleet.goto(url+"/agents?tab=add");
      await fleet.getByText("Profile conflict",{exact:true}).waitFor();
      await fleet.getByText("Authorization expired",{exact:true}).waitFor();
      await fleet.screenshot({path:path.join(output,`55-fleet-onboarding-attention-${width}-${color}.png`),fullPage:true});
      await fleet.goto(url+"/settings?tab=activity");
      await fleet.getByText("Review draft",{exact:true}).waitFor();
      await fleet.getByText("Mail performance since restart",{exact:true}).click();
      await fleet.getByText("Estimated distinct recipient inboxes",{exact:false}).waitFor();
      await fleet.screenshot({path:path.join(output,`56-activity-overdue-${width}-${color}.png`),fullPage:true});
      await fleet.getByText("Seat listener checks",{exact:true}).click();
      await fleet.getByText(/fleet-agent-00 ·/).waitFor();
      await fleet.screenshot({path:path.join(output,`79-listener-checks-${width}-${color}.png`),fullPage:true});
      await fleet.getByRole("button",{name:"Bulk expire stale requests",exact:true}).click();
      await fleet.getByText(/This closes 1 requests open more than 72 hours/).waitFor();
      await fleet.screenshot({path:path.join(output,`57-expire-confirm-${width}-${color}.png`),fullPage:true});
      const expireConfirm = fleet.locator(".request-confirmation");
      await fleet.keyboard.press("Escape");
      const expireAfterEscape = await expireConfirm.isVisible();
      await expireConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await fleet.keyboard.press("Enter");
      await expireConfirm.waitFor({ state: "hidden" });
      const expireTrigger = fleet.getByRole("button", { name: "Bulk expire stale requests", exact: true });
      await expireTrigger.focus();
      await fleet.keyboard.press("Enter");
      await expireConfirm.waitFor();
      const expireFocus = await fleet.evaluate(() => ({
        tag: document.activeElement?.tagName,
        text: document.activeElement?.textContent?.trim().slice(0, 60),
      }));
      await fleet.keyboard.press("Tab");
      const expireNext = await fleet.evaluate(() => ({
        text: document.activeElement?.textContent?.trim().slice(0, 60),
        inside: !!document.activeElement?.closest(".request-confirmation"),
      }));
      await expireConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await fleet.keyboard.press("Enter");
      await expireConfirm.waitFor({ state: "hidden" });
      console.log("Bulk expiry confirmation", width, color, "visible after Escape", expireAfterEscape,
        "keyboard opening focus", JSON.stringify(expireFocus), "next Tab", JSON.stringify(expireNext), "Cancel closed");
      const requestsPanel = fleet.getByRole("region", { name: "Requests" });
      await requestsPanel.getByRole("combobox").selectOption("fleet-agent-00");
      await requestsPanel.getByRole("button", { name: "Expire 1 request for fleet-agent-00", exact: true }).click();
      await requestsPanel.getByText("This closes the 1 overdue request for fleet-agent-00.", { exact: true }).waitFor();
      await fleet.screenshot({ path: path.join(output, `108-inbox-expiry-confirm-${width}-${color}.png`), fullPage: true });
      await requestsPanel.locator(".request-confirmation").getByRole("button", { name: "Cancel", exact: true }).click();
      await requestsPanel.locator(".request-confirmation").waitFor({ state: "hidden" });
      const rejectClose = route => route.fulfill({ status: 503, json: { error: "Request update unavailable (fixture)" } });
      await fleet.route("**/api/desk/close-request", rejectClose);
      await requestsPanel.getByRole("button", { name: "Resolve Review draft", exact: true }).click();
      await requestsPanel.getByRole("alert").getByText("Request update unavailable (fixture)", { exact: true }).waitFor();
      await fleet.screenshot({ path: path.join(output, `109-request-update-failed-${width}-${color}.png`), fullPage: true });
      await fleet.unroute("**/api/desk/close-request", rejectClose);
      const acceptClose = async route => {
        const payload = route.request().postDataJSON();
        if (payload.seat !== "fleet-agent-00" || payload.action !== "resolve" ||
            payload.ids?.length !== 1 || payload.ids[0] !== "fixture-message") {
          throw Error("Retry sent unexpected request update");
        }
        fixtureResolved = true;
        await route.fulfill({ json: { ok: true } });
      };
      await fleet.route("**/api/desk/close-request", acceptClose);
      const refreshed = fleet.waitForResponse(response =>
        new URL(response.url()).pathname === "/api/desk/overdue-requests" && response.ok()
      );
      await requestsPanel.getByRole("button", { name: "Resolve Review draft", exact: true }).click();
      await refreshed;
      await requestsPanel.getByText("No overdue requests for this inbox.", { exact: true }).waitFor();
      await requestsPanel.getByRole("alert").waitFor({ state: "hidden" });
      await fleet.unroute("**/api/desk/close-request", acceptClose);
      console.log("Mock overdue request retry removed row and cleared error", width, color);
      await requestsPanel.getByRole("combobox").selectOption("");
      await fleet.getByRole("button",{name:"Remove host fixture-host",exact:true}).click();
      await fleet.getByRole("button",{name:"Yes, remove this host",exact:true}).waitFor();
      await fleet.screenshot({path:path.join(output,`58-host-removal-confirm-${width}-${color}.png`),fullPage:true});
      const hostConfirm = fleet.getByRole("group", { name: "Confirm: Remove host fixture-host" });
      await hostConfirm.waitFor();
      await fleet.keyboard.press("Escape");
      const afterEscape = await hostConfirm.isVisible();
      await hostConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await fleet.keyboard.press("Enter");
      await hostConfirm.waitFor({ state: "hidden" });
      const hostTrigger = fleet.getByRole("button", { name: "Remove host fixture-host", exact: true });
      await hostTrigger.focus();
      await fleet.keyboard.press("Enter");
      await hostConfirm.waitFor();
      const openedFocus = await fleet.evaluate(() => document.activeElement?.tagName);
      await fleet.keyboard.press("Tab");
      const nextFocus = await fleet.evaluate(() => ({
        text: document.activeElement?.textContent?.trim().slice(0, 60),
        inside: !!document.activeElement?.closest('[role="group"]'),
      }));
      await hostConfirm.getByRole("button", { name: "Cancel", exact: true }).focus();
      await fleet.keyboard.press("Enter");
      await hostConfirm.waitFor({ state: "hidden" });
      console.log("Host confirmation", width, color, "visible after Escape", afterEscape,
        "keyboard opening focus", openedFocus, "next Tab", JSON.stringify(nextFocus), "Cancel closed");
    }
    await fleet.close();
    const errors=await context.newPage();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await errors.setViewportSize({width,height:900}); await errors.emulateMedia({colorScheme:color});
      await errors.route("**/api/desk/live**",route=>route.fulfill({status:503,json:{error:"offline"}}));
      await errors.goto(url+"/settings?tab=activity");
      await errors.getByText("Reconnecting",{exact:true}).waitFor();
      await errors.screenshot({path:path.join(output,`68-activity-disconnected-${width}-${color}.png`),fullPage:true});
      await errors.unroute("**/api/desk/live**");
      await errors.route("**/api/desk/overdue-requests?**",route=>route.fulfill({status:503,json:{error:"offline"}}));
      await errors.reload();
      await errors.getByText("Could not load overdue requests.",{exact:false}).waitFor();
      await errors.screenshot({path:path.join(output,`69-overdue-load-error-${width}-${color}.png`),fullPage:true});
      await errors.unroute("**/api/desk/overdue-requests?**");
      const requestsPanel = errors.getByRole("region", { name: "Requests" });
      const retry = errors.waitForResponse(response =>
        new URL(response.url()).pathname === "/api/desk/overdue-requests" && response.ok()
      );
      await requestsPanel.getByRole("button", { name: "Retry", exact: true }).click();
      const retried = await retry;
      const data = await retried.json();
      if (!Array.isArray(data.rows)) throw Error("Overdue retry returned an invalid batch");
      await requestsPanel.getByText("Could not load overdue requests.", { exact: false }).waitFor({ state: "hidden" });
      if (data.rows.length === 0) await requestsPanel.getByText("No overdue requests.", { exact: true }).waitFor();
      console.log("Overdue load retry recovered against daemon", width, color, "rows", data.rows.length);
      await errors.goto(url+"/settings?tab=mail");
      await errors.getByLabel("Email domain",{exact:true}).fill("invalid.example.com");
      await errors.getByLabel("Public IP of your mail server",{exact:true}).fill("127.0.0.1");
      await errors.getByRole("button",{name:"Save domain",exact:true}).click();
      await errors.getByText("Enter a domain, a mail hostname, a public server IP and a DKIM selector",{exact:true}).waitFor();
      await errors.screenshot({path:path.join(output,`70-mail-domain-validation-${width}-${color}.png`),fullPage:true});
      await errors.route("**/api/session",route=>route.fulfill({status:503,json:{error:"Session unavailable (fixture)"}}));
      await errors.goto(url+"/");
      await errors.getByText("Session unavailable (fixture)",{exact:true}).waitFor();
      await errors.screenshot({path:path.join(output,`71-session-error-${width}-${color}.png`),fullPage:true});
      await errors.unroute("**/api/session");
    }
    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await errors.setViewportSize({ width, height: 900 });
      await errors.emulateMedia({ colorScheme: color });

      await errors.goto(url + "/agents");
      await errors.getByRole("button", { name: "Open inbox of research" }).waitFor();
      await errors.getByLabel("Find an agent").fill("research");
      await errors.getByRole("button", { name: "Open inbox of research" }).waitFor();
      await errors.screenshot({ path: path.join(output, `90-agent-search-match-${width}-${color}.png`), fullPage: true });
      await errors.getByLabel("Find an agent").fill("no-such-fixture-agent");
      await errors.getByText("No matching agents.", { exact: true }).waitFor();
      await errors.screenshot({ path: path.join(output, `85-agent-search-empty-${width}-${color}.png`), fullPage: true });

      let releaseFailure;
      const failure = new Promise(resolve => { releaseFailure = resolve; });
      const mockVersionFailure = async route => {
        await failure;
        await route.fulfill({ status: 503, json: { error: "Fixture health unavailable" } });
      };
      await errors.route("**/api/health", mockVersionFailure);
      try {
        await errors.goto(url + "/settings?tab=updates");
        await errors.getByText("Checking…", { exact: true }).waitFor();
        await errors.screenshot({ path: path.join(output, `86-version-checking-${width}-${color}.png`), fullPage: true });
      } finally {
        releaseFailure();
      }
      await errors.getByText("Unavailable", { exact: true }).waitFor();
      await errors.screenshot({ path: path.join(output, `87-version-unavailable-${width}-${color}.png`), fullPage: true });
      await errors.unroute("**/api/health", mockVersionFailure);
      const versionResponse = errors.waitForResponse(response => new URL(response.url()).pathname === "/api/health" && response.ok());
      await errors.getByRole("button", { name: "Check again", exact: true }).click();
      const { version } = await (await versionResponse).json();
      await errors.getByText(version, { exact: true }).and(errors.locator("output")).waitFor();

      await errors.goto(url + "/agents?tab=add");
      const pairing = errors.locator("details").filter({
        has: errors.locator("summary").filter({ hasText: "Pair a CLI on a new machine" }),
      });
      if (await pairing.getAttribute("open") === null) await pairing.locator("summary").click();
      const generate = pairing.getByRole("button", { name: "Generate pairing token" });
      await generate.click();
      const cancel = pairing.getByRole("button", { name: "Cancel pairing" });
      await cancel.click();
      await pairing.getByText("Pairing canceled.", { exact: true }).waitFor();
      await cancel.waitFor({ state: "hidden" });
      await pairing.getByLabel("Pairing token", { exact: true }).waitFor({ state: "hidden" });
      await errors.screenshot({ path: path.join(output, `88-pairing-canceled-${width}-${color}.png`), fullPage: true });

      await errors.route("**/api/desk/pair", route => route.fulfill({
        json: { id: "fixture-expired-pair", code: "fixture-only", expires: 1 },
      }));
      await generate.click();
      await pairing.getByText("Pairing token expired.", { exact: true }).waitFor();
      await pairing.getByLabel("Pairing token", { exact: true }).waitFor({ state: "hidden" });
      await errors.screenshot({ path: path.join(output, `89-pairing-expired-${width}-${color}.png`), fullPage: true });
      await errors.unroute("**/api/desk/pair");
    }
    await errors.close();
    const activeMail=await context.newPage();
    await activeMail.route("**/api/desk/email/setup",route=>route.fulfill({json:{domains:[{domain:"agents.example.com",mx:"mx.agents.example.com",ip:"192.0.2.1",selector:"mail",proof:"fixture-proof",active:true}],edge:true,relay:true,host_domain:"",primary:"agents.example.com"}}));
    await activeMail.route("**/api/desk/email/addresses?**",route=>route.fulfill({json:{box:"operator",names:["operator","support"],domain:"agents.example.com",may_send:true}}));
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await activeMail.setViewportSize({width,height:900}); await activeMail.emulateMedia({colorScheme:color});
      await activeMail.goto(url+"/settings?tab=mail");
      await activeMail.getByText("Domain active",{exact:true}).waitFor();
      await activeMail.screenshot({path:path.join(output,`59-mail-active-${width}-${color}.png`),fullPage:true});
      await activeMail.route("**/api/desk/email/aliases", route =>
        route.fulfill({ status: 503, json: { error: "Alias unavailable (fixture)" } })
      );
      await activeMail.getByLabel("Additional name", { exact: true }).fill("fixture-alias");
      await activeMail.getByRole("button", { name: "Add alias", exact: true }).click();
      await activeMail.getByRole("alert").getByText("Alias unavailable (fixture)", { exact: true }).waitFor();
      if (await activeMail.getByLabel("Additional name", { exact: true }).inputValue() !== "fixture-alias") {
        throw Error("Alias input was lost after failed creation");
      }
      await activeMail.screenshot({ path: path.join(output, `102-mail-alias-failed-${width}-${color}.png`), fullPage: true });
      await activeMail.unroute("**/api/desk/email/aliases");

      await activeMail.route("**/api/desk/email/sender", route =>
        route.fulfill({ status: 503, json: { error: "Sender update unavailable (fixture)" } })
      );
      const sender = activeMail.getByLabel("Allow this inbox to send Internet email");
      await sender.click();
      await activeMail.getByRole("alert").getByText("Sender update unavailable (fixture)", { exact: true }).waitFor();
      if (!await sender.isChecked()) throw Error("Sender permission visually changed after failed update");
      await activeMail.screenshot({ path: path.join(output, `103-mail-sender-failed-${width}-${color}.png`), fullPage: true });
      await activeMail.unroute("**/api/desk/email/sender");
      console.log("Mail alias and sender failures retained input and permission", width, color);

    }
    await activeMail.close();
    const opPage=await context.newPage();
    let opState={name:null,setup:true,openpassword:true,linked:false};
    await opPage.route("**/api/session",route=>route.fulfill({json:opState}));
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await opPage.setViewportSize({width,height:900}); await opPage.emulateMedia({colorScheme:color});
      opState={name:null,setup:true,openpassword:true,linked:false};
      await opPage.goto(url+"/");
      await opPage.getByRole("button",{name:"Continue with OpenPassword",exact:true}).waitFor();
      await opPage.screenshot({path:path.join(output,`60-openpassword-first-setup-${width}-${color}.png`),fullPage:true});
      opState={name:null,setup:false,openpassword:true,linked:false};
      await opPage.reload();
      await opPage.getByRole("heading",{name:"Welcome back"}).waitFor();
      await opPage.screenshot({path:path.join(output,`61-openpassword-signin-${width}-${color}.png`),fullPage:true});
      opState={name:"Rod",setup:false,openpassword:true,linked:false};
      await opPage.goto(url+"/inboxes/operator");
      if(width===390) await opPage.getByRole("button",{name:"Mailboxes",exact:true}).click();
      await opPage.getByRole("button",{name:"Link OpenPassword",exact:true}).waitFor();
      await opPage.screenshot({path:path.join(output,`62-openpassword-link-${width}-${color}.png`),fullPage:true});
    }
    await opPage.close();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.goto(url+"/inboxes/operator");
      if(width===390) await page.getByRole("button",{name:"Mailboxes",exact:true}).click();
      await page.getByLabel(/^Switch workspace, current workspace /).click();
      await page.getByLabel("Workspace URL").waitFor();
      await page.screenshot({path:path.join(output,`25-workspace-switcher-${width}-${color}.png`),fullPage:true});
      await page.getByLabel("Workspace URL").fill("http://example.test");
      await page.getByRole("button",{name:"Add workspace",exact:true}).click();
      await page.getByText("Enter an HTTPS workspace URL without a path.",{exact:true}).waitFor();
      await page.screenshot({path:path.join(output,`37-workspace-error-${width}-${color}.png`),fullPage:true});
    }
    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.goto(url + "/inboxes/operator");
      if (width === 390) await page.getByRole("button", { name: "Mailboxes", exact: true }).click();
      await page.getByLabel(/^Switch workspace, current workspace /).click();
      const workspace = page.getByLabel("Workspace URL");
      const add = page.getByRole("button", { name: "Add workspace", exact: true });
      const link = page.getByRole("link", { name: "audit-workspace.example.test", exact: true });
      await workspace.fill("https://audit-workspace.example.test");
      await add.click();
      await link.waitFor();
      await workspace.fill("https://audit-workspace.example.test");
      await add.click();
      await page.getByText("This workspace is already listed.", { exact: true }).waitFor();
      if (await link.count() !== 1) throw Error("Duplicate workspace was added");
      await page.screenshot({ path: path.join(output, `107-workspace-duplicate-${width}-${color}.png`), fullPage: true });
      await page.getByRole("button", { name: "Remove audit-workspace.example.test", exact: true }).click();
      await link.waitFor({ state: "detached" });
    }
    await page.goto(url+"/inboxes/operator");
    await page.setViewportSize({width:1440,height:900});
    await page.getByRole("button",{name:"Sign out",exact:true}).click();
    await page.getByRole("heading",{name:"Welcome back"}).waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.screenshot({path:path.join(output,`26-sign-in-${width}-${color}.png`),fullPage:true});
    }
    await page.getByLabel("Username").fill("Rod");
    await page.getByLabel("Password",{exact:false}).fill("incorrect-password");
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    await page.getByRole("alert").waitFor();
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900}); await page.emulateMedia({colorScheme:color});
      await page.screenshot({path:path.join(output,`30-sign-in-error-${width}-${color}.png`),fullPage:true});
    }
    await page.goto(url+"/settings?tab=mail");
    await page.getByRole("heading",{name:"Welcome back"}).waitFor();
    await page.getByLabel("Username").fill("Rod");
    await page.getByLabel("Password",{exact:false}).fill("disposable-test-only");
    await page.getByRole("button",{name:"Sign in",exact:true}).click();
    await page.getByRole("link",{name:"Mail & Domains",exact:true}).waitFor();
    if(new URL(page.url()).searchParams.get("tab")!=="mail")throw Error("Sign-in lost settings destination");
    await page.reload();
    await page.getByRole("link",{name:"Mail & Domains",exact:true}).waitFor();
    if(new URL(page.url()).searchParams.get("tab")!=="mail")throw Error("Reload lost settings destination");
    await page.setViewportSize({width:1440,height:900});
    for (const target of ["/inboxes/operator","/inboxes/operator/sent","/inboxes/operator?q=reading+list&view=requests","/inboxes/operator/sent?q=reading+list","/compose","/agents?tab=add","/agents?tab=settings","/settings","/settings?tab=updates","/settings?tab=mail","/settings?tab=activity","/agents",new URL(message).pathname,new URL(conversation).pathname+new URL(conversation).search]) {
      await page.evaluate(async()=>{await fetch("/api/logout",{method:"POST",headers:{"Content-Type":"application/json"},body:"{}"})});
      await page.goto(url+target);
      await page.getByRole("heading",{name:"Welcome back"}).waitFor();
      await page.getByLabel("Username").fill("Rod");
      await page.getByLabel("Password",{exact:false}).fill("disposable-test-only");
      await page.getByRole("button",{name:"Sign in",exact:true}).click();
      const observed=[];
      for (const stage of ["login","reload"]) {
        if(stage==="reload") await page.reload();
        await page.getByRole("button",{name:"Compose",exact:true}).waitFor();
        const actual=new URL(page.url());
        if(actual.searchParams.has("q")) {
          const search=page.getByLabel("Search messages",{exact:true});
          await search.waitFor();
          if(await search.inputValue()!=="reading list")throw Error("Search field lost query after "+stage+": "+target);
          if(actual.searchParams.get("view")==="requests" &&
             await page.getByRole("button",{name:"Needs reply",exact:true}).getAttribute("aria-pressed")!=="true") {
            throw Error("Requests filter lost selection after "+stage+": "+target);
          }
          console.log("Filtered view",stage,"query and selection rendered for",target);
        }
        observed.push(actual);
      }
      const [afterLogin,afterReload]=observed;
      console.log("Deep link",target,"login=",afterLogin.pathname+afterLogin.search,"reload=",afterReload.pathname+afterReload.search);
      if (afterLogin.pathname + afterLogin.search !== target || afterReload.pathname + afterReload.search !== target) {
        throw Error("Deep link destination changed during sign-in or reload: " + target);
      }
    }
    const timelineTarget = new URL(conversation);
    timelineTarget.pathname += "/timeline";
    timelineTarget.search = new URLSearchParams({ zoom: "day", start: String(Date.UTC(2024, 1, 1)) });
    const routeVariants = [
      { target: "/inboxes/operator?view=requests", ready: p => p.getByRole("button", { name: "Needs reply", exact: true, pressed: true }) },
      { target: "/settings?tab=activity", ready: p => p.getByRole("link", { name: "Activity & Overdue Requests", exact: true }) },
      { target: "/agents?tab=add", ready: p => p.getByLabel("Agent names", { exact: true }) },
      { target: timelineTarget.pathname + timelineTarget.search, ready: p => p.getByRole("heading", { name: "No messages in this period", exact: true }) },
    ];
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      for (const { target, ready } of routeVariants) {
        await page.evaluate(() => fetch("/api/logout", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" }));
        await page.goto(url + target);
        await page.getByRole("heading", { name: "Welcome back" }).waitFor();
        await page.getByLabel("Username").fill("Rod");
        await page.getByLabel("Password", { exact: false }).fill("disposable-test-only");
        await page.getByRole("button", { name: "Sign in", exact: true }).click();
        for (const stage of ["login", "reload"]) {
          if (stage === "reload") await page.reload();
          await ready(page).waitFor();
          const actual = new URL(page.url());
          if (actual.pathname + actual.search !== target) {
            throw Error(`Route variant changed after ${stage}: ${target}`);
          }
          const header = page.locator(".desk > header");
          const links = await header.getByRole("link").evaluateAll(items => items.map(item => item.getAttribute("href")));
          console.log("Route variant", width, stage, target, "header", JSON.stringify(await header.innerText()), "links", JSON.stringify(links));
        }
      }

      await page.goto(url + "/inboxes/operator");
      await page.getByLabel("Search messages", { exact: true }).waitFor();
      await page.keyboard.press("ControlOrMeta+k");
      const switcher = page.getByRole("dialog", { name: "Switch inbox" });
      const search = switcher.getByLabel("Find an inbox");
      await search.fill("research");
      await search.press("ArrowDown");
      const result = switcher.getByRole("link", { name: "research", exact: false });
      if (!await result.evaluate(element => element === document.activeElement)) {
        throw Error("ArrowDown did not focus the filtered inbox result");
      }
      await switcher.evaluate(dialog => {
        dialog.addEventListener("close", () => { dialog.dataset.auditClosed = "true"; }, { once: true });
      });
      await page.keyboard.press("Enter");
      await page.waitForURL(url + "/inboxes/research");
      await page.locator("dialog[data-audit-closed]").waitFor({ state: "attached" });
      const focus = await page.evaluate(() => ({ tag: document.activeElement?.tagName, inboxTrigger: document.activeElement?.matches(".inbox-search") }));
      console.log("Inbox switcher keyboard selection", width, "ArrowDown and Enter opened research, focus returned to", JSON.stringify(focus));
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(url+"/inboxes/operator");
    await page.getByLabel("Search messages",{exact:true}).waitFor();
    await page.locator("body").click({position:{x:5,y:5}});
    await page.keyboard.press("/");
    const searchFocused=await page.getByLabel("Search messages",{exact:true}).evaluate(el=>el===document.activeElement);
    await page.keyboard.type("/");
    const slashInSearch=await page.getByLabel("Search messages",{exact:true}).inputValue();
    console.log("Mailbox slash shortcut: focused="+searchFocused+" input="+JSON.stringify(slashInSearch));
    if(!searchFocused || slashInSearch!=="/")throw Error("Mailbox slash shortcut or text entry failed");
    await page.getByLabel("Search messages",{exact:true}).fill("reading list");
    await page.getByRole("button",{name:"Search",exact:true}).click();
    await page.waitForURL(url+"/inboxes/operator?q=reading+list");
    await page.reload();
    await page.getByLabel("Search messages",{exact:true}).waitFor();
    const savedMailboxQuery=await page.getByLabel("Search messages",{exact:true}).inputValue();
    console.log("Mailbox search reload: query retained="+(savedMailboxQuery==="reading list")+" url="+new URL(page.url()).pathname+new URL(page.url()).search);
    if(savedMailboxQuery!=="reading list")throw Error("Mailbox search query lost on reload");
    await page.goto(url+"/agents");
    await page.getByRole("button",{name:"Open inbox of research"}).waitFor();
    await page.getByLabel("Find an agent").fill("research");
    await page.getByLabel("Status",{exact:true}).selectOption("all");
    const agentFilterURL=new URL(page.url()).pathname+new URL(page.url()).search;
    await page.reload();
    await page.getByRole("button",{name:"Open inbox of research"}).waitFor();
    const savedAgentQuery=await page.getByLabel("Find an agent").inputValue();
    const savedAgentStatus=await page.getByLabel("Status",{exact:true}).inputValue();
    console.log("Agent filters reload: url="+agentFilterURL+" query retained="+(savedAgentQuery==="research")+" status retained="+(savedAgentStatus==="all"));
    await page.goto(url+"/compose");
    const draft=page.getByLabel("Message",{exact:true});
    await draft.fill("Draft / sentinel");
    await draft.focus();
    await page.keyboard.press("ControlOrMeta+k");
    await page.getByRole("dialog",{name:"Switch inbox"}).waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("dialog",{name:"Switch inbox"}).waitFor({state:"hidden"});
    const draftAfterSwitcher=await draft.inputValue();
    console.log("Compose switcher Escape: draft retained="+(draftAfterSwitcher==="Draft / sentinel"));
    if(draftAfterSwitcher!=="Draft / sentinel")throw Error("Inbox switcher dismissal lost compose draft");
    await page.goto(url+"/compose");
    await page.getByLabel("Message",{exact:true}).fill("Unsaved draft sentinel");
    let promptSeen=false;
    page.on("dialog", dialog=>{promptSeen=true; void dialog.dismiss()});
    await page.getByRole("button",{name:"Settings",exact:true}).click();
    await page.getByRole("link",{name:"General",exact:true}).waitFor();
    await page.goto(url+"/compose");
    const retained=await page.getByLabel("Message",{exact:true}).inputValue();
    console.log("Compose navigation: dialog="+promptSeen+" retained="+(retained==="Unsaved draft sentinel"));
    await page.getByLabel("Message",{exact:true}).fill("Reload draft sentinel");
    promptSeen=false;
    await page.reload();
    await page.getByLabel("Message",{exact:true}).waitFor();
    const retainedAfterReload=await page.getByLabel("Message",{exact:true}).inputValue();
    console.log("Compose reload: dialog="+promptSeen+" retained="+(retainedAfterReload==="Reload draft sentinel"));
    await page.goto(url+"/inboxes/operator");
    await page.getByRole("button",{name:"Compose",exact:true}).click();
    await page.getByLabel("Message",{exact:true}).fill("Back draft sentinel");
    promptSeen=false;
    await page.goBack();
    await page.getByLabel("Search messages",{exact:true}).waitFor();
    await page.goForward();
    await page.getByLabel("Message",{exact:true}).waitFor();
    const retainedAfterHistory=await page.getByLabel("Message",{exact:true}).inputValue();
    console.log("Compose browser history: dialog="+promptSeen+" retained="+(retainedAfterHistory==="Back draft sentinel"));
    await page.getByRole("heading",{name:"New message",exact:true}).click();
    await page.keyboard.press("?");
    console.log("Shortcut help dialogs visible="+await page.getByRole("dialog").count());
    for (const target of ["/settings?tab=mail", "/agents"]) {
      await page.goto(url + target);
      await page.getByRole("button", { name: "Compose", exact: true }).waitFor();
      await page.locator("body").click({ position: { x: 5, y: 5 } });
      await page.keyboard.press("/");
      const slashFocus = await page.evaluate(() => ({
        tag: document.activeElement?.tagName,
        label: document.activeElement?.getAttribute("aria-label"),
      }));
      await page.keyboard.press("?");
      const helpCount = await page.getByRole("dialog").count();
      await page.keyboard.press("ControlOrMeta+k");
      const switcher = page.getByRole("dialog", { name: "Switch inbox" });
      await switcher.waitFor();
      await page.keyboard.press("Escape");
      await switcher.waitFor({ state: "hidden" });
      console.log("Shortcut audit", target, "slash focus", JSON.stringify(slashFocus),
        "help dialogs", helpCount, "inbox switcher opened and closed");
    }
    await page.goto(url + "/agents?tab=settings");
    await page.getByLabel("Agent to revoke", { exact: true }).selectOption("research");
    await page.getByRole("button", { name: "Revoke agent…", exact: true }).click();
    const confirmation = page.getByRole("group", { name: "Confirm: Revoke agent…" });
    await confirmation.waitFor();
    await page.keyboard.press("Escape");
    console.log("Revoke confirmation after Escape visible=" + await confirmation.isVisible());
    await confirmation.getByRole("button", { name: "Cancel", exact: true }).click();

    await page.goto(url + "/inboxes/operator");
    await page.getByText("Reading list reply", { exact: true }).first().click();
    await page.getByLabel("Reply", { exact: true }).waitFor();
    const inlineConversation = page.url();
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      const conversationSearch = page.getByLabel("Search this conversation", { exact: true });
      await conversationSearch.fill("");
      await page.locator("body").click({ position: { x: 5, y: 5 } });
      await page.keyboard.press("/");
      if (!await conversationSearch.evaluate(element => element === document.activeElement)) {
        throw Error("Slash did not focus conversation search");
      }
      await page.keyboard.type("/");
      if (await conversationSearch.inputValue() !== "/") throw Error("Conversation search lost typed slash");
      await page.keyboard.press("ControlOrMeta+k");
      const switcher = page.getByRole("dialog", { name: "Switch inbox" });
      const switcherSearch = switcher.getByLabel("Find an inbox");
      await switcherSearch.fill("");
      await switcherSearch.press("/");
      if (await switcherSearch.inputValue() !== "/") throw Error("Switcher lost typed slash");
      if (!await switcherSearch.evaluate(element => element === document.activeElement)) {
        throw Error("Conversation search stole focus from the switcher");
      }
      await switcherSearch.fill("");
      await page.keyboard.press("Escape");
      await switcher.waitFor({ state: "hidden" });
      console.log("Conversation slash and switcher focus passed", width);
    }
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto(inlineConversation);
      const reply = page.getByLabel("Reply", { exact: true });
      await reply.waitFor();
      const body = "Inline keyboard / reply? " + width;
      await reply.pressSequentially(body);
      if (await reply.inputValue() !== body || await page.getByRole("dialog").count()) {
        throw Error("Inline reply shortcuts interrupted text entry");
      }
      const sends = [];
      const trackSend = request => {
        if (new URL(request.url()).pathname === "/api/desk/send" && request.method() === "POST") sends.push(request);
      };
      page.on("request", trackSend);
      const sent = page.waitForResponse(response =>
        new URL(response.url()).pathname === "/api/desk/send" && response.request().method() === "POST"
      );
      await reply.press("ControlOrMeta+Enter");
      if (!(await sent).ok()) throw Error("Inline keyboard send failed");
      await page.getByText("Reply sent.", { exact: true }).waitFor();
      await page.getByText(body, { exact: true }).waitFor();
      if (sends.length !== 1) throw Error("Inline keyboard send made multiple requests");
      page.off("request", trackSend);
      console.log("Inline reply text and keyboard send passed", width);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    const inlineReply = page.getByLabel("Reply", { exact: true });
    await inlineReply.fill("Unsaved inline reply sentinel");
    promptSeen = false;
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("link", { name: "General", exact: true }).waitFor();
    await page.goto(inlineConversation);
    await page.getByLabel("Reply", { exact: true }).waitFor();
    const inlineRetained = await page.getByLabel("Reply", { exact: true }).inputValue();
    console.log("Inline reply navigation: dialog=" + promptSeen +
      " retained=" + (inlineRetained === "Unsaved inline reply sentinel"));
    await page.goto(url + "/agents?tab=add");
    await page.getByLabel("Agent names", { exact: true }).fill("overdue-fixture");
    await page.getByLabel("Where it runs", { exact: true }).selectOption({
      label: "Somewhere without a paired CLI: give me a token",
    });
    await page.getByRole("button", { name: "Add agent", exact: true }).click();
    const overdueToken = (await page.getByLabel("Token for overdue-fixture", { exact: true }).textContent()).trim();
    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      const subject = "Real overdue retry " + width + " " + color;
      const sent = await page.evaluate(async ({ token, subject, key }) => {
        const response = await fetch("/api/agent/send", {
          method: "POST",
          headers: { "Content-Type": "application/json", Authorization: "Bearer " + token },
          body: JSON.stringify({ to: "operator", subject, body: "Disposable overdue request.",
            intent: "request", due: Date.now() + 2000, key }),
        });
        if (!response.ok) throw Error("Overdue fixture send failed: " + response.status);
        return response.json();
      }, { token: overdueToken, subject, key: randomUUID() });
      const unrelated = await page.evaluate(async ({ token, subject, key }) => {
        const response = await fetch("/api/agent/send", {
          method: "POST",
          headers: { "Content-Type": "application/json", Authorization: "Bearer " + token },
          body: JSON.stringify({ to: "operator", subject: subject + " unrelated", body: "Independent request.",
            intent: "request", due: Date.now() + 3600000, key }),
        });
        if (!response.ok) throw Error("Independent request send failed: " + response.status);
        return response.json();
      }, { token: overdueToken, subject, key: randomUUID() });
      async function stateOf(id) {
        const result = await page.request.get(url + "/api/desk/message/" + id);
        if (!result.ok()) throw Error("Could not read request state: " + result.status());
        return result.json();
      }
      const deadline = Date.now() + 30000;
      let overdue = false;
      while (Date.now() < deadline) {
        const result = await page.request.get(url + "/api/desk/overdue-requests?seat=operator");
        if (!result.ok()) throw Error("Could not read overdue requests: " + result.status());
        const batch = await result.json();
        overdue = batch.rows.some(row => row[0] === sent.id);
        if (overdue) break;
        await delay(500);
      }
      if (!overdue) throw Error("Escalation worker did not record overdue request within 30 seconds");
      await page.goto(url + "/settings?tab=activity");
      const panel = page.getByRole("region", { name: "Requests" });
      const action = panel.getByRole("button", { name: "Resolve " + subject, exact: true });
      await action.waitFor({ timeout: 30000 });
      const reject = route => route.fulfill({ status: 503, json: { error: "Request update unavailable (fixture)" } });
      await page.route("**/api/desk/close-request", reject);
      await action.click();
      await panel.getByRole("alert").getByText("Request update unavailable (fixture)", { exact: true }).waitFor();
      await action.waitFor();
      if ((await stateOf(sent.id)).state !== "pending") throw Error("Injected failure changed request state");
      await page.screenshot({
        path: path.join(output, `113-real-overdue-update-failed-${width}-${color}.png`),
        fullPage: true,
      });
      await page.unroute("**/api/desk/close-request", reject);
      const response = page.waitForResponse(result =>
        new URL(result.url()).pathname === "/api/desk/close-request" && result.request().method() === "POST");
      await action.click();
      const closed = await response;
      if (!closed.ok() || (await closed.json()).closed !== 1) throw Error("Real overdue retry did not close one request");
      await action.waitFor({ state: "hidden" });
      const repeat = await page.evaluate(async id => {
        const response = await fetch("/api/desk/close-request", {
          method: "POST", headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ seat: "operator", ids: [id], action: "resolve" }),
        });
        if (!response.ok) throw Error("Repeated close failed: " + response.status);
        return response.json();
      }, sent.id);
      if (repeat.closed !== 0) throw Error("Repeated close changed an already closed request");
      const resolved = await stateOf(sent.id);
      const independent = await stateOf(unrelated.id);
      if (resolved.state !== "resolved" || resolved.due !== 0) throw Error("Resolved request retained an open state or due time");
      if (independent.state !== "pending" || !independent.due) throw Error("Independent request changed during retry");
      console.log("Real overdue retry resolved request, retained unrelated request, and repeat closed zero", width, color);
    }
    await auditPaging(page, url, output);
    await browser.close();
    context = undefined;
    browser = await chromium.launch(launchOptions);
    await auditOpenPassword({ browser, daemon, output, freePort, waitForFixture });
    await browser.close();
    browser = await chromium.launch(launchOptions);
    await auditOpenPassword({ browser, daemon, output, freePort, waitForFixture, setupOnly: true });
    console.log("Captured route baseline in", output, "; settings deep link survived sign-in and reload");
  } catch (error) {
    const failedPage = context?.pages().at(-1);
    if (failedPage) {
      const screenshot = path.resolve(process.env.INBOX_BROWSER_FAILURE_SCREENSHOT ||
        path.join(__dirname, "../../build/browser-failure.png"));
      try {
        fs.mkdirSync(path.dirname(screenshot), { recursive: true });
        await failedPage.screenshot({
          path: screenshot,
          timeout: 5000,
          mask: [
            failedPage.locator('input[type="password"]'),
            failedPage.getByLabel("Setup code"),
            failedPage.getByLabel("Pairing token", { exact: true }),
            failedPage.locator(".issued-credential pre"),
          ],
        });
        console.error("Browser failure screenshot:", screenshot);
      } catch (captureError) {
        console.error("Could not capture browser failure:", captureError.message);
      }
    }
    throw error;
  } finally {
    try {
      if (browser) await browser.close();
    } finally {
      if (proc) {
        proc.kill();
        await closed;
      }
      fs.rmSync(dir, { force: true, recursive: true });
    }
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
