/**
 * The root layout: <html> and <body>, the Team of Silicons look (Silicon UI's tokens, the Allo font, Present's own
 * tokens and the base) and the metadata every page shares. It ships no client code of its own: the public pages stay
 * server-rendered HTML with a few small islands, and the signed-in workspace mounts its providers in
 * app/(workspace)/layout.tsx. Every page renders per request (the CSP nonce from proxy.ts changes each time).
 */
import "@teamofsilicons/silicon-ui/styles.css";
import "@/styles/fonts.css";
import "@/styles/tokens.css";
import "@/styles/squircle.css";
import "@/styles/base.css";
import type { Metadata, Viewport } from "next";
import { headers } from "next/headers";
import type { ReactNode } from "react";
import { appConfig } from "@/lib/app.config";
import { publicOrigin } from "@/lib/server/site";

export async function generateMetadata(): Promise<Metadata> {
  const origin = publicOrigin();
  return {
    metadataBase: new URL(origin),
    title: { default: appConfig.name, template: `%s · ${appConfig.name}` },
    description: appConfig.description,
    applicationName: appConfig.name,
    referrer: "strict-origin-when-cross-origin",
    // The signed-in workspace is private; the landing page opens itself to search engines (app/page.tsx).
    robots: { index: false, follow: false },
    manifest: "/manifest.webmanifest",
    openGraph: { type: "website", siteName: appConfig.name, locale: "en_US", images: [{ url: `${origin}/og.png`, width: 1200, height: 630, alt: `${appConfig.name}: ${appConfig.tagline}` }] },
    twitter: { card: "summary_large_image" },
  };
}

export const viewport: Viewport = {
  width: "device-width",
  initialScale: 1,
  viewportFit: "cover",
  // Light only, as Silicon Accounts: one page colour, no dark variant.
  themeColor: "#FCFCFC",
  colorScheme: "light",
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const nonce = (await headers()).get("x-nonce") ?? undefined;
  return (
    <html lang="en" data-theme="light" suppressHydrationWarning>
      <head>
        {/* Shows the controls that only work with script ([data-js-only]) before the first paint. */}
        <script nonce={nonce} dangerouslySetInnerHTML={{ __html: "document.documentElement.dataset.js=''" }} />
        <link rel="preload" href="/fonts/allo/allo-latin-v1.woff2" as="font" type="font/woff2" crossOrigin="anonymous" />
      </head>
      <body>{children}</body>
    </html>
  );
}
