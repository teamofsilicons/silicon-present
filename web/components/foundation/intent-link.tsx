"use client";

import Link from "next/link";
import { useState, type ComponentProps } from "react";

/**
 * next/link that loads its page when someone reaches for it (pointer or keyboard) instead of once for every link on
 * screen: every page of the workspace is rendered per request, so prefetching them all costs a server render each.
 */
export function IntentLink(props: ComponentProps<typeof Link>) {
  const [intent, setIntent] = useState(false);
  const show = () => setIntent(true);
  return <Link {...props} prefetch={intent ? null : false} onPointerEnter={show} onFocus={show} />;
}
