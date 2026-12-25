/**
 * The page container under a workspace page's PageBar (Silicon UI): one centred column with the site's gutters, as on
 * Silicon Accounts. Server-safe.
 */
import type { ReactNode } from "react";
import styles from "./layout.module.css";

export interface PageProps {
  /** "default" for lists and settings (896px), "wide" for grids that need it (1120px). */
  width?: "default" | "wide";
  children: ReactNode;
}

export function Page({ width = "default", children }: PageProps) {
  return <div className={styles.page} data-width={width}>{children}</div>;
}
