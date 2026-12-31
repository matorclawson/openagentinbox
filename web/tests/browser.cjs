// Browser stderr and process termination are captured by Playwright's driver.
process.env.DEBUG = "pw:browser";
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

async function sentReload(page,url){
    // Opened from Sent, the pane stays Sent across siblings, grouped and alone, reload and Back.
    await page.evaluate(async()=>{
      const send=(subject,replyTo)=>fetch("/api/desk/send",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({to:"pane-peer",subject,body:"pane",intent:"fyi",replyTo,key:crypto.randomUUID()})}).then(r=>{if(!r.ok)throw Error("send "+r.status);return r.json()});
      const made=await fetch("/api/desk/agents",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({name:"pane-peer"})});
      if(!made.ok)throw Error("add pane-peer "+made.status);
      const peer=(await made.json()).credential;
      await send("pane alone one");
      await send("pane alone two");
      const root=await send("pane grouped");
      // Only the recipient can answer, which makes the message a conversation.
      const answer=await fetch("/api/agent/send",{method:"POST",credentials:"omit",headers:{"Content-Type":"application/json",Authorization:"Bearer "+peer},body:JSON.stringify({to:"operator",subject:"Re: pane grouped",body:"pane",intent:"fyi",replyTo:root.id,key:crypto.randomUUID()})});
      if(!answer.ok)throw Error("answer "+answer.status);
    });
    await page.goto(url+"/inboxes/operator/sent");
    await page.locator(".post-row").filter({hasText:"pane alone one"}).click();
    const sentPane=page.locator('.inbox-pane[aria-label="Sent by operator"]');
    const stays=async what=>{await sentPane.locator(".pane-row[aria-current]").waitFor({timeout:5000}).catch(()=>{throw Error("The Sent pane was lost "+what)})};
    await stays("on opening");
    await sentPane.locator(".pane-row").filter({hasText:"pane alone two"}).click();
    await stays("on a sibling message");
    await sentPane.locator(".pane-row").filter({hasText:"pane grouped"}).click();
    await page.waitForURL("**/inboxes/operator/threads/**");
    await stays("on a conversation");
    await sentPane.locator(".pane-row").filter({hasText:"pane alone one"}).click();
    await stays("on returning to a message");
    await page.waitForURL(u=>u.pathname.startsWith("/messages/") && u.searchParams.get("sentBy")==="operator");
    await page.evaluate(()=>history.replaceState(null,"",location.href));
    await page.reload();
    await stays("on reload");
    await page.goBack();
    await stays("on Back");
    await sentPane.locator(".pane-row").filter({hasText:"pane alone two"}).click();
    await page.waitForURL(u=>u.pathname.startsWith("/messages/"));
    for (const hint of ["pane-peer","unknown-seat"]) {
      const forged = new URL(page.url());
      forged.searchParams.set("sentBy",hint);
      await page.goto(forged.href);
      await stays("after mismatched sender hint");
    }
    console.log("PASS Sent siblings, grouped thread, history-free reload and Back");
    return sentPane;
}

// Model a historical sender absent from both roster feeds. Keep real desk authorization.
async function slowSibling(page,url) {
  const [first,second,third]=await page.evaluate(async()=>{
    const response=await fetch("/api/desk/agents",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({name:"retired"})});
    if(!response.ok) throw Error("create sender "+response.status);
    const {credential}=await response.json();
    const ids=[];
    for(const subject of ["Sibling one","Sibling two","Sibling three"]){
      const sent=await fetch("/api/agent/send",{method:"POST",credentials:"omit",headers:{"Content-Type":"application/json",Authorization:"Bearer "+credential},body:JSON.stringify({to:"operator",subject,body:"pane",intent:"fyi",key:crypto.randomUUID()})});
      if(!sent.ok) throw Error("send sibling "+sent.status);
      ids.push((await sent.json()).id);
    }
    return ids;
  });
  for(const endpoint of ["accounts","live*"]){
    await page.route("**/api/desk/"+endpoint,async route=>{
      const response=await route.fetch();
      const json=await response.json();
      for(const key of ["agents","inboxes"]) if(json[key]) json[key]=json[key].filter(row=>row[0]!=="retired");
      await route.fulfill({response,json});
    });
  }
  await page.goto(url+"/messages/"+first+"?sentBy=retired");
  const pane=page.locator('.inbox-pane[aria-label="Sent by retired"]');
  await pane.locator(".pane-row[aria-current]").waitFor();
  const original=await pane.elementHandle();
  // Hold both answers and deliver the superseded one last.
  async function hold(id){
    const target="**/api/desk/message/"+id;
    let release;
    const pending=new Promise(resolve=>{release=resolve});
    await page.route(target,async route=>{await pending;await route.continue()});
    return {target,release};
  }
  const older=await hold(second), newest=await hold(third);
  const mounted=async()=>{
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
    if(!await original.evaluate(node=>node.isConnected)) throw Error("Historical Sent pane remounted while pending");
  };
  try {
    for(const [label,held] of [["Sibling two",older],["Sibling three",newest]]){
      await Promise.all([
        page.waitForRequest(held.target),
        pane.locator(".pane-row").filter({hasText:label}).click(),
      ]);
      await mounted();
    }
    for(const held of [newest,older]){
      const response=page.waitForResponse(held.target);
      held.release();
      if(!(await response).ok()) throw Error("Sibling response failed");
      await mounted();
    }
    await page.waitForURL(u=>u.pathname==="/messages/"+third && u.searchParams.get("sentBy")==="retired");
    await pane.locator(".pane-row[aria-current]").filter({hasText:"Sibling three"}).waitFor();
    await page.getByRole("heading",{name:"Sibling three",exact:true}).first().waitFor();
  } finally { older.release(); newest.release(); }
  console.log("PASS absent roster, two pending Sent clicks, late older response and mounted pane");
}

(async () => {
  const daemon = process.argv[2];
  if (!daemon || !path.isAbsolute(daemon)) throw Error("Supply the absolute path of the built fixture daemon");
  const arch = process.arch === "x64" ? "amd64" : process.arch;
  const native = daemon;
  fs.accessSync(daemon, fs.constants.X_OK);
  fs.accessSync(native, fs.constants.X_OK);
  if (!process.env.TMPDIR || !path.isAbsolute(process.env.TMPDIR) ||
      Buffer.byteLength(os.tmpdir()) + 64 > 103)
    throw Error("Use a short absolute TMPDIR in the private runner scratch");
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "oai-browser-")));
  const fixtureEnv = { HOME: dir, TMPDIR: os.tmpdir(), PATH: "/usr/bin:/bin" };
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
        args: ["--no-sandbox", "--disable-dev-shm-usage"],
      } : {}),
    });
    browser.on("disconnected",()=>console.error("Chromium disconnected"));
    context = await browser.newContext({
      viewport: { width: 1200, height: 800 },
    });
    context.on("page",p=>p.on("crash",()=>console.error("Chromium renderer crashed")));
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    page.on("pageerror", console.error);
    await page.goto(url + "/login/reset");
    await page.getByRole("heading",{name:"Recover access"}).waitFor();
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
    if(process.argv[3]==="--sent-only"){await sentReload(page,url);await slowSibling(page,url);return;}
    const workspace = page.getByLabel(/^Switch workspace, current workspace /);
    await workspace.waitFor();
    if (!(await workspace.innerText()).includes(new URL(url).host)) throw Error("Workspace switcher did not show the host");
    await page.locator(".account-footer").getByText(/^rod$/i).waitFor();
    await workspace.click();
    await page.getByLabel("Workspace URL").fill("https://workspace.example.test");
    await page.getByRole("button", {name: "Add workspace"}).click();
    await page.getByRole("link", {name: "workspace.example.test", exact: true}).waitFor();
    await workspace.click();
    await page.getByRole("button", {name: "Settings", exact: true}).click();
    const settingsNav = page.getByRole("navigation", {name: "Settings sections"});
    await page.getByText("Installed server version", {exact: true}).waitFor();
    await settingsNav.getByRole("link", {name: "General"}).click();
    await page.getByRole("group", {name: "Appearance"}).waitFor();
    await settingsNav.getByRole("link", {name: "About"}).click();
    await page.getByText("Installed server version", {exact: true}).waitFor();
    await settingsNav.getByRole("link", {name: "Mail & Domains"}).click();
    await page.getByRole("heading", {name: /Choose where your agents receive email/}).waitFor();
    // Addresses are offered once there is a domain to put them on.
    if (await page.getByRole("heading", {name: "Agent addresses and sending permissions"}).count()) throw Error("Addresses are offered before a domain");
    await page.getByLabel("Email domain").fill("agents.example.test");
    await page.getByLabel("Public IP of your mail server").fill("203.0.113.7");
    await page.getByRole("button", {name: "Save domain"}).click();
    await page.getByText("Domain settings saved.").waitFor();
    await page.route("**/api/desk/email/aliases", route => route.fulfill({status: 503, contentType: "application/json", body: JSON.stringify({error: "refused for the test"})}));
    const aliasForm = page.locator("form").filter({hasText: "Additional name"});
    await aliasForm.getByLabel("Additional name").fill("customer-support");
    await aliasForm.getByRole("button", {name: "Add alias"}).click();
    await aliasForm.getByRole("alert").filter({hasText: "refused for the test"}).waitFor();
    await page.unroute("**/api/desk/email/aliases");
    const home = page.getByRole("link", {name: "OpenAgentInbox home"});
    if (await home.getAttribute("href") !== "/") throw Error("Brand link does not point home");
    await home.click();
    await page.getByRole("heading", {name: "Workspace activity"}).waitFor();
    if (!page.url().endsWith("/activity")) throw Error("Home is not Activity: " + page.url());
    await page.getByRole("button",{name:"Agents",exact:true}).click();
    // Agents is three pages: the list, adding, and settings.
    const agentsTab=name=>page.getByRole("navigation",{name:"Agent pages"}).getByRole("link",{name}).click();
    await agentsTab(/^Add an agent/);
    await page.getByText("Pair a CLI on a new machine").click();
    await page.getByRole("button",{name:"Generate pairing token"}).click();
    const pairCode=await page.getByLabel("Pairing token",{exact:true}).inputValue();
    if(!(await page.getByLabel("Login command",{exact:true}).textContent()).startsWith("openagentinbox login http"))throw Error("The login command is not a complete copyable block");
    await page.locator(".copy-value").filter({has:page.getByLabel("Login command",{exact:true})}).getByRole("button",{name:"Copy",exact:true}).waitFor();
    const login=child.spawnSync(native,["login",url],{env:fixtureEnv,input:pairCode+"\n",encoding:"utf8"});
    if(login.status!==0 || JSON.parse(login.stdout).status!=="paired")throw Error("CLI login failed");
    await page.getByText("CLI paired.",{exact:true}).waitFor();
    // The only paired CLI is already chosen: adding a name is typing it and pressing one button.
    await page.getByLabel("Agent names",{exact:true}).fill("onboarding-demo");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    await page.getByText(/^Added onboarding-demo to /).waitFor();
    const onboard=child.spawnSync(native,["onboard",url],{env:fixtureEnv,encoding:"utf8"});
    if(onboard.status!==0||JSON.parse(onboard.stdout).status!=="verified")throw Error("Native onboarding failed: "+onboard.stderr);
    await page.getByText(/CLI verified/).first().waitFor();
    const snapshot = await page.evaluate(async () => (await fetch("/api/desk/live")).json());
    const fleet = await page.context().newPage();
    const receipts = Array.from({length:76}, (_, i) => [
      "fleet-seat-" + String(i).padStart(2, "0"), "Mac-mini.local", "rodadmin",
      Date.UTC(2026,10,23,4,45,40) + Math.floor(i*10/75)*1000, 0, "", "paired-mac"
    ]);
    await fleet.route("**/api/desk/live?**", route => route.fulfill({json:{...snapshot,onboarding:receipts}}));
    await fleet.goto(url+"/agents?tab=add");
    const card = fleet.getByRole("region",{name:"Onboarding status"});
    await card.getByRole("heading",{name:"76 CLI verified · 0 ticket verified · 0 access enabled"}).waitFor();
    await card.getByText("Mac-mini.local · Authorized by rodadmin",{exact:true}).waitFor();
    if(await card.getByRole("table").count()) throw Error("Healthy receipts must start collapsed");
    await card.getByRole("button",{name:"Browse receipts"}).click();
    if(await card.locator("tbody tr").count()!==10) throw Error("Incorrect receipt page size");
    await card.getByRole("button",{name:"Next"}).click();
    await card.getByRole("rowheader",{name:"fleet-seat-10"}).waitFor();
    await card.getByLabel("Find a seat").fill("seat-75");
    await card.getByRole("rowheader",{name:"fleet-seat-75"}).waitFor();
    if(await card.locator("time").getAttribute("datetime")!=="2026-11-23T04:45:50.000Z") throw Error("Wrong receipt timestamp");
    await fleet.setViewportSize({width:390,height:844});
    receipts[0][3]=0;
    receipts[1][3]=0; receipts[1][4]=Date.now()+600000; receipts[1][5]="profile-conflict";
    receipts[2][3]=0; receipts[2][4]=Date.now()+600000;
    await fleet.reload();
    await card.getByRole("heading",{name:"73 CLI verified · 0 ticket verified · 0 access enabled"}).waitFor();
    await card.getByText("Authorization expired",{exact:true}).waitFor();
    await card.getByText("Profile conflict",{exact:true}).waitFor();
    if(await card.locator("tbody tr").count()!==2) throw Error("Expected attention filter");
    if(await card.evaluate(el=>el.getBoundingClientRect().right>innerWidth || el.scrollWidth>el.clientWidth+1)) throw Error("Mobile receipts overflow");
    await card.getByRole("combobox").selectOption("waiting");
    await card.getByRole("rowheader",{name:"fleet-seat-02"}).waitFor();
    if (process.env.INBOX_SCREENSHOT_DIR) {
      await fleet.setViewportSize({width:1440,height:900});
      await card.getByLabel("Find a seat").fill("");
      await card.getByRole("combobox").selectOption("all");
      fs.mkdirSync(process.env.INBOX_SCREENSHOT_DIR, {recursive:true});
      await fleet.screenshot({path:path.join(process.env.INBOX_SCREENSHOT_DIR,"onboarding-status.png"),fullPage:true});
    }
    await fleet.close();
    // Removing a silent host from Activity asks first, like every other revocation.
    const silent = await page.context().newPage();
    const removed = [];
    await silent.route("**/api/desk/live?**", route => route.fulfill({json:{...snapshot,probes:[["old-host",0,1,0,"cli:old"]]}}));
    await silent.route("**/api/desk/pair/revoke", route => { removed.push(route.request().postDataJSON().id); return route.fulfill({json:{ok:true}}); });
    await silent.goto(url+"/activity");
    await silent.getByRole("button",{name:"Remove host old-host",exact:true}).click();
    await silent.getByRole("button",{name:"Cancel",exact:true}).click();
    await silent.getByRole("button",{name:"Remove host old-host",exact:true}).click();
    if(removed.length)throw Error("A host was removed without confirmation");
    const sent = silent.waitForResponse("**/api/desk/pair/revoke");
    await silent.getByRole("button",{name:"Yes, remove this host",exact:true}).click();
    await sent;
    if(removed.join()!=="cli:old")throw Error("The confirmation removed the wrong host: "+removed.join());
    if(await silent.evaluate(()=>document.activeElement.textContent)!=="Delivery health")throw Error("Removing a host dropped focus");
    // An earlier roster's row goes away once cancelled, so its confirmation hands focus to the heading.
    const canceled = [];
    await silent.close();
    const roster = await page.context().newPage();
    await roster.route("**/api/desk/live?**", route => route.fulfill({json:{...snapshot,roster:canceled.length?[]:[["old-roster",2,Date.now()+3600000,"old/roster"]]}}));
    await roster.route("**/api/desk/roster/cancel", route => { canceled.push(route.request().postDataJSON().id); return route.fulfill({json:{ok:true}}); });
    await roster.goto(url+"/agents?tab=add");
    await roster.getByRole("button",{name:"Cancel remaining tickets",exact:true}).click();
    await roster.getByRole("button",{name:"Yes, cancel tickets",exact:true}).click();
    await roster.getByText("Unclaimed tickets canceled.",{exact:true}).waitFor();
    if(canceled.join()!=="old/roster")throw Error("The confirmation cancelled the wrong roster: "+canceled.join());
    if(!(await roster.evaluate(()=>document.activeElement.textContent)).startsWith("Paired CLIs"))throw Error("Cancelling tickets dropped focus");
    await roster.close();
    // A name given a token and then sent to the CLI too keeps that token on the page.
    await page.getByLabel("Where it runs",{exact:true}).selectOption("token");
    await page.getByLabel("Agent names",{exact:true}).fill("kept-token");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    const kept=(await page.getByLabel("Token for kept-token",{exact:true}).textContent()).trim();
    await page.getByLabel("Where it runs",{exact:true}).selectOption({index:0});
    await page.getByLabel("Agent names",{exact:true}).fill("kept-token");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    await page.getByText(/^Added kept-token to /).waitFor();
    if((await page.getByLabel("Token for kept-token",{exact:true}).textContent()).trim()!==kept)throw Error("Adding to the CLI dropped the token");
    // Revoking asks first: backing out leaves the CLI paired.
    const revokeCLI=page.getByRole("button",{name:/^Revoke CLI /});
    await revokeCLI.click();
    const focusedText=()=>page.evaluate(()=>document.activeElement.textContent.trim());
    if(await focusedText()!=="Cancel")throw Error("The confirmation did not take focus");
    await page.keyboard.press("Escape");
    if(await focusedText()!=="Revoke CLI…")throw Error("Escape did not return focus to the revoke button");
    await revokeCLI.press("Enter");
    await page.keyboard.press("Enter");
    if(await focusedText()!=="Revoke CLI…")throw Error("Cancel did not return focus to the revoke button");
    if(child.spawnSync(native,["status",url],{env:fixtureEnv,encoding:"utf8"}).status!==0)throw Error("CLI revoked without confirmation");
    await revokeCLI.click();
    await page.getByRole("button",{name:"Yes, revoke CLI",exact:true}).click();
    await page.getByText("CLI revoked.",{exact:true}).waitFor();
    if(await page.evaluate(()=>document.activeElement===document.body))throw Error("Revoking a CLI dropped focus");
    const status=child.spawnSync(native,["status",url],{env:fixtureEnv,encoding:"utf8"});
    if(status.status!==1||!status.stderr.includes("401"))throw Error("CLI still authorized after revocation");
    const discovery = await (
      await fetch(url + "/.well-known/openagentinbox.json")
    ).json();
    if(discovery.mode!=="nonlinear"||discovery.cli!=="openagentinbox")throw Error("Unexpected deployment discovery");
    for(const route of ["/clients/linux-amd64","/install-client.sh","/setup-mail-edge.sh"]){
      if((await fetch(url+route)).status!==410)throw Error("Unsafe distribution route "+route);
    }
    const cli = native;
    const exec = require("node:util").promisify(child.execFile);
    const call = async (...args) =>
      JSON.parse(
        (
          await exec(cli, args, {
            env: {
              ...fixtureEnv,
              OPENAGENTINBOX_PROFILE: path.join(dir, "codex/agent.json"),
            },
          })
        ).stdout,
      );
    const req = await call("join", url, "research");
    if (req.status !== "pending") throw Error("missing pending state");
    if(await page.getByRole("heading",{name:"Workspace activity"}).count()) throw Error("Activity leaked onto Agents");
    await page.getByRole("button",{name:"Activity",exact:true}).click();
    await page.waitForURL(/\/activity$/);
    await page.reload();
    await page.getByRole("heading",{name:"Workspace activity"}).waitFor();
    await page.getByRole("button", {name:/Awaiting approval.*1/}).click();
    await page.getByRole("button", {name:"Approve research",exact:true}).click();
    await page.getByText("Access granted to research.",{exact:true}).waitFor();
    if ((await call("join", url, "research")).status !== "active")
      throw Error("enrollment not active");
    await page.getByRole("button", { name: "Compose" }).click();
    await page.getByRole("heading", {name: "New message"}).waitFor();
    if (await page.getByRole("button", {name: "Compose", exact: true}).count()) throw Error("Compose is offered while composing");
    const message = page.getByRole("textbox", {name: "Message", exact: true});
    await message.fill("A draft that must survive");
    await page.getByRole("button", {name: "Inbox", exact: true}).click();
    await page.getByRole("button", {name: "Compose", exact: true}).click();
    if (await message.inputValue() !== "A draft that must survive") throw Error("Draft was lost on navigation");
    await page.reload();
    await message.waitFor();
    if (await message.inputValue() !== "A draft that must survive") throw Error("Draft was lost on reload");
    const another = await context.newPage();
    await another.goto(url+"/compose");
    const remote = another.getByRole("textbox",{name:"Message",exact:true});
    await remote.waitFor();
    if(await remote.inputValue()!=="A draft that must survive")throw Error("Other tab did not recover the draft");
    await page.evaluate(()=>{
      const key=Object.keys(localStorage).find(k=>k.startsWith("ac.zeo.openagentinbox.draft.") && k.endsWith(',"new"]'));
      window.lockKey=key;
      window.originalRevision=JSON.parse(localStorage.getItem(key)).rev;
      return new Promise(done=>navigator.locks.request(key,()=>new Promise(release=>{
        window.unlockDraft=release;
        done();
      })));
    });
    const queued=n=>page.waitForFunction(async n=>(await navigator.locks.query()).pending.filter(e=>e.name===window.lockKey).length>=n,n);
    await remote.fill("Updated in another tab");
    await queued(1);
    await message.fill("Racing text");
    await queued(2);
    await page.evaluate(()=>window.unlockDraft());
    await page.getByRole("button",{name:"Load saved version"}).waitFor();
    if(await message.inputValue()!=="Racing text")throw Error("Live editor was overwritten");
    await page.waitForFunction(async()=>!(await navigator.locks.query()).pending.some(e=>e.name===window.lockKey));
    if(!await page.evaluate(()=>JSON.parse(localStorage.getItem(window.lockKey)).rev===window.originalRevision+1))throw Error("Two writers committed");
    console.log("PASS simultaneous queued writers, one revision, losing editor retained");
    if(!await page.getByRole("button",{name:"Send message",exact:true}).isDisabled())throw Error("Stale tab may send");
    await another.close();
    await page.getByRole("button",{name:"Load saved version"}).click();
    await page.waitForFunction(()=>document.querySelector(".composer textarea")?.value==="Updated in another tab");
    await page.evaluate(()=>{
      const key=Object.keys(localStorage).find(k=>k.startsWith("ac.zeo.openagentinbox.draft.") && k.endsWith(',"new"]'));
      const record=JSON.parse(localStorage.getItem(key));
      record.expires=Date.now()-1000;
      localStorage.setItem(key,JSON.stringify(record));
    });
    await page.reload();
    await message.waitFor();
    if(await message.inputValue())throw Error("Expired draft survived");
    await message.fill("discard me");
    console.log("PASS cross-tab draft recovery, conflict detection, closed-tab recovery and expiry");
    await page.getByRole("button", {name: "Discard draft"}).click();
    if (await message.inputValue() !== "") throw Error("Discard kept the draft");
    await page.getByLabel("To", { exact: true }).fill("research");
    await page.getByRole("button", { name: "research", exact: true }).click();
    await page.getByText("Request", { exact: true }).click();
    await page
      .getByLabel("Subject", { exact: true })
      .fill("Weekly reading list");
    await page
      .getByLabel("Message", { exact: true })
      .fill("Send me the three papers you recommend.");
    await page.getByRole("button", { name: "Send message" }).click();
    await page.getByText("Message sent.", { exact: true }).waitFor();
    const mail = await call("inbox");
    if (mail.rows.length !== 1) throw Error("agent inbox");
    if (
      (await call("read", mail.rows[0].id)).body !==
      "Send me the three papers you recommend."
    )
      throw Error("agent body");
    // Exercise the partial page UI separately from the 9,001-message storage fixture.
    const scan=await context.newPage();
    await scan.route("**/api/desk/threads?**",route=>{
      const deeper=new URL(route.request().url()).searchParams.get("before")==="77";
      return route.fulfill({json:{rows:[],next:deeper?null:"77",scanIncomplete:!deeper}});
    });
    await scan.goto(url+"/inboxes/operator?q=deploy");
    const more=scan.getByRole("button",{name:"Continue deeper search"});
    await more.waitFor();
    if(await scan.getByText("No matching messages").count())throw Error("Incomplete scan shown as empty");
    await more.click();
    await scan.getByText("No matching messages").waitFor();
    await scan.close();
    console.log("PASS empty partial search continues with the server cursor");
    const reply = await call(
      "reply", mail.rows[0].id,
      "operator",
      "Your reading list",
      "The reading list is ready.",
    );
    if (!reply.id) throw Error("Agent reply did not return a message ID");
    await page.getByRole("button", { name: "Inbox", exact: true }).click();
    await page.locator(`a[data-message="${reply.id}"]`)
      .getByText("Your reading list", { exact: true }).click();
    await page.getByRole("heading", { name: "Weekly reading list", exact: true }).waitFor();
    const latest = page.locator(`button[aria-controls="conversation-message-${reply.id}"]`);
    if (await latest.getAttribute("aria-expanded") !== "true") throw Error("Latest reply did not open automatically");
    const earlier = page.getByRole("button", { name: /Weekly reading list/ });
    if (await earlier.getAttribute("aria-expanded") !== "false") throw Error("Earlier message opened automatically");
    await earlier.click();
    await page.getByText("Send me the three papers you recommend.", { exact: true }).waitFor();
    await earlier.click();
    await page.getByLabel("Reply", { exact: true }).fill("**Thanks** for the list. https://example.com/papers");
    await page.getByLabel("Reply", { exact: true }).press("Control+Enter");
    await page.getByText("Reply sent.", { exact: true }).waitFor();
    await page.getByRole("link", { name: "https://example.com/papers", exact: true }).waitFor();
    const linked = (await call("inbox")).rows[0];
    if ((await call("read", linked.id)).thread !== mail.rows[0].id) throw Error("Inline reply left the conversation");
    const conversation = new URL(page.url());
    for (const period of ["month", "week", "day", "band"]) {
      const saved = new URL(conversation);
      saved.pathname += "/timeline";
      saved.search = new URLSearchParams({period, start: String(Date.UTC(2024, 1, 1))});
      const scale = period === "month" ? "calendar-month" : period;
      const loaded = page.waitForResponse(response =>
        response.url().includes("/api/desk/threads/") &&
        new URL(response.url()).searchParams.get("zoom") === scale && response.ok());
      await page.goto(saved.href);
      await loaded;
      await page.getByRole("heading", {name: "No messages in this period", exact: true}).waitFor();
      if (await page.getByText("The reading list is ready.", {exact: true}).count())
        throw Error("Saved " + period + " link showed a message outside its window");
    }
    await page.goto(conversation.href);
    await page.getByRole("heading", {name: "Weekly reading list", exact: true}).waitFor();
    const incoming = latest.locator("..");
    if (await latest.getAttribute("aria-expanded") === "false") await latest.click();
    await incoming.getByRole("link", { name: "Open message page", exact: true }).click();
    await page.waitForURL(`**/messages/${reply.id}`);
    await page.getByText("The reading list is ready.").waitFor();
    const receipt=await call("receipt",mail.rows[0].id);
    if(receipt.state!=="resolved"||receipt.opened<=0||receipt.replied<=0)throw Error("Incomplete request receipt");
    const permalink = page.url();
    const messageID = new URL(permalink).pathname.split("/")[2];
    if (!messageID) throw Error("Missing message permalink");
    await page.reload();
    await page.getByText("The reading list is ready.").waitFor();
    await page.context().grantPermissions(["clipboard-read","clipboard-write"]);
    await page.getByRole("button",{name:"Copy message ID"}).click();
    await page.getByText("Message ID copied.", { exact: true }).waitFor();
    if (await page.evaluate(()=>navigator.clipboard.readText()) !== messageID) throw Error("Wrong ID copied");
    const agents = await page.evaluate(async () => {
      const result=[];
      for(let i=1;i<=75;i++){
        const name="seat-"+String(i).padStart(2,"0");
        const r=await fetch("/api/desk/agents",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({name})});
        if(!r.ok)throw Error("create test seat "+i);
        if(i===75)result.push(await r.json());
      }
      return result;
    });
    const seat=agents[0].name;
    const profiles=path.join(dir,".config/ac.zeo/openagentinbox/seats");
    fs.mkdirSync(profiles,{recursive:true});
    fs.writeFileSync(path.join(profiles,seat+".json"),JSON.stringify({name:seat,origin:url,token:agents[0].credential}),{mode:0o600});
    const seatCLI=(...args)=>child.spawnSync(native,["--seat",seat,...args],{env:fixtureEnv,encoding:"utf8"});
    if(JSON.parse(seatCLI("whoami").stdout).name!==seat || !seatCLI("read",messageID).stderr.includes("404"))throw Error("Unexpected initial seat access");
    await page.getByText("Share access", { exact: true }).click();
    await page.getByLabel("Grant read access to an agent").fill(seat);
    await page.getByRole("button",{name:"Grant access"}).click();
    await page.getByText(seat+" can now read this message by ID.").waitFor();
    if(JSON.parse(seatCLI("read",messageID).stdout).id!==messageID || fs.existsSync(path.join(profiles,"../agent.json")))throw Error("Seat profile lookup failed");
    await page.getByRole("button", {name: "Compose", exact: true}).click();
    const recipient = page.getByRole("searchbox", {name: "To", exact: true});
    await recipient.fill("research");
    await recipient.press("Enter");
    await page.getByRole("button", {name: "Remove research", exact: true}).waitFor();
    await recipient.fill(seat);
    await page.getByRole("button", {name: seat, exact: true}).click();
    const removeSeat = page.getByRole("button", {name: "Remove " + seat, exact: true});
    await removeSeat.click();
    await removeSeat.waitFor({state: "detached"});
    await recipient.fill(seat);
    await recipient.press("Enter");
    await removeSeat.waitFor();
    await page.getByRole("radio", {name: "Request", exact: true}).check();
    const deadline = await page.evaluate(() => {
      const date = new Date(Date.now() + 60 * 60 * 1000);
      date.setSeconds(0, 0);
      const local = new Date(date.getTime() - date.getTimezoneOffset() * 60 * 1000);
      return {input: local.toISOString().slice(0, 16), timestamp: date.getTime()};
    });
    await page.getByLabel("Reply due (optional)", {exact: true}).fill(deadline.input);
    const groupSubject = "Review the reading list";
    await page.getByLabel("Subject", {exact: true}).fill(groupSubject);
    await page.getByLabel("Message", {exact: true}).fill("Compare your recommendations.");
    await page.getByLabel("Message", {exact: true}).press("Control+Enter");
    await page.getByText("Message sent.", {exact: true}).waitFor();
    const researchDelivery = (await call("inbox")).rows.find(row => row.subject === groupSubject);
    const seatDelivery = JSON.parse(seatCLI("inbox").stdout).rows.find(row => row.subject === groupSubject);
    if (!researchDelivery || !seatDelivery || researchDelivery.id !== seatDelivery.id)
      throw Error("Compose did not deliver the same request to both inboxes");
    const researchReceipt = await call("receipt", researchDelivery.id);
    const seatReceipt = JSON.parse(seatCLI("receipt", seatDelivery.id).stdout);
    if (researchReceipt.recipient !== "research" || seatReceipt.recipient !== seat ||
        [researchReceipt, seatReceipt].some(receipt => receipt.state !== "pending" || receipt.due !== deadline.timestamp))
      throw Error("Compose did not preserve the deadline on both recipient receipts");
    await page.goto(url + "/messages/" + researchDelivery.id);
    await page.getByText("Delivery details", {exact: true}).click();
    const recipientReceipts = page.getByRole("list", {name: "Recipient receipts", exact: true});
    for (const name of ["research", seat]) {
      await recipientReceipts.getByRole("listitem").filter({hasText: name}).filter({hasText: "Request · pending"}).waitFor();
    }

    // A second sender in the thread must not take over a reply already being written.
    const replyBox = page.getByLabel("Reply", {exact: true});
    const addressee = page.locator(".inline-composer .compose-address b");
    await call("reply", researchDelivery.id, "operator", "Re: " + groupSubject, "Mine first.");
    const groupThread = new URL(permalink);
    groupThread.pathname = conversation.pathname.replace(mail.rows[0].id, researchDelivery.id);
    await page.goto(groupThread.href);
    await replyBox.fill("Meant for research");
    if (await addressee.innerText() !== "research") throw Error("Inline reply did not start with the latest sender");
    const secondReply = seatCLI("reply", seatDelivery.id, "operator", "Re: " + groupSubject, "Mine second.");
    if (secondReply.status !== 0) throw Error("Second sender could not reply: " + secondReply.stderr);
    await page.reload();
    await page.getByText("Mine second.", {exact: true}).waitFor();
    if (await addressee.innerText() !== "research") throw Error("A newer message retargeted the saved reply");
    if (await replyBox.inputValue() !== "Meant for research") throw Error("Inline draft was lost on reload");
    await replyBox.press("Control+Enter");
    await page.getByText("Reply sent.", {exact: true}).waitFor();
    if ((await call("read", (await call("inbox")).rows[0].id)).body !== "Meant for research")
      throw Error("The saved reply did not reach its addressee");
    await page.locator(".inline-composer .compose-address b").filter({hasText: seat}).waitFor();
    await replyBox.fill("Discard me");
    await page.getByRole("button", {name: "Discard draft"}).click();
    if (await addressee.innerText() !== seat) throw Error("Discard did not return to the latest sender");

    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    // The message page holds the same reply box as the conversation.
    const draft = page.getByRole("textbox", {name: "Reply", exact: true});
    await draft.fill("A reply that must survive");
    await page.reload();
    await draft.waitFor();
    if (await draft.inputValue() !== "A reply that must survive") throw Error("Reply draft was lost on reload");
    await page.getByRole("button", {name: "Agents", exact: true}).click();
    await page.getByRole("navigation", {name: "Agent pages"}).waitFor();
    await page.goBack();
    await draft.waitFor();
    if (await draft.inputValue() !== "A reply that must survive") throw Error("Reply draft was lost in history");
    await page.evaluate(() => sessionStorage.setItem("openagentinbox.draft-owner", "someone else"));
    await page.reload();
    await draft.waitFor();
    if (await draft.inputValue() !== "") throw Error("Another owner's draft was shown");
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    await page.keyboard.press("ControlOrMeta+k");
    const switcher = page.getByRole("dialog", {name: "Search"});
    await switcher.getByRole("searchbox", {name: "Find a page or inbox"}).fill(seat);
    await switcher.getByRole("link").filter({hasText: seat}).first().click();
    await switcher.waitFor({state: "hidden"});
    if(!page.url().endsWith("/inboxes/"+seat))throw Error("Wrong inbox URL");
    await page.goBack();
    await page.getByText("The reading list is ready.").waitFor();
    await page.goForward();
    await page.getByRole("heading",{name:"Inbox",exact:true}).waitFor();
    await page.keyboard.press("?");
    const sheet = page.getByRole("dialog", {name: "Keyboard shortcuts"});
    await sheet.waitFor();
    await page.keyboard.press("Escape");
    await sheet.waitFor({state: "hidden"});
    const topbarSearch = page.getByRole("button", {name: "Search pages and inboxes"});
    if (await topbarSearch.isVisible()) throw Error("The desktop offers a second search button");
    await page.setViewportSize({width: 600, height: 800});
    await topbarSearch.waitFor();
    await page.setViewportSize({width: 1200, height: 800});
    await page.getByRole("button", {name: "Find an inbox"}).click();
    await switcher.getByRole("searchbox", {name: "Find a page or inbox"}).fill("abt ver");
    await page.keyboard.press("Enter");
    await switcher.waitFor({state: "hidden"});
    await page.getByText("Installed server version").waitFor();
    if(!page.url().endsWith("/settings/about"))throw Error("Search did not open Settings, About");
    // Permalinks load directly and survive a reload; earlier ?tab= links are replaced by them.
    for (const [from, to, shown] of [["/settings/security","/settings/security","Workspace identity"],["/settings?tab=updates", "/settings/updates", "Installed server version"],
      ["/settings/updates", "/settings/updates", "Installed server version"], ["/settings?tab=about", "/settings/about", "Installed server version"],
      ["/settings?tab=mail", "/settings/mail", "Choose where your agents receive email"], ["/mail-setup", "/settings/mail", "Choose where your agents receive email"], ["/agents?tab=add", "/agents/new", "Pair a CLI on a new machine"], ["/settings", "/settings/about", "Installed server version"], ["/", "/activity", "Workspace activity"]]) {
      await page.goto(url+from);
      for (const visit of ["first load", "reload"]) {
        await page.getByText(shown).first().waitFor();
        if (page.url() !== url+to) throw Error(from+" shows "+page.url()+" on "+visit+", not "+to);
        if (visit === "first load") await page.reload();
      }
    }
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    await page.getByRole("button",{name:"Agents",exact:true}).click();
    await page.getByText("Rename inboxes from a roster",{exact:true}).click();
    await page.getByLabel("Existing address and current seat name").fill("seat-75 customer-support");
    await page.getByRole("button",{name:"Preview mappings"}).click();
    await page.getByText("Ready to apply.",{exact:true}).waitFor();
    await page.getByRole("button",{name:"Apply mappings"}).click();
    await page.getByText("Mappings applied.",{exact:true}).waitFor();
    await page.getByText("Revoke inbox access from a list",{exact:true}).click();
    await page.getByLabel("Current addresses to revoke").fill("seat-71\nseat-72");
    await page.getByRole("button",{name:"Preview revocation"}).click();
    await page.getByRole("button",{name:"Revoke 2 credentials"}).click();
    await page.getByText("2 credentials revoked.",{exact:true}).waitFor();
    if(JSON.parse(seatCLI("whoami").stdout).name!=="customer-support")throw Error("Rename did not reach native CLI");
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    // A request is answered with one click; deferring picks tomorrow morning.
    const asked = seatCLI("request", "operator", "Choose a venue", "Which room?");
    if (asked.status !== 0) throw Error("Seat could not ask: " + asked.stderr);
    const askedID = JSON.parse(asked.stdout).id;
    await page.goto(url + "/messages/" + askedID);
    const answers = page.getByRole("group", {name: "Answer this request"});
    await answers.getByRole("button", {name: "Defer to tomorrow"}).click();
    await page.getByText(/Request · deferred · Due /).waitFor();
    const morning = await page.evaluate(() => { const d = new Date(); d.setDate(d.getDate() + 1); d.setHours(9, 0, 0, 0); return d.getTime(); });
    const deferred = JSON.parse(seatCLI("receipt", askedID).stdout);
    if (deferred.state !== "deferred" || deferred.due !== morning) throw Error("Defer did not set tomorrow morning");
    // A time the person chooses is kept to the minute.
    const chosen = await page.evaluate(() => {
      const date = new Date(Date.now() + 3 * 60 * 60 * 1000);
      date.setSeconds(0, 0);
      return {input: new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16), time: date.getTime()};
    });
    await answers.getByText("Another time", {exact: true}).click();
    await answers.getByLabel("Next update (local time)").fill(chosen.input);
    const saved = page.waitForResponse(response => response.url().endsWith("/api/desk/request") && response.ok());
    await answers.getByRole("button", {name: "Defer until then"}).click();
    await saved;
    if (JSON.parse(seatCLI("receipt", askedID).stdout).due !== chosen.time) throw Error("The chosen defer time was not kept");
    await answers.getByRole("button", {name: "Accept"}).click();
    await answers.getByRole("button", {name: "Accept"}).waitFor({state: "detached"});
    // A slow answer does not take over the message opened in the meantime.
    const other = seatCLI("request", "operator", "Choose a date", "Which day?");
    if (other.status !== 0) throw Error("Seat could not ask again: " + other.stderr);
    const otherPath = "/messages/" + JSON.parse(other.stdout).id;
    let release;
    const held = new Promise(resolve => release = resolve);
    await page.route("**/api/desk/request", async route => { await held; await route.continue(); });
    await answers.getByRole("button", {name: "Done"}).click();
    await page.locator(`.inbox-pane .pane-row[href="${otherPath}"]`).click();
    await page.getByRole("heading", {name: "Choose a date"}).waitFor();
    const late = page.waitForResponse(response => response.url().endsWith("/api/desk/message/" + askedID));
    release();
    await late;
    await page.unroute("**/api/desk/request");
    await page.waitForTimeout(300);
    if (!await page.getByRole("heading", {name: "Choose a date"}).isVisible()) throw Error("A late answer replaced the open message");
    if (JSON.parse(seatCLI("receipt", askedID).stdout).state !== "resolved") throw Error("Done did not resolve the request");
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    // Beside an opened message the inbox list stays, holds its place, and does not move between siblings.
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    const pane=page.locator(".inbox-pane");
    await pane.locator(".pane-row").first().waitFor();
    const hrefs=await pane.locator(".pane-row").evaluateAll(rows=>rows.map(row=>row.getAttribute("href")));
    const boxes=[];
    for(const href of hrefs.slice(0,3)){
      await pane.locator(`.pane-row[href="${href}"]`).click();
      await page.waitForURL("**"+href);
      await pane.locator(`.pane-row[href="${href}"][aria-current]`).waitFor();
      boxes.push(await pane.evaluate(el=>{const b=el.getBoundingClientRect();return [b.x,b.width].join()}));
    }
    if(new Set(boxes).size!==1)throw Error("The list moved between siblings: "+boxes.join(" | "));
    const sentPane=await sentReload(page,url);
    // The pane reaches past the newest page without leaving the opened message.
    await page.evaluate(async()=>{
      for(let i=1;i<=45;i++){
        const r=await fetch("/api/desk/send",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({to:"pane-peer",subject:"pane filler "+i,body:"pane",intent:"fyi",key:crypto.randomUUID()})});
        if(!r.ok)throw Error("filler "+r.status);
      }
    });
    await page.goto(url+"/inboxes/operator/sent");
    await page.locator(".post-row").filter({hasText:"pane filler 45"}).click();
    const oldest=sentPane.locator(".pane-row").filter({hasText:"pane alone one"});
    await sentPane.locator(".pane-row[aria-current]").waitFor();
    if(await oldest.count())throw Error("The first pane page already holds the oldest message");
    const opened=page.url();
    await sentPane.getByRole("button",{name:"Older"}).click();
    await oldest.waitFor();
    if(page.url()!==opened)throw Error("Loading older mail left the opened message");
    // More new mail than a page holds, arriving at once, leaves nothing Older cannot reach.
    const send=(from,to)=>page.evaluate(async([from,to])=>{
      for(let i=from;i<=to;i++){
        const r=await fetch("/api/desk/send",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({to:"pane-peer",subject:"pane burst "+i,body:"pane",intent:"fyi",key:crypto.randomUUID()})});
        if(!r.ok)throw Error("burst "+r.status);
      }
    },[from,to]);
    await page.route("**/api/desk/threads?**",route=>route.abort());
    await send(1,45);
    await page.unroute("**/api/desk/threads?**");
    await send(46,46);
    const burst=n=>sentPane.locator("strong").getByText("pane burst "+n,{exact:true});
    await burst(46).waitFor();
    await sentPane.getByRole("button",{name:"Older"}).click();
    await burst(1).waitFor();
    // A long conversation previews its collapsed messages and folds the middle.
    const long=await page.evaluate(async()=>{
      const r=await fetch("/api/desk/send",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({to:"customer-support",subject:"long talk",body:"opening line",intent:"fyi",key:crypto.randomUUID()})});
      if(!r.ok)throw Error("long "+r.status);
      return (await r.json()).id;
    });
    for(let i=1;i<=9;i++){
      const turn=seatCLI("reply",long,"operator","Re: long talk",i===8?"**turn** 8 [the log](https://example.invalid/run)":"turn "+i);
      if(turn.status!==0)throw Error("Turn "+i+" failed: "+turn.stderr);
    }
    await page.goto(url+"/inboxes/operator/threads/"+long);
    const toggles=page.locator(".thread-message-toggle");
    await page.getByRole("button",{name:"Show 5 earlier messages"}).waitFor();
    if(await toggles.count()!==5)throw Error("The long thread was not folded");
    await toggles.first().locator(".thread-preview").filter({hasText:"opening line"}).waitFor();
    await page.getByRole("button",{name:"Show 5 earlier messages"}).click();
    await toggles.nth(9).waitFor();
    await toggles.nth(8).locator(".thread-preview").getByText("turn 8 the log",{exact:true}).waitFor();
    await page.setViewportSize({width:390,height:844});
    await pane.waitFor({state:"detached"});
    await page.setViewportSize({width:1200,height:800});
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    // A token is copied, never typed: its own line, a Copy button that says what happened, the one-time wording,
    // and no overlap or overflow from 320 to 1440 px.
    await page.getByRole("button",{name:"Agents",exact:true}).click();
    await agentsTab(/^Add an agent/);
    await page.getByLabel("Agent names",{exact:true}).fill("copy-demo");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    const issued=page.getByRole("group",{name:"New token for copy-demo",exact:true});
    await page.getByRole("note").getByText(/shown once/).waitFor();
    // A revoked name stays taken, so the way to another token is Replace token on the agent's row.
    await page.getByRole("note").getByText(/use Replace token under Manage/).waitFor();
    await page.getByLabel("Bind command for copy-demo",{exact:true}).getByText("openagentinbox --seat copy-demo bind " + url + " --token-stdin").waitFor();
    await page.getByLabel("Command for copy-demo",{exact:true}).getByText("openagentinbox --seat copy-demo inbox").waitFor();
    const issuedToken=(await issued.getByLabel("Token for copy-demo",{exact:true}).textContent()).trim();
    if(issuedToken.length<20)throw Error("Issued token missing");
    for(const width of [320,1440]){
      await page.setViewportSize({width,height:900});
      const broken=await issued.evaluate(el=>{
        const b=el.querySelector("button").getBoundingClientRect(),v=el.querySelector("pre").getBoundingClientRect();
        return (b.top<v.bottom&&b.bottom>v.top&&b.left<v.right&&b.right>v.left)||v.right>innerWidth||document.documentElement.scrollWidth>innerWidth;
      });
      if(broken)throw Error("Issued token overlaps its Copy button or overflows at "+width+" px");
      const shots=process.env.INBOX_SCREENSHOT_DIR;
      if(shots)await page.screenshot({path:`${shots}/agent-token-${width}.png`,fullPage:true});
    }
    await context.grantPermissions(["clipboard-read","clipboard-write"]);
    await issued.getByRole("button",{name:"Copy",exact:true}).click();
    await issued.getByRole("button",{name:"Copied",exact:true}).waitFor();
    if(await page.evaluate(()=>navigator.clipboard.readText())!==issuedToken)throw Error("Copy did not put the token on the clipboard");
    // A second token joins the first, which is still there, and only the one copied says so.
    await page.getByLabel("Agent names",{exact:true}).fill("copy-demo-2");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    const second=page.getByRole("group",{name:"New token for copy-demo-2",exact:true});
    const secondToken=(await second.getByLabel("Token for copy-demo-2",{exact:true}).textContent()).trim();
    if((await issued.getByLabel("Token for copy-demo",{exact:true}).textContent()).trim()!==issuedToken)throw Error("The first token changed");
    await second.getByRole("button",{name:"Copy",exact:true}).click();
    await second.getByRole("button",{name:"Copied",exact:true}).waitFor();
    if(await page.evaluate(()=>navigator.clipboard.readText())!==secondToken)throw Error("Copy did not put the second token on the clipboard");
    // A refused clipboard says what to do instead.
    await page.evaluate(()=>{navigator.clipboard.writeText=()=>Promise.reject(new Error("refused"));});
    await second.getByRole("button",{name:"Copied",exact:true}).click();
    await second.getByRole("button",{name:"Select the value and copy it",exact:true}).waitFor();
    // An addition that fails half way keeps the token it did issue, also after the rest is sent again.
    await page.route("**/api/desk/agents",route=>route.request().postDataJSON().name==="half-b"?route.fulfill({status:500,json:{error:"refused for the test"}}):route.continue());
    await page.getByLabel("Agent names",{exact:true}).fill("half-a half-b");
    await page.getByRole("button",{name:"Add 2 agents",exact:true}).click();
    await page.getByText("half-b: refused for the test. Created before it: half-a. The rest are still in the box; check the agent list before adding half-b again.",{exact:true}).waitFor();
    const halfToken=(await page.getByLabel("Token for half-a",{exact:true}).textContent()).trim();
    await page.unroute("**/api/desk/agents");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    await page.getByLabel("Token for half-b",{exact:true}).waitFor();
    if((await page.getByLabel("Token for half-a",{exact:true}).textContent()).trim()!==halfToken)throw Error("The retry lost an issued token");
    // The first create commits and its answer is lost: the reloaded list already holds the name.
    await page.route("**/api/desk/agents",async route=>{
      if(route.request().method()!=="POST")return route.continue();
      await route.fetch();
      await route.fulfill({status:500,json:{error:"lost for the test"}});
    });
    await page.getByLabel("Agent names",{exact:true}).fill("lost-a");
    await page.getByRole("button",{name:"Add agent",exact:true}).click();
    await page.getByText(/lost-a: lost for the test\. The rest are still in the box/).waitFor();
    await page.getByText("Already taken: lost-a",{exact:true}).waitFor();
    await page.unroute("**/api/desk/agents");
    // Names are pasted however they come. A bad one is named, and nothing is sent until it is gone.
    await page.getByLabel("Agent names",{exact:true}).fill("paste-a, Paste_B\npaste-c");
    await page.getByText("Not a valid name: Paste_B",{exact:true}).waitFor();
    if(!await page.getByRole("button",{name:"Add 2 agents",exact:true}).isDisabled())throw Error("An invalid name did not block adding");
    await page.getByLabel("Agent names",{exact:true}).fill("paste-a, paste-b\npaste-c paste-a,");
    await page.getByRole("button",{name:"Add 3 agents",exact:true}).click();
    await page.getByText("Created paste-a, paste-b, paste-c.",{exact:true}).waitFor();
    for(const name of ["paste-a","paste-b","paste-c"])await page.getByLabel("Token for "+name,{exact:true}).waitFor();
    await page.getByLabel("Agent names",{exact:true}).fill("paste-a");
    await page.getByText("Already taken: paste-a",{exact:true}).waitFor();
    // Replacing and revoking one agent's token are on its row, and both ask first.
    await agentsTab("Agent list");
    await page.getByRole("button",{name:/^\d+ All$/}).click();
    await page.getByLabel("Find an agent",{exact:true}).fill("paste-b");
    if(await page.getByRole("button",{name:/Revoke agent|Replace token/}).count())throw Error("Token changes showed before Manage");
    await page.getByRole("button",{name:"Manage paste-b",exact:true}).click();
    const onRow=()=>page.evaluate(()=>document.activeElement.hasAttribute("data-home"));
    await page.getByRole("button",{name:"Replace token…",exact:true}).click();
    await page.getByRole("button",{name:"Yes, replace token",exact:true}).click();
    await page.getByRole("group",{name:"New token for paste-b"}).waitFor();
    if(!await onRow())throw Error("Confirming dropped focus instead of leaving it on the row");
    // A token is shown once, so another replacement says so first, and a refused one leaves it on the page.
    await page.route("**/api/desk/rotate",route=>route.fulfill({status:500,json:{error:"refused for the test"}}));
    await page.getByLabel("Find an agent",{exact:true}).fill("paste-a");
    await page.getByRole("button",{name:"Manage paste-a",exact:true}).click();
    await page.getByRole("button",{name:"Replace token…",exact:true}).click();
    await page.getByText(/The new token shown for paste-b leaves this page, so copy it first\./).waitFor();
    await page.getByRole("button",{name:"Yes, replace token",exact:true}).click();
    await page.getByRole("alert").filter({hasText:"refused for the test"}).waitFor();
    if(!await page.getByRole("group",{name:"New token for paste-b"}).count())throw Error("A refused replacement dropped the token on the page");
    await page.unroute("**/api/desk/rotate");
    await page.getByLabel("Find an agent",{exact:true}).fill("paste-b");
    await page.getByRole("button",{name:"Manage paste-b",exact:true}).click();
    await page.getByRole("button",{name:"Revoke agent…",exact:true}).click();
    await page.getByRole("button",{name:"Yes, revoke paste-b",exact:true}).click();
    await page.getByText("Token revoked for paste-b",{exact:true}).waitFor();
    if(!await onRow())throw Error("Confirming dropped focus instead of leaving it on the row");
    await page.getByRole("row").filter({hasText:"paste-b"}).getByRole("cell",{name:/Access revoked/}).waitFor();
    await page.getByLabel("Find an agent",{exact:true}).fill("");
    await page.getByRole("button",{name:/^\d+ Access revoked$/}).click();
    await page.getByRole("button",{name:"Open inbox of paste-b",exact:true}).waitFor();
    if(await page.getByRole("button",{name:"Open inbox of paste-a",exact:true}).count())throw Error("The status filter did not filter");
    // A separate, synthetic roster for review captures: seven archived names are
    // omitted from the live endpoint just as the daemon omits archived mailboxes.
    if (process.env.INBOX_SCREENSHOT_DIR) {
      const names = ["architect", "org-ledger-maintainer", "openagentinbox-maintainer", "harnessdoctor-maintainer", "zeoruntime-maintainer", "zeomessenger-maintainer", "nonlinear-maintainer", "org-reviewer-cc", "org-reviewer-cx", "rasa-maintainer", ...Array.from({length:30}, (_, i) => ["atlas", "birch", "cedar", "delta", "ember", "fjord", "grove", "harbor", "iris", "juniper"][i%10] + "-" + ["maintainer", "contributor", "reviewer"][Math.floor(i/10)])];
      const archived = Array.from({length:7}, (_, i) => "retired-project-" + i);
      const now = Date.now();
      const roster = {...snapshot, now, agents:names.map((n,i)=>[n,i<37?1:0,n]), watching:Object.fromEntries(names.slice(0,12).map(n=>[n,true])), listeners:names.slice(0,12).map((n,i)=>[n,now-i*1000,"available"]), agent_mail_times:names.slice(0,30).map((n,i)=>[n,now-i*3600000,now-i*1800000]), onboarding:[], pending:[]};
      if (archived.some(n => roster.agents.some(a => a[0] === n))) throw Error("Archived fixture leaked into current agents");
      const review = await page.context().newPage();
      await review.setViewportSize({width:1440,height:900});
      await review.route("**/api/desk/live?**", route => route.fulfill({json:roster}));
      for (const [query, file] of [["", "agent-list"], ["?tab=add", "add-agent"]]) {
        await review.goto(url+"/agents"+query);
        await review.getByRole("navigation",{name:"Agent pages"}).waitFor();
        if (!query) {
          await review.getByRole("button",{name:"Open inbox of architect"}).waitFor();
          if (await review.getByRole("button",{name:"Open inbox of juniper-reviewer"}).count()) throw Error("Revoked agents must be hidden by default");
          if (await review.getByRole("button",{name:"Open inbox of retired-project-0"}).count()) throw Error("Archived agents must be hidden");
        }
        await review.screenshot({path:path.join(process.env.INBOX_SCREENSHOT_DIR,file+".png"),fullPage:true});
      }
      await review.close();
    }
    for(const name of ["Agent list",/^Add an agent/]){
      await page.setViewportSize({width:1440,height:900});
      await agentsTab(name);
      await page.setViewportSize({width:320,height:900});
      if(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth))throw Error(name+" overflows at 320 px");
    }
    // A row's actions fit a phone too.
    await agentsTab("Agent list");
    await page.getByRole("button",{name:"Manage paste-a",exact:true}).click();
    await page.setViewportSize({width:320,height:900});
    if(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth))throw Error("A managed row overflows at 320 px");
    if(process.env.INBOX_SCREENSHOT_DIR)await page.screenshot({path:`${process.env.INBOX_SCREENSHOT_DIR}/agent-manage-320.png`});
    await page.setViewportSize({width:1440,height:900});
    if(process.env.INBOX_SCREENSHOT_DIR)await page.screenshot({path:`${process.env.INBOX_SCREENSHOT_DIR}/agent-manage-1440.png`});
    await page.setViewportSize({width:1440,height:900});
    await agentsTab("Agent list");
    await page.getByRole("button",{name:"Open inbox of paste-a",exact:true}).click();
    await page.waitForURL("**/inboxes/paste-a");
    await page.goto(permalink);
    await page.getByText("The reading list is ready.").waitFor();
    await page.setViewportSize({ width: 390, height: 844 });
    if (
      await page.evaluate(
        () => document.documentElement.scrollWidth > innerWidth,
      )
    )
      throw Error("mobile overflows");
    const mailboxes = page.getByRole("button", { name: "Mailboxes", exact: true });
    await mailboxes.click();
    const drawer = await page.locator(".shell>aside").evaluate(el => {
      const box = el.getBoundingClientRect();
      return {position: getComputedStyle(el).position, height: box.height, width: box.width};
    });
    if (drawer.position !== "fixed" || drawer.height !== 844 || drawer.width >= 390) throw Error("Mobile menu is not a slide-over drawer");
    // The page stays visible behind the drawer: its shade must let it through.
    const shade = await page.locator(".drawer-shade").evaluate(el => getComputedStyle(el).backgroundColor);
    if (!/^rgba\(.*, 0\.\d+\)$/.test(shade)) throw Error("The drawer shade is not translucent: " + shade);
    await page.keyboard.press("Escape");
    if (await mailboxes.getAttribute("aria-expanded") !== "false") throw Error("Escape did not close the drawer");
    await mailboxes.click();
    await page.mouse.click(370, 400);
    if (await mailboxes.getAttribute("aria-expanded") !== "false") throw Error("The shade did not close the drawer");
    await mailboxes.click();
    // Escape closes the account menu first and leaves the drawer open around it.
    const account = page.locator(".account-footer summary");
    await account.press("Enter");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Escape");
    if (await page.locator(".account-footer details[open]").count()) throw Error("Escape did not close the account menu");
    if (!await account.evaluate(el => el === document.activeElement)) throw Error("Escape did not return focus to the account menu");
    if (await mailboxes.getAttribute("aria-expanded") !== "true") throw Error("Escape in the account menu closed the drawer");
    await account.click();
    await page.getByRole("button", { name: "Sign out", exact: true }).click();
    await page.getByRole("button", { name: "Sign in", exact: true }).waitFor();
    if(await page.evaluate(()=>Object.keys(localStorage).some(k=>k.startsWith("ac.zeo.openagentinbox.draft."))))throw Error("Draft survived sign-out");
    console.log(
      "PASS: Browser onboarding, provisioning, compose, agent reply, conversation, message detail, mobile width and sign-out",
    );
  } catch (error) {
    const failedPage = context?.pages().at(-1);
    if (failedPage) {
      const screenshot = path.resolve(process.env.INBOX_BROWSER_FAILURE_SCREENSHOT ||
        path.join(os.tmpdir(), "ac.zeo.openagentinbox-browser-"+process.pid+".png"));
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
