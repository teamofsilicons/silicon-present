import type { DeckJson, Element } from "@silicon-present/deck";

// Cards show a video's poster only, so a grid of decks never downloads video files in the background.
const postersOnly = (elements: Element[]): Element[] => elements.map(element => (element.kind === "video" ? { ...element, src: "" } : element));

/** What a deck's card draws: the deck with its first slide alone. Null when the content is not a deck. */
export function previewOf(deck: DeckJson): DeckJson | null {
  if (!(deck?.size?.width > 0) || !(deck.size.height > 0) || !Array.isArray(deck.slides) || !Array.isArray(deck.master?.elements)) return null;
  return {
    ...deck,
    master: { ...deck.master, elements: postersOnly(deck.master.elements) },
    slides: deck.slides.slice(0, 1).map(slide => ({ ...slide, notes: "", elements: postersOnly(slide.elements) })),
  };
}
