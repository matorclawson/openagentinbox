import type { NextConfig } from "next";
const config: NextConfig = {
  webpack: (config) => {
    config.plugins.push({ apply(compiler: any) {
      compiler.hooks.compilation.tap("StableFlightIdsProbe", (compilation: any) => {
        const normalizedIds = new Map<any, string>();
        compilation.hooks.beforeModuleIds.tap("StableFlightIdsProbe", (modules: any) => {
          const crypto = require("node:crypto");
          const root = compiler.context;
          const used = new Map<string, string>();
          for (const mod of modules) {
            const original = mod.identifier();
            if (!original.includes("next-flight-client-entry-loader") && !original.includes("next-client-pages-loader") && !original.includes("next-app-loader/")) continue;
            if (original.includes("%ROOT%") || original.includes("<ROOT>")) throw new Error("reserved identity sentinel");
            const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
            if (!/^[\x20-\x7e]+$/.test(root)) throw new Error("non-ASCII root unsupported");
            const hex = (c: string) => /[A-F]/.test(c) ? `[${c}${c.toLowerCase()}]` : c;
            const byte = (n: number) => [...n.toString(16).toUpperCase().padStart(2, "0")].map(hex).join("");
            const encodedPattern = [...root].map((c: string) => /[A-Za-z0-9_.~-]/.test(c) ? `(?:${escape(c)}|%${byte(c.charCodeAt(0))})` : `%${byte(c.charCodeAt(0))}`).join("");
            const encoded = new RegExp(encodedPattern + "(?=%2[fF]|%22|&|$)", "g");
            const literal = new RegExp(escape(root) + "(?=/|[!|?]|$)", "g");
            const normalized = original.replace(encoded, "%ROOT%").replace(literal, "<ROOT>");
            if (used.has(normalized) && used.get(normalized) !== original) throw new Error("flight identity collision");
            used.set(normalized, original);
            normalizedIds.set(mod, normalized);
            const id = "flight-" + crypto.createHash("sha256").update(normalized).digest("hex");
            compilation.chunkGraph.setModuleId(mod, id);
          }
        });
        compilation.hooks.afterOptimizeModuleIds.tap("StableFlightIdsAudit", (modules: any) => {
          const seen = new Map<string, string>();
          let selected = 0, uncovered = 0;
          const root = compiler.context;
          const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
          const hex = (c: string) => /[A-F]/.test(c) ? `[${c}${c.toLowerCase()}]` : c;
          const byte = (n: number) => [...n.toString(16).toUpperCase().padStart(2, "0")].map(hex).join("");
          const pattern = [...root].map((c: string) => /[A-Za-z0-9_.~-]/.test(c) ? `(?:${escape(c)}|%${byte(c.charCodeAt(0))})` : `%${byte(c.charCodeAt(0))}`).join("");
          const encodedRoot = new RegExp(pattern + "(?=%2[fF]|%22|&|$)");
          for (const mod of modules) {
            const identity = mod.identifier();
            const id = compilation.chunkGraph.getModuleId(mod);
            if (id === null) continue;
            const key = String(id);
            const query = identity.split("!").map((part: string) => part.includes("?") ? part.slice(part.indexOf("?")) : "").join("&");
            if (/%25/i.test(query)) throw new Error("nested percent encoding in module query");
            if (query.includes(root)) throw new Error("raw root in module query");
            if (seen.has(key)) throw new Error("duplicate assigned module id " + key);
            seen.set(key, identity);
            if (key.startsWith("flight-")) {
              selected++;
              if (encodedRoot.test(normalizedIds.get(mod) || "")) throw new Error("residual encoded root in selected identity");
            } else if (encodedRoot.test(identity)) { uncovered++; console.log("UNCOVERED_ID", identity); }
          }
          console.log("STABLE_ID_AUDIT", JSON.stringify({selected, uncovered, ids: seen.size}));
          if (uncovered) throw new Error("uncovered encoded root module identity");
        });
      });
    }});
    return config;
  },
  output: "export",
  poweredByHeader: false,
  devIndicators: false,
  experimental: { cpus: 2 },
  generateBuildId: async () => process.env.INBOX_BUILD_ID || null,
};
export default config;
