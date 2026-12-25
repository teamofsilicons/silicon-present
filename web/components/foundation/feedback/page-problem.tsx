/** A workspace page whose data could not be loaded: its page bar, then the service's own words. */
import { PageBar } from "@teamofsilicons/silicon-ui/page-bar";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Page } from "@/components/foundation/layout/layout";
import type { ApiErrorInit } from "@/lib/errors";

export function PageProblem({ page, parent, error, title }: { page: string; parent?: { label: string; href: string }; error: ApiErrorInit; title: string }) {
  return (
    <>
      <PageBar title={page} parent={parent} />
      <Page><ErrorAlert error={error} title={title} /></Page>
    </>
  );
}
