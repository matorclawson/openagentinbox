// After the static export: put the console's page at each path that is loaded directly. The
// daemon's file server then serves a reload or a pasted link, with no route of its own.
import { copyFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { staticPages } from "../app/routes.ts";

// Not the URL's pathname, which spells a space as %20.
const out = fileURLToPath(new URL("../out", import.meta.url));
for (const page of staticPages) {
  mkdirSync(out + page, { recursive: true });
  copyFileSync(out + "/index.html", out + page + "/index.html");
}
