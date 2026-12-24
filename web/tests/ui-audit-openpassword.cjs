// A disposable broker exercises the real console's browser redirect and callback.
const { execFileSync, spawn } = require("node:child_process");
const { generateKeyPairSync, randomUUID, sign } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const http = require("node:http");
const https = require("node:https");
const os = require("node:os");
const path = require("node:path");

const host = "127.0.0.1";

async function start(server) {
  server.listen(0, host);
  await once(server, "listening");
  return server.address().port;
}

function json(response, body) {
  response.setHeader("Content-Type", "application/json");
  response.end(JSON.stringify(body));
}

async function auditOpenPassword({ browser, daemon, output, freePort, waitForFixture, setupOnly = false }) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oai-broker-audit-"));
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const encode = value => Buffer.from(JSON.stringify(value)).toString("base64url");
  const app = "fixture";
  let broker, proxy, proc, closed, context, spawnError;
  try {
    const key = path.join(dir, "key.pem"), cert = path.join(dir, "cert.pem");
    execFileSync("/usr/bin/openssl", [
      "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
      "-subj", "/CN=localhost", "-keyout", key, "-out", cert,
    ], { stdio: "ignore" });
    const upstream = await freePort();
    proxy = https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert) }, (req, res) => {
      const forward = http.request({
        hostname: host, port: upstream, path: req.url, method: req.method, headers: req.headers,
      }, reply => {
        res.writeHead(reply.statusCode, reply.headers);
        reply.pipe(res);
      });
      forward.on("error", () => {
        res.writeHead(502).end("Fixture unavailable");
      });
      req.pipe(forward);
    });
    const origin = "https://" + host + ":" + await start(proxy);
    let brokerOrigin, decline = false;
    broker = http.createServer((req, res) => {
      req.resume();
      const target = new URL(req.url, brokerOrigin);
      if (target.pathname === "/delegate") {
        const callback = new URL("/api/callback", origin);
        callback.searchParams.set("code", "fixture-code");
        callback.searchParams.set("state", target.searchParams.get("state"));
        res.writeHead(303, { Location: callback.href }).end();
      } else if (target.pathname === "/delegate/exchange") {
        if (decline) {
          res.writeHead(403).end();
          return;
        }
        const now = Math.floor(Date.now() / 1000);
        const header = encode({ alg: "EdDSA", typ: "openpassword-human-delegation+jwt", kid: "fixture" });
        const claims = encode({
          iss: brokerOrigin, hiss: brokerOrigin + "/auth/v1", sub: "owner", org: "fixture",
          app, aud: "openagentinbox", exp: now + 600, nbf: now - 10, classes: [],
        });
        const payload = header + "." + claims;
        const signature = sign(null, Buffer.from(payload), privateKey).toString("base64url");
        json(res, { delegation: payload + "." + signature });
      } else if (target.pathname === "/delegate/status") {
        json(res, { grant: "active", membership: "active", registration: "live" });
      } else if (target.pathname === "/.well-known/openpassword-jwks.json") {
        json(res, { keys: [{ ...publicKey.export({ format: "jwk" }), kid: "fixture" }] });
      } else {
        res.writeHead(404).end();
      }
    });
    brokerOrigin = "http://localhost:" + await start(broker);
    // Use a distinct browser site for the broker so the callback exercises the
    // console's actual top-level navigation and session cookies.
    const instance = randomUUID();
    proc = spawn(daemon, ["serve"], {
      env: {
        HOME: dir, TMPDIR: dir, PATH: "/usr/bin:/bin",
        INBOX_LISTEN: host, INBOX_ORIGIN: origin, INBOX_PORT: String(upstream),
        INBOX_UI: path.resolve(__dirname, "../out"), INBOX_DATA: dir, INBOX_DEPLOY_INSTANCE: instance,
        OPENPASSWORD_ORIGIN: brokerOrigin, OPENPASSWORD_APP: app,
      },
      stdio: ["ignore", "inherit", "inherit"],
    });
    closed = new Promise(resolve => proc.once("close", resolve));
    proc.on("error", error => { spawnError = error; });
    await waitForFixture("http://" + host + ":" + upstream, instance, () =>
      spawnError ?? (proc.exitCode === null ? null : Error("OpenPassword fixture exited: " + proc.exitCode))
    );
    context = await browser.newContext({ ignoreHTTPSErrors: true });
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    const continueButton = page.getByRole("button", { name: "Continue with OpenPassword", exact: true });
    const target = "/settings?tab=mail";
    const callbackResponse = () => page.waitForResponse(
      response => new URL(response.url()).pathname === "/api/callback"
    );
    async function finishSignIn() {
      const callback = callbackResponse();
      await continueButton.click();
      const response = await callback;
      const location = response.headers().location;
      await page.getByRole("button", { name: "Add your first agent" }).waitFor();
      const landing = new URL(page.url());
      if (response.status() !== 303 || location !== "/" || landing.href !== origin + "/inboxes/operator") {
        throw Error("Update the audit: OpenPassword callback or landing page changed");
      }
      return landing.pathname;
    }

    if (setupOnly) {
      await page.goto(origin + target);
      await page.getByLabel("Setup code").fill(fs.readFileSync(path.join(dir, "setup-code"), "utf8").trim());
      await finishSignIn();
      const session = await (await page.request.get(origin + "/api/session")).json();
      if (!session.linked || !session.name || session.setup) throw Error("OpenPassword first setup did not establish the owner");
      console.log("OpenPassword first setup succeeded through disposable broker");
      return;
    }

    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.goto(origin + target);
      await page.getByLabel("Setup code").fill("invalid-fixture-code");
      await continueButton.click();
      await page.getByRole("alert").getByText("Invalid setup code", { exact: true }).waitFor();
      await page.screenshot({ path: path.join(output, `96-openpassword-invalid-setup-${width}-${color}.png`), fullPage: true });
    }
    await page.getByLabel("Setup code").fill(fs.readFileSync(path.join(dir, "setup-code"), "utf8").trim());
    await page.getByLabel("Username").fill("Fixture owner");
    await page.getByLabel("Password", { exact: false }).fill("disposable-test-only");
    await page.getByRole("button", { name: "Create account", exact: true }).click();
    await page.getByRole("link", { name: "Mail & Domains", exact: true }).waitFor();

    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.goto(origin + "/inboxes/operator");
      if (width === 390) await page.getByRole("button", { name: "Mailboxes", exact: true }).click();
      decline = true;
      const failed = callbackResponse();
      await page.getByRole("button", { name: "Link OpenPassword", exact: true }).click();
      if ((await failed).status() !== 502) throw Error("Unexpected link exchange failure status");
      await page.getByText("Upstream request declined", { exact: false }).waitFor();
      await page.screenshot({ path: path.join(output, `106-openpassword-link-declined-${width}-${color}.png`), fullPage: true });
    }
    decline = false;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(origin + "/inboxes/operator");
    const linked = callbackResponse();
    await page.getByRole("button", { name: "Link OpenPassword", exact: true }).click();
    if ((await linked).status() !== 303) throw Error("OpenPassword link callback failed");
    await page.getByRole("button", { name: "Add your first agent" }).waitFor();
    const session = await (await page.request.get(origin + "/api/session")).json();
    if (!session.linked || !session.name) throw Error("OpenPassword identity did not link to the owner");
    console.log("OpenPassword account link succeeded after exchange failures");

    for (const width of [1440, 390]) for (const color of ["light", "dark"]) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: color });
      await page.request.post(origin + "/api/logout", { headers: { Origin: origin }, data: {} });
      await page.goto(origin + target);
      await page.getByRole("heading", { name: "Welcome back" }).waitFor();
      decline = true;
      const failed = callbackResponse();
      await continueButton.click();
      if ((await failed).status() !== 502) throw Error("Unexpected OpenPassword exchange failure status");
      await page.getByText("Upstream request declined", { exact: false }).waitFor();
      await page.screenshot({ path: path.join(output, `97-openpassword-exchange-declined-${width}-${color}.png`), fullPage: true });

      decline = false;
      await page.goto(origin + target);
      const landing = await finishSignIn();
      console.log("OpenPassword broker fixture", width, color, "requested", target, "callback 303 to /, landed at", landing);
      await page.screenshot({ path: path.join(output, `98-openpassword-returned-to-inbox-${width}-${color}.png`), fullPage: true });
    }
  } finally {
    await context?.close();
    proc?.kill();
    await closed;
    proxy?.close();
    broker?.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

module.exports = { auditOpenPassword };
