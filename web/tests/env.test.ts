/** The boot check: every setting read at once, one exact sentence per problem, never a secret's value. */
import assert from "node:assert/strict";
import { test } from "node:test";
import { storageProblems } from "../lib/server/boot";
import { allowedOrigins, callbackUrl, EnvError, readEnv, secureCookies } from "../lib/server/env";
import { TEST_ENV } from "./env";

const read = (overrides: Record<string, string | undefined>) => {
  const source: Record<string, string | undefined> = { ...TEST_ENV, ...overrides };
  for (const [key, value] of Object.entries(overrides)) if (value === undefined) delete source[key];
  return readEnv(source);
};

const problemsOf = (overrides: Record<string, string | undefined>): string[] => {
  try {
    read(overrides);
  } catch (error) {
    assert.ok(error instanceof EnvError, `expected an EnvError, got ${error}`);
    return error.problems;
  }
  assert.fail("expected the environment to be refused");
};

test("a complete environment is read and normalised", () => {
  const env = read({ SILICON_ACCOUNTS_URL: "http://localhost:9590/", SILICON_PRESENT_BACKEND_URL: "http://127.0.0.1:4261/base/" });
  assert.equal(env.appId, "present");
  assert.equal(env.accountsUrl, "http://localhost:9590");
  assert.equal(env.accountsBackendUrl, "http://127.0.0.1:9589");
  assert.equal(env.backendUrl, "http://127.0.0.1:4261/base");
  assert.equal(env.publicUrl, "http://127.0.0.1:4260");
  assert.equal(callbackUrl(env), "http://127.0.0.1:4260/auth/callback");
  assert.equal(secureCookies(env), false);
});

test("APP_ID defaults to lib/app.config.ts", () => {
  assert.equal(read({ APP_ID: undefined }).appId, "present");
});

test("every address defaults to Team of Silicons, with a backend of its own", () => {
  const env = read({ SILICON_ACCOUNTS_URL: undefined, SILICON_ACCOUNTS_BACKEND_URL: undefined, SILICON_PRESENT_BACKEND_URL: undefined, SILICON_PRESENT_URL: undefined });
  assert.equal(env.publicUrl, "https://present.teamofsilicons.com");
  assert.equal(env.backendUrl, "https://backend.present.teamofsilicons.com");
  assert.equal(env.accountsUrl, "https://accounts.teamofsilicons.com");
  assert.equal(env.accountsBackendUrl, "https://backend.accounts.teamofsilicons.com");
  assert.equal(env.tingUrl, "https://ting.teamofsilicons.com");
});

test("every address can be changed, and your own Accounts needs only its backend", () => {
  const env = read({ SILICON_PRESENT_URL: "https://slides.example.com", SILICON_PRESENT_BACKEND_URL: "https://backend.slides.example.com", SILICON_TING_URL: "https://ting.example.com" });
  assert.equal(env.publicUrl, "https://slides.example.com");
  assert.equal(env.backendUrl, "https://backend.slides.example.com");
  assert.equal(env.tingUrl, "https://ting.example.com");
  const own = read({ SILICON_ACCOUNTS_URL: undefined, SILICON_ACCOUNTS_BACKEND_URL: "https://backend.accounts.example.com" });
  assert.equal(own.accountsBackendUrl, "https://backend.accounts.example.com");
  assert.equal(own.accountsUrl, null, "its sign-in page is read from it");
});

test("backends are https, except on this machine, and a page on https needs one", () => {
  assert.deepEqual(problemsOf({ SILICON_ACCOUNTS_BACKEND_URL: "http://accounts.example.com" }), ['SILICON_ACCOUNTS_BACKEND_URL is "http://accounts.example.com"; it must use https:// (plain http is only for localhost and 127.0.0.1).']);
  assert.deepEqual(problemsOf({ SILICON_PRESENT_BACKEND_URL: "http://10.0.0.4:4261" }), ['SILICON_PRESENT_BACKEND_URL is "http://10.0.0.4:4261"; it must use https:// (plain http is only for localhost and 127.0.0.1).']);
  assert.deepEqual(problemsOf({ SILICON_PRESENT_URL: "https://present.example" }), ['SILICON_PRESENT_BACKEND_URL is "http://127.0.0.1:4261"; pages on https://present.example open live connections to it, so it must use https:// too.']);
});

test("on Vercel, the table that keeps sign-ins must be set", () => {
  assert.deepEqual(storageProblems({}), []);
  assert.deepEqual(storageProblems({ VERCEL: "1", REFRESH_STATE_TABLE: "t", REFRESH_STATE_REGION: "us-east-1" }), []);
  assert.match(storageProblems({ VERCEL: "1", REFRESH_STATE_PATH: "/tmp/x" }).join(" "), /^REFRESH_STATE_TABLE is not set\..*REFRESH_STATE_REGION is not set\./);
});

test("every missing setting is named at once, with what to set", () => {
  const problems = problemsOf({ APP_SECRET: undefined, SESSION_SECRET: undefined });
  assert.equal(problems.length, 2);
  assert.match(problems[0]!, /^APP_SECRET is not set\. It is the app secret of "present" \(sa_app_…\)/);
  assert.match(problems[1]!, /^SESSION_SECRET is not set\. .*openssl rand -base64 48$/);
  const error = (() => { try { read({ APP_SECRET: undefined }); } catch (failure) { return failure as EnvError; } })()!;
  assert.match(error.message, /^Present cannot start: one setting is missing or wrong\.\n {2}- APP_SECRET is not set\./);
});

test("malformed values are refused with the reason, and secrets are never echoed", () => {
  const secret = "not-a-secret-value-123";
  const problems = problemsOf({ APP_SECRET: secret, SESSION_SECRET: "too short", APP_ID: "Present Kit!" });
  assert.ok(problems.some(problem => problem.startsWith('APP_ID is "Present Kit!"; an app_id is 2 to 40 characters')));
  assert.ok(problems.includes('APP_SECRET does not look like a Silicon Accounts app secret: those start with "sa_app_". Copy the secret of "Present Kit!" exactly.'));
  assert.ok(problems.includes("SESSION_SECRET is 9 bytes; it must be at least 32. Generate one with: openssl rand -base64 48"));
  assert.ok(!problems.join(" ").includes(secret), "the secret's value never appears");
  assert.ok(!problems.join(" ").includes("too short"), "the session secret's value never appears");
});

test("URLs must be http(s) origins where an origin is meant", () => {
  assert.deepEqual(problemsOf({ SILICON_ACCOUNTS_URL: "accounts.teamofsilicons.com" }), ['SILICON_ACCOUNTS_URL is "accounts.teamofsilicons.com", which is not a URL. Set it to something like https://accounts.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ SILICON_PRESENT_URL: "https://example.test/app" }), ['SILICON_PRESENT_URL is "https://example.test/app"; it must be an origin alone (scheme://host[:port]) without the path "/app", like https://present.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ SILICON_ACCOUNTS_URL: "ftp://accounts.example" }), ['SILICON_ACCOUNTS_URL is "ftp://accounts.example"; it must start with https:// (or http:// for a local stack), like https://accounts.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ SILICON_PRESENT_BACKEND_URL: "https://user:pw@api.example" }), ['SILICON_PRESENT_BACKEND_URL is "https://user:pw@api.example"; it must not carry credentials, a query or a #fragment. Set it to something like https://backend.present.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ EXTRA_IMG_ORIGINS: "http://127.0.0.1:9594, nope" }), ['EXTRA_IMG_ORIGINS has "nope", which is not an origin; each entry must look like https://example.com.']);
});

test("production needs https outside loopback", () => {
  assert.deepEqual(problemsOf({ NODE_ENV: "production", SILICON_PRESENT_URL: "http://remind.example" }), ['SILICON_PRESENT_URL is "http://remind.example"; it must use https:// (plain http is only for localhost and 127.0.0.1).']);
  const env = read({ NODE_ENV: "production", SILICON_PRESENT_URL: "https://remind.teamofsilicons.com", SILICON_PRESENT_BACKEND_URL: "https://backend.remind.teamofsilicons.com", SILICON_ACCOUNTS_URL: "https://accounts.teamofsilicons.com", SILICON_ACCOUNTS_BACKEND_URL: undefined });
  assert.equal(secureCookies(env), true);
  assert.equal(env.production, true);
  // A local production run (next start on a loopback address) is fine.
  assert.equal(read({ NODE_ENV: "production" }).publicUrl, "http://127.0.0.1:4260");
});

test("the same-origin guard accepts this site, EXTRA_ORIGINS and, in development, its loopback twin", () => {
  const dev = allowedOrigins(read({ EXTRA_ORIGINS: "https://present.example" }));
  assert.ok(dev.has("http://127.0.0.1:4260"));
  assert.ok(dev.has("http://localhost:4260"));
  assert.ok(dev.has("https://present.example"));
  assert.ok(!dev.has("http://localhost:4261"));
  const production = allowedOrigins(read({ NODE_ENV: "production", SILICON_PRESENT_URL: "https://present.example", SILICON_PRESENT_BACKEND_URL: "https://backend.present.example" }));
  assert.deepEqual([...production], ["https://present.example"]);
});
