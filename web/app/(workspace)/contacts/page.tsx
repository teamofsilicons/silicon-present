import { PageBar } from "@teamofsilicons/silicon-ui/page-bar";
import { Page } from "@/components/foundation/layout/layout";
import { Contacts } from "@/components/people/contacts";
import { requireSession } from "@/lib/server/rsc";

export const metadata = { title: "Contacts" };

export default async function ContactsPage() {
  await requireSession();
  return (
    <>
      <PageBar title="Contacts" />
      <Page><Contacts /></Page>
    </>
  );
}
