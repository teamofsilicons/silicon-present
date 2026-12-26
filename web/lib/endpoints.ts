/**
 * Every teamofsilicons.com address this website uses, and the settings that change each one. Nothing else in the
 * website spells one out (docs and tests aside); the Rust code has its own `endpoints.rs`.
 *
 * `<app>.teamofsilicons.com` is an app's pages and `backend.<app>.teamofsilicons.com` is its backend. A backend is where
 * requests go; pages are only linked to. The settings are read on the server for every request (lib/server/env.ts),
 * never while building, so one build serves any company. Pages get the links they show from the server
 * (lib/server/site.ts).
 */
export interface Endpoint {
  /** The environment variable, the same in every app. */
  name: string;
  /** Team of Silicons' own address, used when none is set. */
  address: string;
}

export const PRESENT_BACKEND: Endpoint = { name: "SILICON_PRESENT_BACKEND_URL", address: "https://backend.present.teamofsilicons.com" };
export const PRESENT: Endpoint = { name: "SILICON_PRESENT_URL", address: "https://present.teamofsilicons.com" };
export const ACCOUNTS_BACKEND: Endpoint = { name: "SILICON_ACCOUNTS_BACKEND_URL", address: "https://backend.accounts.teamofsilicons.com" };
/** The hosted sign-in, and where people manage their account. Your own Accounts names its pages itself. */
export const ACCOUNTS: Endpoint = { name: "SILICON_ACCOUNTS_URL", address: "https://accounts.teamofsilicons.com" };
export const TING: Endpoint = { name: "SILICON_TING_URL", address: "https://ting.teamofsilicons.com" };
export const ORGANIZATIONS: Endpoint = { name: "SILICON_ORGANIZATIONS_URL", address: "https://organizations.teamofsilicons.com" };
export const APPS: Endpoint = { name: "SILICON_APPS_URL", address: "https://apps.teamofsilicons.com" };

export const ENDPOINTS: readonly Endpoint[] = [PRESENT_BACKEND, PRESENT, ACCOUNTS_BACKEND, ACCOUNTS, TING, ORGANIZATIONS, APPS];
