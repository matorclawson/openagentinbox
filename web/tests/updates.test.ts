import { test } from "node:test";
import assert from "node:assert/strict";
import { parse, shortCommit, releaseDate, updater, upgrade } from "../app/updates.ts";

const answer = (over: object = {}) => JSON.stringify({
  current: "0.16.0", latest: "0.16.1", commit: "a".repeat(40), released_at: "2026-12-28T10:00:00Z",
  update_available: true, pending: false, attempt: null, last: null, ...over,
});

test("a server without an updater is told apart from one that is restarting", () => {
  assert.deepEqual(updater(404, "404 page not found"), { kind: "absent" });
  for (const [status, body] of [[502, "<html>Bad Gateway</html>"], [503, "{\"error\":\"the inbox is not answering\"}"], [200, "<html>"], [0, ""]] as const)
    assert.deepEqual(updater(status, body), { kind: "unreachable" }, `${status} ${body}`);
  assert.deepEqual(parse("[1]"), {});
});

test("an offer and a failed check are read", () => {
  const found = updater(200, answer());
  assert.ok(found.kind === "answer" && found.offer?.latest === "0.16.1" && found.offer.available);
  const failed = updater(502, JSON.stringify({ error: "could not fetch", pending: false, attempt: null, last: null }));
  assert.ok(failed.kind === "answer" && !failed.offer && failed.problem === "could not fetch");
});

test("an upgrade is done when the version is installed, and failed only once nothing is pending", () => {
  const failure = { version: "0.16.1", state: "failed", error: "switched back" };
  assert.deepEqual(upgrade("0.16.1", "0.16.1", updater(503, "")), { step: "done" });
  assert.deepEqual(upgrade("0.16.1", "0.16.0", updater(503, "")), { step: "working" });
  // The record of an earlier try is still there while the new request waits.
  assert.deepEqual(upgrade("0.16.1", "0.16.0", updater(200, answer({ pending: true, attempt: failure }))), { step: "working" });
  assert.deepEqual(upgrade("0.16.1", "0.16.0", updater(200, answer({ attempt: failure }))), { step: "failed", why: "Switched back" });
  assert.deepEqual(upgrade("0.16.2", "0.16.0", updater(200, answer({ attempt: failure }))), { step: "working" });
});

test("a commit and a date are shown only when they are ones", () => {
  assert.equal(shortCommit("a".repeat(40)), "a".repeat(12));
  assert.equal(shortCommit("main"), "");
  assert.equal(releaseDate("not a date"), "");
  assert.notEqual(releaseDate("2026-12-28T10:00:00Z"), "");
});
