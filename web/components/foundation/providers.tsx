"use client";

/**
 * Everything the signed-in workspace shares, mounted once by its layout: the TanStack Query client (errors toast with
 * message and hint; a 401 ends the session), next/link as the link every Silicon UI component renders, the toast stack,
 * and the session keeper started with what the server rendered. The public pages (landing, sign-in) mount none of this.
 */
import { useEffect, useState, type ReactNode } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { SiliconProvider } from "@teamofsilicons/silicon-ui/provider";
import { ToastStack, ToastStackProvider, useToastStack } from "@teamofsilicons/silicon-ui/toast-stack";
import { IntentLink } from "@/components/foundation/intent-link";
import type { SessionView } from "@/lib/account";
import { createQueryClient } from "@/lib/client/query";
import { startSessionKeeper } from "@/lib/client/session";
import { connectToasts } from "@/lib/notify";
import styles from "./providers.module.css";

/** Hands the mounted toast stack to lib/notify, so toasts can be raised from anywhere. */
function ToastBridge() {
  const { toast, update, dismiss } = useToastStack();
  useEffect(() => connectToasts({ toast, update, dismiss }), [toast, update, dismiss]);
  return null;
}

export function Providers({ session, children }: { session: SessionView; children: ReactNode }) {
  const [client] = useState(createQueryClient);

  // The keeper refreshes the sign-in ahead of expiry (lib/client/session.ts). A later render can hand it a newer expiry.
  useEffect(() => {
    startSessionKeeper(session);
  }, [session]);

  return (
    <QueryClientProvider client={client}>
      <SiliconProvider link={IntentLink}>
        <ToastStackProvider>
          {children}
          <ToastBridge />
          <ToastStack label="Notifications" className={styles.toasts} />
        </ToastStackProvider>
      </SiliconProvider>
    </QueryClientProvider>
  );
}
