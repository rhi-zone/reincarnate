#!/usr/bin/env bash
# Cross-corpus error report.
#
# Runs `reincarnate check` against every corpus below and prints per-corpus
# error counts by code. Exits nonzero if any corpus reports any error, or if
# any corpus fails to produce a check summary (crash/panic). Emitted code must
# have zero errors on every corpus; there is no baseline and no delta.
#
# Usage:
#   scripts/check-corpora.sh

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

if [[ $# -gt 0 ]]; then
  echo "unknown argument: $1" >&2
  echo "usage: $0" >&2
  exit 2
fi

# name -> manifest path (~ is expanded below).
CORPORA=(
  "deadestate ~/reincarnate/gamemaker/deadestate/reincarnate.json"
  "bounty ~/reincarnate/gamemaker/bounty/reincarnate.json"
  "undertale ~/reincarnate/gamemaker/undertale/reincarnate.json"
  "dol ~/reincarnate/twine/dol/reincarnate.json"
  "flashcc ~/reincarnate/flash/cc/reincarnate.json"
)

CORPUS_NAMES=()
declare -A CORPUS_MANIFEST=()
for entry in "${CORPORA[@]}"; do
  read -r name manifest <<<"$entry"
  CORPUS_NAMES+=("$name")
  CORPUS_MANIFEST["$name"]="${manifest/#\~/$HOME}"
done

# Verify every manifest exists up front — fail fast with a clear message.
missing=0
for name in "${CORPUS_NAMES[@]}"; do
  manifest="${CORPUS_MANIFEST[$name]}"
  if [[ ! -f "$manifest" ]]; then
    echo "corpus '$name': manifest not found: $manifest" >&2
    missing=1
  fi
done
if [[ "$missing" -eq 1 ]]; then
  exit 2
fi

WORKDIR="$(mktemp -d)"
PRESERVE_WORKDIR=0
trap '[[ "$PRESERVE_WORKDIR" -eq 0 ]] && rm -rf "$WORKDIR" || echo "kept run output in $WORKDIR" >&2' EXIT

FAILED_CORPORA=()  # crashed / no summary
ERROR_CORPORA=()   # produced a summary with errors

total_count="${#CORPUS_NAMES[@]}"
i=0
for name in "${CORPUS_NAMES[@]}"; do
  i=$((i + 1))
  manifest="${CORPUS_MANIFEST[$name]}"
  echo "==> [$i/$total_count] $name ($manifest)" >&2

  stdout_file="$WORKDIR/$name.stdout"
  stderr_file="$WORKDIR/$name.stderr"

  (
    cd "$REPO_ROOT" && \
    cargo run -q -p reincarnate-cli -- check --manifest "$manifest" --examples=0
  ) >"$stdout_file" 2>"$stderr_file"
  exit_code=$?

  # A completed run always prints either a "Total: N error(s), ..." line or
  # "No errors." Absence of both, regardless of exit code, means the run
  # crashed or bailed before producing a summary (e.g. a panic).
  if ! grep -qE '^(Total: [0-9]+ error|No errors\.)' "$stdout_file"; then
    echo "    FAILED to produce a check summary (exit $exit_code) — see $stderr_file" >&2
    tail -n 20 "$stderr_file" >&2
    FAILED_CORPORA+=("$name")
    PRESERVE_WORKDIR=1
    continue
  fi

  errors="$(awk '/^Total: [0-9]+ error/ { split($0, a, " "); s += a[2] + 0 } END { print s + 0 }' "$stdout_file")"

  echo ""
  echo "-- $name: $errors error(s) --"
  # Per-code counts exactly as `check` prints them.
  awk '
    /^By error code:/ { incode = 1; next }
    /^By message/ { incode = 0; next }
    incode == 1 && NF { print }
  ' "$stdout_file"

  if [[ "$errors" -gt 0 ]]; then
    ERROR_CORPORA+=("$name")
  fi
done

echo ""
status=0
if [[ "${#FAILED_CORPORA[@]}" -gt 0 ]]; then
  echo "FAIL — corpora failed to run: ${FAILED_CORPORA[*]}"
  status=1
fi
if [[ "${#ERROR_CORPORA[@]}" -gt 0 ]]; then
  echo "FAIL — corpora with errors: ${ERROR_CORPORA[*]}"
  status=1
fi
if [[ "$status" -eq 0 ]]; then
  echo "PASS — zero errors across ${#CORPUS_NAMES[@]} corpora."
fi
exit "$status"
