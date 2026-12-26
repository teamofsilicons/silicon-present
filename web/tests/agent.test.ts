import { readFileSync } from "node:fs";
/** The public files built from lib/app.config.ts: robots.txt, the sitemap and the llms.txt stub. */
import assert from "node:assert/strict";
import { test } from "node:test";
import { llmsTxt, robotsTxt, sitemapXml } from "../lib/agent/files";
import { markSvg } from "../lib/brand-svg";
import { chapter, guide, openapi } from "../lib/server/docs";
import { applyTestEnv } from "./env";

const ORIGIN = "https://present.example";
applyTestEnv({ SILICON_PRESENT_URL: ORIGIN, SILICON_PRESENT_BACKEND_URL: "https://backend.present.example" });

test("robots.txt opens the public pages and keeps the workspace, sign-in and the proxy out", () => {
  const text = robotsTxt(ORIGIN);
  assert.match(text, /^# https:\/\/present\.example: Present\./);
  for (const line of ["User-agent: ClaudeBot", "User-agent: *", "Allow: /", "Allow: /llms.txt", "Disallow: /api/", "Disallow: /auth/", "Disallow: /sign-in", "Disallow: /decks", "Disallow: /transfers", "Disallow: /trash", "Disallow: /p/", "Disallow: /sandbox/", `Sitemap: ${ORIGIN}/sitemap.xml`]) {
    assert.ok(text.split("\n").includes(line), line);
  }
});

test("the sitemap lists the public pages with their date", () => {
  const xml = sitemapXml(ORIGIN, "2026-10-10");
  assert.match(xml, /^<\?xml version="1\.0" encoding="UTF-8"\?>/);
  assert.ok(xml.includes(`<url><loc>${ORIGIN}/</loc><lastmod>2026-10-10</lastmod></url>`));
  assert.ok(xml.includes(`<loc>${ORIGIN}/llms.txt</loc>`));
});

test("llms.txt says what the app is, how a Silicon installs it and signs in, and where the docs are", () => {
  const text = llmsTxt(ORIGIN);
  assert.match(text, /^# Present\n\n> Slides that Carbons and Silicons make, present and comment on together\.\n/);
  assert.ok(text.includes("`silicon-apps install present`"));
  assert.ok(text.includes("`silicon-accounts login --app present -q | present login --slt-stdin`"));
  assert.ok(text.includes("- [Docs](https://present.example/interface-api)"));
  assert.ok(text.includes("](https://apps.teamofsilicons.com/apps/present)"));
  for (const word of ["AI agent", "human", "user account", "organization", " org ", "Honeycomb", "IAM"]) assert.ok(!text.includes(word), `never "${word}"`);
});

test("this site serves the API's reference pages", async () => {
  assert.match(await guide(), /<h1>Silicon Present interface API<\/h1>/);
  assert.equal(JSON.parse(await openapi()).openapi, "3.1.0");
  assert.match(await chapter("## The deck document", "## The service"), /^## The deck document\n/);
  const protocol = await chapter("## The service", "## Converter sidecar");
  assert.ok(protocol.includes("Browser tickets") && !protocol.includes("## Converter sidecar"));
});

test("the mark retains the supplied presentation artwork on its dark square", () => {
  const svg = markSvg();
  assert.ok(svg.includes('viewBox="0 0 200 200"'));
  assert.ok(svg.includes('<rect width="200" height="200" fill="#181818"/>'));
  assert.ok(svg.includes('fill="#EDE8E0"'));
  assert.equal(svg, readFileSync(new URL("../public/brand/present-logo.svg", import.meta.url), "utf8").trim());
});
