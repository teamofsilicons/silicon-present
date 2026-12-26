#!/usr/bin/env bash
# The two copies test: Postgres, an S3 server, `migrate`, and two copies of the image with a read-only disk, 256 MB of
# memory and no rights. Needs only Docker. Everything it starts is called present-pods-* and is removed at the end, also
# after a failure; nothing gets a port on this computer. See deploy/pods/README.md.
#
#   deploy/pods/two-copies.sh           build the image and test it
#   IMAGE=name deploy/pods/two-copies.sh  test an image that is there already
set -euo pipefail
cd "$(dirname "$0")/../.."
P=present-pods
ALL=("$P-one" "$P-two" "$P-old" "$P-job" "$P-s3" "$P-pg" "$P-net")

cleanup() {
  status=$?
  trap - EXIT
  if [ "$status" -ne 0 ]; then
    for c in "$P-one" "$P-two" "$P-old"; do echo "--- last lines of $c"; docker logs --tail 15 "$c" 2>&1 || true; done
  fi
  docker rm -fv "${ALL[@]}" >/dev/null 2>&1 || true
  docker volume rm "$P-old" >/dev/null 2>&1 || true
  [ "$status" -eq 0 ] && echo "PASSED, except point 2, which was not tested" || echo "FAILED"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
docker rm -fv "${ALL[@]}" >/dev/null 2>&1 || true
docker volume rm "$P-old" >/dev/null 2>&1 || true

if [ -z "${IMAGE:-}" ]; then
  IMAGE=$P-image
  echo "== build"
  docker build -q -t "$IMAGE" . >/dev/null
fi

echo "== start"
# The stand-in for Accounts and Postmark. Every other container shares its network, so all addresses are 127.0.0.1: the
# server accepts plain HTTP for sign-ins only there, and the test doesn't get around that.
docker create --name "$P-net" node:22-alpine node /test/standin.mjs >/dev/null
docker cp deploy/pods/two-copies "$P-net:/test" >/dev/null 2>&1
docker start "$P-net" >/dev/null
net=(--network "container:$P-net")
check() { docker exec "$P-net" node /test/checks.mjs "$@"; }
docker run -d --name "$P-pg" "${net[@]}" -e POSTGRES_USER=present -e POSTGRES_HOST_AUTH_METHOD=trust postgres:17-alpine >/dev/null
docker run -d --name "$P-s3" "${net[@]}" adobe/s3mock:latest >/dev/null
for _ in $(seq 60); do docker exec "$P-pg" pg_isready -q -h 127.0.0.1 -U present && break; sleep 1; done
docker exec "$P-pg" createdb -h 127.0.0.1 -U present old
check bucket present-files present-moved

settings=(
  -e AWS_ACCESS_KEY_ID=test -e AWS_SECRET_ACCESS_KEY=test -e AWS_REGION=us-east-1 -e PRESENT_FILES_ENDPOINT=http://127.0.0.1:9090
  -e PRESENT_APP_SECRET=sa_app_test -e PRESENT_POSTMARK_TOKEN=test -e PRESENT_POSTMARK_URL=http://127.0.0.1:9740
  -e SILICON_ACCOUNTS_BACKEND_URL=http://127.0.0.1:9740 -e SILICON_CONTACTS_BACKEND_URL=http://127.0.0.1:9740
  -e SILICON_ORGANIZATIONS_BACKEND_URL=http://127.0.0.1:9740 -e SILICON_IRIS_URL=http://127.0.0.1:9740
)
# As strict as a pod: nothing can be written anywhere, not even /tmp.
box=("${net[@]}" --read-only --user 65532:65532 --cap-drop ALL --security-opt no-new-privileges --memory 256m --memory-swap 256m)
main=(-e PRESENT_DATABASE_URL=postgres://present@127.0.0.1:5432/present -e PRESENT_FILES_BUCKET=present-files)
before=(-e PRESENT_DATABASE_URL=postgres://present@127.0.0.1:5432/old)
copy() { # name port options...
  local name=$1 port=$2; shift 2
  docker run -d --name "$P-$name" "${box[@]}" "${settings[@]}" -e PRESENT_BIND="127.0.0.1:$port" -e SILICON_PRESENT_BACKEND_URL="http://127.0.0.1:$port" "$@" "$IMAGE" serve >/dev/null
}
job() { docker run --rm --name "$P-job" "${box[@]}" -e AWS_ACCESS_KEY_ID=test -e AWS_SECRET_ACCESS_KEY=test -e AWS_REGION=us-east-1 "$@"; }

echo "== migrate"
copy one 8081 "${main[@]}"
check not-ready
job "${main[@]}" "$IMAGE" migrate >/dev/null
job "${main[@]}" "$IMAGE" migrate >/dev/null
echo "  ok: migrate can run twice"
copy two 8082 "${main[@]}"
check ready 1 2
sleep 3
echo "  image: $(docker image inspect -f '{{.Size}}' "$IMAGE" | awk '{printf "%.0f MB", $1/1000000}'), memory of a copy that has nothing to do: $(docker stats --no-stream --format '{{.MemUsage}}' "$P-two")"

echo "== 1. what copy 1 saves, copy 2 can read at once"
check save
check large
echo "  memory after 512 MB: $(docker stats --no-stream --format '{{.MemUsage}}' "$P-one") and $(docker stats --no-stream --format '{{.MemUsage}}' "$P-two")"

echo "== 2. NOT TESTED: live editing"
echo "  Two people in one deck, or a presenter and a viewer, on different copies don't see each other's changes yet, and a"
echo "  browser ticket works only at the copy that made it. That needs the next step of the work (deploy/pods/README.md)."

echo "== 3. timed work happens once"
check once

echo "== 4. copy 1 is told to stop in the middle of requests"
check traffic & traffic=$!
for _ in $(seq 100); do docker exec "$P-net" test -e /tmp/now && break; sleep 0.2; done
from=$(date +%s)
docker kill -s TERM "$P-one" >/dev/null
code=$(docker wait "$P-one")
took=$(($(date +%s) - from))
wait "$traffic"
[ "$code" = 0 ] && [ "$took" -le 26 ] || { echo "  FAILED: copy 1 ended with code $code after $took s"; exit 1; }
echo "  ok: copy 1 ended by itself after $took s, with code 0"

echo "== 5. both start again with nothing kept"
docker rm -fv "$P-one" "$P-two" >/dev/null
copy one 8081 "${main[@]}"
copy two 8082 "${main[@]}"
check ready 1 2
check still

echo "== move-data, from a folder that can only be read"
docker volume create "$P-old" >/dev/null
docker run --rm --name "$P-job" -v "$P-old:/data" node:22-alpine chown 65532:65532 /data
job "${before[@]}" "$IMAGE" migrate >/dev/null
copy old 8083 "${before[@]}" -v "$P-old:/data" -e PRESENT_DATA_DIR=/data
check ready 3
check old
docker rm -f "$P-old" >/dev/null
fingerprint() { docker run --rm --name "$P-job" -v "$P-old:/data:ro" node:22-alpine sh -c 'cd /data && find . -type f -exec sha256sum {} + | sort | sha256sum'; }
folder=$(fingerprint)
move=("${before[@]}" -v "$P-old:/data:ro" -e PRESENT_DATA_DIR=/data -e PRESENT_FILES_BUCKET=present-moved -e PRESENT_FILES_ENDPOINT=http://127.0.0.1:9090 "$IMAGE" move-data)
job "${move[@]}" | tee /dev/stderr | grep -q '"files":3.*"copied":3'
job "${move[@]}" | grep -q '"files":3.*"copied":0'
echo "  ok: three files copied and compared; a second run copies nothing"
copy old 8083 "${before[@]}" -e PRESENT_FILES_BUCKET=present-moved
check ready 3
check moved
check spoil present-moved
if job "${move[@]}" >/dev/null; then echo "  FAILED: a changed file in the bucket was not noticed"; exit 1; fi
[ "$(fingerprint)" = "$folder" ]
echo "  ok: a changed file in the bucket stops it with an error, and the old folder is as it was"
