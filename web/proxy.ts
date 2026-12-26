/**
 * Next 16 proxy (formerly middleware), run before every page, prefetches included (route handlers under /api and /auth,
 * the agent files and static files set their own headers and never pass through here, so request bodies stream):
 *
 * - Keeps the session fresh: under 2 minutes left on the access token, it refreshes (single-flight, lib/server/tokens.ts),
 *   writes the new cookie on the response and hands it to the page render as a request cookie, so Server Components
 *   (which cannot write cookies) see a token that is good for the render. A sign-in that ended is cleared.
 * - Sends `/` to the workspace (appConfig.home) when signed in, and a workspace address to the hosted sign-in when not.
 * - A fresh CSP nonce per request and the security headers: script-src 'self' 'nonce-…' 'strict-dynamic' (Next adds the
 *   nonce to its own scripts, the root layout to the theme boot script), img-src for Silicon Accounts and Iris profile
 *   photos (plus EXTRA_IMG_ORIGINS), connect-src this site and Present's
 *   backend (live streams and uploads, lib/client/direct.ts), frame-ancestors 'none'.
 *   X-Frame-Options DENY, nosniff, a strict referrer policy, HSTS in production over https.
 */
import { NextResponse, type NextRequest } from "next/server";
import { appConfig } from "./lib/app.config";
import { EnvError, serverEnv, type ServerEnv } from "./lib/server/env";
import { freshSession } from "./lib/server/fresh";
import { clearSession, clientHeaders, readSession, sealSession, sessionCookieName, writeSession } from "./lib/server/session";

const isDev = process.env.NODE_ENV === "development";

/**
 * Slides show pictures, video, audio and fonts from anywhere a deck points (an image by URL, a Google font), so those
 * load from any origin; scripts stay nonce-only and talk only to this site and its backend (connect-src). HTML
 * elements never run in this page: they run in /sandbox/html frames (app/sandbox/html/route.ts), sandboxed to an
 * opaque origin with their own policy.
 */
function contentSecurityPolicy(nonce: string, backendUrl: string): string {
  return [
    "default-src 'self'",
    `script-src 'self' 'nonce-${nonce}' 'strict-dynamic'${isDev ? " 'unsafe-eval'" : ""}`,
    "style-src 'self' 'unsafe-inline' https://fonts.googleapis.com",
    "img-src * data: blob:",
    "font-src 'self' data: https://fonts.gstatic.com",
    `connect-src 'self' ${new URL(backendUrl).origin}`,
    "media-src * data: blob:",
    "frame-src 'self'",
    "object-src 'none'",
    "frame-ancestors 'none'",
    "form-action 'self'",
    "base-uri 'none'",
  ].join("; ");
}

/**
 * Pages a public deck opens on without signing in (lib/session-optional.ts): the deck itself (`/decks/{id}`, the
 * editor's view mode), present mode, and following a presentation. The page asks the service; a private deck then
 * offers to sign in.
 */
export function isPublicPage(pathname: string): boolean {
  return /^\/decks\/[^/]+\/?$/.test(pathname) || /^\/decks\/[^/]+\/present\/?$/.test(pathname) || /^\/p\/[^/]+\/?$/.test(pathname);
}

/** Workspace addresses: the nav's sections and everything under them, except the public pages above. */
function inWorkspace(pathname: string): boolean {
  if (isPublicPage(pathname)) return false;
  return appConfig.nav.some(item => pathname === item.href || pathname.startsWith(`${item.href}/`)) || pathname === appConfig.home;
}

export async function proxy(request: NextRequest) {
  let env: ServerEnv;
  try {
    env = serverEnv();
  } catch (error) {
    if (!(error instanceof EnvError)) throw error;
    console.error(error.message);
    return new NextResponse(`${error.message}\n`, { status: 500, headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" } });
  }
  const { pathname } = request.nextUrl;
  // The address as the reader sees it: a client navigation's own `_rsc` marker is not part of it.
  const query = new URLSearchParams(request.nextUrl.search);
  query.delete("_rsc");
  const here = `${pathname}${query.size ? `?${query.toString()}` : ""}`;
  const state = await freshSession(readSession(request), "page", clientHeaders(request));
  const signedIn = state.kind === "fresh" || state.kind === "unavailable";

  let response: NextResponse;
  if (pathname === "/" && signedIn) {
    response = NextResponse.redirect(new URL(appConfig.home, request.url), 307);
  } else if (!signedIn && inWorkspace(pathname)) {
    response = NextResponse.redirect(new URL(`/auth/sign-in?return_to=${encodeURIComponent(here)}`, request.url), 307);
  } else {
    const nonce = btoa(crypto.randomUUID());
    const csp = contentSecurityPolicy(nonce, env.backendUrl);
    // The render sees the refreshed (or cleared) session as if the browser had sent it.
    if (state.kind === "fresh" && state.rotated) request.cookies.set(sessionCookieName(), sealSession(state.session));
    if (state.kind === "signed_out" && state.clear) request.cookies.delete(sessionCookieName());
    const requestHeaders = new Headers(request.headers);
    requestHeaders.set("x-nonce", nonce);
    requestHeaders.set("x-kit-path", here);
    requestHeaders.set("Content-Security-Policy", csp);
    response = NextResponse.next({ request: { headers: requestHeaders } });
    response.headers.set("Content-Security-Policy", csp);
    response.headers.set("X-Frame-Options", "DENY");
    response.headers.set("X-Content-Type-Options", "nosniff");
    response.headers.set("Referrer-Policy", "strict-origin-when-cross-origin");
    response.headers.set("Permissions-Policy", "camera=(), microphone=(), geolocation=(), payment=()");
    const https = request.nextUrl.protocol === "https:" || request.headers.get("x-forwarded-proto") === "https";
    if (env.production && https) response.headers.set("Strict-Transport-Security", "max-age=63072000; includeSubDomains");
  }
  if (state.kind === "fresh" && state.rotated) writeSession(response, state.session);
  if (state.kind === "signed_out" && state.clear) clearSession(response);
  return response;
}

export const config = {
  matcher: [
    {
      // Route handlers (the BFF under /api and /auth, the API's reference pages, the agent files, the icons and the
      // social image) and static files set their own headers.
      source: "/((?!api/|auth/|interface-api|openapi\\.json|sandbox/|_next/static|_next/image|fonts/|favicon\\.ico|icon|apple-icon|og\\.png|robots\\.txt|sitemap\\.xml|llms\\.txt|manifest\\.webmanifest).*)",
    },
  ],
};
