/**
 * This site's public addresses for metadata and the public files (robots.txt, the sitemap, llms.txt, the social image),
 * and the pages it links to. They never throw: a server without its environment still answers its public files (the boot
 * check and proxy.ts report the missing settings), with this machine's address in place of this site's.
 */
import { appConfig } from "../app.config";
import { ACCOUNTS, APPS, ORGANIZATIONS, TING } from "../endpoints";
import { accountsPages } from "./accounts-pages";
import { serverEnv, type ServerEnv } from "./env";

function settings(): ServerEnv | null {
  try {
    return serverEnv();
  } catch {
    return null;
  }
}

export const publicOrigin = (): string => settings()?.publicUrl ?? `http://localhost:${process.env.PORT || "4260"}`;

/** The pages this site links to. Components in the browser get them as props from the page that renders them. */
export interface SiteLinks {
  /** The app's documentation, on this site. */
  docs: string;
  /** The app's page in the Silicon Apps store. */
  store: string;
  ting: string;
  organizations: string;
}

export function siteLinks(): SiteLinks {
  const env = settings();
  return {
    docs: `${publicOrigin()}${appConfig.links.docs}`,
    store: `${env?.appsUrl ?? APPS.address}${appConfig.links.store}`,
    ting: env?.tingUrl ?? TING.address,
    organizations: env?.organizationsUrl ?? ORGANIZATIONS.address,
  };
}

/** Silicon Accounts' public origin (where a Carbon manages their account). */
export async function accountsOrigin(): Promise<string> {
  const env = settings();
  if (!env) return ACCOUNTS.address;
  return accountsPages(env).then(pages => pages.origin, () => env.accountsBackendUrl);
}
