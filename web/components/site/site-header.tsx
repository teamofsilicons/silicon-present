/**
 * The public pages' header (server-rendered), as on Silicon Accounts: the wordmark on the left, the site's links in one
 * quiet group in the middle, the way in on the right. On narrow screens the links move into a menu, which is a native
 * popover (no script; components/site/enhancer.tsx closes it when a link only moves within the page).
 */
import { Menu } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { BRAND_NAME, Wordmark } from "@/components/foundation/brand/app-mark";
import { appConfig } from "@/lib/app.config";
import { siteLinks } from "@/lib/server/site";
import styles from "./site.module.css";

export function SiteHeader({ signedIn }: { signedIn: boolean }) {
  const account = signedIn ? { href: appConfig.home, label: `Open ${appConfig.name}` } : { href: "/auth/sign-in", label: "Sign in" };
  const { docs, store } = siteLinks();
  const links = [
    { href: "/#for-carbons", label: "For Carbons" },
    { href: "/#for-silicons", label: "For Silicons" },
    { href: docs, label: "Docs", external: true },
    { href: store, label: "Silicon Apps", external: true },
  ].map(link => <a key={link.href} href={link.href} className={styles.link} rel={link.external ? "noopener" : undefined}>{link.label}</a>);
  return (
    <header className={styles.header}>
      <a className="skip-link" data-sq="surface" href="#main">Skip to content</a>
      <nav className={styles.bar} aria-label="Site">
        <a href="/" className={styles.brand} aria-label={`${BRAND_NAME}, home`}><Wordmark size={24} /></a>
        <div className={styles.group}>{links}</div>
        <div className={styles.account}><ButtonLink href={account.href} size="sm">{account.label}</ButtonLink></div>
        <button type="button" className={styles.toggle} popoverTarget="site-menu" aria-label="Menu"><Menu size={20} aria-hidden="true" /></button>
        <div id="site-menu" popover="auto" className={styles.menu}>{links}</div>
      </nav>
    </header>
  );
}
