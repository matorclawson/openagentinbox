import { test } from "node:test";
import assert from "node:assert/strict";
import { listenerStatus, snapshotExpiry } from "../app/listener-status.ts";

test("a seat that stopped checking in shows Offline, not its last mode", () => {
  const now = 1_800_000_000_000;
  assert.equal(listenerStatus(now, "available", now), "available");
  assert.equal(listenerStatus(now - 180_000, "busy", now), "busy");
  for (const mode of ["available", "busy", "focus", "mute"])
    assert.equal(listenerStatus(now - 180_001, mode, now), "Offline");
  assert.equal(listenerStatus(0, "unknown", now), "No listener check recorded");
});

test("a snapshot is fetched again within 30 seconds, or sooner when something in it expires", () => {
  assert.equal(snapshotExpiry(1_000_000, []), 1_030_000);
  assert.equal(snapshotExpiry(1_000_000, [2_000_000]), 1_030_000);
  assert.equal(snapshotExpiry(1_000_000, [1_010_000, 1_020_000]), 1_010_000);
});
