// ROUTES.md, read from the route registrations themselves. `node --experimental-strip-types
// web/scripts/routes-table.mjs` rewrites it; web/tests/routes.test.ts fails when it has drifted.
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { pages } from "../app/routes.ts";

const root = fileURLToPath(new URL("../..", import.meta.url));
const read = file => readFileSync(root + file, "utf8");
const app = name => "web/app/" + name;

/** Every `add`, `Handle` and `HandleFunc` in the console, with loops over literal lists expanded. */
function daemonRoutes() {
  const dir = "internal/console/";
  const files = readdirSync(root + dir).filter(name => name.endsWith(".go") && !name.endsWith("_test.go")).sort();
  const sources = files.map(name => [dir + name, read(dir + name)]);
  const defines = handler => sources.find(([, text]) => new RegExp("^func \\(s \\*server\\) " + handler + "\\(", "m").test(text))?.[0];
  const found = [];
  for (const [file, text] of sources) {
    const loops = [];
    const lines = text.split("\n");
    lines.forEach((line, at) => {
      const indent = line.match(/^\t*/)[0];
      const loop = line.match(/^\t*for _, (\w+) := range \[\]string\{("[^"]*"(?:, "[^"]*")*)\} \{$/);
      if (loop) loops.push({ name: loop[1], values: JSON.parse("[" + loop[2] + "]"), indent });
      else if (loops.length && line === loops.at(-1).indent + "}") loops.pop();
      const call = line.match(/^\t*(?:add|m\.HandleFunc|mux\.HandleFunc|mux\.Handle)\(([^,]+),\s*(.*)$/);
      if (!call) return;
      // The one registration inside the `add` helper itself.
      if (call[1] === "route" && lines[at - 1].includes("add := func(route string")) return;
      let patterns = [""];
      for (const part of call[1].split("+").map(part => part.trim())) {
        const values = part.startsWith('"') ? [JSON.parse(part)] : loops.find(loop => loop.name === part)?.values;
        if (!values) throw Error(`${file}:${at + 1}: cannot read the route ${call[1]}`);
        patterns = patterns.flatMap(before => values.map(value => before + value));
      }
      const handler = call[2].match(/^s\.(\w+)\)/)?.[1];
      for (const pattern of patterns) found.push({ pattern, file: (handler && defines(handler)) || file });
    });
  }
  return found;
}

function updaterRoutes() {
  const file = "updater/src/serve.rs";
  return [...read(file).matchAll(/"(\/[^"]*)" if (get \|\| post|get|post) =>/g)].flatMap(([, path, methods]) =>
    methods.split(" || ").map(method => ({ pattern: method.toUpperCase() + " " + path, file })));
}

// The requests a source file makes, by the helper it calls: what each one puts before its argument.
const helpers = { api: "/api/", post: "/api/desk/", request: "/api/desk/email/", ask: "", fetch: "" };

function requests(name) {
  const text = read(app(name)), found = [];
  for (const [, helper, argument] of text.matchAll(/(?<!function )\b(api|post|request|ask|fetch)\(([^,;{}]*)/g)) {
    // A helper's own definition passes on what it was given.
    if (/^\s*"[^"]*"\s*\+\s*path\b/.test(argument)) continue;
    const literals = [...argument.matchAll(/"([^"]*)"/g)].map(match => match[1]);
    // A path that starts with its text, or a choice between whole paths.
    for (const literal of argument.trimStart().startsWith('"') ? literals.slice(0, 1) : argument.includes("?") ? literals : [])
      found.push((helpers[helper] + literal).split("?")[0]);
  }
  return found;
}

/** A view's file and what it imports, short of another view's. */
function sources(view) {
  const views = new Set(pages.map(page => page.view));
  const seen = new Set();
  const add = name => {
    if (seen.has(name)) return;
    seen.add(name);
    for (const [, local] of read(app(name)).matchAll(/from "\.\/([\w.-]+)"/g)) {
      const file = [local, local + ".tsx", local + ".ts"].find(file => /\.tsx?$/.test(file) && existsSync(root + app(file)));
      if (file && !views.has(file)) add(file);
    }
  };
  add(view);
  return [...seen];
}

export function table() {
  const routes = [], served = new Set();
  for (const { pattern, file } of daemonRoutes()) {
    const [method, path] = pattern.includes(" ") ? pattern.split(" ") : ["", pattern];
    if (path === "/") continue;
    if (method === "GET" && !path.startsWith("/api/") && !path.startsWith("/.well-known/")) served.add(path);
    else routes.push({ pattern, path, file, callers: new Set() });
  }
  // A page the daemon routes must be a permalink or an earlier link to one.
  for (const path of served)
    if (!pages.some(page => page.path === path || page.from?.includes(path))) throw Error("routes.ts does not list " + path);
  for (const { pattern, file } of updaterRoutes()) routes.push({ pattern, path: pattern.split(" ")[1], file, callers: new Set() });
  const rows = pages.map(({ path, view, from = [], also = [], api = [] }) => {
    const handlers = new Set();
    const asks = [...sources(view), ...also].flatMap(source => requests(source).map(asked => [source, asked]));
    for (const [source, asked] of [...asks, ...api.map(asked => [view, asked])]) {
      // A text ending in "/" is completed by a name.
      const answer = routes.filter(route => route.path === asked || asked.endsWith("/") && route.path.startsWith(asked + "{"));
      if (!answer.length) throw Error(`${app(source)} asks for ${asked}, which nothing serves`);
      for (const route of answer) { handlers.add(route.file); route.callers.add(app(source)); }
    }
    return `| \`${path}\` | ${list(from)} | \`${app(view)}\` | ${list([...handlers].sort())} |`;
  });
  return [
    "# Routes", "",
    "Generated by `web/scripts/routes-table.mjs`; `web/tests/routes.test.ts` fails when it differs from the code.", "",
    "## Pages", "", "| Canonical path | Redirects from | View | Backend handler / API file |", "|---|---|---|---|", ...rows,
    "| `/{file}` | — | `web/public/` | `internal/console/server.go` |",
    "", "Every page itself is served by `internal/console/server.go`. The API files are those answering what the view, and the components it imports, ask for. They are associations by source file, not a trace of each page: views that share a file list the same ones, and a request assembled some other way is not found.",
    "The browser replaces an earlier link by its permalink (`canonical` in `web/app/routes.ts`).",
    "", "## API", "", "| Request | Called from | Handled by |", "|---|---|---|",
    ...routes.map(({ pattern, file, callers }) => `| \`${pattern}\` | ${list([...callers].sort())} | \`${file}\` |`).sort(),
    "", "`/health` and `/api/updates` are answered by the update service on `127.0.0.1:4311`; everything else by the daemon.",
    "The read-only service in `server/` is not deployed by the installers and is not listed.", "",
  ].join("\n");
}

const list = items => items.map(item => "`" + item + "`").join(", ") || "—";

if (process.argv[1] === fileURLToPath(import.meta.url)) writeFileSync(root + "ROUTES.md", table());
