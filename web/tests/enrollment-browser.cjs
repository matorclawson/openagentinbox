// The owner's enrollment flow in a real browser against a disposable server: pair a CLI,
// approve, dismiss, and requests that end without the owner doing anything here.
const { chromium } = require("playwright-core");
const fs = require("node:fs"),
  child = require("node:child_process"),
  path = require("node:path"),
  os = require("node:os");
const { randomUUID, randomBytes } = require("node:crypto");
const { once } = require("node:events");
const { createServer } = require("node:net");
const { setTimeout: delay } = require("node:timers/promises");
const { DatabaseSync } = require("node:sqlite");
const run = require("node:util").promisify(child.execFile);

const host = "127.0.0.1";
const ENDED = "This enrollment request has expired or was already handled";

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
  const arch = process.arch === "x64" ? "amd64" : process.arch;
  const native = daemon;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oai-enroll-"));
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
    // A daemon that cannot start rejects this before anyone waits for it; the finally block reads it.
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
    await page.getByRole("button", { name: "Agents", exact: true }).click();

    // Pair a CLI.
    const agentsTab = name => page.getByRole("navigation", { name: "Agent pages" }).getByRole("link", { name }).click();
    await agentsTab(/^Add an agent/);
    await page.getByText("Pair a CLI on a new machine").click();
    await page.getByRole("button", { name: "Generate pairing token" }).click();
    const code = await page.getByLabel("Pairing token", { exact: true }).inputValue();
    const login = child.spawnSync(native, ["login", url], { env, input: code + "\n", encoding: "utf8" });
    if (login.status !== 0 || JSON.parse(login.stdout).status !== "paired") throw Error("CLI login failed: " + login.stderr);
    await page.getByText("CLI paired.", { exact: true }).waitFor();

    // One request through the paired client, one from nobody the owner knows.
    const join = async name => JSON.parse((await run(native, ["join", url, name], {
      env: { ...env, OPENAGENTINBOX_PROFILE: path.join(dir, "profiles", name + ".json") },
    })).stdout);
    const stranger = async (name, token = randomBytes(32).toString("base64url")) => {
      const r = await fetch(url + "/api/agent/enroll", { method: "POST",
        headers: { "Content-Type": "application/json", Authorization: "Bearer " + token }, body: JSON.stringify({ name }) });
      if (!r.ok) throw Error("enroll " + name + ": " + r.status);
      return r.json();
    };
    const row = name => page.getByRole("listitem", { name: "Request from " + name, exact: true });
    if ((await join("known")).status !== "pending") throw Error("no pending request");
    await stranger("stranger");
    await row("known").getByText(/Asked through the paired client /).waitFor();
    if (await row("known").getByText("Not from a paired client.").count()) throw Error("a paired request carries the warning");
    await row("stranger").getByText("Not from a paired client.").waitFor();
    await row("stranger").getByText(/did not give a name/).waitFor();
    await row("stranger").getByText(/expires /).waitFor();

    // A machine's own name is shown as its claim, without invisible characters.
    const claimed = await fetch(url + "/api/agent/enroll", { method: "POST",
      headers: { "Content-Type": "application/json", Authorization: "Bearer " + randomBytes(32).toString("base64url") },
      body: JSON.stringify({ name: "claimant", host: "ghost\u202Ebox" }) });
    if (!claimed.ok) throw Error("enroll claimant: " + claimed.status);
    await row("claimant").getByText(/calling itself ghostbox \(its own claim\)/).waitFor();
    await row("claimant").getByText("Not from a paired client.").waitFor();
    await page.getByRole("button", { name: "Dismiss claimant", exact: true }).click();
    await row("claimant").waitFor({ state: "detached" });

    // A pairing withdrawn while its request waits no longer vouches for it.
    if ((await join("orphaned")).status !== "pending") throw Error("no pending request");
    await row("orphaned").getByText(/Asked through the paired client /).waitFor();

    // Waiting requests come before the form, in one page scroll.
    if (!await page.evaluate(() => Boolean(document.querySelector(".queue").compareDocumentPosition(document.querySelector(".add-agents")) & Node.DOCUMENT_POSITION_FOLLOWING))) throw Error("waiting requests sit below the form");
    if (await page.locator(".agents-page .requests").evaluate(el => getComputedStyle(el).overflowY) !== "visible") throw Error("the queue scrolls on its own");

    // Approve and Dismiss.
    await page.getByRole("button", { name: "Approve known", exact: true }).click();
    await page.getByText("Access granted to known.", { exact: true }).waitFor();
    await row("known").waitFor({ state: "detached" });
    if ((await join("known")).status !== "active") throw Error("approval did not give access");
    await page.getByRole("button", { name: "Dismiss stranger", exact: true }).click();
    await page.getByText("Request from stranger dismissed.", { exact: true }).waitFor();
    await row("stranger").waitFor({ state: "detached" });

    // The CLI is revoked from its own row, on the same page as the requests it vouched for.
    await page.getByRole("button", { name: /^Revoke CLI / }).click();
    await page.getByRole("button", { name: "Yes, revoke CLI", exact: true }).click();
    await page.getByText("CLI revoked.", { exact: true }).waitFor();
    await row("orphaned").getByText("Not from a paired client.").waitFor();
    if (await row("orphaned").getByText(/Asked through the paired client /).count()) throw Error("a revoked pairing still vouches");
    await page.getByRole("button", { name: "Dismiss orphaned", exact: true }).click();
    await row("orphaned").waitFor({ state: "detached" });

    // Two ask for one name: the second cannot be approved, says why, and can be dismissed.
    await stranger("twin");
    await stranger("twin");
    const twins = row("twin");
    await twins.nth(1).waitFor();
    await twins.first().getByRole("button", { name: "Approve twin" }).click();
    await page.getByText("Access granted to twin.", { exact: true }).waitFor();
    await twins.nth(1).waitFor({ state: "detached" });
    await twins.getByRole("button", { name: "Approve twin" }).click();
    await page.getByText(/^twin: Inbox already assigned.*Dismiss this request\.$/).waitFor();
    await twins.getByRole("button", { name: "Dismiss twin" }).click();
    await page.getByText("Request from twin dismissed.", { exact: true }).waitFor();
    await twins.waitFor({ state: "detached" });

    // Decided elsewhere: the open page drops it by itself.
    const elsewhere = await stranger("elsewhere");
    await row("elsewhere").waitFor();
    const decided = await page.request.post(url + "/api/desk/enrollment", {
      headers: { Origin: url }, data: { name: "elsewhere", code: elsewhere.code, approve: false } });
    if (!decided.ok()) throw Error("decision from elsewhere: " + decided.status());
    await row("elsewhere").waitFor({ state: "detached" });
    const late = await page.request.post(url + "/api/desk/enrollment", {
      headers: { Origin: url }, data: { name: "elsewhere", code: elsewhere.code, approve: true } });
    if (late.status() !== 404 || (await late.json()).error !== ENDED) throw Error("an ended request did not say so");

    // Expiry: shorten one request in the store, and let another change refresh the page.
    const short = await stranger("shortlived");
    await row("shortlived").waitFor();
    const store = new DatabaseSync(path.join(data, "console.sqlite"));
    store.exec("PRAGMA busy_timeout=5000");
    store.prepare("UPDATE enrollments SET expires=? WHERE code=?").run(Date.now() + 4000, short.code);
    store.close();
    await stranger("bystander");
    await row("bystander").waitFor();
    await row("shortlived").waitFor({ state: "detached", timeout: 45000 });

    // A followed link: a waiting request is marked, an ended or unknown one says so.
    const followed = await stranger("followed");
    await page.goto(url + "/?enroll=" + followed.code);
    await page.locator('li[aria-current="true"][aria-label="Request from followed"]').waitFor();
    for (const gone of [short.code, "000000000000"]) {
      await page.goto(url + "/?enroll=" + gone);
      await page.getByText(/The request you followed .* has ended/).waitFor();
      await page.getByRole("button", { name: "Close", exact: true }).click();
      await page.getByText(/The request you followed/).waitFor({ state: "detached" });
      await page.reload();
      await page.getByRole("heading", { name: /Enrollment queue/ }).waitFor();
      if (await page.getByText(/The request you followed/).count()) throw Error("a closed notice came back");
    }
    console.log("PASS: Pair a CLI, requester and warning, approve, dismiss, name conflict, decided elsewhere, expiry and followed links");
  } finally {
    // A browser that will not close must not leave the daemon or its store behind.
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
