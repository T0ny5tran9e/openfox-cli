#!/bin/sh
# Test-only PATH shim: injects --standalone into `run` invocations so the
# unmodified OpenFox adapter exercises the documented v2 CI invocation
# (private server) inside the polar Docker run. All other argv (probes
# such as --version/--help) pass through unchanged. Never shipped.
REAL=/root/.opencode/bin/opencode
if [ "$1" = "run" ]; then
  shift
  exec "$REAL" run --standalone "$@"
fi
exec "$REAL" "$@"
