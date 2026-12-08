import { test } from "node:test";
import assert from "node:assert/strict";
import { listenerStatus } from "../app/listener-status.ts";

test("a seat that stopped checking in shows Offline, not its last mode", () => {
  const now = 1_800_000_000_000;
  assert.equal(listenerStatus(now, "available", now), "available");
  assert.equal(listenerStatus(now - 180_000, "busy", now), "busy");
  for (const mode of ["available", "busy", "focus", "mute"])
    assert.equal(listenerStatus(now - 180_001, mode, now), "Offline");
  assert.equal(listenerStatus(0, "unknown", now), "No listener check recorded");
});
