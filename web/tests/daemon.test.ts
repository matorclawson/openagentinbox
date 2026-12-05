import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { service } from "./daemon.ts";

test("a taken port is never mistaken for the daemon under test", async () => {
  // Another server on the port answers as a healthy inbox would.
  const other = createServer((_, res) => {
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ product: "openagentinbox", instance: "other", setup: false }));
  });
  other.listen(0, "127.0.0.1");
  await once(other, "listening");
  const taken = (other.address() as AddressInfo).port;
  const spare = createServer();
  spare.listen(0, "127.0.0.1");
  await once(spare, "listening");
  const free = (spare.address() as AddressInfo).port;
  spare.close();
  await once(spare, "close");
  const dir = mkdtempSync(join(tmpdir(), "inbox-port-"));
  const ports = [taken, free];
  try {
    const daemon = await service({ dir, origin: "https://inbox.example" }, () => ports.shift()!);
    try {
      assert.equal(daemon.base, "http://127.0.0.1:" + free);
      assert.deepEqual(ports, []);
    } finally {
      await daemon.close();
    }
  } finally {
    other.close();
    rmSync(dir, { recursive: true });
  }
});
