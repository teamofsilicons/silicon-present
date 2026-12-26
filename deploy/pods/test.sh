#!/usr/bin/env bash
# All tests of the finished backend image, in one command. It ends with 0 only when every one of them passed.
#
#   deploy/pods/test.sh IMAGE    without IMAGE it builds one first
exec "$(dirname "$0")/two-copies.sh" "$@"
