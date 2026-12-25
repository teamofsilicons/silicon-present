# Present in Silicon Accounts' look

The landing page, sign-in, workspace, editor, present mode and social image use Silicon UI's components and tokens with the Allo typeface, as Silicon Accounts does (`web/DESIGN.md`). The vendored Arc components, their squircle and theme code, and BDO Grotesk are gone.

Deck cards load the first slide only (`GET /api/v1/decks/{id}/preview` on the site) instead of the whole deck. Links prefetch on hover or focus, listings the server just rendered are not fetched again, the slide renderer and Share dialog load after the page is ready, and each page gets close to only its own CSS (`cssChunking: "graph"`).

A 401 from Organizations is now a 403 from Present, so it no longer ends the caller's Present session. A failed organization lookup is a quiet line in the Share dialog.

## Release

Production revision `3980de348f9c-2d63deec7ffc` uses source commit `3980de3`. The host verified all 6,549 manifest files. The archive is `s3://silicon-present-production-backups-0wgfrhuv1g1i/releases/3980de348f9c-2d63deec7ffc.tar.gz` with SHA-256 `a3db817126806aeb03ea8e4ca8d526955424560044caaa5c2fd53c89bfcc0eff`. Node, Caddy and the bundled CLI are the ones from `0faf9e899f6c-73da10f2f21b`; the web app and `present-service` are new. There are no new migrations, so either earlier release can be restored: `aaddbbbeb611-64c7310627e4` (the same look, before the CSS split) or `0faf9e899f6c-73da10f2f21b` (the previous look). The database and assets were backed up before each install, last under `20261225T024922Z`.

The first install attempt stopped before touching the service because Ubuntu's daily package update held the apt lock; the installer kept the running release. Wait for that lock before installing.

The second install left the site down for about 45 seconds (02:49:28 to 02:50:13 UTC): the web process did not exit on SIGTERM and systemd killed it at `TimeoutStopSec`. Earlier stops in the journal took about a second. The likely cause, not confirmed, is a browser holding the live library stream open. Expect this on the next install until it is fixed.

## Verification

128 web unit tests and the service tests passed. In the last full browser run (95 tests, with WCAG 2.2 AA checks), 88 passed, one sharing test failed and the six after it did not run; that file then passed on its own on the released build. The full run was on the build before the last one-line button width rule.

The failure is a real, older flaw: a card's menu follows its card, and the live list re-sorts when another deck changes, so an open menu can move or leave the screen. The other test groups were changing decks in the same account at the time. It is not fixed.

In production, `si:saket-agents` made a deck with live HTML, commented on it, rendered a PNG and exported PDF and PPTX; a signed-out browser opened and presented it at 1440 and 390 px with no console errors; made private, the page said only that the deck is not public and the API answered 401. The deck is in that account's trash.

## Speed, measured about 250 ms per round trip away from the server

| | Before | After |
| --- | --- | --- |
| Deck pictures on a repeat visit to `/decks` | about 5.2 s | 1.1 to 2.0 s |
| First visit to `/decks`, everything loaded (one sample each) | 11.9 s | 5.7 s |
| First visit to the landing page, first paint | about 1.3 s (2 samples) | 1.5 s (median of 7) |

The landing page paints slightly later because Allo is a larger font than BDO Grotesk. What is left is mostly distance to us-east-2: connecting alone takes 0.5 s. A CDN in front of the site is the next real gain.
