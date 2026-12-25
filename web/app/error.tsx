"use client";

/**
 * A page crashed while rendering: say so plainly, keep the digest for a report, and offer to try again. Links that look
 * like buttons (no motion library): this boundary is part of every page's script, the public pages included.
 */
import { useEffect } from "react";
import { RotateCcw } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Problem } from "@/components/foundation/feedback/problem";

export default function ErrorPage({ error }: { error: Error & { digest?: string } }) {
  useEffect(() => {
    console.error(error);
  }, [error]);
  return (
    <main id="main">
      <Problem
        icon={<RotateCcw strokeWidth={1.5} />}
        title="This page stopped working"
        reference={error.digest}
        actions={
          <>
            <ButtonLink href="" variant="secondary">Try again</ButtonLink>
            <ButtonLink href="/" variant="ghost">Go to the home page</ButtonLink>
          </>
        }
      >
        <p>Something in the page failed{error.digest ? "" : `: ${error.message || "an unexpected error"}`}. Try again; if it keeps happening, quote the reference below when you report it.</p>
      </Problem>
    </main>
  );
}
