// Pictures of slides: when the converter waits, what it asks for again, and how many it makes at once.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import type { Server } from "node:http";
import { normalizeDeck, type DeckJson } from "@silicon-present/deck";
import { browser, closeBrowser, withTurn } from "../src/browser";
import { AnswerStore } from "../src/network";
import { contractDeck, contractNames, exportDeck, startAssetServer, startConverter, type Converter } from "./helpers";

let c: Converter;
let assets: { base: string; server: Server; hits: string[] };
before(async () => {
  assets = await startAssetServer();
  c = await startConverter();
});
after(async () => {
  await c.stop();
  await closeBrowser();
  assets.server.close();
});

const LIVE = new Set(["html", "video"]);

/** Without Google's fonts, so that nothing depends on the network. */
function offline(deck: DeckJson): DeckJson {
  const text = JSON.stringify({ ...deck, theme: { ...deck.theme, fonts: { heading: "Arial", body: "Arial" } } });
  return normalizeDeck(JSON.parse(text.replace(/"font":"[^"]*"/g, '"font":"Arial"')));
}

async function picture(deck: DeckJson, slide: string, more: object = {}) {
  const from = performance.now();
  const r = await c.post("/render", { deck, slide, width: 640, assetBase: assets.base, ...more });
  assert.equal(r.status, 200, await r.clone().text().then((t) => t.slice(0, 200)));
  return { png: Buffer.from(await r.arrayBuffer()), lasting: r.headers.get("x-converter-lasting") === "1", ms: performance.now() - from };
}

/** The largest difference between two pictures in any colour of any pixel, 0 to 255. */
async function difference(a: Buffer, b: Buffer): Promise<number> {
  const page = await (await browser()).newPage();
  try {
    return await page.evaluate(async (urls) => {
      const [x, y] = await Promise.all(urls.map(async (url) => {
        const img = new Image();
        img.src = url;
        await img.decode();
        const at = new OffscreenCanvas(img.width, img.height).getContext("2d")!;
        at.drawImage(img, 0, 0);
        return at.getImageData(0, 0, img.width, img.height).data;
      }));
      return x!.length === y!.length ? x!.reduce((most, v, i) => Math.max(most, Math.abs(v - y![i]!)), 0) : 255;
    }, [a, b].map((png) => `data:image/png;base64,${png.toString("base64")}`));
  } finally {
    await page.close();
  }
}

test("a slide without HTML or video gives the same picture with and without waiting", async () => {
  let compared = 0;
  for (const deck of [exportDeck(), ...contractNames().map(contractDeck)].map(offline)) {
    const still = deck.slides.filter((s) => ![...s.elements, ...deck.master.elements].some((e) => LIVE.has(e.kind)));
    for (const s of still.slice(0, 6)) {
      const [now, later] = [await picture(deck, s.id), await picture(deck, s.id, { at: 1500 })];
      // Chromium itself rounds a shadow differently by 1 from time to time.
      const most = await difference(now.png, later.png);
      assert.ok(most <= 2, `${deck.title} ${s.id}: ${most}`);
      compared++;
    }
  }
  assert.ok(compared >= 5, `${compared} slides compared`);
});

test("a slide with HTML still gets its time to run, and its picture is never one to keep", async () => {
  const deck = offline(exportDeck());
  const live = deck.slides.find((s) => s.elements.some((e) => e.kind === "html"))!;
  const p = await picture(deck, live.id);
  assert.ok(p.ms >= 1500, `${p.ms} ms`);
  assert.equal(p.lasting, false);
});

test("only a complete picture made from the deck alone is one to keep", async () => {
  const deck = offline(exportDeck());
  const base = { layout: "blank", elements: [{ id: "e_pic001", kind: "image", src: "asset:Img1aaaaaaaa", x: 0, y: 0, w: 400, h: 400 }] };
  const make = (more: object) => normalizeDeck({ ...deck, master: { elements: [] }, slides: [{ ...base, id: "s_one001", ...more }] } as never);
  assert.equal((await picture(make({}), "s_one001")).lasting, true);
  const image = (src: string) => ({ elements: [{ ...base.elements[0], src }] });
  assert.equal((await picture(make(image("asset:Gone00000000")), "s_one001")).lasting, false, "a file that is missing");
  assert.equal((await picture(make(image("https://127.0.0.1:1/a.png")), "s_one001")).lasting, false, "a picture from outside");
  assert.equal((await picture(make({ background: { image: "http://127.0.0.1:1/a.png", fit: "cover" } }), "s_one001")).lasting, false, "a background from outside");
});

test("at most three pages are open at once, and one that fails gives its place back", async () => {
  let open = 0, most = 0, done = 0;
  const one = (i: number) => withTurn(async () => {
    most = Math.max(most, ++open);
    await new Promise((r) => setTimeout(r, 5));
    open--;
    if (i % 4 === 0) throw new Error("fails");
    done++;
  });
  await Promise.allSettled(Array.from({ length: 32 }, (_, i) => one(i)));
  assert.deepEqual([most, open, done], [3, 0, 24]);
  await one(1);
  assert.equal(done, 25);
});

test("the store of fonts keeps good answers only, for a while, up to its limit", async () => {
  let asked = 0;
  const answer = (status: number, size: number) => async () => { asked++; return { status, headers: {}, data: Buffer.alloc(size) }; };
  const store = new AnswerStore(100, 50);
  await Promise.all([store.get("a", answer(200, 40)), store.get("a", answer(200, 40))]);
  await store.get("a", answer(200, 40));
  assert.deepEqual([asked, store.size], [1, 40], "asked once, also by two at the same time");
  await store.get("bad", answer(503, 10));
  await store.get("bad", answer(200, 10));
  await assert.rejects(store.get("gone", async () => { throw new Error("no network"); }));
  await store.get("gone", answer(200, 10));
  assert.deepEqual([asked, store.size], [4, 60]);
  await store.get("a", answer(200, 40));
  await store.get("big", answer(200, 45));
  assert.equal(store.size, 95, "the one used longest ago went");
  await store.get("a", answer(200, 40));
  assert.equal(asked, 5, "the one used last stayed");
  await new Promise((r) => setTimeout(r, 60));
  await store.get("a", answer(200, 40));
  assert.equal(asked, 6, "an old answer is asked for again");
});
