#!/usr/bin/env bash
# Tests the converter's image as strictly as a pod: read-only disk except /tmp, no rights, 2 GB of memory. Needs only
# Docker. Everything is called present-converter-check* and is removed at the end; nothing gets a port on this computer.
set -euo pipefail
cd "$(dirname "$0")/../.."
P=present-converter-check
IMAGE=${1:-${IMAGE:-}}
cleanup() {
  status=$?
  trap - EXIT
  [ "$status" -eq 0 ] || docker logs --tail 20 "$P" 2>&1 || true
  docker rm -fv "$P" "$P-client" >/dev/null 2>&1 || true
  [ "$status" -eq 0 ] && echo "PASSED" || echo "FAILED"
  exit "$status"
}
trap cleanup EXIT
docker rm -fv "$P" "$P-client" >/dev/null 2>&1 || true
if [ -z "$IMAGE" ]; then
  IMAGE=$P-image
  echo "== build"
  built=$(docker build --progress=plain -f deploy/converter/Dockerfile -t "$IMAGE" . 2>&1) || { tail -n 25 <<<"$built"; exit 1; }
fi
docker run -d --name "$P" --read-only --tmpfs /tmp:size=1g,mode=1777 --user 65532:65532 --cap-drop ALL --security-opt no-new-privileges \
  --memory 2g --memory-swap 2g -e CONVERTER_SECRET=test "$IMAGE" >/dev/null
docker create --name "$P-client" --network "container:$P" node:24-alpine node /test/check.mjs >/dev/null
docker cp renderer/test/fixtures "$P-client:/test" >/dev/null 2>&1
docker cp deploy/converter/check.mjs "$P-client:/test/check.mjs" >/dev/null 2>&1
docker start -a "$P-client" & client=$!
until docker logs "$P-client" 2>&1 | grep 'stop me now' >/dev/null || ! kill -0 "$client" 2>/dev/null; do sleep 0.2; done
echo "  image: $(docker image inspect -f '{{.Size}}' "$IMAGE" | awk '{printf "%.0f MB", $1/1000000}'), memory: $(docker stats --no-stream --format '{{.MemUsage}}' "$P")"
from=$(date +%s)
docker kill -s TERM "$P" >/dev/null
code=$(docker wait "$P")
took=$(($(date +%s) - from))
wait "$client"
[ "$code" = 0 ] && [ "$took" -le 26 ] || { echo "  FAILED: it ended with code $code after $took s"; exit 1; }
echo "  ok: it ended by itself after $took s, with code 0"
