"use client";

import { useEffect } from "react";

const clamp = (value: number) => Math.max(0, Math.min(1, value));

/**
 * The landing page's one scroll script. It sets two numbers and the stylesheet does the rest: how much of the story has
 * been read (--read, in words) and how far the slides have opened (--open, 0 to 1). Without it, or with reduced motion,
 * the page is already in its finished state.
 */
export function StoryProgress() {
  useEffect(() => {
    const story = document.querySelector<HTMLElement>("[data-story]");
    const portal = document.querySelector<HTMLElement>("[data-portal]");
    if (!story || !portal) return;
    const words = story.querySelectorAll("[data-word]").length;
    let frame = 0;
    const paint = () => {
      frame = 0;
      const { top, height } = portal.getBoundingClientRect();
      const viewport = window.innerHeight;
      const start = top + window.scrollY - viewport * 0.12;
      const read = start > 0 ? clamp(window.scrollY / start) : 1;
      const open = clamp(-top / Math.max(1, height - viewport));
      story.style.setProperty("--read", (read * (words + 4)).toFixed(2));
      portal.style.setProperty("--open", open.toFixed(4));
      portal.toggleAttribute("data-open", open >= 0.94);
    };
    const schedule = () => { frame ||= requestAnimationFrame(paint); };
    paint();
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    return () => {
      window.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      cancelAnimationFrame(frame);
    };
  }, []);
  return null;
}
