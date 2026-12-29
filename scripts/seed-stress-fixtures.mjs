// Seeds a disposable daemon with the ADR-002 stress profile: 45 seats, 250 threads and 1,000+ messages.
// Usage: node scripts/seed-stress-fixtures.mjs DAEMON NEW-DATA-DIR
//        node scripts/seed-stress-fixtures.mjs DAEMON DEMO-DIR --demo-user
// --demo-user seeds the same content into a demo workspace and serves it on loopback until interrupted.
// Running it again resets the workspace. It only ever removes a directory it created itself.
// Content is deterministic. Times are relative to the run, so overdue and stale states stay true.
// Everything goes through the HTTP API, except ageing mail and listener checks in the stopped database.
// Only external mail can carry an attachment. While seeding, the daemon gets an .invalid domain and a relay on
// a closed loopback port, so nothing leaves the machine; a served demo has no email configured.
import {spawn} from "node:child_process";
import {randomBytes} from "node:crypto";
import {existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {dirname, join, resolve} from "node:path";
import {DatabaseSync} from "node:sqlite";
import {setTimeout as delay} from "node:timers/promises";

const args = process.argv.slice(2), demo = args.includes("--demo-user");
const [daemon, target] = args.filter(v => v !== "--demo-user");
if (!daemon || !target) throw Error("Usage: seed-stress-fixtures.mjs DAEMON NEW-DATA-DIR [--demo-user]");
const dir = resolve(target), marker = join(dir, ".demo-workspace");
const owner = demo ? {username: "demo", password: randomBytes(12).toString("base64url")} : {username: "stress", password: "disposable-stress-only"};
const port = demo ? Number(process.env.DEMO_PORT || 18787) : 21000 + (process.pid % 20000), url = "http://127.0.0.1:" + port;
// A demo must not be reset underneath a daemon, whatever port it is on. One run at a time holds the
// directory: SQLite's file lock goes with the process, so a crash leaves nothing to clean up. The marker
// also records where the workspace was last served, for a daemon that outlived its script.
let lock;
if (demo) {
  mkdirSync(dirname(dir), {recursive: true});
  // The wait lets one of two runs that start together get the lock; without it each can turn the other away.
  lock = new DatabaseSync(dir + ".lock", {timeout: 1000});
  try { lock.exec("BEGIN EXCLUSIVE") } catch { throw Error("Another demo run is using " + dir + ". Stop it first.") }
  const last = existsSync(marker) && readFileSync(marker, "utf8").match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  for (const address of new Set([url, last].filter(Boolean)))
    if (await fetch(address + "/api/health").catch(() => null)) throw Error("Something is already serving " + address + ". Stop it first, or set DEMO_PORT if it is not this demo.");
}
if (existsSync(dir)) {
  if (!demo || !existsSync(marker)) throw Error("The data directory must not exist: " + dir);
  rmSync(dir, {recursive: true});
}
mkdirSync(dir, {recursive: true, mode: 0o700});
if (demo) writeFileSync(marker, "Created by seed-stress-fixtures.mjs --demo-user. A reset removes this directory.\nServed at " + url + "\n");
let state = 2463534242;
const random = n => { state ^= state << 13; state >>>= 0; state ^= state >>> 17; state ^= state << 5; state >>>= 0; return state % n; };
const pick = list => list[random(list.length)];
const uuid = n => "00000000-0000-4000-8000-" + n.toString(16).padStart(12, "0");

const roles = ["maintainer", "sparring", "reviewer", "director", "distribute", "runtime", "architect", "ledger"];
const products = ["openpassword", "nonlinear", "opendynamics", "openagentinbox", "harnessdoctor", "pomar", "dt-editorialstudio", "dt-animationstudio"];
const seats = ["qa", "ops", "a-very-long-seat-name-for-the-broadcasting-studio-render-queue",
  ...Array.from({length: 42}, (_, i) => products[i % 8] + "-" + roles[(i + Math.floor(i / 8)) % 8] + "-" + (i + 1))];
const subjects = ["ok", "FYI", "Re: gate", "Evaluación de la migración — Münster", "日本語の件名: リリース確認",
  "Review request: receipts and listener state before the release window closes",
  "Überfällige Anfrage: bitte die Prüfsumme bestätigen (€1.234,56 • 100 % • №7)",
  "sha256:9f2c4a7e0b1d8c3f5a6e2d4b7c9a1f0e3d5b7a9c2e4f6a8b0c1d3e5f7a9b0c1d",
  "https://github.com/rodriveracom/openagentinbox/actions/runs/123456789012/job/987654321098?pr=116",
  "A long subject that keeps going well past what any list column can show, to prove that truncation holds and nothing pushes the layout sideways at all"];
const bodies = ["Done.", "Head is ready.\n\n1. Gate passed.\n2. Receipt attached below.",
  "Please check [the run log](https://example.invalid/runs/42) and the table:\n\n| step | result |\n| --- | --- |\n| build | pass |\n| test | fail |",
  "```\nmake verify-web\nrc=1 " + "x".repeat(300) + "\n```",
  Array.from({length: 30}, (_, i) => "Paragraph " + (i + 1) + ": the daemon keeps identity, mailboxes, delivery and authorization in one place.").join("\n\n")];

let server, cookie = "", serving = false;
// A signal to this script alone must not leave its daemon behind. While the demo is served, stopping the
// daemon ends the run; during seeding the run ends here, once the daemon has: the directory lock lasts
// as long as this process.
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => {
  const end = () => process.exit(signal === "SIGINT" ? 130 : 143);
  if (!server || server.exitCode !== null || server.signalCode !== null) { if (!serving) end(); return; }
  if (!serving) server.once("close", end);
  server.kill("SIGTERM");
});
async function start(email = {}) {
  server = spawn(resolve(daemon), ["serve"], {env: {...email, PATH: "/usr/bin:/bin", HOME: dir, TMPDIR: dir, INBOX_DATA: dir,
    INBOX_LISTEN: "127.0.0.1", INBOX_ORIGIN: url, INBOX_PORT: String(port), INBOX_UI: resolve(import.meta.dirname, "../web/out")},
    stdio: ["ignore", "ignore", "inherit"]});
  for (let i = 0; !(await fetch(url + "/api/health").catch(() => null))?.ok; i++) {
    if (i > 100 || server.exitCode !== null) throw Error("The fixture daemon did not start");
    await delay(100);
  }
}
const running = () => server.exitCode === null && server.signalCode === null;
async function stop() { if (!running()) return; const done = new Promise(r => server.once("close", r)); server.kill("SIGTERM"); await done; }
async function call(path, body, token) {
  const headers = token ? {Authorization: "Bearer " + token} : {Origin: url, Cookie: cookie};
  if (body) headers["Content-Type"] = "application/json";
  const response = await fetch(url + path, {method: body ? "POST" : "GET", headers, body: body && JSON.stringify(body)});
  const text = await response.text();
  if (!response.ok) throw Object.assign(Error(path + " " + response.status + " " + text.slice(0, 200)), {status: response.status});
  const set = response.headers.get("set-cookie");
  if (set) cookie = set.split(";")[0];
  return text ? JSON.parse(text) : null;
}

const started = Date.now();
// A socket path has a short limit, so it does not live in the data directory.
const mailDir = mkdtempSync("/tmp/oai-lmtp-");
process.on("exit", () => rmSync(mailDir, {recursive: true, force: true}));
await start({INBOX_EMAIL_DOMAIN: "fixture.invalid", INBOX_EMAIL_SOCKET: join(mailDir, "s"),
  INBOX_EMAIL_RELAY: "127.0.0.1:1", INBOX_EMAIL_SENDERS: "operator"});
try {
  await call("/api/setup", {...owner, code: readFileSync(join(dir, "setup-code"), "utf8")});
  const operator = "operator", token = {};
  for (const name of seats) token[name] = (await call("/api/desk/agents", {name})).credential;
  const send = (from, message) => from === operator ? call("/api/desk/send", message) : call("/api/agent/send", message, token[from]);

  // Five 40-message threads, then 245 shorter ones.
  const sizes = Array.from({length: 250}, (_, i) => i < 5 ? 40 : 1 + random(6));
  for (let i = 5; sizes.reduce((a, b) => a + b) < 1050; i = 5 + (i - 4) % 245) sizes[i]++;
  const sent = [];
  let key = 0;
  for (let t = 0; t < sizes.length; t++) {
    const seat = seats[t % seats.length], other = t % 7 === 0 ? seats[(t + 3) % seats.length] : operator;
    const subject = subjects[t % subjects.length] + (t >= subjects.length ? " · " + t : "");
    let last = "";
    for (let m = 0; m < sizes[t]; m++) {
      const from = m % 2 ? other : seat, to = m % 2 ? seat : other;
      // A reply answers a request, so some threads also end on one that stays open.
      const intent = m === 0 && t % 4 === 0 ? (t % 20 === 0 ? "urgent" : "request") : m === sizes[t] - 1 && t % 4 === 1 ? "request" : "fyi";
      const {id} = await send(from, {to, subject: m ? "Re: " + subject : subject, body: bodies[(t + m) % bodies.length], replyTo: last, intent, key: uuid(++key)});
      last = id;
      sent.push({id, from, to, intent, thread: t});
    }
  }
  // Outbound mail with attachments: a short name, the longest the daemon takes (120, ASCII only), and the
  // largest size.
  const files = [["a.txt", 5], ["Quarterly reconciliation " + "x".repeat(91) + ".pdf", 4096], ["trace.log", 96 << 10]];
  const attached = [];
  for (const [i, [fileName, size]] of files.entries()) {
    const {id} = await send(operator, {to: "auditor-" + (i + 1) + "@example.invalid", subject: "Attachment " + (i + 1) + ": " + fileName,
      body: "The file is attached.", replyTo: "", intent: "fyi", key: uuid(++key), fileName, fileData: Buffer.alloc(size, 97).toString("base64")});
    attached.push(id);
  }
  // Recipients open most mail; the newest stay unread. Some requests move on.
  let opened = 0, moved = 0;
  for (const [n, message] of sent.entries()) {
    if (n > sent.length - 60 || n % 5 === 0) continue;
    await call((message.to === operator ? "/api/desk/message/" : "/api/agent/message/") + message.id, null, token[message.to]);
    opened++;
  }
  for (const [n, message] of sent.filter(v => v.intent !== "fyi").entries()) {
    const action = [null, "accept", "defer", "resolve", "decline"][n % 5];
    if (!action) continue;
    const done = await call(message.to === operator ? "/api/desk/request" : "/api/agent/request",
      {id: message.id, action, until: action === "defer" ? Date.now() + 86400000 : 0}, token[message.to])
      .catch(e => { if (e.status !== 409) throw e; return null; }); // already answered by a reply
    if (done) moved++;
  }
  // Seats: listening, busy, stale (checked days ago), never checked, and revoked.
  for (const [i, name] of seats.entries()) {
    if (i % 5 < 3) await call("/api/agent/listener", {Mode: i % 5 === 1 ? "busy" : "available"}, token[name]);
  }
  const revoked = seats.filter((_, i) => i % 9 === 8);
  for (const name of revoked) await call("/api/desk/revoke", {name});
  let enrollments = 0;
  for (let i = 0; i < 12; i++) {
    const response = await fetch(url + "/api/agent/enroll", {method: "POST", headers: {"Content-Type": "application/json", Authorization: "Bearer " + ("stress-enrollment-" + i + "-").padEnd(43, "0")},
      body: JSON.stringify({name: "waiting-seat-" + (i + 1)})});
    if (!response.ok) { console.log("enrollment stopped at", enrollments, response.status, (await response.text()).slice(0, 120)); break; }
    enrollments++;
  }
  await stop();

  // Age the data: threads spread over 60 days (the newest within minutes), stale checks, overdue requests.
  const file = readdirSync(dir).find(f => f.endsWith(".db") || f.endsWith(".sqlite"));
  const db = new DatabaseSync(join(dir, file));
  const columns = table => db.prepare("SELECT name FROM pragma_table_info(?)").all(table).map(r => r.name);
  const messageCols = columns("messages"), deliveryCols = columns("deliveries"), now = Date.now();
  db.exec("PRAGMA foreign_keys=ON; BEGIN");
  for (const [n, message] of sent.entries()) {
    const at = now - Math.round(((sent.length - 1 - n) / sent.length) ** 2 * 60 * 86400000) - 60000;
    const row = db.prepare("SELECT seq FROM messages WHERE id=?").get(message.id);
    for (const [table, cols] of [["messages", messageCols], ["deliveries", deliveryCols]]) {
      const set = [], values = [];
      for (const [column, value] of [["created_at", at], ["accepted_at", at], ["created_milli", at], ["created_text", new Date(at).toISOString()]])
        if (cols.includes(column)) { set.push(column + "=?"); values.push(value); }
      db.prepare("UPDATE " + table + " SET " + set.join(",") + " WHERE seq=?").run(...values, row.seq);
    }
  }
  for (const [i, name] of seats.entries()) if (i % 5 === 2) db.prepare("UPDATE listener_checks SET at=? WHERE seat=?").run(now - 3 * 86400000, name);
  const open = db.prepare("SELECT id,seat FROM mail_receipts WHERE state IN ('pending','accepted') ORDER BY id").all();
  for (const [n, row] of open.entries()) db.prepare("UPDATE mail_receipts SET due=? WHERE id=? AND seat=?").run(now + (n % 2 ? -1 : 1) * (n + 1) * 3600000, row.id, row.seat);
  db.exec("COMMIT");
  const count = sql => db.prepare(sql).get().n;
  const receipt = {command: "node scripts/seed-stress-fixtures.mjs", database: file, seconds: Math.round((Date.now() - started) / 100) / 10,
    messages: count("SELECT count(*) n FROM messages"), deliveries: count("SELECT count(*) n FROM deliveries"),
    threads: sizes.length, longestThread: Math.max(...sizes), seats: seats.length, revoked: revoked.length, opened, requestsMoved: moved,
    openRequests: open.length, overdue: Math.floor(open.length / 2), enrollmentsWaiting: enrollments, attachments: attached.length};
  db.close();
  writeFileSync(join(dir, "fixture-receipt.json"), JSON.stringify({...receipt, owner, ids: {attachments: attached, longThread: sent.find(v => v.thread === 1).id, siblings: sent.filter(v => v.to === operator).slice(-4).map(v => v.id)}}, null, 1));
  console.log(JSON.stringify(receipt));
  if (demo) {
    await start();
    console.log("\nDemo workspace: " + url + "\nUsername: " + owner.username + "\nPassword: " + owner.password + "\nPress Ctrl+C to stop. Run again to reset.");
    serving = true;
    if (running()) await new Promise(r => server.once("close", r));
  }
} finally {
  await stop();
  lock?.close();
}
