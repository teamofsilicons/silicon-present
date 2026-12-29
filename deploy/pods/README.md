# Present's backend as a pod

Last updated: 2026-12-29

A pod is one running copy of the backend in its own small box. Any copy can stop at any moment and nothing is lost: records are in
Postgres, uploaded files in one private S3 bucket. The website is not part of this: it belongs on Vercel. What the pod needs is in
[`../pod.yaml`](../pod.yaml), every setting in [`../../.env.example`](../../.env.example). Present runs this way since
2026-12-26. The servers before it are described in [`../README.md`](../README.md).

Two people in one deck may be connected to different copies. Postgres numbers every change, and the copies tell each other with `NOTIFY`:
"Several copies of the service" in [`../../docs/architecture.md`](../../docs/architecture.md) explains it.

**The first switch needs a short stop.** The version from before migration 10 must not run next to this one: it doesn't notice the changes
of the new copies, so edits made through it would fail. Stop it, run `migrate`, then start the pods. Later versions can run side by side.

## The three commands

| Command | What it does | Needs |
| --- | --- | --- |
| `/server serve` (also without a word) | Runs the backend. Never changes the database's tables | All settings |
| `/server migrate` | Brings the database up to this version. Run it once before each update, not in every copy | `PRESENT_DATABASE_URL` |
| `/server move-data` | Copies the uploaded files from the old folder to the bucket and compares each one | `PRESENT_DATABASE_URL`, `PRESENT_DATA_DIR`, `PRESENT_FILES_BUCKET` |

- `GET /healthz` and `GET /health`: the program runs, `ok`. They ask nobody.
- `GET /readyz`: it can work. It asks only Postgres. 503 comes with a reason: `database_unreachable`, `migrations_missing` or `stopping`.

## Stopping

On `SIGTERM` a copy says 503 at `/readyz`, ends all event streams, and takes no new email or notification to send. For 5 more seconds
(`PRESENT_STOP_WAIT_SECONDS`) it still answers requests, because the load balancer needs a moment to notice. Then it closes its door,
finishes what runs, and exits. After 25 seconds it exits in any case. Pages connect again by themselves after a random 0.2 to 2 seconds, and
wait longer after each failure.

## Moving the files

1. Start with the database moved already: the tables say which files there must be.
2. Run `move-data`, with the old folder mounted read-only. The old service may still run.
3. Stop the old service and run it again. It copies only what is new.
4. It ends with an error at the first file that is missing or different, and names it. Every other file is copied anyway.

The command never writes to the folder or the database, and never replaces a file in the bucket. Files in the folder that no table
mentions, such as those of deleted decks, are only counted.

## Trying two copies on your own computer

```sh
deploy/pods/test.sh          # builds the image and tests it
deploy/pods/test.sh IMAGE    # tests an image that is there already
```

It needs only Docker. It starts Postgres 18 with encrypted connections, an S3 server and small stand-ins for Accounts, Postmark and the
other neighbours, and then two copies with a read-only disk, no rights and 256 MB of memory. It checks all five points of the two copies
test, a 512 MB file, every call of the API, and `move-data`. **A new route needs a check in `two-copies/calls.mjs`,** or the test fails.
How merged typing survives a copy that dies in the middle is a Rust test: `crates/present-service/tests/two_copies.rs`.

With `CONVERTER_IMAGE=...` it tests the converter's image too.

GitHub runs it for every pull request and every push to `staging` (`.github/workflows/backend.yml`), next to all other tests (`tests.yml`). A
merge of `staging` to `main` brings exactly the tested images live, then the website, as `DEPLOYS.md` in `silicon-infrastructure` explains. As long as the variable
`SILICON_DEPLOYS` isn't `on`, nothing goes live.

## What surprises people

- **Postgres must be reached directly.** No PgBouncer in transaction mode and no RDS Proxy: live editing uses `LISTEN`, which they break. One of a copy's
  five connections always listens.
- **A hanging copy can't block a deck for long.** Postgres ends a change that does nothing for 15 seconds, and nobody waits longer than 10 for one.
- **Two tables may be empty after a crash of Postgres:** who is in a deck right now, and browser tickets. Pages fill both again by themselves.
- **The pod's role needs `s3:ListBucket` on the bucket** besides reading, writing and deleting objects. Without it S3 answers "forbidden" for a file
  that doesn't exist, and Present reports a broken storage instead of a missing file. Present never lists anything.
- **Unfinished uploads.** If a copy is killed during a large upload, S3 keeps the parts that had arrived. Give the bucket a lifecycle rule that
  removes incomplete multipart uploads after a day.
- **Opening a file as a deck needs much memory.** `POST /v1/imports` hands the whole file to the converter in one JSON request, so a file of 512 MB
  needs about 2 GB for a moment. Uploading a file into a deck doesn't: it passes through in pieces of 8 MB.
- **Emails from before this version are never sent.** The worker takes only emails that have a `next_attempt_at`, and older rows have none.
- **An email can arrive twice** when a copy dies between sending it and writing that down. Postmark can't recognise a repeated request.
- **The converter is a second program with its own image** (`renderer/`, `deploy/converter/`): Node with a headless browser. Try it with
  `deploy/converter/check.sh`. It has no database and keeps nothing. Present also runs without it: leave `PRESENT_CONVERTER_URL` empty, and
  opening files, exports and pictures of slides say that they are not available yet.
- **`.ppt`, `.odp` and `.key` don't work in the pod yet.** They need LibreOffice, which must run in a box of its own because it opens files from
  strangers. The server before the cluster used bubblewrap for that, which a normal container refuses. The new box is being built in Silicon Write
  (Landlock and seccomp). Until then the converter answers 501 for these formats and never opens them unprotected.
