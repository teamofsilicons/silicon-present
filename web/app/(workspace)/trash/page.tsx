/** /trash: everything deleted, with its full history: restore it, or delete it for good (asks to type its name). */
import type { Metadata } from "next";
import { TrashView } from "@/components/decks/trash-view";
import { PageProblem } from "@/components/foundation/feedback/page-problem";
import { loadPlace } from "@/lib/present/server";
import { requireSession } from "@/lib/server/rsc";

export const metadata: Metadata = { title: "Trash" };

export default async function TrashPage() {
  const [session, listing] = await Promise.all([requireSession(), loadPlace("trash", null)]);
  if (listing.error) return <PageProblem page="Trash" error={listing.error} title="The trash could not be loaded" />;
  return <TrashView initial={listing.data} at={listing.at} me={{ uuid: session.account.uuid, id: session.account.id }} />;
}
