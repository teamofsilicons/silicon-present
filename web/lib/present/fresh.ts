/**
 * Lists other people change (decks, the trash, transfers, versions). The page's own server render counts as a read, so
 * the browser does not ask again for what it was just given; anything older than a few seconds (going back to a page) is
 * read again when shown, and library events cover changes in between.
 */
export const servedAt = (at: number) => ({ initialDataUpdatedAt: at, staleTime: 10_000 });
