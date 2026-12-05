import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { randomPort, service } from "./daemon.ts";

const origin = "https://inbox.example";

async function inDirectory(run: (dir: string) => Promise<void>) {
  const dir = mkdtempSync(join(tmpdir(), "inbox-helper-"));
  try {
    await run(dir);
  } finally {
    rmSync(dir, { recursive: true });
  }
}

test("a taken port is never mistaken for the daemon under test", () => inDirectory(async (dir) => {
  // Another server on the port answers as a healthy inbox would.
  const other = createServer((_, res) => {
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ product: "openagentinbox", instance: "other", setup: false }));
  });
  other.listen(0, "127.0.0.1");
  try {
    await once(other, "listening");
    const taken = (other.address() as AddressInfo).port;
    let picks = 0;
    const daemon = await service({ dir, origin }, { pick: () => (picks++ === 0 ? taken : randomPort()) });
    try {
      assert.notEqual(daemon.base, "http://127.0.0.1:" + taken);
      assert.ok(picks >= 2);
    } finally {
      await daemon.close();
    }
  } finally {
    other.close();
  }
}));

test("a daemon that cannot be run is an ordinary failed start", () => inDirectory(async (dir) => {
  let picks = 0;
  await assert.rejects(
    service({ dir, origin }, { binary: join(dir, "missing"), pick: () => (picks++, randomPort()) }),
    (error: Error) => error.message === "daemon failed to start" && (error.cause as NodeJS.ErrnoException).code === "ENOENT",
  );
  assert.equal(picks, 1);
}));

test("a daemon that never answers and ignores the stop signal is killed", () => inDirectory(async (dir) => {
  const wedged = join(dir, "wedged");
  writeFileSync(wedged, '#!/bin/sh\ntrap "" TERM\necho $$ > "$INBOX_DATA/pid"\nexec sleep 60\n', { mode: 0o700 });
  await assert.rejects(service({ dir, origin }, { binary: wedged, startMs: 3000, stopMs: 500 }), /daemon failed to start/);
  const pid = Number(readFileSync(join(dir, "pid"), "utf8"));
  assert.throws(() => process.kill(pid, 0), { code: "ESRCH" });
}));
