/**
 * POST /api/ticket {"method":"GET","path":"/v1/decks/{id}/live"}: lets this page make that one request to Present's
 * backend itself. Live streams stay open and files are large, so they go straight there instead of through this server.
 *
 * The sign-in token stays here: this server asks the backend for a ticket with it (docs/architecture.md, "Browser
 * tickets"), and the page gets only the ticket, good for that request, once, within a minute. Which requests a ticket
 * can open, and who may make them, is the backend's to say. Used by lib/client/direct.ts.
 */
import { NextResponse, type NextRequest } from "next/server";
import { EnvError, serverEnv } from "@/lib/server/env";
import { publicReadPath } from "@/lib/server/forward";
import { freshSession } from "@/lib/server/fresh";
import { json, misconfigured } from "@/lib/server/responses";
import { clearSession, clientHeaders, errorBody, readSession, sameOriginProblem, writeSession } from "@/lib/server/session";
import { viewerEmailCookieName, viewerEmailHeaders } from "@/lib/server/viewer-email";

export const dynamic = "force-dynamic";

export async function POST(request: NextRequest): Promise<NextResponse> {
  let env;
  try {
    env = serverEnv();
  } catch (error) {
    if (error instanceof EnvError) return misconfigured(error);
    throw error;
  }
  const problem = sameOriginProblem(request);
  if (problem) return json(403, errorBody("cross_site_request", problem, "Use this site's own pages."));
  const wanted = (await request.json().catch(() => null)) as { method?: unknown; path?: unknown } | null;
  if (typeof wanted?.method !== "string" || typeof wanted.path !== "string" || !wanted.path.startsWith("/v1/")) {
    return json(400, errorBody("invalid_request", "A ticket needs the method and the path of the request it is for."));
  }
  const { method, path } = wanted;

  // The ticket carries this access token for as long as a stream lives, so it gets the longest lead before it expires.
  const state = await freshSession(readSession(request), "keeper", clientHeaders(request));
  if (state.kind === "unavailable") return json(state.status, errorBody(state.code, state.message, "Wait a moment and try again."));
  if (state.kind === "signed_out" && !publicReadPath(method, path.slice(1))) return json(401, errorBody("signed_out", state.message, "Sign in again."), state.clear ? clearSession : undefined);
  const session = state.kind === "fresh" ? state.session : null;
  const settle = (response: NextResponse) => {
    if (state.kind === "fresh" && state.rotated) writeSession(response, state.session);
    if (state.kind === "signed_out" && state.clear) clearSession(response);
  };

  let answer: Response;
  try {
    answer = await fetch(`${env.backendUrl}/v1/tickets`, {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...clientHeaders(request),
        ...viewerEmailHeaders(request.cookies.get(viewerEmailCookieName())?.value),
        ...(session ? { Authorization: `Bearer ${session.at}` } : {}),
      },
      body: JSON.stringify({ method, path }),
      redirect: "manual",
      cache: "no-store",
      signal: AbortSignal.timeout(20_000),
    });
  } catch (error) {
    const reason = error instanceof Error ? (error.cause instanceof Error ? error.cause.message : error.message) : String(error);
    return json(502, errorBody("service_unreachable", `This site could not reach its service: ${reason}.`, "Wait a moment and try again."), settle);
  }
  const body = (await answer.json().catch(() => null)) as Record<string, unknown> | null;
  if (answer.ok && body) return json(200, { ...body, backend: env.backendUrl }, settle);
  // The service no longer accepts this sign-in: end it here too, as /api/* does.
  if (answer.status === 401 && session) return json(401, body ?? errorBody("signed_out", "The service did not accept this sign-in.", "Sign in again."), clearSession);
  return json(answer.ok ? 502 : answer.status, body ?? errorBody("service_unreachable", `The service answered HTTP ${answer.status} without a ticket.`, "Wait a moment and try again."), settle);
}
