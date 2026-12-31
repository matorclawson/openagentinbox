import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { canonical, pages, settingsSections, staticPages } from "../app/routes.ts";
import { table } from "../scripts/routes-table.mjs";

test("ROUTES.md is what the route registrations say, and names files that exist", () => {
  const written = readFileSync(new URL("../../ROUTES.md", import.meta.url), "utf8");
  assert.equal(written, table(), "run: node --experimental-strip-types web/scripts/routes-table.mjs");
  for (const [, file] of written.matchAll(/`((?:web|internal|updater|src)\/[^`]+)`/g))
    assert.ok(existsSync(new URL("../../" + file, import.meta.url)), file);
  for (const page of pages) assert.ok(written.includes("| `" + page.path + "` |"), page.path);
});

test("every page the console links to or tests for is a listed one", () => {
  const app = new URL("../app/", import.meta.url);
  const source = readdirSync(app).filter(name => /\.tsx?$/.test(name) && name !== "routes.ts")
    .map(name => readFileSync(new URL(name, app), "utf8")).join("\n");
  const listed = pages.flatMap(page => [page.path, ...page.from ?? []]).map(path => path.split("?")[0]);
  const isPage = (path: string) => listed.some(known => known === path || known.startsWith(path + "/{")) ||
    existsSync(new URL("../public" + path, import.meta.url));
  // Whole paths in links, `navigate` calls and the page lists; a path built from a name starts "/inboxes/" or "/messages/".
  const linked = [...source.matchAll(/(?:href=|href: |navigate\(|replaceState\([^"]*"", |, )"(\/[^"?#]*)/g)].map(match => match[1]);
  assert.ok(linked.length > 10, "no links found");
  for (const path of linked) assert.ok(isPage(path.replace(/(.)\/$/, "$1")), path + " is not in routes.ts");
  // A view picked by a part of the path, as page.tsx does: a listed path has that part there.
  for (const [, at, part] of source.matchAll(/parts\[(\d)\] === "([^"]+)"/g))
    assert.ok(listed.some(path => path.split("/")[Number(at)] === part), "parts[" + at + "] " + part + " is not in routes.ts");
});

test("earlier links become permalinks and keep what else they carried", () => {
  for (const page of pages) for (const from of page.from ?? []) assert.equal(canonical(from), page.path, from);
  for (const [from, to] of [
    ["/settings?tab=nothing", "/settings/about"], ["/?enroll=ABC", "/activity?enroll=ABC"],
    ["/agents?tab=add&enroll=ABC#x", "/agents/new?enroll=ABC#x"],
    ["/settings/updates/", "/settings/updates"],
    ["/settings/about?tab=mail", "/settings/about"], ["/activity?tab=x", "/activity"], ["/inboxes/rod?tab=x&q=a", "/inboxes/rod?q=a"], ["/agents/new/", "/agents/new"], ["/settings/", "/settings/about"],
  ]) assert.equal(canonical(from), to, from);
  for (const kept of ["/inboxes/rod?q=a%20b+c", "/inboxes/rod/threads/1?atSeq=2", ...settingsSections.map(section => section.href)])
    assert.equal(canonical(kept), kept);
  for (const page of staticPages) assert.ok(pages.some(known => canonical(page) === known.path), page);
});

test("the build writes each page, also from a checkout whose path has a space", () => {
  const web = join(mkdtempSync(join(tmpdir(), "oai pages ")), "web");
  try {
    for (const file of ["app/routes.ts", "scripts/section-pages.mjs"])
      cpSync(fileURLToPath(new URL("../" + file, import.meta.url)), join(web, file));
    mkdirSync(join(web, "out"));
    writeFileSync(join(web, "out/index.html"), "the console");
    execFileSync(process.execPath, ["--experimental-strip-types", join(web, "scripts/section-pages.mjs")]);
    for (const page of staticPages) assert.equal(readFileSync(join(web, "out" + page, "index.html"), "utf8"), "the console", page);
  } finally {
    rmSync(join(web, ".."), { recursive: true, force: true });
  }
});
