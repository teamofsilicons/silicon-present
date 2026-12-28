// Every call of the API over HTTP, against the two copies of the image that deploy/pods/two-copies.sh has started. Each call
// goes to the other copy than the one before it. Made-up people and data only.
//
// The list of calls comes from the router's own source (/test/src), and a route without a check fails the test. A check
// is `check("METHOD /path", {...})` and always has four parts, or it is refused:
//   without sign-in        `out`    what is expected: [status, code], or { sees } when it is allowed. Default: 401
//   somebody else          `other`  the same, as eve, who was given nothing. Default: 403 no_access
//   wrong input            `wrong`  [status, code, { what is different }], or ONLY_SIGN_IN when the call takes no input
//   the normal case        `sees`   looks at the answer; `status` is 200 unless said otherwise
// A sign-in that isn't one is tried everywhere too. The refusals come first, so the normal case shows they did no harm.
// Something wrong is noted, and the test goes on: one run shows everything.
import assert from "node:assert/strict";
import { createHash, createHmac, randomBytes } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";

const COPIES = ["http://127.0.0.1:8081", "http://127.0.0.1:8082"], STANDIN = "http://127.0.0.1:9740", S3 = "http://127.0.0.1:9090";
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const sha = bytes => createHash("sha256").update(bytes).digest("hex");
const standin = async path => (await fetch(STANDIN + path)).json();
const uuidOf = token => JSON.parse(Buffer.from(token.split(".")[1], "base64url")).sub;
const includes = (list, id) => list.some(x => x.id === id);

// ---- the routes of the backend

/** The text inside the brackets that open at `from`. */
function inside(text, from) {
  for (let i = from, depth = 0; i < text.length; i++) {
    if (text[i] === '"') { while (text[++i] !== '"') if (text[i] === "\\") i++; }
    else if (text[i] === "(") depth++;
    else if (text[i] === ")" && --depth === 0) return text.slice(from + 1, i);
  }
  throw new Error("unbalanced brackets");
}

function routesOf(folder) {
  const found = new Set();
  for (const name of readdirSync(folder, { recursive: true }).filter(name => name.endsWith(".rs"))) {
    const source = readFileSync(`${folder}/${name}`, "utf8").split("#[cfg(test)]")[0].replace(/^\s*\/\/.*$/gm, "");
    assert.ok(!/\.(nest|nest_service|route_service|fallback_service)\(/.test(source), `${name} adds routes in a way that this test can't read yet`);
    const prefixes = [...source.matchAll(/both!\(\w+, "([^"]+)"/g)].map(m => m[1]);
    for (const { index } of source.matchAll(/\.route\(/g)) {
      const text = inside(source, index + 6).trim();
      const [, shared, path] = text.match(/^(concat!\(\$prefix, )?"([^"]+)"/);
      const methods = [...text.matchAll(/(?:^|[^\w:]|axum::routing::)(get|post|put|patch|delete)\(/g)].map(m => m[1].toUpperCase());
      assert.ok(methods.length, `${name}: no method found for ${path}`);
      for (const prefix of shared ? prefixes : [""]) for (const method of methods) found.add(`${method} ${prefix}${path}`);
    }
  }
  return found;
}

const routes = routesOf(process.argv[2] ?? "/test/src");
if (process.argv[3] === "--list") { console.log([...routes].sort().join("\n")); process.exit(0); }

// ---- asking

let turn = 0, asked = 0;
const checked = new Set(), problems = [];
const ONLY_SIGN_IN = Symbol("the call takes no input");

async function ask(method, path, { who, send, file, text, headers } = {}) {
  asked++;
  const base = COPIES[turn++ % 2], stop = new AbortController();
  const r = await fetch(base + path, {
    method, signal: stop.signal, body: send !== undefined ? JSON.stringify(send) : file?.bytes ?? text,
    headers: {
      ...(who && { authorization: `Bearer ${who}` }), ...(send !== undefined && { "content-type": "application/json" }),
      ...(file && { "content-type": file.type, "x-filename": encodeURIComponent(file.name) }), ...headers,
    },
  });
  const answer = { where: `${method} ${base}${path}`, status: r.status, headers: r.headers };
  if (r.headers.get("content-type")?.startsWith("text/event-stream")) return { ...answer, events: events(r.body, () => stop.abort()) };
  answer.bytes = Buffer.from(await r.arrayBuffer());
  try { answer.value = JSON.parse(answer.bytes); } catch { answer.value = answer.bytes.toString(); }
  return answer;
}

/** The events of a stream. `next` waits for one that fits and wasn't taken yet. */
function events(body, close) {
  const seen = [];
  (async () => {
    let text = "";
    for await (const chunk of body.pipeThrough(new TextDecoderStream())) {
      const parts = (text += chunk).split("\n\n");
      text = parts.pop();
      for (const part of parts) {
        const field = name => part.split("\n").find(line => line.startsWith(`${name}:`))?.slice(name.length + 1).trim();
        if (field("event")) seen.push({ event: field("event"), data: JSON.parse(field("data") || "null") });
      }
    }
  })().catch(() => {});
  const next = async (event, fits = () => true) => (await until(`the event ${event}`, async () => {
    const at = seen.findIndex(e => e.event === event && fits(e.data));
    return at >= 0 && seen.splice(at, 1)[0];
  })).data;
  return { seen, next, close };
}

async function until(what, test, seconds = 15) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(50)) {
    const found = await test();
    if (found) return found;
  }
  throw new Error(`waited ${seconds} s in vain: ${what}`);
}

function refused(kind, answer, [status, code]) {
  answer.events?.close();
  assert.equal(answer.status, status, `${kind}: ${answer.where} answered ${answer.status} ${JSON.stringify(answer.value)}`);
  const error = answer.value.error;
  assert.equal(error?.code, code, `${kind}: ${answer.where} answered ${JSON.stringify(answer.value)}`);
  assert.ok(error.message && error.hint, `${kind}: ${answer.where} doesn't say what to do`);
}

async function accepted(kind, answer, { status = 200, sees }) {
  assert.equal(answer.status, status, `${kind}: ${answer.where} answered ${answer.status} ${JSON.stringify(answer.value)}`);
  try {
    if (answer.events) assert.ok(sees, "a stream needs `sees`");
    await sees?.(answer.events ?? answer.value, answer);
  } catch (e) {
    e.message = `${kind}: ${answer.where}: ${e.message}`;
    throw e;
  } finally {
    answer.events?.close();
  }
}

/** Notes what goes wrong in `work` and lets the test go on. */
async function noting(what, work) {
  try {
    return await work();
  } catch (e) {
    const line = (e.stack.match(new RegExp(`at (?:async )?${what.replace(/\W/g, ".")} \\(.*:(\\d+):\\d+\\)`)) ?? e.stack.match(/calls\.mjs:(\d+):/))?.[1];
    problems.push(`${what}${line ? ` (line ${line})` : ""}: ${e.message}`);
  }
}

/** A step that a check needs, or its follow-up. It must work. */
async function good(method, path, who, send, more) {
  const answer = await ask(method, path, { who, send, ...more });
  assert.ok(answer.status < 300, `${answer.where} answered ${answer.status} ${JSON.stringify(answer.value)}`);
  return answer.value;
}

async function check(route, spec) {
  assert.ok(routes.has(route), `the backend has no route ${route} any more`);
  assert.ok(spec.wrong, `the check of ${route} doesn't say what is wrong input`);
  const [method, template] = route.split(" ");
  const run = ({ at, query, as, ...rest }) => ask(rest.method ?? method,
    template.replace(/\{(\w+)\}/g, (_, name) => encodeURIComponent(at[name])) + (query ? `?${new URLSearchParams(query)}` : ""), { who: as, ...rest });
  const judge = (kind, base, expected) => noting(route, async () => {
    if (!Array.isArray(expected)) return accepted(kind, await run({ ...base, ...expected }), { status: spec.status, ...expected });
    refused(kind, await run({ ...base, ...expected[2] }), expected);
  });
  const normal = { as: cora, ...spec };
  await judge("without sign-in", { ...normal, as: null }, spec.out ?? [401, "sign_in_required"]);
  await judge("somebody else", { ...normal, as: eve }, spec.other ?? [403, "no_access"]);
  const unauthenticated = spec.out ?? [401, "sign_in_required"];
  if (Array.isArray(unauthenticated)) await judge("no real sign-in", { ...normal, as: "nonsense" }, [401, "token_invalid"]);
  else assert.notEqual(spec.wrong, ONLY_SIGN_IN);
  if (spec.wrong !== ONLY_SIGN_IN) await judge("wrong input", normal, spec.wrong);
  await judge("normal", normal, { sees: spec.sees });
  checked.add(route);
}

// ---- what a page sends

/** A Yjs update that sets the deck's size, newer than everything the state vector knows. */
function resize(stateVector, width, height) {
  const known = Buffer.from(stateVector, "base64");
  let at = 0;
  const read = () => { let n = 0, by = 1, byte; do { byte = known[at++]; n += (byte & 127) * by; by *= 128; } while (byte > 127); return n; };
  let client = 0;
  for (let left = read(); left > 0; left--) { client = Math.max(client, read()); read(); }
  const uint = n => { const out = []; for (; n > 127; n = Math.floor(n / 128)) out.push(128 | n % 128); return [...out, n]; };
  const int = n => [(n > 63 ? 128 : 0) | n % 64, ...(n > 63 ? uint(Math.floor(n / 64)) : [])];
  const string = s => [...uint(s.length), ...Buffer.from(s)];
  // One client, one item from its clock 0: a plain value (8) under a key (32) of the shared map `deck`. Nothing deleted.
  return Buffer.from([1, 1, ...uint(client + 1), 0, 8 | 32, 1, ...string("deck"), ...string("size"), 1,
    118, 2, ...string("width"), 125, ...int(width), ...string("height"), 125, ...int(height), 0]).toString("base64");
}

const webhook = (secret, body) => {
  const time = Math.floor(Date.now() / 1000);
  return { "content-type": "application/json", "x-accounts-timestamp": String(time), "x-accounts-signature": `v1=${createHmac("sha256", secret).update(`${time}.${body}`).digest("hex")}` };
};

// ---- everybody

const [cora, bob, eve, ann, ben] = await Promise.all(["cora", "bob", "eve", "acme.ann", "acme.ben"].map(async name => (await standin(`/_token?name=${name}`)).token));
const nowhere = "nowhere";
const title = "Quarter 4 🙂";
const picture = { bytes: randomBytes(70_000), type: "image/png", name: "Bild 📊.png" };

async function open() {
  const both = sees => ({ out: { sees }, other: { sees }, sees, wrong: [405, "method_not_allowed", { method: "POST" }] });
  await check("GET /healthz", both(v => assert.equal(v, "ok")));
  await check("GET /readyz", both(v => assert.equal(v.ready, true)));
  await check("GET /health", both(v => assert.deepEqual([v.ok, v.database, v.converter, v.ting], [true, "ok", true, true])));
  await check("GET /openapi.json", both(v => assert.ok(v.openapi && v.paths)));
  refused("no such call", await ask("GET", "/v1/nothing", { who: cora }), [404, "not_found"]);
}

async function accounts() {
  await check("GET /v1/me", { wrong: ONLY_SIGN_IN, sees: v => assert.equal(v.id, "c:cora"), other: { sees: v => assert.equal(v.id, "c:eve") } });
  await good("GET", "/v1/me", bob);
  const sees = v => assert.deepEqual([v.account.uuid, v.account.id], [uuidOf(bob), "c:bob"]);
  await check("GET /v1/accounts/resolve", { query: { q: "c:bob" }, sees, other: { sees }, wrong: [400, "invalid_query", { query: { q: "bob" } }] });
}

async function decks() {
  let id, folder, inner;
  const owner = name => v => assert.equal(v.owner.id, name);
  await check("POST /v1/folders", { send: { name: "Team" }, status: 201, sees: v => { owner("c:cora")(v); folder = v.id; }, other: { sees: owner("c:eve") }, wrong: [400, "title_too_long", { send: { name: "x".repeat(301) } }] });
  await check("GET /v1/folders", { query: { scope: "mine" }, sees: v => assert.ok(includes(v.folders, folder)), other: { sees: v => assert.ok(!includes(v.folders, folder)) }, wrong: [400, "invalid_scope", { query: { scope: "all" } }] });
  await check("GET /v1/folders/{id}", { at: { id: folder }, sees: v => assert.equal(v.name, "Team"), wrong: [404, "folder_not_found", { at: { id: nowhere } }] });
  inner = (await good("POST", "/v1/folders", cora, { name: "Inner", parent: folder })).id;
  await check("PATCH /v1/folders/{id}", { at: { id: inner }, send: { name: "Inner 2", parent: "root" }, sees: v => assert.deepEqual([v.name, v.parent], ["Inner 2", null]), wrong: [400, "name_empty", { send: { name: " " } }] });

  await check("POST /v1/decks", { send: { title }, status: 201, sees: v => { owner("c:cora")(v); id = v.id; }, other: { sees: owner("c:eve") }, wrong: [400, "title_too_long", { send: { title: "x".repeat(301) } }] });
  await check("GET /v1/decks", { query: { scope: "mine" }, sees: v => assert.ok(includes(v.decks, id)), other: { sees: v => assert.ok(!includes(v.decks, id)) }, wrong: [400, "invalid_scope", { query: { scope: "all" } }] });
  await check("GET /v1/decks/{id}", { at: { id }, sees: v => assert.deepEqual([v.title, v.role, v.version], [title, "owner", 1]), wrong: [404, "deck_not_found", { at: { id: nowhere } }] });
  await check("PATCH /v1/decks/{id}", { at: { id }, send: { title: `${title} plan`, folder }, sees: v => assert.deepEqual([v.title, v.folder], [`${title} plan`, folder]), wrong: [400, "title_empty", { send: { title: " " } }] });
  return { id, folder, inner };
}

async function editing({ id }) {
  const at = { id };
  const content = () => good("GET", `/v1/decks/${id}/content`, cora);
  await check("POST /v1/decks/{id}/edits", {
    at, send: { ops: [{ op: "add_slide", slide: { id: "s_two", notes: "The orange number" } }] },
    sees: v => assert.deepEqual([v.version, v.slidesAdded], [2, ["s_two"]]), wrong: [400, "no_ops", { send: { ops: [] } }],
  });
  await check("GET /v1/decks/{id}/content", { at, sees: v => assert.deepEqual([v.version, v.slides.length, v.slides[1].notes], [2, 2, "The orange number"]), wrong: [400, "invalid_format", { query: { format: "xml" } }] });
  assert.match(await good("GET", `/v1/decks/${id}/content?format=text`, cora), /The orange number/);

  let known;
  await check("GET /v1/decks/{id}/live", {
    at, query: { session: "tab-1" }, wrong: [400, "invalid_base64", { query: { sv: "!" } }],
    sees: async events => {
      const start = await events.next("sync");
      assert.equal(start.version, 2);
      await good("POST", `/v1/decks/${id}/edits`, cora, { ops: [{ op: "update_slide", slide: "s_two", set: { notes: "The orange number: 42" } }] });
      assert.equal((await events.next("update")).version, 3);
      await good("POST", `/v1/decks/${id}/presence`, cora, { session: "tab-2", slide: "s_two" });
      assert.equal((await events.next("presence", d => d.session === "tab-2")).account.id, "c:cora");
      known = start.sv;
    },
  });
  await check("POST /v1/decks/{id}/updates", { at, send: { update: resize(known, 1280, 720), session: "tab-1" }, sees: v => assert.deepEqual([v.version, v.changed], [4, true]), wrong: [400, "invalid_base64", { send: { update: "!" } }] });
  assert.deepEqual((await content()).size, { width: 1280, height: 720 });
  await check("POST /v1/decks/{id}/presence", { at, send: { session: "tab-1", slide: "s_two", selection: [], cursor: { x: 1, y: 2 } }, sees: v => assert.equal(v.ok, true), wrong: [400, "invalid_session", { send: { session: "" } }] });

  await check("POST /v1/decks/{id}/versions/{version}/name", { at: { id, version: 2 }, send: { name: "Draft" }, sees: v => assert.deepEqual(v, { version: 2, name: "Draft" }), wrong: [400, "version_not_found", { at: { id, version: 999 } }] });
  await check("GET /v1/decks/{id}/versions", { at, query: { limit: 10 }, sees: v => assert.equal(v.versions.find(x => x.version === 2)?.name, "Draft"), wrong: [400, "invalid_query", { query: { limit: "ten" } }] });
  await check("GET /v1/decks/{id}/compare", { at, query: { from: 1, to: 2 }, sees: v => assert.ok(v.authors.s_two.some(a => a.id === "c:cora")), wrong: [400, "invalid_query", { query: { to: 2 } }] });
  await check("POST /v1/decks/{id}/restore", { at, send: { version: 1 }, sees: v => assert.deepEqual([v.version, v.changed], [5, true]), wrong: [400, "version_not_found", { send: { version: 999 } }] });
  assert.equal((await content()).slides.length, 1);
  await check("POST /v1/decks/{id}/undo-account", { at, send: { account: "c:cora", since: 4 }, sees: v => assert.deepEqual([v.version, v.updatesUndone], [6, 1]), wrong: [404, "account_not_found", { send: { account: "c:nobody", since: 4 } }] });
  assert.equal((await content()).slides.length, 2);
  await check("GET /v1/decks/{id}/events", { at, sees: v => assert.ok(v.events.some(e => e.kind === "deck.renamed")), wrong: [404, "deck_not_found", { at: { id: nowhere } }] });
  await check("GET /v1/search", { query: { q: "orange number" }, sees: v => assert.deepEqual(v.results.map(r => r.deck.id), [id]), other: { sees: v => assert.deepEqual(v.results, []) }, wrong: [400, "empty_query", { query: { q: " " } }] });
}

async function sharing({ id: deck, folder, inner }) {
  for (const [kind, id, name] of [["decks", deck, "deck"], ["folders", folder, "folder"]]) {
    const at = { id }, member = uuidOf(bob), route = path => path.replace("*", `/v1/${kind}/{id}`);
    await check(route("POST */access"), { at, send: { to: "c:bob", role: "viewer" }, status: 201, sees: v => assert.deepEqual([v.member, v.role], [member, "viewer"]), wrong: [400, "invalid_role", { send: { to: "c:bob", role: "boss" } }] });
    const guests = [`calls-${kind}@example.test`, ...(name === "deck" ? ["later@example.test"] : [])];
    for (const to of guests) await good("POST", `/v1/${kind}/${id}/access`, cora, { to, role: "viewer" });
    await check(route("PATCH */access/{member}"), { at: { id, member }, send: { role: "commenter" }, sees: v => assert.equal(v.role, "commenter"), wrong: [400, "invalid_member", { at: { id, member: "nobody" } }] });
    await check(route("DELETE */access/{member}"), { at: { id, member: `email:${guests[0]}` }, status: 204, wrong: [404, "member_not_found", { at: { id, member: "email:nobody@example.test" } }] });
    await check(route("GET */access"), { at, wrong: [404, `${name}_not_found`, { at: { id: nowhere } }], sees: v => assert.deepEqual(v.members.filter(m => m.resource.id === id).map(m => m.member), [member, ...guests.slice(1).map(g => `email:${g}`)]) });
    assert.equal((await good("GET", `/v1/${kind}/${id}`, bob)).role, "commenter");

    await check(route("PUT */public"), { at, send: { mode: "view" }, sees: v => assert.equal(v.publicMode, "view"), wrong: [400, "invalid_mode", { send: { mode: "everyone" } }] });
    assert.equal((await good("GET", `/v1/${kind}/${id}`)).role, "viewer");
    refused("a visitor of a public link", await ask("PATCH", `/v1/${kind}/${id}`, { who: eve, send: name === "deck" ? { title: "Mine" } : { name: "Mine" } }), [403, "edit_not_allowed"]);
    if (name === "deck") {
      await good("PUT", `/v1/decks/${id}/public`, cora, { mode: "view", requireEmail: true });
      refused("a visitor without an email", await ask("GET", `/v1/decks/${id}/content`), [403, "email_required"]);
      await good("GET", `/v1/decks/${id}/content`, null, undefined, { headers: { "x-present-viewer-email": "reader@example.test" } });
    }
    await good("PUT", `/v1/${kind}/${id}/public`, cora, { mode: "off", ...(name === "deck" && { requireEmail: false }) });

    // One transfer is taken back, the other is accepted.
    const given = name === "deck" ? id : inner;
    let transfer;
    await check(route("POST */transfer"), { at: { id: given }, send: { to: "c:bob" }, status: 201, sees: v => { assert.equal(v.state, "pending"); transfer = v.id; }, wrong: [404, "account_not_found", { send: { to: "c:nobody" } }] });
    await check("GET /v1/transfers", { wrong: ONLY_SIGN_IN, sees: v => assert.ok(includes(v.outgoing, transfer)), other: { sees: v => assert.deepEqual(v, { incoming: [], outgoing: [] }) } });
    const [as, action, state] = name === "deck" ? [cora, "cancel", "cancelled"] : [bob, "accept", "accepted"];
    await check("POST /v1/transfers/{id}/{action}", { as, at: { id: transfer, action }, sees: v => assert.equal(v.state, state), other: [404, "transfer_not_found"], wrong: [404, "not_found", { at: { id: transfer, action: "explode" } }] });
    assert.equal((await good("GET", `/v1/${kind}/${given}`, cora)).role, name === "deck" ? "owner" : "editor");
  }
  await check("GET /v1/decks/{id}/viewers", { at: { id: deck }, sees: v => assert.deepEqual(v.viewers.map(x => [x.email, x.source]), [["reader@example.test", "entered"]]), wrong: [404, "deck_not_found", { at: { id: nowhere } }] });
  await check("POST /v1/tickets", {
    send: { method: "GET", path: `/v1/decks/${deck}/live` }, status: 201, sees: v => assert.ok(v.ticket && v.writes.ticket),
    wrong: [400, "ticket_not_offered", { send: { method: "GET", path: "/v1/decks" } }],
  });
}

async function comments({ id }) {
  const at = { id };
  let thread, comment;
  await check("POST /v1/decks/{id}/threads", { at, send: { anchor: { kind: "slide", slide: "s_two" }, body: "@c:bob is this right?" }, status: 201, sees: v => { assert.equal(v.comments[0].mentions[0].id, "c:bob"); thread = v.id; }, wrong: [400, "empty_comment", { send: { anchor: { kind: "deck" }, body: " " } }] });
  await good("POST", `/v1/decks/${id}/threads`, bob, { anchor: { kind: "deck" }, body: "Nice" });
  await check("GET /v1/decks/{id}/threads", { at, query: { state: "open" }, sees: v => assert.equal(v.threads.length, 2), wrong: [400, "invalid_state", { query: { state: "closed" } }] });
  await check("POST /v1/threads/{id}/replies", { as: bob, at: { id: thread }, send: { body: "Yes 👍" }, status: 201, sees: v => { assert.equal(v.comment.author.id, "c:bob"); comment = v.comment.id; }, wrong: [400, "empty_comment", { send: { body: " " } }] });
  await check("POST /v1/threads/{id}/resolve", { as: bob, at: { id: thread }, sees: v => assert.deepEqual([v.state, v.resolvedBy.id], ["resolved", "c:bob"]), wrong: [404, "thread_not_found", { at: { id: nowhere } }] });
  await check("POST /v1/threads/{id}/reopen", { at: { id: thread }, sees: v => assert.equal(v.state, "open"), wrong: [404, "thread_not_found", { at: { id: nowhere } }] });
  const mine = v => v.comments.find(c => c.id === comment);
  await check("PATCH /v1/comments/{id}", { as: bob, at: { id: comment }, send: { body: "Yes, 42" }, sees: v => assert.equal(mine(v).body, "Yes, 42"), wrong: [400, "empty_comment", { send: { body: " " } }] });
  refused("another reader", await ask("PATCH", `/v1/comments/${comment}`, { who: cora, send: { body: "No" } }), [403, "not_your_comment"]);
  await check("PUT /v1/comments/{id}/reactions/{emoji}", { at: { id: comment, emoji: "👍" }, sees: v => assert.deepEqual(mine(v).reactions.map(r => [r.emoji, r.count]), [["👍", 1]]), wrong: [400, "invalid_emoji", { at: { id: comment, emoji: "x".repeat(17) } }] });
  await check("DELETE /v1/comments/{id}/reactions/{emoji}", { at: { id: comment, emoji: "👍" }, sees: v => assert.deepEqual(mine(v).reactions, []), wrong: [404, "comment_not_found", { at: { id: nowhere, emoji: "👍" } }] });
  await check("DELETE /v1/comments/{id}", { as: bob, at: { id: comment }, status: 204, wrong: [404, "comment_not_found", { at: { id: nowhere } }] });
}

async function files({ id, folder }) {
  let asset;
  const same = (_, answer) => assert.equal(sha(answer.bytes), sha(picture.bytes));
  await check("POST /v1/decks/{id}/assets", { at: { id }, file: picture, status: 201, sees: v => { assert.deepEqual([v.size, v.filename], [picture.bytes.length, picture.name]); asset = v.id; }, wrong: [400, "empty_upload", { file: { ...picture, bytes: Buffer.alloc(0) } }] });
  await check("GET /v1/assets/{id}", { at: { id: asset }, sees: same, wrong: [404, "asset_not_found", { at: { id: nowhere } }] });

  // A theme keeps its own copy of a deck's font, and gives another deck one.
  const font = { bytes: randomBytes(9000), type: "font/woff2", name: "Brand.woff2" };
  const uploaded = await good("POST", `/v1/decks/${id}/assets`, cora, undefined, { file: font });
  const { theme } = await good("GET", `/v1/decks/${id}/content`, cora);
  await good("POST", `/v1/decks/${id}/edits`, cora, { ops: [{ op: "update_deck", set: { theme: { ...theme, customFonts: [{ family: "Brand Sans", src: uploaded.ref }] } } }] });
  const plain = (await good("POST", "/v1/decks", cora, { title: "Plain", folder })).id;
  let brand;
  await check("POST /v1/themes", { send: { deck: id, name: "Brand" }, status: 201, sees: v => { assert.match(v.customFonts[0].src, /^theme-font:/); brand = v.id; }, wrong: [400, "theme_source_required", { send: { name: "Brand" } }] });
  const at = { id: brand }, other = [404, "theme_not_found"], unknown = [404, "theme_not_found", { at: { id: nowhere } }];
  await check("GET /v1/themes", { wrong: ONLY_SIGN_IN, sees: v => assert.ok(includes(v.themes, brand)), other: { sees: v => assert.deepEqual(v.themes, []) } });
  await check("GET /v1/themes/{id}", { at, other, wrong: unknown, sees: v => assert.equal(v.name, "Brand") });
  await check("PATCH /v1/themes/{id}", { at, other, send: { name: "Brand 2", colors: { accent: "#123456" } }, sees: v => assert.deepEqual([v.name, v.colors.accent], ["Brand 2", "#123456"]), wrong: [400, "invalid_theme", { send: { colors: { sparkle: "#123456" } } }] });
  await check("POST /v1/themes/{id}/use", {
    at, other, send: { deck: plain }, wrong: [400, "deck_required", { send: {} }],
    sees: async v => {
      const given = await ask("GET", `/v1/assets/${v.theme.customFonts[0].src.replace("asset:", "")}`, { who: cora });
      assert.equal(sha(given.bytes), sha(font.bytes));
    },
  });
  await check("DELETE /v1/themes/{id}", { at, other, status: 204, wrong: unknown });

  // The converter. The stand-in puts the uploaded bytes into the deck as a picture, and reads pictures over the signed address.
  const slides = { bytes: randomBytes(5000), type: "application/vnd.openxmlformats-officedocument.presentationml.presentation", name: "Übersicht.pptx" };
  const empty = [400, "empty_upload", { file: { ...slides, bytes: Buffer.alloc(0) } }];
  const pictureIn = async (deck, who) => (await good("GET", `/v1/decks/${deck}/content`, who)).slides[0].elements[0].src.replace("asset:", "");
  let opened;
  await check("POST /v1/imports", { file: slides, status: 201, wrong: empty, sees: v => { assert.equal(v.title, "Opened Übersicht.pptx"); opened = v.id; }, other: { sees: v => assert.equal(v.owner.id, "c:eve") } });
  await check("POST /v1/decks/{id}/imports", { at: { id: plain }, file: slides, wrong: empty, sees: v => assert.equal(v.changed, true) });
  for (const deck of [opened, plain]) assert.equal(sha((await ask("GET", `/v1/assets/${await pictureIn(deck, cora)}`, { who: cora })).bytes), sha(slides.bytes));
  const image = await pictureIn(opened, cora);
  let signed;
  await check("GET /v1/decks/{id}/export", {
    at: { id: opened }, query: { format: "pdf" }, wrong: [400, "invalid_format", { query: { format: "doc" } }],
    sees: (v, { headers }) => {
      assert.equal(headers.get("content-type"), "application/pdf");
      assert.deepEqual([v.format, v.files], ["pdf", { [image]: sha(slides.bytes) }]);
      signed = v.assetBase;
    },
  });
  await check("GET /v1/decks/{id}/slides/{slide}/render", { at: { id: opened, slide: "s_open" }, query: { format: "jpg", width: 640 }, sees: v => assert.deepEqual([v.slide, v.format, v.width, v.files[image]], ["s_open", "jpg", 640, sha(slides.bytes)]), wrong: [404, "slide_not_found", { at: { id: opened, slide: "s_nope" } }] });
  // A signed address works for whoever has it, at every copy, and for nothing else.
  const [deck, exp, sig] = new URL(signed).pathname.split("/").slice(3);
  const sees = (_, answer) => assert.equal(sha(answer.bytes), sha(slides.bytes));
  const link = { deck, exp, sig, id: image };
  await check("GET /v1/signed/{deck}/{exp}/{sig}/assets/{id}", { at: link, sees, out: { sees }, other: { sees }, wrong: [403, "bad_signature", { at: { ...link, exp: Number(exp) + 1 } }] });
  refused("a file of another deck", await ask("GET", `/v1/signed/${deck}/${exp}/${sig}/assets/${asset}`), [404, "asset_not_found"]);

  // A copy of a deck has files of its own.
  const copy = await good("POST", "/v1/decks", cora, { from: { deck: opened } });
  const copied = await pictureIn(copy.id, cora);
  assert.notEqual(copied, image);
  assert.equal(sha((await ask("GET", `/v1/assets/${copied}`, { who: cora })).bytes), sha(slides.bytes));
  return { asset };
}

async function presenting({ id }) {
  let show;
  await check("POST /v1/decks/{id}/presentations", { at: { id }, send: { slide: "s_two" }, status: 201, sees: v => { assert.equal(v.slide, "s_two"); show = v.id; }, wrong: [404, "slide_not_found", { send: { slide: "s_nope" } }] });
  await check("GET /v1/decks/{id}/presentations", { at: { id }, sees: v => assert.ok(includes(v.presentations, show)), wrong: [404, "deck_not_found", { at: { id: nowhere } }] });
  const at = { id: show }, unknown = [404, "presentation_not_found", { at: { id: nowhere } }];
  await check("GET /v1/presentations/{id}", { at, wrong: unknown, sees: v => assert.equal(v.presenter.id, "c:cora") });
  await check("PUT /v1/presentations/{id}", { at, send: { slide: "s_two", step: 1 }, sees: v => assert.equal(v.step, 1), wrong: [404, "slide_not_found", { send: { slide: "s_nope" } }] });
  await check("GET /v1/presentations/{id}/live", {
    at, wrong: unknown,
    sees: async events => {
      await events.next("state", d => d.step === 1);
      await good("PUT", `/v1/presentations/${show}`, cora, { step: 2 });
      await events.next("state", d => d.step === 2);
    },
  });
  await check("DELETE /v1/presentations/{id}", { at, wrong: unknown, status: 204 });
  assert.ok((await good("GET", `/v1/presentations/${show}`, cora)).endedAt);
}

async function library({ id }) {
  const rename = n => good("PATCH", `/v1/decks/${id}`, cora, { title: `${title} ${n}` });
  await check("GET /v1/library/events", {
    wrong: ONLY_SIGN_IN,
    // Eve hears nothing of a deck that isn't shared with her.
    other: { sees: async events => { await events.next("ready"); await rename(1); await sleep(2000); assert.ok(!events.seen.some(e => e.event === "library")); } },
    sees: async events => { await events.next("ready"); await rename(2); await events.next("library"); },
  });
}

async function neighbours({ id }) {
  // Organizations. Ann and Ben are in the same team.
  await check("GET /v1/organizations", { as: ann, wrong: ONLY_SIGN_IN, sees: v => assert.deepEqual(v.organizations.map(o => o.id), ["acme"]), other: { sees: v => assert.deepEqual(v.organizations, []) } });
  await check("GET /v1/organizations/{org}", { as: ann, at: { org: "acme" }, sees: v => assert.equal(v.name, "Acme"), other: [403, "not_a_member"], wrong: [404, "organization_not_found", { at: { org: nowhere } }] });
  await check("POST /v1/organizations/{org}/actions", { as: ann, at: { org: "acme" }, send: { action: "rename" }, headers: { "idempotency-key": "once" }, sees: v => assert.deepEqual(v, { done: { action: "rename" }, number: 1 }), other: [403, "not_a_member"], wrong: [400, "idempotency_key_required", { headers: {} }] });
  for (const kind of ["decks", "folders"]) {
    const shared = (await good("POST", `/v1/${kind}`, ann, kind === "decks" ? { title: "Work" } : { name: "Work" })).id, at = { id: shared };
    refused("a colleague, before", await ask("GET", `/v1/${kind}/${shared}`, { who: ben }), [403, "no_access"]);
    const sees = v => assert.deepEqual(v.groups, [{ principal: "team:design", name: "Design", role: "viewer", inherited: false }]);
    await check(`PUT /v1/${kind}/{id}/groups`, { as: ann, at, send: { principal: "team:design", role: "viewer" }, sees, wrong: [400, "invalid_role", { send: { principal: "team:design", role: "boss" } }] });
    await check(`GET /v1/${kind}/{id}/groups`, { as: ann, at, sees, wrong: [404, `${kind.slice(0, -1)}_not_found`, { at: { id: nowhere } }] });
    assert.equal((await good("GET", `/v1/${kind}/${shared}`, ben)).role, "viewer");
  }
  refused("a work account without an organization", await ask("GET", "/v1/me", { who: (await standin("/_token?name=gone.zoe")).token }), [403, "organization_access_denied"]);

  // Accounts tells Present that Bob has a new name.
  await standin("/_rename?name=bob&as=Robert");
  const event = JSON.stringify({ event_id: "evt_1", type: "account.updated", occurred_at: new Date().toISOString(), app_id: "present", data: { uuid: uuidOf(bob), membership_id: `present:${uuidOf(bob)}`, changed: ["display_name"] } });
  const forged = [401, "bad_webhook_signature"];
  await check("POST /v1/accounts/webhook", { as: null, text: event, headers: webhook("whsec_test", event), sees: v => assert.equal(v.event, "evt_1"), out: [...forged, { headers: {} }], other: [...forged, { headers: webhook("whsec_other", event) }], wrong: [...forged, { text: event.replace("evt_1", "evt_2") }] });
  await until("Bob's new name", async () => (await good("GET", `/v1/decks/${id}/access`, cora)).members.some(m => m.account?.displayName === "Robert"));

  // Contacts. Nothing is read before someone connects it, and everyone has their own.
  const other = [403, "contacts_not_connected"], person = uuidOf(bob);
  await check("PUT /v1/contacts/connection", { send: { connected: true }, sees: v => assert.equal(v.connected, true), other: { send: { connected: false }, sees: v => assert.equal(v.connected, false) }, wrong: [400, "invalid_json", { send: { connected: "yes" } }] });
  await check("GET /v1/contacts/connection", { wrong: ONLY_SIGN_IN, sees: v => assert.equal(v.connected, true), other: { sees: v => assert.equal(v.connected, false) } });
  await check("POST /v1/contacts", { other, send: { id: "c:bob", name: "Bobby", trust: 3 }, sees: v => assert.deepEqual([v.displayName, v.trust], ["Bobby", 3]), wrong: [400, "invalid_contact", { send: { id: "c:bob", name: " ", trust: 3 } }] });
  let photo;
  for (const path of ["/v1/contacts", "/v1/people"]) {
    await check(`GET ${path}`, {
      query: { q: "bobby" }, wrong: [400, "invalid_query", { query: { q: "x".repeat(321) } }], other: { sees: v => assert.deepEqual([v.connected, v.items], [false, []]) },
      sees: v => { assert.deepEqual([v.connected, v.items.map(i => i.uuid)], [true, [person]]); photo = v.items[0].pfp.split("/").pop(); },
    });
  }
  await check("GET /v1/contacts/photos/{photo}", { other, at: { photo }, sees: (_, answer) => assert.equal(answer.bytes.toString("hex"), "89504e470d0a1a0a"), wrong: [404, "contact_not_found", { at: { photo: person } }] });
  await check("DELETE /v1/contacts/{id}", { other, at: { id: person }, wrong: [404, "contact_not_found", { at: { id: uuidOf(eve) } }] });
  assert.equal((await good("GET", "/v1/contacts", cora)).total, 0);

  await check("POST /v1/reports", { send: { message: "It works" }, status: 201, sees: v => assert.ok(v.id), other: { sees: v => assert.ok(v.id) }, wrong: [400, "message_required", { send: {} }] });
}

async function deleting({ id, folder }, { asset }) {
  // A file in the trash is there for its owner only, and gone for good only after its exact name was sent.
  const away = [404, "deck_in_trash"], name = (await good("GET", `/v1/decks/${id}`, cora)).title;
  const parts = { id }, really = { permanent: true, confirm: name };
  await check("DELETE /v1/decks/{id}", { at: parts, sees: v => assert.ok(v.trashedAt), wrong: [400, "invalid_query", { query: { permanent: "maybe" } }] });
  await check("POST /v1/decks/{id}/untrash", { at: parts, out: away, other: away, sees: v => assert.equal(v.trashedAt, null), wrong: [404, "deck_not_found", { at: { id: nowhere } }] });
  const kept = () => fetch(`${S3}/present-files/assets/${asset}`).then(r => r.status);
  assert.equal(await kept(), 200);
  await good("DELETE", `/v1/decks/${id}`, cora);
  await check("DELETE /v1/decks/{id}", { at: parts, query: really, status: 204, out: away, other: away, wrong: [400, "confirmation_required", { query: { ...really, confirm: "Yes" } }] });
  refused("a deleted deck", await ask("GET", `/v1/decks/${id}`, { who: cora }), [404, "deck_not_found"]);
  assert.equal(await kept(), 404);

  const at = { id: folder }, inside = (await good("GET", `/v1/decks?folder=${folder}`, cora)).decks[0].id;
  await check("DELETE /v1/folders/{id}", { at, sees: v => assert.ok(v.trashedAt), wrong: [400, "invalid_query", { query: { permanent: "maybe" } }] });
  refused("a deck in a folder in the trash", await ask("GET", `/v1/decks/${inside}`, { who: bob }), [404, "deck_in_trash"]);
  await check("POST /v1/folders/{id}/untrash", { at, other: [403, "owner_only"], sees: v => assert.equal(v.trashedAt, null), wrong: [404, "folder_not_found", { at: { id: nowhere } }] });
  await good("DELETE", `/v1/folders/${folder}`, cora);
  await check("DELETE /v1/folders/{id}", { at, query: { permanent: true, confirm: "Team" }, status: 204, wrong: [400, "confirmation_required", { query: { permanent: true } }] });
  refused("a deck of a deleted folder", await ask("GET", `/v1/decks/${inside}`, { who: cora }), [404, "deck_not_found"]);
}

/** What the workers of both copies did meanwhile: every message once, also those whose first try failed. */
async function workers(before) {
  const since = async () => (await standin("/_tings")).tings.slice(before.tings.length);
  const mine = email => /^(calls-|later@)/.test(email.To) || email.Subject.startsWith("Silicon Present report from c:cora:");
  const emails = async () => (await standin("/_sent")).filter(mine);
  await until("all emails", async () => (await emails()).length >= 6, 40);
  const { types } = await standin("/_tings");
  assert.ok(types.length >= 7, String(types));
  await until("a ting of every type", async () => {
    const seen = new Set((await since()).map(t => t.type));
    return types.every(type => seen.has(type));
  }, 40);
  await sleep(3000);
  const sent = (await emails()).map(e => e.To);
  assert.deepEqual([sent.length, sent.filter(to => to.endsWith("@example.test")).sort()], [6, ["calls-decks@example.test", "calls-folders@example.test", "later@example.test"]]);
  assert.deepEqual(await standin("/_fail"), [], "a first try was meant to fail and never came");
  const tings = await since();
  assert.equal((await standin("/_tings")).repeated, before.repeated);
  for (const to of [cora, bob]) assert.ok(tings.some(t => t.for === uuidOf(to)));
  assert.ok(!tings.some(t => t.for === uuidOf(eve)), "eve was told something");
  console.log(`  ok: ${sent.length} emails and ${tings.length} notifications of all ${types.length} types, each sent once, also after a first try that failed`);
}

const before = await standin("/_tings");
for (const next of ["later@example.test", "present.mentionReceived"]) await standin(`/_fail?next=${next}`);
const part = (work, ...given) => noting(work.name, () => work(...given));
await part(open);
await part(accounts);
const deck = await part(decks) ?? {};
await part(editing, deck);
await part(sharing, deck);
await part(comments, deck);
const kept = await part(files, deck) ?? {};
await part(presenting, deck);
await part(library, deck);
await part(neighbours, deck);
await part(deleting, deck, kept);
await part(workers, before);
const missing = [...routes].filter(route => !checked.has(route));
if (missing.length) problems.push(`${problems.length ? "not reached, or" : "routes"} without a check here: ${missing.join(", ")}`);
if (problems.length) {
  console.error(`  FAILED: ${problems.length} problems, ${checked.size} of ${routes.size} calls checked\n${problems.map(p => `  - ${p}`).join("\n")}`);
  process.exit(1);
}
console.log(`  ok: all ${routes.size} calls of the API, each without sign-in, as somebody else, with wrong input and the normal way (${asked} requests)`);
process.exit(0);
