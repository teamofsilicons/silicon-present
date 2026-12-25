/**
 * The loading stand-in for a workspace page, drawn like the page it becomes: the page bar, then the content column, so
 * nothing jumps when the page arrives. Announced once as "Loading".
 */
import { Page } from "@/components/foundation/layout/layout";
import { SkeletonBlock } from "./skeleton-block";
import styles from "./page-skeleton.module.css";

export function PageSkeleton() {
  return (
    <div aria-busy="true" aria-label="Loading">
      <div className={styles.bar}><SkeletonBlock width="8rem" height="1.5rem" /></div>
      <Page>
        <SkeletonBlock width="100%" height="2.25rem" index={1} />
        <SkeletonBlock width="100%" height="16rem" radius="var(--radius-container)" index={2} />
      </Page>
    </div>
  );
}
