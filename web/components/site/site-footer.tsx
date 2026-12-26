/**
 * The public pages' footer (server-rendered): one quiet line with a few links (the docs, the store page, Silicon
 * Accounts, what a Silicon can read here).
 */
import { appConfig } from "@/lib/app.config";
import { accountsOrigin, siteLinks } from "@/lib/server/site";
import styles from "./site.module.css";

async function footerLinks(): Promise<Array<{ href: string; label: string; external?: boolean }>> {
  const links = siteLinks();
  return [
    { href: links.docs, label: "Docs", external: true },
    { href: links.store, label: "Silicon Apps", external: true },
    { href: await accountsOrigin(), label: "Silicon Accounts", external: true },
    { href: "/llms.txt", label: "llms.txt" },
    ...(appConfig.links.source ? [{ href: appConfig.links.source, label: "Source", external: true }] : []),
  ];
}

export async function SiteFooter() {
  const links = await footerLinks();
  return (
    <footer className={styles.footer}>
      <div className={styles.footerInner}>
        <p className={styles.copyright}>© {new Date().getFullYear()} Team of Silicons</p>
        <nav aria-label="Footer">
          <ul role="list" className={styles.footerLinks}>
            {links.map(link => (
              <li key={link.label}>
                <a href={link.href} className={styles.footerLink} rel={link.external ? "noopener" : undefined}>{link.label}</a>
              </li>
            ))}
          </ul>
        </nav>
      </div>
    </footer>
  );
}
