import type { NextConfig } from "next";
import { stableModuleIds } from "./stable-module-ids.mjs";

const config: NextConfig = {
  output: "export",
  outputFileTracingRoot: process.cwd(),
  typescript: { ignoreBuildErrors: process.env.INBOX_PRECHECKED === "1" },
  poweredByHeader: false,
  devIndicators: false,
  experimental: { cpus: 1, webpackMemoryOptimizations: true },
  generateBuildId: async () => process.env.INBOX_BUILD_ID || null,
  webpack: (config) => {
    config.plugins.push(stableModuleIds());
    return config;
  },
};
export default config;
