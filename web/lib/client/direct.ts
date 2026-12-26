/**
 * Requests a page makes to Present's backend itself: live streams, live edits and uploads. They stay open or are large,
 * so they skip this site's server (lib/client/api.ts sends everything else through it).
 *
 * The page never holds a sign-in token. This site's server keeps it and asks the backend for a ticket to the one
 * request the page names (app/api/ticket/route.ts). A ticket opens that request once, within a minute, so every
 * reconnect asks for a new one. A deck's stream comes with a second ticket for this page's edits and presence in it.
 */
import { api, queryString, type DirectTo, type QueryValue } from "./api";

export interface Ticket extends DirectTo {
  /** For a signed-in reader's deck stream: sends edits and presence for as long as the stream can last. */
  writes: { ticket: string } | null;
}

/** Asks for a ticket. Rejects with the service's own ApiError when this person may not make the request. */
export const ticketFor = (method: "GET" | "POST", path: string, signal?: AbortSignal) => api.post<Ticket>("/ticket", { method, path }, { signal });

/** The address of a stream for EventSource, which can't send headers. Open it without credentials. */
export const streamUrl = (to: Ticket, path: string, query: Record<string, QueryValue> = {}) => `${to.backend}${path}${queryString({ ...query, ticket: to.ticket })}`;

/** Whether the backend refused the ticket itself (it ended, or was used), not what the person asked for. */
export const ticketEnded = (error: unknown): boolean => String((error as { code?: unknown } | null)?.code ?? "").startsWith("ticket_");
