#!/usr/bin/env bash
# check-provenance.sh - Gate G0 provenance consistency check.
#
# Usage:
#   bash scripts/check-provenance.sh [ROOT]      validate ROOT (default: repo root)
#   bash scripts/check-provenance.sh --self-test prove the detector can fail
#
# For every [repo "URL"] in docs/upstream-references.lock it asserts:
#   (a) a commit_sha line matching ^[0-9a-f]{40}$
#   (b) an inspected_paths section with at least one path line
#   (c) THIRD-PARTY-NOTICES.md has a section for URL carrying a License: line
#       or an explicit blocked-do-not-copy status
# Exit 0 when every repo is consistent; non-zero with named VIOLATION lines.

set -u

self_test=0
root=""
for arg in "$@"; do
  case "$arg" in
    --self-test) self_test=1 ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    -*) echo "unknown flag: $arg" >&2; exit 2 ;;
    *) root="$arg" ;;
  esac
done

validate() {
  local r="$1"
  local lock="$r/docs/upstream-references.lock"
  local notices="$r/THIRD-PARTY-NOTICES.md"
  local fail=0 urls=() url block sha nblock before

  if [[ ! -f "$lock" ]]; then
    echo "VIOLATION: lock-missing: $lock" >&2
    return 1
  fi
  if [[ ! -f "$notices" ]]; then
    echo "VIOLATION: notices-missing: $notices" >&2
    return 1
  fi

  mapfile -t urls < <(grep -oE '^\[repo "[^"]+"\]' "$lock" \
                       | sed -E 's/^\[repo "([^"]+)"\]$/\1/')

  if (( ${#urls[@]} == 0 )); then
    echo "VIOLATION: lock-empty: no [repo \"...\"] entries in $lock" >&2
    return 1
  fi

  for url in "${urls[@]}"; do
    before=$fail
    block=$(awk -v h="[repo \"$url\"]" \
      '$0 == h { inb=1; next }
       inb && /^\[repo "/ { inb=0 }
       inb { print }' "$lock")

    # (a) immutable 40-hex SHA
    sha=$(printf '%s\n' "$block" \
          | grep -E '^commit_sha[[:space:]]*=' \
          | head -n1 \
          | sed -E 's/^commit_sha[[:space:]]*=[[:space:]]*//; s/["'\'']//g; s/[[:space:]]+$//')
    if [[ ! "$sha" =~ ^[0-9a-f]{40}$ ]]; then
      echo "VIOLATION: bad-sha: $url has commit_sha='${sha:-<missing>}' (need 40 lowercase hex)" >&2
      fail=$((fail+1))
    fi

    # (b) inspected paths section with >=1 path line
    if ! printf '%s\n' "$block" | grep -qE '^inspected_paths:'; then
      echo "VIOLATION: missing-inspected-paths: $url has no inspected_paths: section" >&2
      fail=$((fail+1))
    elif ! printf '%s\n' "$block" | grep -qE '^[[:space:]]{2}[^[:space:]]'; then
      echo "VIOLATION: empty-inspected-paths: $url lists no paths" >&2
      fail=$((fail+1))
    fi

    # (c) notices section with a license line or an explicit blocked status
    if ! grep -qF "## $url" "$notices"; then
      echo "VIOLATION: notices-missing-entry: $url has no '## $url' section" >&2
      fail=$((fail+1))
      continue
    fi
    nblock=$(awk -v h="## $url" \
      '$0 == h { inb=1; next }
       inb && /^## / { inb=0 }
       inb { print }' "$notices")
    if ! printf '%s\n' "$nblock" | grep -qiE 'License[[:space:]]*:' \
       && ! printf '%s\n' "$nblock" | grep -qF 'blocked-do-not-copy'; then
      echo "VIOLATION: notices-no-license-or-status: $url section has neither 'License:' nor 'blocked-do-not-copy'" >&2
      fail=$((fail+1))
    fi

    if (( fail == before )); then
      echo "OK: $url $sha"
    fi
  done

  if (( fail > 0 )); then
    echo "G0 FAIL: $fail violation(s)" >&2
    return 1
  fi
  echo "G0 PASS: ${#urls[@]} upstream repo(s) fully pinned and noticed"
  return 0
}

run_self_test() {
  local tmp rc=0
  tmp=$(mktemp -d)
  # shellcheck disable=SC2064
  trap "rm -rf '$tmp'" EXIT
  mkdir -p "$tmp/good/docs" "$tmp/missing/docs" "$tmp/badsha/docs"

  cat > "$tmp/good/docs/upstream-references.lock" <<'LOCK'
[repo "https://github.com/example/clean"]
default_branch = main
commit_sha = aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
resolved_at = 2026-01-01T00:00:00Z
resolution_method = git ls-remote
inspected_paths:
  LICENSE | MIT | Copyright (c) Example
LOCK
  cat > "$tmp/good/THIRD-PARTY-NOTICES.md" <<'N'
## https://github.com/example/clean
- License: MIT
- Status: clean
N

  # inconsistent fixture 1: section present but no License line and no blocked status
  cp "$tmp/good/docs/upstream-references.lock" "$tmp/missing/docs/"
  printf '## https://github.com/example/clean\n- Status: clean\n' > "$tmp/missing/THIRD-PARTY-NOTICES.md"

  # inconsistent fixture 2: malformed SHA (proves the (a) assertion can fail)
  sed 's/^commit_sha = .*/commit_sha = deadbeef/' \
    "$tmp/good/docs/upstream-references.lock" > "$tmp/badsha/docs/upstream-references.lock"
  cp "$tmp/good/THIRD-PARTY-NOTICES.md" "$tmp/badsha/"

  echo "[self-test] consistent fixture (expect exit 0)"
  if bash "$0" "$tmp/good" >/dev/null 2>&1; then
    echo "  PASS: exit 0"
  else
    echo "  FAIL: expected exit 0" >&2; rc=1
  fi

  echo "[self-test] missing-license fixture (expect non-zero)"
  if bash "$0" "$tmp/missing" >/dev/null 2>&1; then
    echo "  FAIL: expected non-zero, got 0" >&2; rc=1
  else
    echo "  PASS: non-zero exit"
  fi

  echo "[self-test] malformed-sha fixture (expect non-zero)"
  if bash "$0" "$tmp/badsha" >/dev/null 2>&1; then
    echo "  FAIL: expected non-zero, got 0" >&2; rc=1
  else
    echo "  PASS: non-zero exit"
  fi

  if (( rc == 0 )); then
    echo "SELF-TEST PASS: detector rejects broken fixtures and accepts a consistent one"
  else
    echo "SELF-TEST FAIL: detector did not behave as required" >&2
  fi
  return "$rc"
}

if (( self_test )); then
  run_self_test
  exit $?
fi

: "${root:=$(cd "$(dirname "$0")/.." && pwd)}"
validate "$root"
