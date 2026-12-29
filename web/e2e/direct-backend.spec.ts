/**
 * Pages open live streams and send edits, presence and files to the backend itself, not through this site's server.
 * Those requests carry a ticket and never a cookie or a token, and the tickets are worth nothing anywhere else.
 */
import { expect, test, type Request } from "@playwright/test";
import { API, openDeck, setPublic, settled, share } from "./editor-support";
import { call, createDeck, eventually, signedIn } from "./pages-support";
import { BASE, runAccounts, storedSession } from "./support";

test("live editing and uploads go straight to the backend with a ticket", async ({ browser }) => {
  test.setTimeout(120_000);
  expect(new URL(API).origin).not.toBe(new URL(BASE).origin);
  const ada = await signedIn(browser, "carbon");
  const bo = await signedIn(browser, "friend");
  const sent: Request[] = [];
  ada.page.on("request", request => sent.push(request));
  const deck = await createDeck(ada.context, "Straight to the backend");
  await share(ada.context, deck, runAccounts().friend.id, "editor");
  await openDeck(ada.page, deck);
  await openDeck(bo.page, deck);
  await ada.page.getByTestId("speaker-notes").fill("Sent with a ticket");
  await expect(bo.page.getByTestId("speaker-notes")).toHaveValue("Sent with a ticket");
  await settled(ada.page);

  const direct = sent.filter(request => request.url().startsWith(API));
  const to = (path: string) => direct.filter(request => request.method() !== "OPTIONS" && new URL(request.url()).pathname === `/v1/decks/${deck}/${path}`);
  expect(to("live").length).toBeGreaterThan(0);
  expect(to("updates").length).toBeGreaterThan(0);
  await eventually(async () => expect(to("presence").length).toBeGreaterThan(0));
  for (const request of direct) {
    const headers = await request.allHeaders();
    expect(headers.cookie, request.url()).toBeUndefined();
    expect(headers.authorization, request.url()).toBeUndefined();
  }
  const { session } = await storedSession(ada.context);
  const seen = sent.map(request => `${request.url()} ${request.postData() ?? ""}`).join("\n");
  expect(seen).not.toContain(session.at);
  expect(sent.filter(request => /\/api\/v1\/.*\/(live|updates|presence)$/.test(new URL(request.url()).pathname))).toEqual([]);

  // A ticket a page used opens nothing again, and one can't be asked for from another site.
  const used = to("live")[0]!.url();
  expect((await ada.context.request.get(used, { headers: { Origin: new URL(BASE).origin } })).status()).toBe(401);
  const asked = await ada.context.request.post(`${BASE}/api/ticket`, { headers: { Origin: "https://evil.example", "Content-Type": "application/json" }, data: { method: "GET", path: `/v1/decks/${deck}/live` } });
  expect(asked.status()).toBe(403);

  expect(ada.errors).toEqual([]);
  expect(bo.errors).toEqual([]);
  await ada.context.close();
  await bo.context.close();
});

test("a signed-out reader follows a public deck", async ({ browser }) => {
  const ada = await signedIn(browser, "carbon");
  const deck = await createDeck(ada.context, "Open to all");
  await setPublic(ada.context, deck, "view");
  const visitor = await browser.newContext({ baseURL: BASE });
  const page = await visitor.newPage();
  const stream = page.waitForResponse(response => response.url().startsWith(`${API}/v1/decks/${deck}/live`));
  await page.goto(`/decks/${deck}`);
  expect((await stream).status()).toBe(200);
  await call(ada.context, "PATCH", `/v1/decks/${deck}`, { title: "Renamed for all" });
  await expect(page).toHaveTitle(/Renamed for all/);

  // The site serves pages only: the API is at the backend's address and nowhere else.
  expect((await visitor.request.get(`${BASE}/v1/decks/${deck}`)).status()).toBe(404);
  await visitor.close();
  await ada.context.close();
});
