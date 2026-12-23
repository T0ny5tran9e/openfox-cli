#!/usr/bin/env bash
# Exact OpenFox Mode B invocation against the pinned binary in the image.
# Env knobs:
#   OPENFOX_MODEL   provider/model forwarded as --model <value> (required)
#   EXTRA_ARGS      extra argv inserted after `run`, before --format
#                   (variants: "--standalone", "--standalone --archived",
#                    "--standalone --auto --archived")
#   PROMPT_MODE     "exact" (default, transport test, no tools)
#                   "tools" (permission test: harmless `ls` via shell tool)
#   RESULTS_DIR     if set and writable, raw outputs are copied there
#   PERMISSIONS     "readonly" installs /opt/permissions.json as the user
#                   config: deny-all, allow read/glob/grep only (no ask waits)
#   TIMEOUT_SECS    outer timeout for the run (default 180)
set -euo pipefail

if [ "${PERMISSIONS:-}" = "readonly" ]; then
  mkdir -p ~/.config/opencode
  cp /opt/permissions.json ~/.config/opencode/opencode.json
  echo "=== READONLY PERMISSIONS INSTALLED ==="
  cat ~/.config/opencode/opencode.json
fi

echo "=== AUTH LIST (triggers legacy auth.json -> SQLite migration) ==="
timeout 30s opencode auth list || true

echo "=== VERSION ==="
opencode --version
if [ -n "${OPENCODE_VERSION:-}" ]; then
  actual="$(opencode --version | tr -d '\r' | awk '{print $NF}' | sed 's/^v//')"
  if [ "$actual" != "$OPENCODE_VERSION" ]; then
    echo "VERSION MISMATCH: expected $OPENCODE_VERSION got $actual" >&2
    exit 42
  fi
fi

echo "=== RUN HELP ==="
opencode run --help || true

case "${PROMPT_MODE:-exact}" in
  exact)
    cat > /tmp/prompt.txt <<'PROMPT'
You are testing a headless coding agent integration.

Do not edit files.
Do not execute shell commands.
Do not use tools.

Return exactly this text and nothing else:

OPENFOX_V2_TEXT_EVENT_OK
PROMPT
    ;;
  tools)
    cat > /tmp/prompt.txt <<'PROMPT'
You are testing a headless coding agent integration in a disposable container.

Use your shell tool to list the files in the current working directory.
After the tool call, return exactly this text and nothing else:

OPENFOX_V2_TOOLS_OK
PROMPT
    ;;
  *)
    echo "unknown PROMPT_MODE: ${PROMPT_MODE}" >&2
    exit 41
    ;;
esac

echo "=== INVOCATION ==="
echo "opencode run ${EXTRA_ARGS:-} --format json --model ${OPENFOX_MODEL:-<unset>}"

start="$(date +%s)"
set +e
# EXTRA_ARGS is intentionally unquoted: it carries multiple flags.
# shellcheck disable=SC2086
timeout --signal=TERM --kill-after=10s "${TIMEOUT_SECS:-180}s" \
  opencode run ${EXTRA_ARGS:-} --format json --model "$OPENFOX_MODEL" \
  < /tmp/prompt.txt \
  > /tmp/openfox-exact.jsonl \
  2> /tmp/openfox-exact.stderr
status=$?
set -e
end="$(date +%s)"

echo "Exit status: $status"
echo "Duration seconds: $((end - start))"

if [ "$status" -eq 124 ] || [ "$status" -eq 137 ]; then
  echo "=== TIMEOUT DIAGNOSTICS ==="
  timeout 15s opencode service status || true
  echo "--- server log (role=server, tail) ---"
  grep -a "role=server" ~/.local/share/opencode/log/opencode.log 2>/dev/null | tail -20 || true
  echo "--- server log (tail) ---"
  tail -20 ~/.local/share/opencode/log/opencode.log 2>/dev/null || true
fi
echo "=== STDERR ==="
cat /tmp/openfox-exact.stderr

echo "=== RAW JSONL ==="
cat /tmp/openfox-exact.jsonl

echo "=== EVENT TYPES ==="
jq -r '.type // "NO_TYPE"' /tmp/openfox-exact.jsonl 2>/dev/null || true

echo "=== TEXT EVENT SHAPES ==="
jq -c 'select(.type == "text") |
  {type, part_type: .part.type, text_type: (.part.text | type), text: .part.text}' \
  /tmp/openfox-exact.jsonl 2>/dev/null || true

echo "=== STEP FINISH EVENTS ==="
jq -c 'select(.type == "step_finish") | .part' \
  /tmp/openfox-exact.jsonl 2>/dev/null || true

echo "=== MARKER PRESENT ==="
if grep -q "OPENFOX_V2_TEXT_EVENT_OK\|OPENFOX_V2_TOOLS_OK" /tmp/openfox-exact.jsonl; then
  echo "yes"
else
  echo "no"
fi

if [ -n "${RESULTS_DIR:-}" ]; then
  mkdir -p "$RESULTS_DIR" 2>/dev/null || true
  cp /tmp/openfox-exact.jsonl "$RESULTS_DIR/openfox-exact.jsonl" 2>/dev/null || true
  cp /tmp/openfox-exact.stderr "$RESULTS_DIR/openfox-exact.stderr" 2>/dev/null || true
  cp /tmp/prompt.txt "$RESULTS_DIR/prompt.txt" 2>/dev/null || true
fi

exit "$status"
