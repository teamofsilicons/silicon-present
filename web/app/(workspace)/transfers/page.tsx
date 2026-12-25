/** /transfers: decks and folders offered to you (accept or decline) and the ones you offered (cancel). */
import type { Metadata } from "next";
import { TransfersView } from "@/components/decks/transfers-view";
import { PageProblem } from "@/components/foundation/feedback/page-problem";
import { loadTransfers } from "@/lib/present/server";
import { requireSession } from "@/lib/server/rsc";

export const metadata: Metadata = { title: "Transfers" };

export default async function TransfersPage() {
  const [session, transfers] = await Promise.all([requireSession(), loadTransfers()]);
  if (transfers.error) return <PageProblem page="Transfers" error={transfers.error} title="Transfers could not be loaded" />;
  return <TransfersView initial={transfers.data} at={transfers.at} me={{ uuid: session.account.uuid, id: session.account.id }} />;
}
