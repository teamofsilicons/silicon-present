"use client";

import dynamic from "next/dynamic";
import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Presentation } from "lucide-react";
import { useSessionView } from "@/lib/client/session";
import type { Deck } from "@/lib/present/types";
import { getPreview } from "@/lib/present/versions";
import styles from "./deck-thumbnail.module.css";

const loadSlide = () => import("./first-slide");
const FirstSlide = dynamic(loadSlide, { ssr: false });

export interface DeckThumbnailProps {
  deck: Deck;
  /** The immutable UUID of the account whose listing contains this deck. */
  accountId: string;
}

/** A noninteractive picture that can be placed inside the card's link. */
export function DeckThumbnail({ deck, accountId }: DeckThumbnailProps) {
  // What the picture depends on: another account, version, role or sharing setting is another picture, asked for anew.
  const identity = JSON.stringify([accountId, deck.id, deck.version, deck.updatedAt, deck.role, deck.public, deck.requireEmail, deck.trashedAt]);
  return <Thumbnail key={identity} deck={deck} identity={identity} accountId={accountId} />;
}

function Thumbnail({ deck, identity, accountId }: DeckThumbnailProps & { identity: string }) {
  const session = useSessionView();
  const box = useRef<HTMLDivElement>(null);
  const [nearby, setNearby] = useState(false);
  useEffect(() => {
    const node = box.current;
    if (!node) return;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) {
        setNearby(true);
        void loadSlide(); // beside the picture's own request, not after it
        observer.disconnect();
      }
    }, { rootMargin: "300px" });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  // A listing from a previous account never loads or shows a preview under a new sign-in.
  const mine = session.signedIn && session.account?.uuid === accountId;
  const preview = useQuery({
    queryKey: ["deck-thumbnail", identity],
    queryFn: ({ signal }) => getPreview(deck.id, signal),
    enabled: nearby && mine,
    // One deck version never changes; losing access changes the listing, which removes the card.
    staleTime: Infinity,
    retry: false,
  });
  const content = mine ? preview.data : null;
  const first = content?.slides[0];
  const text = preview.error?.code === "email_required" ? "Open to enter your email" : preview.isError ? "Preview unavailable" : content && !first ? "No slides yet" : null;

  return (
    <div ref={box} className={styles.preview} role="img" aria-label={first ? `First slide of ${deck.title || "Untitled deck"}` : text ?? "Loading preview"} data-state={first ? "ready" : preview.isError ? "unavailable" : content ? "empty" : "loading"}>
      {content && first ? (
        <div className={styles.slide} aria-hidden="true" inert>
          <FirstSlide deck={content} />
        </div>
      ) : text ? (
        <div className={styles.placeholder} aria-hidden="true"><Presentation size={24} strokeWidth={1.5} /><span>{text}</span></div>
      ) : null}
    </div>
  );
}
