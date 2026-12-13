import type { NextConfig } from "next";
import { stableModuleIds } from "./stable-module-ids.mjs";

const config: NextConfig = {
  output: "export",
  poweredByHeader: false,
  devIndicators: false,
  experimental: { cpus: 2 },
  generateBuildId: async () => process.env.INBOX_BUILD_ID || null,
  webpack: (config) => {
    config.plugins.push(stableModuleIds());
    return config;
  },
};
export default config;
