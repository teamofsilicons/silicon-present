# Present's part of the live server

Since 2026-12-25 Present runs on a server that it shares with other apps. Its own EC2 instance, described in
[the deployment guide](../README.md) and [stack.json](../stack.json), was terminated that day. The
`silicon-present-production` stack still exists in AWS and still owns the release and backup bucket.

These files were read from the shared server on 2026-12-26 and copied unchanged. They are a record, not an installer.

| File | On the server |
| --- | --- |
| [Caddyfile.present](Caddyfile.present) | Present's two sites in `/etc/caddy/Caddyfile`. The website goes to local port 4320 and the API to 4321. |
| [systemd/](systemd) | Present's units in `/etc/systemd/system`: API, website, converter, and the daily backup with its timer |
| `systemd/*.service.d/90-shared-host.conf` | Settings added for the shared server. They block the instance metadata address over IPv4 and IPv6, and limit the converter's memory. |
| [present-backup](present-backup) | `/usr/local/sbin/present-backup` (mode 0700), which the timer runs |

The server-wide Caddy options and the other apps' sites are left out. The LibreOffice sandbox files on the server are
identical to [soffice-sandbox](../soffice-sandbox), [soffice-sandbox.py](../soffice-sandbox.py) and
[soffice-sandbox.sudoers](../soffice-sandbox.sudoers).

The units and the backup script match what `install.py` writes for the live release, which was built from `3980de3`.

## Settings

The values are in root-only files under `/etc/present` and are not in this repository. The names are:

- `api.env`: `ACCOUNTS_URL`, `CONVERTER_SECRET`, `PRESENT_ACCOUNTS_WEBHOOK_SECRET`, `PRESENT_APP_ID`,
  `PRESENT_APP_SECRET`, `PRESENT_BIND`, `PRESENT_CONVERTER_URL`, `PRESENT_DATABASE_URL`, `PRESENT_DATA_DIR`,
  `PRESENT_MAIL_FROM`, `PRESENT_POSTMARK_TOKEN`, `PRESENT_PUBLIC_URL`, `PRESENT_TING_URL`, `PRESENT_WEB_URL`
- `web.env`: `ACCOUNTS_URL`, `APP_API_URL`, `APP_ID`, `APP_SECRET`, `HOSTNAME`, `NEXT_TELEMETRY_DISABLED`,
  `NODE_ENV`, `PORT`, `PUBLIC_URL`, `SESSION_SECRET`
- `converter.env`: `CONVERTER_PORT`, `CONVERTER_SECRET`, `CONVERTER_TMP`, `FFMPEG_PATH`, `NODE_ENV`, `PATH`,
  `PDFINFO_PATH`, `PDFTOCAIRO_PATH`, `PDFTOPPM_PATH`, `PDFTOTEXT_PATH`, `PLAYWRIGHT_BROWSERS_PATH`, `SOFFICE_PATH`

## Before the next release

- **Do not run `install.py` on the shared server.** It was written for a server of Present's own. It starts a second
  Caddy, `present-caddy`, on the same ports as the shared one.
- **Rename the settings in `api.env`.** `PRESENT_TING_URL` becomes `SILICON_TING_BACKEND_URL`; without it no tings are
  sent. Remove `ACCOUNTS_URL`, `PRESENT_PUBLIC_URL` and `PRESENT_WEB_URL`: nothing reads them, and the defaults are right.
- **The website moves to Vercel** ([web/README.md](../../web/README.md), "Deploying"). Use the same `SESSION_SECRET` there
  and people stay signed in. Once `present.teamofsilicons.com` points at Vercel, take its site out of the Caddyfile and
  stop `present-web`.
- **Move saved profile photos.** `accounts.pfp_url` holds full links to photos uploaded to Silicon Accounts. Each is
  fetched again when it is over an hour old and shown, but the first view would still use the old link. Once
  `backend.accounts.teamofsilicons.com` answers, run this. It is not a migration, so an earlier release still starts.

  ```sql
  update accounts
     set pfp_url = 'https://backend.accounts.teamofsilicons.com/v1/photos/'
                   || substr(pfp_url, length('https://accounts.teamofsilicons.com/v1/photos/') + 1)
   where starts_with(pfp_url, 'https://accounts.teamofsilicons.com/v1/photos/');
  ```
