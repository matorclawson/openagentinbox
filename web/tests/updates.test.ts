import { test } from "node:test";
import assert from "node:assert/strict";
import { follow, notesLink, parse, shortCommit, releaseDate, updater, upgrade } from "../app/updates.ts";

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

const tried = (version: string, state: string, pending: boolean, error: string | null = null) =>
  updater(200, answer({ pending, attempt: { version, state, error } }));

test("an upgrade ends on the updater's outcome, not on the version that is answering", () => {
  // The new release answers while the updater still checks it, and it then switches back.
  assert.deepEqual(upgrade("0.16.1", "0.16.1", tried("0.16.1", "running", true)), { step: "working" });
  assert.deepEqual(upgrade("0.16.1", "0.16.1", updater(503, "")), { step: "working" });
  assert.deepEqual(upgrade("0.16.1", "0.16.0", tried("0.16.1", "failed", false, "switched back")), { step: "failed", why: "Switched back" });
  assert.deepEqual(upgrade("0.16.1", "0.16.1", tried("0.16.1", "done", false)), { step: "done" });
  assert.deepEqual(upgrade("0.16.1", "0.16.0", tried("0.16.1", "done", false)), { step: "working" });
  // The record of an earlier try is still there while the new request waits.
  assert.deepEqual(upgrade("0.16.1", "0.16.0", tried("0.16.1", "failed", true)), { step: "working" });
  assert.deepEqual(upgrade("0.16.2", "0.16.0", tried("0.16.1", "failed", false)), { step: "working" });
});

test("a request made elsewhere is followed by the version the updater runs", () => {
  // Nothing names a waiting request: not an earlier record, and not the version asked for here.
  assert.equal(follow("", tried("0.16.0", "done", true)), "");
  assert.equal(follow("", updater(200, answer({ pending: true }))), "");
  assert.equal(follow("", tried("0.16.1", "running", true)), "0.16.1");
  assert.equal(follow("", tried("0.16.1", "done", false)), "0.16.1");
  assert.equal(follow("", tried("0.16.1", "running", false)), "");
  assert.equal(follow("0.16.2", tried("0.16.1", "running", true)), "0.16.2");
  assert.deepEqual(upgrade("", "0.16.0", updater(200, answer())), { step: "ended" });
});

test("a commit and a date are shown only when they are ones", () => {
  assert.equal(shortCommit("a".repeat(40)), "a".repeat(12));
  assert.equal(shortCommit("main"), "");
  assert.equal(releaseDate("not a date"), "");
  assert.notEqual(releaseDate("2026-12-28T10:00:00Z"), "");
});

test("the upgrade history is read, and an entry that says too little is left out", () => {
  const found = updater(200, answer({ history: [{ from: "0.16.0", to: "0.16.1", result: "updated", at: 1798500000 }, { to: "0.16.0" }, 7] }));
  assert.ok(found.kind === "answer");
  assert.deepEqual(found.history, [{ from: "0.16.0", to: "0.16.1", result: "updated", at: 1798500000 }]);
  const without = updater(200, answer({ history: "none" }));
  assert.ok(without.kind === "answer" && without.history.length === 0);
});

test("a checksum and a notes link are shown only when they are ones", () => {
  const sum = (sha256?: string) => {
    const found = updater(200, answer({ sha256 }));
    return found.kind === "answer" ? found.offer?.sha256 : undefined;
  };
  assert.equal(sum("b".repeat(64)), "b".repeat(64));
  assert.equal(sum("<script>"), "");
  assert.equal(sum(), "");
  assert.equal(notesLink("0.17.0"), "https://github.com/rodriveracom/openagentinbox/releases/tag/v0.17.0");
  assert.ok(notesLink("0.17.0-alpha.9").endsWith("/v0.17.0-alpha.9"));
  assert.equal(notesLink("0.17.0-alpha.01"),"");
  assert.equal(notesLink("0.17.0/../x"), "");
});
