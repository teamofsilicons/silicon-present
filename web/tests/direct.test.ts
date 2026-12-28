/**
 * Connecting to the backend directly: the ticket route (the token stays on this server, the page gets a ticket), the
 * calls made with one, and the page policy that allows them.
 */
import assert from "node:assert/strict";
import { afterEach, beforeEach, test } from "node:test";
import { NextRequest } from "next/server";
import { POST as ticketRoute } from "../app/api/ticket/route";
import { api } from "../lib/client/api";
import { streamUrl, ticketEnded } from "../lib/client/direct";
import { ApiError } from "../lib/errors";
import { sealSession, type StoredSession } from "../lib/server/session";
import { writeViewerEmail } from "../lib/server/viewer-email";
import { config, proxy } from "../proxy";
import { NextResponse } from "next/server";
import { applyTestEnv, json, mockFetch, TEST_ENV, tokenBody } from "./env";

const ACCOUNT = { uuid: "nln", kind: "carbon" as const, id: "c:ada", display_name: "Ada", pfp_url: null, custodian: null };
const session = (overrides: Partial<StoredSession> = {}): StoredSession => ({ v: 1, ab: TEST_ENV.SILICON_ACCOUNTS_BACKEND_URL, at: "eyJ.live.sig", rt: "sar_live", ae: Date.now() + 20 * 60_000, re: Date.now() + 86_400_000, scope: "profile", acct: ACCOUNT, ...overrides });
const LIVE = { method: "GET", path: "/v1/decks/dk1/live" };
const ask = (body: unknown, headers: Record<string, string> = {}) =>
  ticketRoute(new NextRequest("http://127.0.0.1:4260/api/ticket", { method: "POST", headers: { origin: "http://127.0.0.1:4260", "content-type": "application/json", ...headers }, body: JSON.stringify(body) }));
const signedIn = (value: StoredSession = session()) => ({ cookie: `present_session=${sealSession(value)}` });

let restore: () => void = () => undefined;
beforeEach(() => applyTestEnv());
afterEach(() => restore());

test("the page gets a ticket and the backend's address; the token goes only from server to server", async () => {
  const mock = mockFetch(() => json(201, { ticket: "t1", expiresIn: 60, writes: { ticket: "w1", expiresIn: 360 } }));
  restore = mock.restore;
  const response = await ask(LIVE, signedIn());
  assert.equal(response.status, 200);
  const text = await response.text();
  assert.deepEqual(JSON.parse(text), { backend: "http://127.0.0.1:4261", ticket: "t1", expiresIn: 60, writes: { ticket: "w1", expiresIn: 360 } });
  assert.ok(!text.includes("eyJ") && !text.includes("sar_"));
  assert.equal(response.headers.get("cache-control"), "no-store");
  assert.equal(mock.calls[0]!.url, "http://127.0.0.1:4261/v1/tickets");
  assert.equal(new Headers(mock.calls[0]!.init.headers).get("authorization"), "Bearer eyJ.live.sig");
  assert.equal(new Headers(mock.calls[0]!.init.headers).get("cookie"), null);
  assert.equal(mock.calls[0]!.init.body, JSON.stringify(LIVE));
});

test("only this site's pages may ask, and only a public deck's streams without a sign-in", async () => {
  const mock = mockFetch(() => json(201, { ticket: null, expiresIn: 60, writes: null }));
  restore = mock.restore;
  assert.equal((await ask(LIVE, { ...signedIn(), origin: "https://evil.example" })).status, 403);
  assert.equal((await ask(LIVE, { ...signedIn(), "sec-fetch-site": "same-site" })).status, 403, "the backend's own pages are another site");
  assert.equal((await ask({ method: "GET", path: "https://evil.example/private" }, signedIn())).status, 400);
  assert.equal((await ask({ method: "POST", path: "/v1/imports" })).status, 401);
  assert.equal((await ask({ method: "GET", path: "/v1/library/events" })).status, 401);
  assert.equal(mock.calls.length, 0);
  assert.equal((await ask(LIVE)).status, 200);
  assert.equal(new Headers(mock.calls[0]!.init.headers).get("authorization"), null);
});

test("a visitor's entered email goes with the ticket", async () => {
  const mock = mockFetch(() => json(201, { ticket: "t", expiresIn: 60, writes: null }));
  restore = mock.restore;
  const response = NextResponse.json({});
  writeViewerEmail(response, "guest@example.com");
  await ask(LIVE, { cookie: response.headers.get("set-cookie")!.split(";")[0]! });
  assert.equal(new Headers(mock.calls[0]!.init.headers).get("x-present-viewer-email"), "guest@example.com");
});

test("a token that would end during the stream is renewed first; one the service refuses ends the session", async () => {
  let mock = mockFetch(url => (url.endsWith("/v1/oauth/token") ? json(200, tokenBody(3)) : json(201, { ticket: "t", expiresIn: 60, writes: null })));
  restore = mock.restore;
  const renewed = await ask(LIVE, signedIn(session({ ae: Date.now() + 4 * 60_000, rt: "sar_due" })));
  assert.equal(new Headers(mock.calls[1]!.init.headers).get("authorization"), "Bearer eyJ.access-3.sig");
  assert.match(renewed.headers.get("set-cookie") ?? "", /^present_session=v1\./);
  restore();
  mock = mockFetch(() => json(401, { error: { code: "token_inactive", message: "Signed out." } }));
  restore = mock.restore;
  const refused = await ask(LIVE, signedIn());
  assert.equal(refused.status, 401);
  assert.match(refused.headers.get("set-cookie") ?? "", /present_session=;.*Max-Age=0/i);
  restore();
  mock = mockFetch(() => json(403, { error: { code: "email_required", message: "Enter your email." } }));
  restore = mock.restore;
  const denied = await ask(LIVE);
  assert.deepEqual([denied.status, (await denied.json()).error.code], [403, "email_required"], "the service's own answer reaches the page");
});

test("a direct call carries the ticket and never cookies", async () => {
  const mock = mockFetch(() => json(200, { version: 2 }));
  restore = mock.restore;
  await api.post("/v1/decks/dk1/updates", { update: "AA==" }, { direct: { backend: "https://backend.present.example", ticket: "w1" } });
  const { url, init } = mock.calls[0]!;
  assert.equal(url, "https://backend.present.example/v1/decks/dk1/updates");
  assert.equal(init.credentials, "omit");
  assert.equal(new Headers(init.headers).get("x-present-ticket"), "w1");
  assert.equal(streamUrl({ backend: "https://b.example", ticket: "t", writes: null }, LIVE.path, { sv: "A+=", session: null }), "https://b.example/v1/decks/dk1/live?sv=A%2B%3D&ticket=t");
  assert.equal(streamUrl({ backend: "https://b.example", ticket: null, writes: null }, LIVE.path), "https://b.example/v1/decks/dk1/live");
  assert.ok(ticketEnded(new ApiError({ status: 401, code: "ticket_invalid", message: "" })));
  assert.ok(!ticketEnded(new ApiError({ status: 403, code: "forbidden", message: "" })));
});

test("pages may connect to this site and its backend, and nowhere else", async () => {
  const response = await proxy(new NextRequest("http://127.0.0.1:4260/sign-in"));
  assert.match(response.headers.get("content-security-policy")!, /; connect-src 'self' http:\/\/127\.0\.0\.1:4261;/);
  const pages = new RegExp(`^${config.matcher[0]!.source}$`);
  for (const path of ["/", "/v1/decks/dk1", "/sign-in", "/v1/decks"]) assert.ok(pages.test(path), path);
  for (const path of ["/api/ticket", "/interface-api", "/interface-api/protocol", "/openapi.json", "/llms.txt"]) assert.ok(!pages.test(path), path);
});
