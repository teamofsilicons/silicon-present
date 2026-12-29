// Only for deploy/pods/two-copies.sh. Plays every neighbour of the backend, on 127.0.0.1:9740:
//   Accounts: signs people in for the test (`/_token?name=ada`), publishes its keys, says whether a token is good, knows
//     names and emails, and issues proofs. Someone's email is <name>@example.test. `/_rename` changes a name.
//   Postmark: records every email (`/_emails`, `/_sent`).
//   Ting: takes types, subscriptions and tings (`/_tings`), and hands hints to receivers on a WebSocket.
//   Contacts and Organizations: an address book per account; one organization, `acme`, whose people are called acme.<name>.
//   The converter: answers with what it was given, and reads files over the signed address like the real one.
// `/_fail?next=` makes the next email to an address, or the next ting of a type, fail once.
// The backend itself has no way around sign-in: it checks these tokens exactly as it checks real ones.
import { createHash, generateKeyPairSync, randomUUID, sign } from "node:crypto";
import { createServer } from "node:http";

const at = "http://127.0.0.1:9740";
const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const key = { ...publicKey.export({ format: "jwk" }), kid: "test", alg: "EdDSA", use: "sig" };
const b64 = value => Buffer.from(JSON.stringify(value)).toString("base64url");
const uuid = name => createHash("sha256").update(name).digest("hex").replace(/^(.{8})(.{4}).(.{3}).(.{3})(.{12}).*$/, "$1-$2-4$3-8$4-$5");
const app = `Basic ${Buffer.from("present:sa_app_test").toString("base64")}`;

const people = new Map(); // uuid → { name, shown, signedIn }
const person = name => {
  if (!people.has(uuid(name))) people.set(uuid(name), { name, shown: "", signedIn: false });
  return people.get(uuid(name));
};
["ada", "bob", "cora", "eve"].forEach(person);
const account = (id, p = people.get(id)) => p && { uuid: id, kind: "carbon", id: `c:${p.name}`, display_name: p.shown, pfp_url: "", status: "active" };

function token(name) {
  person(name).signedIn = true;
  const now = Math.floor(Date.now() / 1000);
  const claims = { iss: at, sub: uuid(name), aud: "present", iat: now, exp: now + 3600, kind: "carbon", id: `c:${name}`, mid: `present:${uuid(name)}`, fid: uuid(`sign-in of ${name}`) };
  const text = `${b64({ alg: "EdDSA", typ: "JWT", kid: key.kid })}.${b64(claims)}`;
  return `${text}.${sign(null, Buffer.from(text), privateKey).toString("base64url")}`;
}
const claimsOf = token => JSON.parse(Buffer.from(token.split(".")[1], "base64url"));

const sent = [];
const failing = new Set(); // an address or a type of ting whose next try fails

const proofs = new Map(); // token → { app, scopes, uuid }
const issue = (receiver, scopes, who) => {
  const proof = `sap_${randomUUID()}`;
  proofs.set(proof, { app: receiver, scopes, uuid: who });
  return { proof_token: proof, expires_at: new Date(Date.now() + 300_000).toISOString() };
};
/** The proof in the Authorization header, if it is for this app and scope. */
const proven = (req, scheme, receiver, scope) => {
  const [given, proof] = (req.headers.authorization ?? "").split(" ");
  const found = proofs.get(proof);
  return given === scheme && found?.app === receiver && found.scopes.includes(scope) ? found : null;
};

const ting = { types: [], tings: [], repeated: 0, subscribed: new Set(), receivers: new Map() };
const books = new Map(); // account → Map(contact → what is saved)
const png = Buffer.from("89504e470d0a1a0a", "hex");
const acted = new Map(); // Idempotency-Key → answer of Organizations

// All containers share this one's network, so a surprise is shown and doesn't end it.
process.on("uncaughtException", e => console.error(e));

/** Ting's WebSocket, as much of it as the backend uses: one small text message per frame, and pings. */
function receive(req, socket) {
  const id = randomUUID();
  const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  const frame = (kind, data) => socket.write(Buffer.concat([Buffer.from(data.length < 126 ? [128 | kind, data.length] : [128 | kind, 126, data.length >> 8, data.length & 255]), data]));
  const tell = value => frame(1, Buffer.from(JSON.stringify(value)));
  let bytes = Buffer.alloc(0);
  socket.on("data", chunk => {
    bytes = Buffer.concat([bytes, chunk]);
    for (;;) {
      const long = (bytes[1] & 127) === 126, start = long ? 8 : 6;
      if (bytes.length < start) return;
      const size = long ? bytes.readUInt16BE(2) : bytes[1] & 127;
      if (bytes.length < start + size) return;
      const kind = bytes[0] & 15, mask = bytes.subarray(start - 4, start);
      const data = Buffer.from(bytes.subarray(start, start + size).map((b, i) => b ^ mask[i % 4]));
      bytes = bytes.subarray(start + size);
      if (kind === 9) frame(10, data);
      if (kind === 8) socket.end();
      if (kind === 1) {
        const { app_ids, request_id } = JSON.parse(data);
        ting.receivers.set(id, tell);
        tell({ op: "registered", request_id, session_id: id, for: null, app_ids });
      }
    }
  });
  socket.on("close", () => ting.receivers.delete(id)).on("error", () => socket.destroy());
  tell({ op: "ready", protocol: "v1", session_id: id, receiver_id: id });
}

createServer(async (req, res) => {
  const url = new URL(req.url, at), path = url.pathname;
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  const text = Buffer.concat(chunks).toString();
  const body = req.headers["content-type"]?.startsWith("application/json") && text ? JSON.parse(text) : {};
  const say = (status, value) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(value));
  const no = (status, code) => say(status, { error: { code, message: `The stand-in says ${code}.` } });
  const part = (start, method = "GET") => req.method === method && path.startsWith(start) && decodeURIComponent(path.slice(start.length));
  let found;

  // For the test itself.
  if (path === "/_token") return say(200, { token: token(url.searchParams.get("name")) });
  if (path === "/_rename") return say(200, person(url.searchParams.get("name")).shown = url.searchParams.get("as"));
  if (path === "/_fail") return say(200, [...(url.searchParams.has("next") ? failing.add(url.searchParams.get("next")) : failing)]);
  if (path === "/_emails") return say(200, sent.map(email => email.To));
  if (path === "/_sent") return say(200, sent);
  if (path === "/_tings") return say(200, { types: ting.types, tings: ting.tings, repeated: ting.repeated });

  // Postmark.
  if (path === "/email") {
    if (failing.delete(body.To)) return no(500, "try_again");
    sent.push({ To: body.To, Subject: body.Subject });
    return setTimeout(() => say(200, { ErrorCode: 0 }), 50);
  }

  // Accounts. What only the app may ask needs the app's secret.
  if (path === "/.well-known/jwks.json") return say(200, { keys: [key] });
  if (path === "/.well-known/openid-configuration")
    return say(200, { issuer: at, authorization_endpoint: `${at}/authorize`, token_endpoint: `${at}/v1/oauth/token`, jwks_uri: `${at}/.well-known/jwks.json` });
  if (/^\/v1\/(oauth|proofs|accounts|apps\/present\/users)\//.test(path)) {
    if (req.headers.authorization !== app) return no(401, "invalid_app_credentials");
    if (path === "/v1/oauth/introspect") {
      const claims = claimsOf(new URLSearchParams(text).get("token"));
      return say(200, { active: true, token_type: "access_token", sub: claims.sub, client_id: claims.aud });
    }
    if (path === "/v1/proofs/user-verification") return say(201, issue(body.receiving_app, body.scopes, claimsOf(body.subject_token).sub));
    if (path === "/v1/proofs/app-verification") return say(201, issue(body.receiving_app, body.scopes));
    if ((found = part("/v1/accounts/by-id/c:") || part("/v1/accounts/by-id/c%3A"))) found = uuid(found);
    else if ((found = part("/v1/apps/present/users/"))) {
      const p = people.get(found);
      return p?.signedIn ? say(200, { user: { ...account(found), email: `${p.name}@example.test` } }) : no(404, "user_not_found");
    } else found = part("/v1/accounts/");
    return people.has(found) ? say(200, account(found)) : no(404, "account_not_found");
  }

  // Ting.
  if (path === "/v1/apps/present/types") {
    if (!proven(req, "Bearer", "ting", "types.manage")) return no(401, "invalid_proof");
    if (ting.types.includes(body.type)) return no(409, "type_exists");
    ting.types.push(body.type);
    return say(201, {});
  }
  if (path === "/v1/subscriptions") {
    if (proven(req, "Bearer", "ting", "subscriptions.register")?.uuid !== body.for) return no(401, "invalid_proof");
    ting.subscribed.add(body.for);
    return say(201, {});
  }
  if (path === "/v1/tings") {
    if (!proven(req, "Bearer", "ting", "tings.send")) return no(401, "invalid_proof");
    if (!ting.types.includes(body.type)) return no(404, "type_not_found");
    if (body.session_id ? !ting.receivers.has(body.session_id) : !ting.subscribed.has(body.for)) return no(403, body.session_id ? "session_gone" : "subscription_required");
    if (failing.delete(body.type)) return no(503, "try_again");
    if (ting.tings.some(t => t.key === body.key)) ting.repeated++;
    else {
      ting.tings.push(body);
      ting.receivers.get(body.session_id)?.({ op: "tings", session_id: body.session_id, tings: [body] });
    }
    return say(201, { id: body.key, status: "accepted" });
  }

  // Organizations: asked with the person's own sign-in.
  if (path.startsWith("/v1/integrations/present/")) {
    const id = claimsOf(req.headers.authorization.split(" ")[1]).sub;
    const member = people.get(id)?.name.startsWith("acme.");
    if (path.endsWith("/present/me"))
      return say(200, {
        account_uuid: id, organizations: member ? [{ id: "acme", name: "Acme" }] : [], groups: member ? ["organization:acme", "team:design"] : [],
        share_targets: member ? [{ type: "team", id: "design", name: "Design", org_id: "acme" }] : [],
      });
    const [org, action] = part("/v1/integrations/present/orgs/", req.method).split("/");
    if (org !== "acme") return no(404, "organization_not_found");
    if (!member) return no(403, "not_a_member");
    if (!action) return say(200, { id: "acme", name: "Acme" });
    const once = req.headers["idempotency-key"];
    if (!acted.has(once)) acted.set(once, { done: body, number: acted.size + 1 });
    return say(200, acted.get(once));
  }

  // Contacts: asked with a proof of who the person is.
  if (/^\/v1\/(me|lookup|relationships|contacts|photos)(\/|$)/.test(path)) {
    const who = proven(req, "Proof", "silicon-contacts", req.method === "GET" ? "contacts.read" : "contacts.write")?.uuid;
    if (!who) return no(403, "invalid_proof");
    if (!books.has(who)) books.set(who, new Map());
    const book = books.get(who);
    if (path === "/v1/me") return say(200, account(who));
    if (path === "/v1/relationships") return say(200, { items: [] });
    if (path === "/v1/lookup") {
      const id = url.searchParams.get("q").replace(/^c:(.*)$/, (_, name) => uuid(name));
      return people.has(id) ? say(200, account(id)) : no(404, "account_not_found");
    }
    if (path === "/v1/contacts" && req.method === "GET") return say(200, { items: [...book.values()], total: book.size });
    if (path === "/v1/contacts") {
      const { id, name, trust } = body;
      book.set(id, { uuid: id, name, trust, blocked: false, photo_id: uuid("photo"), account: account(id) });
      return say(200, book.get(id));
    }
    if (path === `/v1/photos/${uuid("photo")}`) return res.writeHead(200, { "content-type": "image/png" }).end(png);
    found = part("/v1/contacts/", req.method);
    if (!book.has(found)) return no(404, "contact_not_found");
    found = book.get(found);
    if (req.method === "DELETE") book.delete(found.uuid);
    return say(200, found);
  }

  // The converter.
  if (["/render", "/export", "/import"].includes(path)) {
    if (req.headers["x-converter-secret"] !== "converter-test") return no(401, "wrong_secret");
    if (path === "/import")
      return say(200, {
        deck: { title: `Opened ${body.filename}`, slides: [{ id: "s_open", elements: [{ id: "e_open", kind: "image", x: 0, y: 0, w: 100, h: 100, src: "asset:picture" }] }] },
        assets: [{ key: "picture", filename: "picture.png", contentType: "image/png", data: body.data }],
      });
    const files = {};
    for (const [, id] of JSON.stringify(body.deck).matchAll(/asset:(\w+)/g)) {
      const file = await fetch(body.assetBase + id);
      files[id] = file.ok ? createHash("sha256").update(Buffer.from(await file.arrayBuffer())).digest("hex") : file.status;
    }
    const { deck, ...asked } = body;
    return res.writeHead(200, { "content-type": path === "/export" ? "application/pdf" : `image/${body.format}` }).end(JSON.stringify({ ...asked, title: deck.title, files }));
  }
  no(404, "not_found");
})
  .on("upgrade", receive)
  .listen(9740, "127.0.0.1", () => console.log("ready"));
