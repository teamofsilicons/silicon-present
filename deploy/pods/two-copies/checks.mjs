// The checks of deploy/pods/two-copies.sh, one step per run. Everything is on 127.0.0.1 because all containers of the
// test share one network. What a later step needs to know is kept in /tmp/state.json of this container.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import http from "node:http";

const ONE = "http://127.0.0.1:8081", TWO = "http://127.0.0.1:8082", OLD = "http://127.0.0.1:8083";
const STANDIN = "http://127.0.0.1:9740", S3 = "http://127.0.0.1:9090";
const MB = 1024 * 1024;
const [step, ...args] = process.argv.slice(2);
const state = existsSync("/tmp/state.json") ? JSON.parse(readFileSync("/tmp/state.json", "utf8")) : {};
const keep = values => writeFileSync("/tmp/state.json", JSON.stringify(Object.assign(state, values)));
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const ok = text => console.log(`  ok: ${text}`);
const sha = bytes => createHash("sha256").update(bytes).digest("hex");
const token = async name => (await (await fetch(`${STANDIN}/_token?name=${name}`)).json()).token;

async function call(base, method, path, who, body, headers = {}) {
  const json = body !== undefined && !(body instanceof Uint8Array);
  const r = await fetch(base + path, {
    method, body: json ? JSON.stringify(body) : body,
    headers: { ...(who && { authorization: `Bearer ${who}` }), ...(json && { "content-type": "application/json" }), ...headers },
  });
  const text = await r.text();
  let value = text;
  try { value = JSON.parse(text); } catch { /* not JSON */ }
  return { status: r.status, value, headers: r.headers };
}
async function good(...request) {
  const answer = await call(...request);
  assert.ok(answer.status >= 200 && answer.status < 300, `${request[1]} ${request[0]}${request[2]} answered ${answer.status} ${JSON.stringify(answer.value)}`);
  return answer.value;
}
async function until(what, test, seconds = 30) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(100)) {
    const found = await test().catch(() => null);
    if (found) return found;
  }
  throw new Error(`waited ${seconds} s in vain: ${what}`);
}
const file = async (base, id, who) => {
  const r = await fetch(`${base}/v1/assets/${id}`, { headers: { authorization: `Bearer ${who}` } });
  assert.equal(r.status, 200, `asset ${id} at ${base}`);
  return Buffer.from(await r.arrayBuffer());
};
const upload = (base, deck, who, bytes, name, headers = {}) =>
  good(base, "POST", `/v1/decks/${deck}/assets`, who, bytes, { "content-type": "image/png", "x-filename": encodeURIComponent(name), ...headers });

/** Sends `size` made-up bytes as they are produced, and answers with their hash. `ms` waits between the pieces. */
function stream(base, deck, who, size, ms = 0, piece = randomBytes(MB)) {
  return new Promise((resolve, reject) => {
    const hash = createHash("sha256");
    const req = http.request(`${base}/v1/decks/${deck}/assets`, { method: "POST", headers: { authorization: `Bearer ${who}`, "content-type": "video/mp4", "x-filename": "big.mp4", "content-length": size } }, async res => {
      let text = "";
      for await (const chunk of res) text += chunk;
      let value = text;
      try { value = JSON.parse(text); } catch { /* not JSON */ }
      resolve({ status: res.statusCode, value, sha256: hash.copy().digest("hex") });
    });
    req.on("error", reject);
    (async () => {
      for (let left = size; left > 0 && !req.destroyed && !req.closed; left -= piece.length) {
        const part = left < piece.length ? piece.subarray(0, left) : piece;
        hash.update(part);
        if (!req.write(part)) await Promise.race([new Promise(r => req.once("drain", r)), new Promise(r => req.once("close", r))]);
        if (ms) await sleep(ms);
      }
      req.end();
    })();
  });
}

/** Opens an event stream and keeps what arrives. `next` waits for an event that fits and wasn't taken yet. */
async function listen(base, path, headers = {}) {
  const stop = new AbortController();
  const r = await fetch(base + path, { headers, signal: stop.signal });
  assert.equal(r.status, 200, `${base}${path} answered ${r.status}`);
  const seen = [];
  (async () => {
    let text = "";
    for await (const chunk of r.body.pipeThrough(new TextDecoderStream())) {
      text += chunk;
      const parts = text.split("\n\n");
      text = parts.pop();
      for (const part of parts) {
        const field = name => part.split("\n").find(line => line.startsWith(`${name}:`))?.slice(name.length + 1).trim();
        if (field("event")) seen.push({ event: field("event"), data: JSON.parse(field("data") || "null") });
      }
    }
  })().catch(() => {});
  const next = (event, fits = () => true) => until(`${event} at ${base}${path}`, async () => {
    const at = seen.findIndex(e => e.event === event && fits(e.data));
    return at >= 0 && seen.splice(at, 1)[0];
  }, 10).then(e => e.data);
  return { seen, next, close: () => stop.abort() };
}

const steps = {
  async bucket() {
    for (const name of args) await until(`the bucket ${name}`, async () => (await fetch(`${S3}/${name}`, { method: "PUT" })).status < 500, 60);
  },

  async "not-ready"() {
    await until("the copy answers", async () => (await fetch(`${ONE}/healthz`)).ok);
    const { status, value } = await call(ONE, "GET", "/readyz");
    assert.deepEqual([status, value.reason], [503, "migrations_missing"]);
    ok("without the migrations a copy runs but is not ready, and says why");
  },

  async ready() {
    for (const n of args) await until(`copy ${n} is ready`, async () => (await fetch(`${{ 1: ONE, 2: TWO, 3: OLD }[n]}/readyz`)).ok);
  },

  // 1. What copy 1 saves, copy 2 can read at once. The same for sign-in.
  async save() {
    const ada = await token("ada");
    const me = await good(ONE, "GET", "/v1/me", ada);
    assert.deepEqual(await good(TWO, "GET", "/v1/me", ada), me);
    ok("a sign-in is good at both copies");
    const { id: deck } = await good(ONE, "POST", "/v1/decks", ada, { title: "Two copies 🙂" });
    assert.equal((await good(TWO, "GET", `/v1/decks/${deck}`, ada)).title, "Two copies 🙂");
    assert.equal((await good(TWO, "GET", `/v1/decks/${deck}/content`, ada)).slides.length > 0, true);
    ok("a deck saved at copy 1 is there at copy 2");
    const picture = randomBytes(300_000);
    const asset = await upload(ONE, deck, ada, picture, "Bild 📊.png", { "idempotency-key": "picture" });
    assert.equal(sha(await file(TWO, asset.id, ada)), sha(picture));
    assert.equal((await call(TWO, "GET", `/v1/assets/${asset.id}`, await token("eve"))).status, 403);
    ok("a file uploaded at copy 1 is the same at copy 2, and still nobody else can open it");
    const again = await call(TWO, "POST", `/v1/decks/${deck}/assets`, ada, picture, { "content-type": "image/png", "x-filename": encodeURIComponent("Bild 📊.png"), "idempotency-key": "picture" });
    assert.deepEqual([again.status, again.value.id, again.headers.get("idempotent-replayed")], [201, asset.id, "true"]);
    const other = await call(TWO, "POST", `/v1/decks/${deck}/assets`, ada, randomBytes(10), { "content-type": "image/png", "x-filename": encodeURIComponent("Bild 📊.png"), "idempotency-key": "picture" });
    assert.deepEqual([other.status, other.value.error.code], [409, "idempotency_key_reused"]);
    ok("an upload repeated at copy 2 is not stored twice, and its key works for no other file");
    keep({ deck, asset: asset.id, sha256: sha(picture) });
  },

  // The copies have 256 MB of memory and no writable disk, so 512 MB can only have passed through in pieces.
  async large() {
    const ada = await token("ada");
    const sent = await stream(ONE, state.deck, ada, 512 * MB);
    assert.deepEqual([sent.status, sent.value.size], [201, 512 * MB], JSON.stringify(sent.value));
    const r = await fetch(`${TWO}/v1/assets/${sent.value.id}`, { headers: { authorization: `Bearer ${ada}` } });
    assert.equal(r.headers.get("content-length"), String(512 * MB));
    const hash = createHash("sha256");
    for await (const chunk of r.body) hash.update(chunk);
    assert.equal(hash.digest("hex"), sent.sha256);
    ok("a file of 512 MB goes up at copy 1 and comes down the same at copy 2");
    const more = await stream(ONE, state.deck, ada, 512 * MB + 1).catch(e => ({ status: e.code }));
    // The refusal can arrive as an answer or, while the client still sends, as a closed connection.
    assert.ok([413, "EPIPE", "ECONNRESET"].includes(more.status), JSON.stringify(more));
    assert.equal((await good(TWO, "GET", "/readyz")).ready, true);
    ok(`one byte more is refused (${more.status})`);
    keep({ large: sent.value.id, largeSha256: sent.sha256 });
  },

  // 2. Two people in one deck, each connected to another copy. How merged typing survives a copy that dies is tested with
  // real Yjs documents in crates/present-service/tests/two_copies.rs.
  async live() {
    const [ada, bob] = [await token("ada"), await token("bob")];
    const { id: deck } = await good(ONE, "POST", "/v1/decks", ada, { title: "Live" });
    await good(ONE, "PUT", `/v1/decks/${deck}/public`, ada, { mode: "edit" });
    const slides = ["s_ada", "s_bob"];
    await good(ONE, "POST", `/v1/decks/${deck}/edits`, ada, { ops: slides.map(id => ({ op: "add_slide", slide: { id, notes: "" } })) });
    const start = (await good(TWO, "GET", `/v1/decks/${deck}`, bob)).version;

    // The way a page connects: with a ticket. It is made at one copy and used at the other, once.
    const path = `/v1/decks/${deck}/live`, page = { origin: "https://present.teamofsilicons.com" };
    const enter = async (made, used, who, session) => {
      const tickets = await good(made, "POST", "/v1/tickets", who, { method: "GET", path });
      const stream = await listen(used, `${path}?session=${session}&ticket=${tickets.ticket}`, page);
      await stream.next("sync");
      assert.equal((await call(made, "GET", `${path}?ticket=${tickets.ticket}`, null, undefined, page)).status, 401);
      return { stream, writes: { ...page, "x-present-ticket": tickets.writes.ticket } };
    };
    const a = await enter(TWO, ONE, ada, "session-ada"), b = await enter(ONE, TWO, bob, "session-bob");
    ok("a browser ticket made at one copy opens the stream at the other, once");

    // Both type at the same time, each at their own copy.
    const edits = 40;
    const type = async (base, who, slide) => {
      for (let n = 0; n < edits; n++) await good(base, "POST", `/v1/decks/${deck}/edits`, who, { ops: [{ op: "update_slide", slide, set: { notes: `${slide} 🙂 ${n}` } }] });
    };
    const from = Date.now();
    await Promise.all([type(ONE, ada, "s_ada"), type(TWO, bob, "s_bob")]);
    const took = Date.now() - from;
    for (const { stream } of [a, b]) {
      await stream.next("update", d => d.version === start + 2 * edits).then(d => stream.seen.push({ event: "update", data: d }));
      const versions = stream.seen.filter(e => e.event === "update").map(e => e.data.version);
      assert.deepEqual(versions, Array.from({ length: 2 * edits }, (_, n) => start + 1 + n));
    }
    const contents = await Promise.all([ONE, TWO].map(base => good(base, "GET", `/v1/decks/${deck}/content`, ada)));
    assert.deepEqual(contents[0], contents[1]);
    assert.deepEqual(contents[0].slides.filter(s => slides.includes(s.id)).map(s => s.notes).sort(), slides.map(id => `${id} 🙂 ${edits - 1}`));
    ok(`two people made ${2 * edits} changes at two copies in ${(took / 1000).toFixed(1)} s: both saw each one, in the same order, and no one was refused`);

    // Who is here, comments and settings.
    const here = { session: "session-ada", slide: "s_ada", selection: [], cursor: { x: 0.5, y: 0.5 } };
    assert.equal((await call(TWO, "POST", `/v1/decks/${deck}/presence`, null, here, a.writes)).status, 200);
    await b.stream.next("presence", d => d.session === "session-ada" && d.slide === "s_ada");
    await good(ONE, "POST", `/v1/decks/${deck}/threads`, ada, { anchor: { kind: "deck" }, body: "Good?" });
    await b.stream.next("comments");
    await good(ONE, "PATCH", `/v1/decks/${deck}`, ada, { title: "Live 2" });
    await b.stream.next("deck", d => d.title === "Live 2");
    ok("who is here, a new comment and a new title arrive at the other copy");

    // One presents at copy 1, the other follows at copy 2.
    const show = await good(ONE, "POST", `/v1/decks/${deck}/presentations`, ada, {});
    const follower = await listen(TWO, `/v1/presentations/${show.id}/live`, { authorization: `Bearer ${bob}` });
    await follower.next("state");
    await good(ONE, "PUT", `/v1/presentations/${show.id}`, ada, { slide: "s_bob", step: 0 });
    await follower.next("state", d => d.slide === "s_bob");
    await good(ONE, "DELETE", `/v1/presentations/${show.id}`, ada);
    await follower.next("ended");
    ok("someone at copy 2 follows a presentation at copy 1");

    // Whoever loses access is out at the other copy too.
    a.stream.close();
    await b.stream.next("presence_left", d => d.session === "session-ada");
    await good(ONE, "PUT", `/v1/decks/${deck}/public`, ada, { mode: "off" });
    await b.stream.next("deck", d => d.role === null);
    ok("whoever leaves disappears at the other copy, and whoever loses access is out there at once");
    b.stream.close();
    keep({ live: deck });
  },

  // 3. Timed work happens once. The timed work of the server itself: every copy looks for due emails all the time.
  async once() {
    const ada = await token("ada");
    const people = Array.from({ length: 30 }, (_, n) => `guest${n}@example.test`);
    await Promise.all(people.map((to, n) => good(n % 2 ? ONE : TWO, "POST", `/v1/decks/${state.deck}/access`, ada, { to, role: "viewer" })));
    const read = async () => (await fetch(`${STANDIN}/_emails`)).json();
    await until("every invitation is sent", async () => (await read()).length >= people.length);
    await sleep(3000);
    assert.deepEqual((await read()).sort(), people.sort());
    ok("30 invitations, two copies looking for work: each was sent exactly once");
  },

  // 4. Copy 1 gets SIGTERM in the middle of requests: none fails, and copy 2 carries on. This step plays the people and
  // the load balancer, which sends requests to copy 1 until it sees that /readyz says no.
  async traffic() {
    const ada = await token("ada");
    let ready = true, stoppedAt = 0, over = false;
    const before = { one: 0, two: 0 }, after = { one: 0, two: 0 }, failed = [];
    const balancer = (async () => {
      while (!over) {
        const fine = await fetch(`${ONE}/readyz`).then(r => r.ok, () => false);
        if (ready && !fine) { stoppedAt = Date.now(); await sleep(1000); ready = false; }
        await sleep(100);
      }
    })();
    const person = async n => {
      for (let i = 0; !over; i++) {
        const base = ready && n % 2 === 0 ? ONE : TWO;
        try {
          if (i % 10 === 0) await good(base, "POST", "/v1/decks", ada, { title: `Deck ${n}.${i}` });
          else if (i % 10 === 5) assert.equal(sha(await file(base, state.asset, ada)), state.sha256);
          else await good(base, "GET", `/v1/decks/${state.deck}/content`, ada);
          (stoppedAt ? after : before)[base === ONE ? "one" : "two"]++;
        } catch (e) { failed.push(`${base} ${e.message} ${e.cause?.code ?? ""}`); }
      }
    };
    const people = Array.from({ length: 12 }, (_, n) => person(n));
    // An event stream, as an open page has one.
    const events = await fetch(`${ONE}/v1/decks/${state.deck}/live`, { headers: { authorization: `Bearer ${ada}` } });
    assert.equal(events.status, 200);
    const ended = (async () => { for await (const _ of events.body); return Date.now(); })().catch(e => `broken off: ${e.message}`);
    await sleep(2000);
    // An upload that is still arriving long after the signal.
    const slow = stream(ONE, state.deck, ada, 24 * MB, 500);
    await sleep(1000);
    writeFileSync("/tmp/now", "");
    await until("copy 1 says it is stopping", async () => stoppedAt > 0, 20);
    const stream_end = await ended;
    assert.equal(typeof stream_end, "number", String(stream_end));
    ok(`the event stream ended properly, ${Math.max(0, stream_end - stoppedAt)} ms after /readyz changed`);
    const upload = await slow;
    assert.equal(upload.status, 201, JSON.stringify(upload.value));
    ok(`an upload that was half done at the signal finished ${((Date.now() - stoppedAt) / 1000).toFixed(1)} s after it`);
    await sleep(3000);
    over = true;
    await Promise.all([balancer, ...people]);
    assert.deepEqual(failed, []);
    assert.ok(after.one > 0 && after.two > 0, JSON.stringify(after));
    assert.equal(sha(await file(TWO, upload.value.id, ada)), upload.sha256);
    ok(`no request failed: ${before.one + before.two} before the signal, ${after.one} at the stopping copy after it, ${after.two} at the other`);
  },

  // 5. Both start again with nothing kept, and everything is still there.
  async still() {
    const ada = await token("ada");
    for (const base of [ONE, TWO]) {
      assert.equal((await good(base, "GET", `/v1/decks/${state.deck}`, ada)).title, "Two copies 🙂");
      assert.equal(sha(await file(base, state.asset, ada)), state.sha256);
      assert.equal(sha(await file(base, state.large, ada)), state.largeSha256);
    }
    const [one, two] = await Promise.all([ONE, TWO].map(base => good(base, "GET", `/v1/decks/${state.live}/content`, ada)));
    assert.deepEqual(one, two);
    assert.equal(one.slides.find(s => s.id === "s_bob").notes, "s_bob 🙂 39");
    ok("both copies are new and everything is still there");
  },

  // The old service, with its files in a folder.
  async old() {
    const ada = await token("ada");
    const { id: deck } = await good(OLD, "POST", "/v1/decks", ada, { title: "From before" });
    const files = {};
    for (const [name, size] of [["Foto 👩🏽‍💻.png", 1234], [`${"sehr langer Name ".repeat(12)}.png`, 1], ["film.mp4", 20 * MB + 7]]) {
      const bytes = randomBytes(size);
      files[(await upload(OLD, deck, ada, bytes, name)).id] = sha(bytes);
    }
    keep({ old: files });
  },
  async moved() {
    const ada = await token("ada");
    for (const [id, sha256] of Object.entries(state.old)) assert.equal(sha(await file(OLD, id, ada)), sha256);
    ok("a copy without the folder serves every file from the bucket");
  },
  async spoil() {
    const r = await fetch(`${S3}/${args[0]}/assets/${Object.keys(state.old)[0]}`, { method: "PUT", body: randomBytes(1234) });
    assert.ok(r.ok);
  },
};

try {
  await steps[step]();
} catch (e) {
  console.error(`  FAILED at "${step}": ${e.stack}`);
  process.exit(1);
}
process.exit(0);
