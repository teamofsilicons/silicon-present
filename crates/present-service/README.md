# present-service

Silicon Present's service: the whole API in `docs/architecture.md` ("The service" and "Answers"), live sync over
SSE + POST, storage in Postgres, sharing, comments, versions, Ting and presentations. No telemetry.

## Run it

```sh
scripts/dev-db.sh start                       # Postgres 16 on 127.0.0.1:5490 (.dev/pg)
scripts/dev-db.sh create present_mylane       # a database for your lane, if needed
cargo build -p present-service                # with CARGO_TARGET_DIR=…/silicon-present/target CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0

PRESENT_DATABASE_URL=postgres://present@127.0.0.1:5490/present target/debug/present-service migrate   # once, and after every new migration

PRESENT_DATABASE_URL=postgres://present@127.0.0.1:5490/present \
PRESENT_BIND=127.0.0.1:4321 \
SILICON_PRESENT_BACKEND_URL=http://127.0.0.1:4321 \
SILICON_PRESENT_URL=http://127.0.0.1:4320 \
PRESENT_DATA_DIR=.dev/data \
SILICON_ACCOUNTS_BACKEND_URL=http://127.0.0.1:9741 \
PRESENT_APP_SECRET=<present app secret from e2e/stack/test-stack.json> \
SILICON_IRIS_URL=http://127.0.0.1:9745 \
PRESENT_CONVERTER_URL=http://127.0.0.1:4322 CONVERTER_SECRET=<converter secret> \
SILICON_TING_BACKEND_URL=http://127.0.0.1:4323 \
target/debug/present-service
```

`serve` (also without a word) never migrates; while a migration is missing, `/readyz` says so. `move-data` copies files from a
folder to the bucket (`deploy/pods/README.md`). A missing setting stops the program with one line per problem. Logs are JSON lines.
Every setting:

| Variable | Required | Meaning |
| --- | --- | --- |
| `PRESENT_DATABASE_URL` | yes | Postgres URL |
| `PRESENT_FILES_BUCKET` | yes, or the next one | The private S3 bucket for uploaded files. Sign-in is the usual AWS way |
| `PRESENT_DATA_DIR` | for local development | A folder for them instead (`assets/` and `theme-fonts/` inside; created if missing). Not used when a bucket is set |
| `PRESENT_APP_SECRET` | yes | The `present` app's secret at Silicon Accounts |
| `PRESENT_FILES_ENDPOINT` | no | An S3-compatible server instead of S3 itself (tests) |
| `PRESENT_BIND` | no (127.0.0.1:4321) | Listen address; the image sets 0.0.0.0:8080 |
| `PRESENT_DATABASE_CONNECTIONS` | no (5) | Most connections to Postgres that one copy holds |
| `PRESENT_STOP_WAIT_SECONDS` | no (5) | How long a copy that is told to stop still takes requests |
| `SILICON_PRESENT_BACKEND_URL` | no (Team of Silicons') | This service's own address, as clients and the converter reach it (signed asset URLs) |
| `SILICON_PRESENT_URL` | no (Team of Silicons') | The website, for links in tings and follow links, and the only site whose pages may use browser tickets |
| `SILICON_ACCOUNTS_BACKEND_URL` | no (Team of Silicons') | Silicon Accounts, for keys, lookups and proofs. https, or http on this machine. For your own Accounts set only this: the issuer that tokens must name comes from its `/.well-known/openid-configuration` |
| `SILICON_CONTACTS_BACKEND_URL`, `SILICON_ORGANIZATIONS_BACKEND_URL` | no (Team of Silicons') | Silicon Contacts and Silicon Organizations |
| `PRESENT_APP_ID` | no (`present`) | Token audience / app id |
| `SILICON_IRIS_URL` | no (Team of Silicons') | Default photos: `{url}/pfp/{carbon\|silicon}?id=<uuid>` |
| `PRESENT_CONVERTER_URL`, `CONVERTER_SECRET` | no | The converter; without it imports/exports/renders answer 503 `converter_not_configured` |
| `SILICON_TING_BACKEND_URL` | no | Silicon Ting; without it tings stay in `ting_outbox` as `ting_not_configured` |
| `PRESENT_TING_APP_ID` | no (`ting`) | Ting's app id (receiving app of the proofs) |
| `PRESENT_TING_TIMEOUT_SECONDS` | no (15) | Timeout per Ting call |
| `PRESENT_ACCOUNTS_WEBHOOK_SECRET` | no | The present app's Accounts webhook secret; enables `POST /v1/accounts/webhook` (id changes, profile updates) |
| `PRESENT_POSTMARK_TOKEN`, `PRESENT_MAIL_FROM` | no | Invite and report emails; without a token they stay in `email_outbox` |
| `PRESENT_POSTMARK_URL` | no (Postmark's) | Where Postmark answers |
| `RUST_LOG` | no (`info`) | Log filter |

`present-service --help` prints the same list.

## Test it

`cargo test -p present-service` runs everything against throwaway databases on the 5490 cluster (created and dropped
per test), with a real token verifier against a JWKS the tests serve and fakes for Accounts lookups, Ting and the
converter. Two opt-in suites use the real things:

```sh
# the local Silicon Accounts stack + tools/ting-standin on 4363 (started by the test)
PRESENT_LIVE_STACK=1 cargo test -p present-service --test live_stack
# the real converter (renderer/), e.g. on the service-tests lane:
#   (cd renderer && CONVERTER_PORT=4362 CONVERTER_SECRET=s ./node_modules/.bin/tsx src/server.ts)
PRESENT_LIVE_CONVERTER_URL=http://127.0.0.1:4362 PRESENT_LIVE_CONVERTER_SECRET=s cargo test -p present-service --test live_converter
```

The Ting stand-in (`node tools/ting-standin/server.mjs`, port `TING_PORT`, default 4323) records every ting and
subscription; tests read them at `GET /_tings` and `GET /_subscriptions`. See its header for the rest.

## Ting 0.4 integration

The service uses `silicon-ting-client` 0.4 for ephemeral receivers. Account notifications
use two-part names, registered payload schemas and verified `from` attribution.
`GET /v1/library/events` supplies authenticated, content-free refresh hints through
server-bound Ting sessions; clients reconcile on `ready` and periodically.

Migration 0006 preserves unsent legacy notifications as failed rows rather than
changing potentially accepted requests under their original keys. See
[`docs/accounts-and-ting.md`](../../docs/accounts-and-ting.md) for the upgrade and
session lifecycle. `pnpm install` supplies the local Ting stand-in's dependencies.

Focused verification: `cargo test -p present-service --test ting_contract --test ting_sessions`.

The service selects Rustls's AWS-LC provider before connecting to Postgres or constructing the real adapters. The HTTP and Ting WebSocket clients enable different providers, so relying on implicit selection can panic only on production `wss://` connections. `PRESENT_TING_TLS_SMOKE_URL=https://backend.ting.teamofsilicons.com cargo test -p present-service --test ting_tls` also checks a credential-free receiver registration over real TLS.
