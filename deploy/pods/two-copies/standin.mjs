// Only for deploy/pods/two-copies.sh. Plays the two neighbours the test needs, on 127.0.0.1:9740:
//   Accounts: signs people in for the test (`/_token?name=ada`), publishes its keys and says whether a token is good.
//   Postmark: records every email it is given (`/_emails`).
// The backend itself has no way around sign-in: it checks these tokens exactly as it checks real ones.
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { createServer } from "node:http";

const at = "http://127.0.0.1:9740";
const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const key = { ...publicKey.export({ format: "jwk" }), kid: "test", alg: "EdDSA", use: "sig" };
const b64 = value => Buffer.from(JSON.stringify(value)).toString("base64url");
const uuid = name => createHash("sha256").update(name).digest("hex").replace(/^(.{8})(.{4}).(.{3}).(.{3})(.{12}).*$/, "$1-$2-4$3-8$4-$5");
const emails = [];

function token(name) {
  const now = Math.floor(Date.now() / 1000);
  const claims = { iss: at, sub: uuid(name), aud: "present", iat: now, exp: now + 3600, kind: "carbon", id: `c:${name}`, mid: `present:${uuid(name)}`, fid: uuid(`sign-in of ${name}`) };
  const text = `${b64({ alg: "EdDSA", typ: "JWT", kid: key.kid })}.${b64(claims)}`;
  return `${text}.${sign(null, Buffer.from(text), privateKey).toString("base64url")}`;
}

createServer(async (req, res) => {
  const url = new URL(req.url, at);
  let body = "";
  for await (const chunk of req) body += chunk;
  const say = (status, value) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(value));
  switch (url.pathname) {
    case "/_token": return say(200, { token: token(url.searchParams.get("name")) });
    case "/_emails": return say(200, emails);
    case "/email":
      emails.push(JSON.parse(body).To);
      return setTimeout(() => say(200, { ErrorCode: 0 }), 50);
    case "/.well-known/jwks.json": return say(200, { keys: [key] });
    case "/.well-known/openid-configuration":
      return say(200, { issuer: at, authorization_endpoint: `${at}/authorize`, token_endpoint: `${at}/v1/oauth/token`, jwks_uri: `${at}/.well-known/jwks.json` });
    case "/v1/oauth/introspect": {
      const claims = JSON.parse(Buffer.from(new URLSearchParams(body).get("token").split(".")[1], "base64url"));
      return say(200, { active: true, token_type: "access_token", sub: claims.sub, client_id: claims.aud });
    }
    default: return say(404, { error: { code: "not_found", message: "The stand-in doesn't know this." } });
  }
}).listen(9740, "127.0.0.1", () => console.log("ready"));
