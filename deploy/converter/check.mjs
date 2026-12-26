// The checks of deploy/converter/check.sh. It runs next to the converter and shares its network.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const BASE = "http://127.0.0.1:8080";
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const ok = text => console.log(`  ok: ${text}`);
const file = name => readFileSync(`/test/${name}`);
const post = (path, body, secret = "test") =>
  fetch(BASE + path, { method: "POST", headers: { "content-type": "application/json", "x-converter-secret": secret }, body: JSON.stringify(body) });
async function good(path, body) {
  const r = await post(path, body);
  assert.equal(r.status, 200, `${path}: ${r.status} ${r.status === 200 ? "" : await r.text()}`);
  return r;
}
const bytes = async r => Buffer.from(await r.arrayBuffer());
const open = async (name, contentType) => (await good("/import", { filename: name, contentType, data: file(name).toString("base64") })).json();

for (let i = 0; ; i++) {
  if (await fetch(`${BASE}/readyz`).then(r => r.ok, () => false)) break;
  assert.ok(i < 300, "it never got ready");
  await sleep(200);
}
assert.equal((await fetch(`${BASE}/healthz`)).status, 200);
assert.equal((await post("/render", {}, "wrong")).status, 401);
ok("it is ready, and refuses a wrong secret");

const { deck, assets } = await open("rich.pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation");
assert.ok(deck.slides.length > 1 && assets.length > 0);
// The pictures go into the deck itself, so nothing has to be fetched.
const text = JSON.stringify(deck).replace(/"asset:([^"]+)"/g, (whole, key) => {
  const a = assets.find(x => x.key === key);
  return a ? JSON.stringify(`data:${a.contentType};base64,${a.data}`) : whole;
});
const whole = JSON.parse(text), slide = whole.slides[0].id;
ok(`a PowerPoint file became a deck with ${deck.slides.length} slides and ${assets.length} files`);
for (const [name, type] of [["rich.pdf", "application/pdf"], ["claude-deck.html", "text/html"], ["picture.svg", "image/svg+xml"]]) {
  assert.ok((await open(name, type)).deck.slides.length > 0, name);
}
ok("a PDF, a web page and a picture became decks");

const png = await bytes(await good("/render", { deck: whole, slide, width: 800 }));
assert.deepEqual([...png.subarray(0, 4)], [0x89, 0x50, 0x4e, 0x47]);
ok(`a slide became a picture (${png.length} bytes)`);
const starts = { pptx: "PK", pdf: "%PDF", png: "PK", svg: "<", txt: "" };
for (const [format, start] of Object.entries(starts)) {
  const made = await bytes(await good("/export", { deck: whole, format, slide: format === "svg" ? slide : undefined }));
  assert.ok(made.length > 50 && made.subarray(0, 20).toString("latin1").includes(start), `${format}: ${made.length} bytes, ${made.subarray(0, 20)}`);
}
ok(`the deck became ${Object.keys(starts).join(", ")}`);

const old = await post("/import", { filename: "rich.ppt", contentType: "application/vnd.ms-powerpoint", data: file("rich.ppt").toString("base64") });
const answer = await old.json();
if (old.status === 200) ok("an old PowerPoint file became a deck");
else {
  assert.deepEqual([old.status, answer.error?.code], [501, "libreoffice_unavailable"]);
  ok("without LibreOffice it says so for .ppt, instead of opening the file unprotected");
}

const last = good("/export", { deck: whole, format: "pdf" }).then(bytes);
await sleep(100);
console.log("stop me now");
for (let i = 0; ; i++) {
  if ((await fetch(`${BASE}/readyz`).catch(() => ({ status: 0 }))).status === 503) break;
  assert.ok(i < 200, "/readyz never said that it is stopping");
  await sleep(50);
}
const during = bytes(await good("/render", { deck: whole, slide, width: 400 }));
assert.equal((await last).subarray(0, 4).toString(), "%PDF");
assert.ok((await during).length > 1000);
ok("told to stop, it finished what was running and still took a request");
