/**
 * The API's reference pages (/interface-api and its two chapters, /openapi.json), from the repository's docs/ folder.
 * They are read while building and served as they are.
 */
import { readFile } from "node:fs/promises";
import { join } from "node:path";

const folder = () => join(process.cwd(), "..", "docs");

export const guide = () => readFile(join(folder(), "interface-api.html"), "utf8");
export const openapi = () => readFile(join(folder(), "openapi.json"), "utf8");

/** One part of docs/architecture.md: from the heading `start` up to the heading that begins with `end`. */
export async function chapter(start: string, end: string): Promise<string> {
  const text = await readFile(join(folder(), "architecture.md"), "utf8");
  const from = text.indexOf(`\n${start}\n`) + 1;
  const to = text.indexOf(`\n${end}`, from) + 1;
  if (!from || !to) throw new Error(`docs/architecture.md has no part from "${start}" to "${end}".`);
  return text.slice(from, to);
}

/** Headers of a page that is only text and its own styles. */
export const docsHeaders = (contentType: string) => ({
  "Content-Type": contentType,
  "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "strict-origin-when-cross-origin",
});
