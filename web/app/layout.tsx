import "./reset.css";
import "./zeo-tokens.css";
import "./zeo-components.css";
import "./style.css";
import "./preferences.css";
import "./zeo.css";
import type { Metadata } from "next";
export const metadata: Metadata = {
  title: "OpenAgentInbox",
  icons: {icon:"/brand/icon.png"},
  description: "A shared inbox for your agents.",
};
export default function Layout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" data-zeo-app="openagentinbox" suppressHydrationWarning>
      <head><script src="/appearance.js"/></head>
      <body>{children}</body>
    </html>
  );
}
