#!/usr/bin/env bash
# All tests of the finished images, in one command. It ends with 0 only when every one of them passed.
#
#   deploy/pods/test.sh IMAGE    without IMAGE it builds one first
#
# With CONVERTER_IMAGE it tests the converter's image too. GitHub always sets it, before a merge and before going live.
# The Rust tests need the source code, not an image: they are a job of their own in .github/workflows/backend.yml.
set -euo pipefail
cd "$(dirname "$0")/../.."
log=$(mktemp)
ended() {
  status=$?
  # GitHub shows a line with ::error:: next to the job, so nobody has to open its log.
  if [ "$status" -ne 0 ] && [ "${GITHUB_ACTIONS:-}" = true ]; then
    why=$({ grep -aE -A4 'panicked at|^error|FAILED|AssertionError' "$log" | tail -n 40; echo ...; tail -n 12 "$log"; } |
      sed 's/\x1b\[[0-9;]*m//g; s/%/%25/g' | awk '{ printf "%s%%0A", $0 }')
    echo "::error::$why"
  fi
  rm -f "$log"
  exit "$status"
}
trap ended EXIT
{
  deploy/pods/two-copies.sh "$@"
  if [ -n "${CONVERTER_IMAGE:-}" ]; then
    echo "== the converter's image"
    deploy/converter/check.sh "$CONVERTER_IMAGE"
  else
    echo "The converter's image was not tested, because CONVERTER_IMAGE is not set. deploy/converter/check.sh builds and tests it."
  fi
} 2>&1 | tee "$log"
