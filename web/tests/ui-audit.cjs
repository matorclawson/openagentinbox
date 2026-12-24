const { chromium } = require("playwright-core");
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
    browser = await chromium.launch({
      executablePath,
      env: fixtureEnv,
      ...(process.platform === "linux" ? {
        args: ["--no-sandbox", "--disable-dev-shm-usage", "--no-zygote", "--single-process"],
      } : {}),
    });
    context = await browser.newContext({
      viewport: { width: 1200, height: 800 },
    });
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    page.on("pageerror", console.error);
    const output = process.env.INBOX_AUDIT_DIR;
    if (!output) throw Error("Set INBOX_AUDIT_DIR");
    fs.mkdirSync(output, {recursive:true});
    for (const width of [1440,390]) for (const color of ["light","dark"]) {
      await page.setViewportSize({width,height:900});
      await page.emulateMedia({colorScheme:color});
      await page.goto(url);
      await page.getByLabel("Setup code").waitFor();
      await page.screenshot({path:path.join(output,`12-setup-${width}-${color}.png`),fullPage:true});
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
    await page.getByRole("link",{name:"View conversation",exact:true}).click();
    await page.getByRole("heading",{name:"Weekly reading list",exact:true}).waitFor();
    const conversation=page.url();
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
    console.log("Captured route baseline in", output);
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
