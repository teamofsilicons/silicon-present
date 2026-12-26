import { PageBar } from "@teamofsilicons/silicon-ui/page-bar";
import { Page } from "@/components/foundation/layout/layout";
import { OrganizationSettings } from "@/components/people/organization-settings";
import { requireSession } from "@/lib/server/rsc";
import { siteLinks } from "@/lib/server/site";

export const metadata = { title: "Organizations" };

export default async function OrganizationsPage() {
  await requireSession();
  return (
    <>
      <PageBar title="Organizations" />
      <Page><OrganizationSettings organizationsUrl={siteLinks().organizations} /></Page>
    </>
  );
}
