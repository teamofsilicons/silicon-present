/**
 * /decks: owned and shared decks together, folders with breadcrumbs (`?folder=<id>`), search, a new deck, a new
 * folder and opening a file. `?scope=mine` and `?scope=shared` filter the home list. The first paint comes from the service here; the list
 * then lives in DecksView (components/decks).
 */
import type { Metadata } from "next";
import { DecksView } from "@/components/decks/decks-view";
import { PageProblem } from "@/components/foundation/feedback/page-problem";
import { loadFolderPath, loadPlace } from "@/lib/present/server";
import type { Scope } from "@/lib/present/types";
import { requireSession } from "@/lib/server/rsc";

export const metadata: Metadata = { title: "Decks" };

export default async function DecksPage({ searchParams }: PageProps<"/decks">) {
  const params = await searchParams;
  const scope: Scope = params.scope === "shared" ? "shared" : params.scope === "mine" ? "mine" : "all";
  const folder = typeof params.folder === "string" && params.folder ? params.folder : null;
  const [session, listing, path] = await Promise.all([requireSession(), loadPlace(scope, folder), folder ? loadFolderPath(folder) : Promise.resolve(null)]);
  if (listing.error) return <PageProblem page={scope === "shared" ? "Shared with me" : "Decks"} error={listing.error} title="Your decks could not be loaded" />;
  return <DecksView key={`${session.account.uuid}:${scope}:${folder ?? ""}`} scope={scope} folder={folder} path={path && !path.error ? path.data : null} initial={listing.data} at={listing.at} me={{ uuid: session.account.uuid, id: session.account.id }} />;
}
