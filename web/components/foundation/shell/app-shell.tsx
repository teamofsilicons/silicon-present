"use client";

/**
 * The signed-in workspace's frame: Silicon UI's AppShell, set as Silicon Accounts sets it. From 900px a sidebar (the
 * wordmark, Search, the sections, the account and links to other sites) beside the page box, which is what scrolls;
 * under that a top bar with a menu sheet. ⌘K opens the command palette.
 *
 * The workspace layout (a Server Component) has already checked the session, so the shell renders signed in from its
 * first frame: no loading flash, no client-side "who am I" request.
 */
import { usePathname, useRouter } from "next/navigation";
import { useEffect, useMemo, type ReactNode } from "react";
import { ArrowUpRight, BookOpen, CircleUserRound, LogOut } from "lucide-react";
import { AccountMenu, AccountMenuItem, AccountMenuSeparator } from "@teamofsilicons/silicon-ui/account-menu";
import { AppShell as Frame, useAppShell, type AppShellPlace } from "@teamofsilicons/silicon-ui/app-shell";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { NavItem, NavList } from "@teamofsilicons/silicon-ui/nav-list";
import { IntentLink } from "@/components/foundation/intent-link";
import { AppGlyph } from "@/components/foundation/brand/app-mark";
import type { SessionAccount } from "@/lib/account";
import { appConfig } from "@/lib/app.config";
import { useSignOut } from "@/lib/client/session";
import { setCommandPaletteOpen, useCommandPaletteOpen, useCommands, type ShellCommand } from "@/lib/commands";
import { kindNoun } from "@/lib/format";
import { navItemFor } from "@/lib/navigation";
import { notifyError } from "@/lib/notify";
import styles from "./shell.module.css";

const icon = { size: 16, strokeWidth: 2, "aria-hidden": true } as const;

function AccountRow({ account, accountsUrl, place, onSignOut, signingOut }: { account: SessionAccount; accountsUrl: string; place: AppShellPlace; onSignOut: () => void; signingOut: boolean }) {
  const { closeMenu } = useAppShell();
  return (
    <AccountMenu
      name={account.display_name}
      avatarSrc={account.pfp_url ?? undefined}
      detail={`${account.id} · ${kindNoun(account.kind)}`}
      presentation={place === "menu" ? "list" : "menu"}
    >
      <AccountMenuItem icon={<CircleUserRound {...icon} />} trailing={<ArrowUpRight {...icon} />} href={accountsUrl} target="_blank" rel="noopener">Your account</AccountMenuItem>
      <AccountMenuSeparator />
      <AccountMenuItem icon={<LogOut {...icon} />} disabled={signingOut} onClick={() => { closeMenu(); onSignOut(); }}>{signingOut ? "Signing out" : "Sign out"}</AccountMenuItem>
    </AccountMenu>
  );
}

export interface AppShellProps {
  account: SessionAccount;
  /** Where the shell's links go (lib/server/site.ts): "Your account" opens Silicon Accounts. */
  links: { accounts: string; docs: string; store: string };
  children: ReactNode;
}

export function AppShell({ account, links, children }: AppShellProps) {
  const pathname = usePathname();
  const router = useRouter();
  const { signOut, pending } = useSignOut();
  const pageCommands = useCommands();
  const paletteOpen = useCommandPaletteOpen();
  const current = navItemFor(pathname);

  // From 900px the page box scrolls, not the window, so a new page has to start at its top.
  useEffect(() => {
    document.getElementById("main")?.scrollTo({ top: 0 });
  }, [pathname]);

  const shellCommands = useMemo<ShellCommand[]>(() => {
    const open = (url: string) => () => void window.open(url, "_blank", "noopener");
    return [
      ...appConfig.nav.map(item => ({ id: `go.${item.href}`, label: item.label, group: "Go to", icon: <item.icon {...icon} />, keywords: item.keywords, run: () => router.push(item.href) })),
      { id: "go.docs", label: `${appConfig.name} docs`, description: "Opens in a new tab", group: "Go to", icon: <BookOpen {...icon} />, keywords: ["docs", "help", "guide"], run: open(links.docs) },
      { id: "go.account", label: "Your account", description: "Silicon Accounts, in a new tab", group: "Go to", icon: <CircleUserRound {...icon} />, keywords: ["account", "profile", "photo"], run: open(links.accounts) },
      { id: "account.signout", label: "Sign out", description: `Sign this browser out of ${appConfig.name}`, group: "Account", icon: <LogOut {...icon} />, keywords: ["logout", "log out", "sign out"], run: () => void signOut().catch(failure => notifyError(failure, "Could not sign out")) },
    ];
  }, [router, links.docs, links.accounts, signOut]);
  const commands = [...pageCommands, ...shellCommands];

  return (
    <Frame
      brand={
        <IntentLink href={appConfig.home} data-sq="surface" className={styles.brand}>
          <AppGlyph size={20} />
          <span className={styles.brandText}>Team of Silicons <b>{appConfig.name}</b></span>
        </IntentLink>
      }
      nav={
        <NavList label={appConfig.name} className={styles.nav}>
          {appConfig.nav.map(item => <NavItem key={item.href} href={item.href} icon={<item.icon strokeWidth={2} aria-hidden="true" />} active={item === current}>{item.label}</NavItem>)}
        </NavList>
      }
      account={place => (
        <AccountRow account={account} accountsUrl={links.accounts} place={place} signingOut={pending} onSignOut={() => void signOut().catch(failure => notifyError(failure, "Could not sign out"))} />
      )}
      links={<>
        <ButtonLink href={links.docs} variant="soft" size="xs" target="_blank" rel="noopener">Docs</ButtonLink>
        <ButtonLink href={links.store} variant="soft" size="xs" target="_blank" rel="noopener">Silicon Apps</ButtonLink>
      </>}
      commands={commands}
      onCommand={item => commands.find(entry => entry.id === item.id)?.run()}
      commandsOpen={paletteOpen}
      onCommandsOpenChange={setCommandPaletteOpen}
      storageKey="present.sidebar-step"
    >
      {children}
    </Frame>
  );
}
