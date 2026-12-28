// After the static export: put the console's page at each path that is loaded directly. The
// daemon's file server then serves a reload or a pasted link, with no route of its own.
import { copyFileSync, mkdirSync } from "node:fs";
import { staticPages } from "../app/routes.ts";

const out = new URL("../out", import.meta.url).pathname;
for (const page of staticPages) {
  mkdirSync(out + page, { recursive: true });
  copyFileSync(out + "/index.html", out + page + "/index.html");
}
