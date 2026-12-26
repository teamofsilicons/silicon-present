/**
 * Staying signed in across a server restart. Silicon Accounts rotates the refresh token on every use and ends the whole
 * sign-in when a used one comes back, so a new server process must know what an earlier one already refreshed.
 *
 * Every "server" here is a separate Node process that only shares the state file, and the browser keeps sending its
 * first cookie, as it does when a restart cuts off the response that carried the new one. This uses only what
 * lib/server/tokens.ts has always exported, so it fails on behaviour, not on a missing module, when the durable store is
 * lost again (the 10 November 2026 release was built without it).
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import type { StoredSession } from "../lib/server/session";
import { TEST_ENV, tokenBody } from "./env";

/** Accounts' rules for a refresh token: one use, a retry with the same Idempotency-Key repeats the answer, reuse ends it. */
function accounts() {
  const answers = new Map<string, { key: string | undefined; body: unknown }>();
  let generation = 0;
  let ended = false;
  const server = createServer(async (req, res) => {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    const token = new URLSearchParams(raw).get("refresh_token") ?? "";
    const key = req.headers["idempotency-key"] as string | undefined;
    const used = answers.get(createHash("sha256").update(token).digest("hex"));
    res.setHeader("Content-Type", "application/json");
    if (used && !(key && used.key === key)) ended = true;
    if (ended) {
      res.statusCode = 400;
      res.end(JSON.stringify({ error: "invalid_grant", error_description: "This refresh token was already used." }));
      return;
    }
    const body = used?.body ?? tokenBody(++generation);
    answers.set(createHash("sha256").update(token).digest("hex"), { key, body });
    res.end(JSON.stringify(body));
  });
  return { server, ended: () => ended, generations: () => generation };
}

test("a restarted server keeps the browser signed in when it still sends the cookie from before the restart", async () => {
  const dir = await mkdtemp(join(tmpdir(), "restart-session-"));
  const mock = accounts();
  await new Promise<void>(resolve => mock.server.listen(0, "127.0.0.1", resolve));
  const address = mock.server.address();
  assert.ok(address && typeof address !== "string");
  const cookie: StoredSession = {
    v: 1, at: "old", rt: "sar_before_restart", ae: Date.now() - 1, re: Date.now() + 86_400_000, scope: "profile",
    ab: `http://127.0.0.1:${address.port}`,
    acct: { uuid: "nln", kind: "carbon", id: "c:ada", display_name: "Ada", pfp_url: null, custodian: null },
  };
  const serverProcess = () => new Promise<{ ok: boolean; error?: string; session?: StoredSession }>((resolve, reject) => {
    const script = `import { refreshSession } from './lib/server/tokens.ts'; console.log(JSON.stringify(await refreshSession(${JSON.stringify(cookie)}, {})));`;
    const child = spawn(process.execPath, ["--import", "tsx", "--input-type=module", "-e", script], {
      cwd: process.cwd(),
      env: { ...process.env, ...TEST_ENV, SILICON_ACCOUNTS_BACKEND_URL: `http://127.0.0.1:${address.port}`, REFRESH_STATE_TABLE: "", REFRESH_STATE_PATH: join(dir, "state.sqlite") },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    let errors = "";
    child.stdout.on("data", chunk => { output += chunk; });
    child.stderr.on("data", chunk => { errors += chunk; });
    child.on("error", reject);
    child.on("close", code => {
      if (code) return reject(new Error(errors));
      try { resolve(JSON.parse(output)); } catch (error) { reject(error); }
    });
  });
  try {
    const before = await serverProcess();
    assert.equal(before.session?.rt, "sar_refresh_1");
    const after = await serverProcess();
    assert.equal(mock.ended(), false, "the restarted server sent a used refresh token, which ends the sign-in");
    assert.equal(after.ok, true);
    assert.equal(after.session?.rt, "sar_refresh_1", "the restarted server knows the current session");
    assert.equal(mock.generations(), 1);
  } finally {
    await new Promise<void>(resolve => mock.server.close(() => resolve()));
    await rm(dir, { recursive: true, force: true });
  }
});
