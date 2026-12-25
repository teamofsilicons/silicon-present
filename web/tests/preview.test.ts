import assert from "node:assert/strict";
import { test } from "node:test";
import type { DeckJson } from "@silicon-present/deck";
import { normalizeDeck } from "@silicon-present/deck";
import { previewOf } from "../lib/present/preview";

test("a card's preview is the first slide alone, without its notes or any video file", () => {
  const video = { kind: "video" as const, src: "asset:clip", poster: "asset:still" };
  const deck = normalizeDeck({ master: { elements: [video] }, slides: [{ id: "s_one001", notes: "Say this quietly", elements: [video] }, { id: "s_two002" }] });
  const preview = previewOf(deck)!;
  assert.deepEqual(preview.slides.map(slide => [slide.id, slide.notes]), [["s_one001", ""]]);
  for (const element of [...preview.master.elements, ...preview.slides[0]!.elements]) {
    assert.equal(element.kind === "video" && element.src, "");
    assert.equal(element.kind === "video" && element.poster, "asset:still");
  }
  assert.equal(deck.slides.length, 2, "the deck itself is untouched");
});

test("content that is not a deck has no preview", () => {
  for (const value of [null, {}, { size: { width: 1920, height: 0 }, slides: [], master: { elements: [] } }, { size: { width: 1920, height: 1080 } }]) assert.equal(previewOf(value as unknown as DeckJson), null);
});
