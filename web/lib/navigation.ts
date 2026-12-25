/** Where the workspace's sections are, from lib/app.config.ts `nav`. */
import { appConfig, type NavItem } from "./app.config";

/** The nav item an address belongs to (the longest matching href wins), or null. */
export function navItemFor(pathname: string): NavItem | null {
  let best: NavItem | null = null;
  for (const item of appConfig.nav) {
    const match = pathname === item.href || ((item.prefix ?? true) && pathname.startsWith(`${item.href}/`));
    if (match && (!best || item.href.length > best.href.length)) best = item;
  }
  return best;
}
