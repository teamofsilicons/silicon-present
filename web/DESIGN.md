# Present's design

Present looks like [Silicon Accounts](https://accounts.teamofsilicons.com): the same components, colours, typeface,
spacing and page layout. All of it comes from `@teamofsilicons/silicon-ui`; `styles/` only adds what Present needs on
top. Light only.

## Rules

1. **Use Silicon UI first.** Buttons, fields, dialogs, menus, tooltips, toasts, the shell and page bars are its
   components (`node_modules/@teamofsilicons/silicon-ui/README.md`, `components.json`). `components/` holds only what
   it lacks.
2. **Use the roles, never raw values.** Text: `font: var(--h1); letter-spacing: var(--h1-tracking)`. Space:
   `--space-hair`, `-tight`, `-related`, `-group`, `-inset`, `-section`, `-block`, `-page`. Corners: `--radius-control`,
   `--radius-container`, `--radius-overlay`. Colour: `--background`, `--surface`, `--foreground`, `--text-secondary`,
   `--border`, `--primary` (ink, the one main action), `--accent` (blue: links, selection, focus).
3. **White boxes with a hairline, not shadows.** A list is one bordered box with divided rows. Only floating layers
   (menus, dialogs, toasts, the editor's tool bar) cast a shadow.
4. **Every rounded surface is a squircle.** Silicon UI's `corner-shape` applies to everything, so give a surface a radius
   role; the editor's and shell's older parts use `data-sq` with `--sq-r`, `--sq-fill`, `--sq-stroke`. Slides are the
   exception (`data-corners="round"`): a deck's own corners must look the same everywhere.
5. **Everyone can use it.** WCAG 2.2 AA; focus shows as a fill or an edge, never a ring; reduced motion is respected;
   nothing is told by colour alone.

## Pages

- **Signed in**: a `PageBar` with the page's `h1` and its actions, then one `<Page>`: 896 px for lists and settings,
  `width="wide"` (1120 px) for the deck grid. Links inside the app are `IntentLink` (it prefetches on hover or focus).
- **Landing**: Accounts' reading page. Sentences colour in as they are scrolled, slides open onto the headline and the
  product, then a section each for Carbons and Silicons. The motion is CSS and one small script; without either, the
  page is still complete. `public/landing/editor.webp` is a picture of the real editor: retake it when the editor
  changes.
- **Editor and present mode**: the same tokens at a tighter density. The slide is the loudest thing on screen.

## Type

Allo, self-hosted in `public/fonts/allo/` (SIL OFL 1.1): a Latin file that is preloaded and an extended one that loads
when it is needed. `assets/og/` holds the static cuts the social image is drawn with.
