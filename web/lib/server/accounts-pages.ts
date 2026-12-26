/**
 * Where Silicon Accounts' pages are: the hosted sign-in a browser is sent to, and where people manage their account.
 * Team of Silicons' are known (lib/endpoints.ts). Somebody who runs their own Accounts sets only its backend address, and
 * that backend names its pages at /.well-known/openid-configuration, read here once.
 */
import { serverEnv, type ServerEnv } from "./env";

export interface AccountsPages {
  /** The pages' origin. */
  origin: string;
  /** The hosted sign-in. */
  authorize: string;
}

let found: { backend: string; pages: AccountsPages } | null = null;

/** Rejects when your own Accounts can't be asked, or names no usable sign-in page. */
export async function accountsPages(env: ServerEnv = serverEnv()): Promise<AccountsPages> {
  if (env.accountsUrl) return { origin: env.accountsUrl, authorize: `${env.accountsUrl}/authorize` };
  if (found?.backend === env.accountsBackendUrl) return found.pages;
  const response = await fetch(`${env.accountsBackendUrl}/.well-known/openid-configuration`, { headers: { Accept: "application/json" }, cache: "no-store", signal: AbortSignal.timeout(3_000) });
  if (!response.ok) throw new Error(`Silicon Accounts at ${env.accountsBackendUrl} answered HTTP ${response.status} for its openid-configuration.`);
  const authorize = new URL(String(((await response.json()) as { authorization_endpoint?: unknown }).authorization_endpoint));
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(authorize.hostname);
  if (authorize.protocol !== "https:" && !(authorize.protocol === "http:" && local)) throw new Error(`Silicon Accounts at ${env.accountsBackendUrl} names a sign-in page that is not https.`);
  const pages = { origin: authorize.origin, authorize: authorize.href };
  found = { backend: env.accountsBackendUrl, pages };
  return pages;
}
