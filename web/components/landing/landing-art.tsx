/** The small pictures that sit in the story's lines, drawn here so they cost no request. Decoration only. */
import type { ReactNode } from "react";
import styles from "./landing.module.css";

function Art({ children, tilt }: { children: ReactNode; tilt: string }) {
  return <span className={styles.art} style={{ rotate: tilt }} aria-hidden="true"><svg viewBox="0 0 48 48" fill="none">{children}</svg></span>;
}

/** Present's own mark, a slide with the next ones either side, in colour. */
export function SlidesArt() {
  return (
    <Art tilt="-6deg">
      <defs>
        <linearGradient id="art-slide" x2=".6" y2="1"><stop stopColor="#6ebcff" /><stop offset="1" stopColor="#2841ed" /></linearGradient>
        <linearGradient id="art-side" x2=".5" y2="1"><stop stopColor="#ffb052" /><stop offset="1" stopColor="#ff562f" /></linearGradient>
      </defs>
      <rect x="1" y="16" width="7" height="16" rx="2" fill="url(#art-side)" />
      <rect x="40" y="16" width="7" height="16" rx="2" fill="url(#art-side)" />
      <rect x="10" y="11" width="28" height="26" rx="4" fill="url(#art-slide)" />
      <path d="M15 18h12M15 23h17" stroke="white" strokeWidth="2.4" strokeLinecap="round" />
      <path d="M16 32v-3M21 32v-5M26 32v-2M31 32v-6" stroke="white" strokeOpacity=".7" strokeWidth="2.4" strokeLinecap="round" />
    </Art>
  );
}

export function TerminalArt() {
  return (
    <Art tilt="5deg">
      <rect x="3" y="7" width="42" height="34" rx="8" fill="#181818" />
      <path d="m12 18 7 6-7 6" stroke="#7fe0a0" strokeWidth="3.4" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M24 31h11" stroke="white" strokeWidth="3.4" strokeLinecap="round" />
    </Art>
  );
}

export function CommentArt() {
  return (
    <Art tilt="-5deg">
      <defs><linearGradient id="art-comment" x2=".7" y2="1"><stop stopColor="#ff9d6b" /><stop offset="1" stopColor="#e63f86" /></linearGradient></defs>
      <path d="M24 5C12.4 5 4 12.3 4 22c0 5.3 2.5 9.9 6.7 13L9 43.5l9.3-5c1.8.4 3.7.6 5.7.6 11.6 0 20-7.3 20-17S35.6 5 24 5Z" fill="url(#art-comment)" />
      <circle cx="15.5" cy="22" r="2.8" fill="white" /><circle cx="24" cy="22" r="2.8" fill="white" /><circle cx="32.5" cy="22" r="2.8" fill="white" />
    </Art>
  );
}

export function HtmlArt() {
  return (
    <Art tilt="6deg">
      <defs><linearGradient id="art-html" x2=".6" y2="1"><stop stopColor="#a98bff" /><stop offset="1" stopColor="#5b35e0" /></linearGradient></defs>
      <rect x="3" y="7" width="42" height="34" rx="8" fill="url(#art-html)" />
      <path d="m17 17-7 7 7 7M31 17l7 7-7 7M27 14l-6 20" stroke="white" strokeWidth="3.2" strokeLinecap="round" strokeLinejoin="round" />
    </Art>
  );
}
