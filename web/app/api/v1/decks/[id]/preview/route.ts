/**
 * GET /api/v1/decks/{id}/preview: the deck's first slide, for its card. It is the ordinary content read (the proxy's
 * sign-in, access and email checks all apply) cut down here, next to the service, so a page of cards does not send
 * every slide of every deck to the browser.
 */
import { NextRequest, NextResponse } from "next/server";
import type { DeckJson } from "@silicon-present/deck";
import { GET as proxy } from "@/app/api/[...path]/route";
import { previewOf } from "@/lib/present/preview";
import { errorBody } from "@/lib/server/session";

export const dynamic = "force-dynamic";

export async function GET(request: NextRequest): Promise<NextResponse> {
  const url = request.nextUrl.clone();
  url.pathname = url.pathname.replace(/\/preview$/, "/content");
  url.search = "?format=json";
  const answer = await proxy(new NextRequest(url, { headers: request.headers, signal: request.signal }));
  if (!answer.ok) return answer;
  const preview = previewOf((await answer.json()) as DeckJson);
  return preview
    ? NextResponse.json(preview, { headers: answer.headers })
    : NextResponse.json(errorBody("invalid_content", "The deck's content could not be read for a preview.", "Open the deck."), { status: 502, headers: answer.headers });
}
