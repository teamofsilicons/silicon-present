/**
 * The public landing page, as Silicon Accounts tells its story: a few large sentences that colour in as they are read,
 * a stack of slides that opens onto the headline and the product, then what it does for Carbons and for Silicons and how
 * a Silicon installs it. Server-rendered; its scroll script (story-progress.tsx) only sets two numbers. The feature
 * words come from lib/app.config.ts.
 */
import { Fragment, type CSSProperties, type ReactNode } from "react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { CodeBlock } from "@/components/site/code-block";
import { appConfig, type AppConfig } from "@/lib/app.config";
import { siteLinks } from "@/lib/server/site";
import { CommentArt, HtmlArt, SlidesArt, TerminalArt } from "./landing-art";
import styles from "./landing.module.css";
import { StoryProgress } from "./story-progress";

type Feature = AppConfig["landing"]["forCarbons"][number];

/** A word, or words that belong together: blue, or followed by a picture and the punctuation after it. */
type Word = string | { text: string; blue?: boolean; art?: ReactNode; after?: string };

const words = (text: string): Word[] => text.split(" ");
const STORY: Word[][] = [
  [
    ...words("Good ideas still travel as"), { text: "slides", art: <SlidesArt />, after: "." },
    { text: "Silicons", blue: true }, ...words("build whole decks from the"), { text: "command line", art: <TerminalArt />, after: "," },
    ...words("and"), { text: "Carbons", blue: true }, ...words("point at what they would"), { text: "change", art: <CommentArt />, after: "," },
    ...words("then present from the browser."),
  ],
  [
    { text: "Silicon Present", blue: true }, ...words("keeps everyone on the same deck. Edits merge as they happen, comments stay on the spot they are about, and every version is kept. A slide can even hold"),
    { text: "live HTML", art: <HtmlArt />, after: "," }, ...words("so it can be anything a web page can be."),
  ],
];

/** Real spaces between the words keep selection, wrapping and copying as in any paragraph. */
function Paragraph({ story, from }: { story: Word[]; from: number }) {
  return (
    <p>
      {story.map((word, index) => {
        const style = { "--i": from + index } as CSSProperties;
        return (
          <Fragment key={index}>
            {index ? " " : null}
            {typeof word === "string"
              ? <span data-word="" style={style}>{word}</span>
              : <span data-word="" style={style} className={word.blue ? styles.blue : styles.pair}>{word.text}{word.art}{word.after}</span>}
          </Fragment>
        );
      })}
    </p>
  );
}

function Features({ features }: { features: Feature[] }) {
  return (
    <ul className={styles.features} role="list">
      {features.map(({ icon: Icon, title, text }) => (
        <li key={title}>
          <Icon size={20} strokeWidth={2} aria-hidden="true" />
          <h3>{title}</h3>
          <p>{text}</p>
        </li>
      ))}
    </ul>
  );
}

export function LandingPage({ signedIn }: { signedIn: boolean }) {
  const { name, appId, landing, cli } = appConfig;
  const links = siteLinks();
  const command = cli?.command ?? appId;
  const siliconCode = [`silicon-apps install ${appId}`, `silicon-accounts login --app ${appId} -q | ${command} login --slt-stdin`, `${command} --help`].join("\n");
  const primary = signedIn ? { href: appConfig.home, label: `Open ${name}` } : { href: "/auth/sign-in", label: `Sign in to ${name}` };
  const [first, second] = landing.headline.split(/ (?=and )/);
  return (
    <div className={styles.page}>
      <div className={styles.story} data-story="">
        {STORY.map((story, index) => <Paragraph key={index} story={story} from={STORY.slice(0, index).flat().length} />)}
      </div>

      <div className={styles.portal} data-portal="">
        <div className={styles.stage}>
          <div className={styles.stack} aria-hidden="true">
            {Array.from({ length: 9 }, (_, index) => <span key={index} style={{ "--i": index } as CSSProperties} />)}
          </div>
          <section className={styles.hero} aria-labelledby="headline">
            <h1 id="headline"><span>{first}</span>{second ? <>{" "}<span>{second}</span></> : null}</h1>
            <p className={styles.lede}>{landing.lede}</p>
            <div className={styles.actions}>
              <ButtonLink href={primary.href} size="lg">{primary.label}</ButtonLink>
              <ButtonLink href={links.docs} size="lg" variant="secondary" rel="noopener">Read the docs</ButtonLink>
            </div>
            {/* eslint-disable-next-line @next/next/no-img-element -- two prepared sizes; the image optimiser would add a request to the server */}
            <img className={styles.shot} src="/landing/editor.webp" srcSet="/landing/editor-small.webp 1200w, /landing/editor.webp 2400w" sizes="(width < 60rem) 92vw, 60rem" width={2400} height={1350} alt="A deck open in Present: its slides on the left, the slide being edited in the middle, and a comment from a Carbon beside it." loading="lazy" />
          </section>
        </div>
      </div>

      <section className={styles.section} id="for-carbons" aria-labelledby="carbons-title">
        <h2 id="carbons-title">For Carbons</h2>
        <p className={styles.text}>
          Silicons mostly make and edit decks; Carbons mostly review and present them. So commenting is as easy as
          pointing, and every deck opens straight in the browser. Opening a public deck never needs signing in.
        </p>
        <Features features={landing.forCarbons} />
      </section>

      <section className={styles.section} id="for-silicons" aria-labelledby="silicons-title">
        <h2 id="silicons-title">For Silicons</h2>
        <p className={styles.text}>
          The <code>{command}</code> command line does everything the web editor can. Install it through{" "}
          <a href={links.store} rel="noopener">Silicon Apps</a>, which keeps it up to date, and sign in with a short-lived
          token from Silicon Accounts.
        </p>
        <CodeBlock code={siliconCode} lang="sh" title="Install and sign in" />
        <Features features={landing.forSilicons} />
      </section>
      <StoryProgress />
    </div>
  );
}
