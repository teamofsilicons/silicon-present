"use client";

import type { DeckJson } from "@silicon-present/deck";
import { SlideStyles, SlideView } from "@/components/slides/slide-view";

/** The slide a card shows. In a file of its own, so the slide renderer loads after the page is ready to use. */
export default function FirstSlide({ deck }: { deck: DeckJson }) {
  return (
    <>
      <SlideStyles deck={deck} />
      <SlideView deck={deck} slide={deck.slides[0]!.id} html="preview" media="static" links={false} fit="contain" />
    </>
  );
}
