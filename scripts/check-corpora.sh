#!/usr/bin/env bash
# Cross-corpus per-error-code regression gate.
#
# Runs `reincarnate check` against every corpus listed in the baselines file
# and compares the resulting per-error-code counts (not just the total)
# against a committed baseline. Exits nonzero if ANY code's count increased
# on ANY corpus, or if any corpus fails to produce a parseable result
# (crash/panic). Aggregate-only comparisons hide regressions that cancel
# out across corpora or across codes within one corpus — this is why the
# comparison is per-code, per-corpus.
#
# Usage:
#   scripts/check-corpora.sh            # measure and compare against baseline
#   scripts/check-corpora.sh --update   # measure and rewrite the baseline file
#
# The nix env here has no `jq`, so results are parsed from the plain-text
# `check` stdout with awk, and the baseline file is a plain sortable text
# format (scripts/corpus-baselines.txt), not JSON.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BASELINES_FILE="${BASELINES_FILE:-$SCRIPT_DIR/corpus-baselines.txt}"

UPDATE=0
for arg in "$@"; do
  case "$arg" in
    --update) UPDATE=1 ;;
    *)
      echo "unknown argument: $arg" >&2
      echo "usage: $0 [--update]" >&2
      exit 2
      ;;
  esac
done

if [[ ! -f "$BASELINES_FILE" ]]; then
  echo "baselines file not found: $BASELINES_FILE" >&2
  exit 2
fi

# ---------------------------------------------------------------------------
# Load corpus list (name -> manifest path) from the baselines file.
# ---------------------------------------------------------------------------

CORPUS_NAMES=()
declare -A CORPUS_MANIFEST=()

while read -r kind name manifest; do
  [[ "$kind" == "CORPUS" ]] || continue
  # Expand a leading ~ (baselines file must not hardcode $HOME).
  manifest="${manifest/#\~/$HOME}"
  CORPUS_NAMES+=("$name")
  CORPUS_MANIFEST["$name"]="$manifest"
done < <(grep -E '^CORPUS[[:space:]]' "$BASELINES_FILE")

if [[ "${#CORPUS_NAMES[@]}" -eq 0 ]]; then
  echo "no CORPUS entries found in $BASELINES_FILE" >&2
  exit 2
fi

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

# ---------------------------------------------------------------------------
# Load baseline counts: BASELINE["$name|$code"] = count.
# ---------------------------------------------------------------------------

declare -A BASELINE=()
while read -r name code count; do
  [[ "$name" == "CORPUS" ]] && continue
  [[ -z "$name" ]] && continue
  BASELINE["$name|$code"]="$count"
done < <(grep -vE '^(#|CORPUS[[:space:]]|[[:space:]]*$)' "$BASELINES_FILE")

# ---------------------------------------------------------------------------
# Run each corpus, parse per-code counts + total from stdout.
# ---------------------------------------------------------------------------

WORKDIR="$(mktemp -d)"
PRESERVE_WORKDIR=0
trap '[[ "$PRESERVE_WORKDIR" -eq 0 ]] && rm -rf "$WORKDIR" || echo "kept run output in $WORKDIR" >&2' EXIT

declare -A CURRENT=()   # CURRENT["$name|$code"] = count
declare -A HAS_RESULT=() # HAS_RESULT["$name"] = 1 if the run produced a parseable summary
FAILED_CORPORA=()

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

  # A successful (or expected-nonzero, i.e. "errors found") run always prints
  # either a "Total: N error(s), ..." line or "No errors." for the target's
  # summary. Absence of both, regardless of exit code, means the run crashed
  # or bailed before producing a summary (e.g. a panic) — treat as failure.
  if ! grep -qE '^(Total: [0-9]+ error|No errors\.)' "$stdout_file"; then
    echo "    FAILED to produce a check summary (exit $exit_code) — see $stderr_file" >&2
    tail -n 20 "$stderr_file" >&2
    FAILED_CORPORA+=("$name")
    PRESERVE_WORKDIR=1
    continue
  fi

  warn_count=0
  while read -r code count; do
    [[ -z "$code" ]] && continue
    if [[ "$code" == "__WARNINGS__" ]]; then
      warn_count="$count"
      continue
    fi
    CURRENT["$name|$code"]="$count"
  done < <(awk '
    /^Total: [0-9]+ error/ {
      split($0, a, " ");
      totalsum += a[2] + 0;
      # "Total: N error(s), M warning(s)" — warnings also land in the
      # per-code section, but not in the error total.
      warnsum += a[4] + 0;
      next
    }
    /^No errors\.$/ { next }
    /^By error code:/ { incode = 1; next }
    /^By message/ { incode = 0; next }
    incode == 1 {
      line = $0;
      gsub(/^[ \t]+/, "", line);
      if (line ~ /^[0-9]+[ \t]+[A-Za-z0-9_]+$/) {
        n = line; sub(/[ \t]+.*/, "", n);
        c = line; sub(/^[0-9]+[ \t]+/, "", c);
        codes[c] += (n + 0);
      }
    }
    END {
      print "TOTAL", totalsum;
      print "__WARNINGS__", warnsum;
      for (c in codes) print c, codes[c];
    }
  ' "$stdout_file")

  # Parser self-check: the sum of parsed per-code counts must equal the
  # parsed total (errors + warnings — warnings appear in the per-code
  # section but not in the error total). If the CLI's output format ever
  # drifts, the per-code regex silently stops matching, every count
  # defaults to 0, and all deltas go negative — a false "pure improvement"
  # PASS, the exact failure mode this script exists to prevent. Fail loud
  # instead.
  code_sum=0
  for key in "${!CURRENT[@]}"; do
    [[ "$key" == "$name|"* ]] || continue
    [[ "$key" == "$name|TOTAL" ]] && continue
    code_sum=$((code_sum + CURRENT[$key]))
  done
  expected=$(( ${CURRENT["$name|TOTAL"]:-0} + warn_count ))
  if [[ "$code_sum" -ne "$expected" ]]; then
    echo "    PARSE MISMATCH: per-code sum ($code_sum) != total+warnings ($expected) — CLI output format may have drifted; see $stdout_file" >&2
    FAILED_CORPORA+=("$name")
    PRESERVE_WORKDIR=1
    # Drop this corpus's parsed counts — they are not trustworthy.
    for key in "${!CURRENT[@]}"; do
      [[ "$key" == "$name|"* ]] && unset 'CURRENT[$key]'
    done
    continue
  fi

  HAS_RESULT["$name"]=1
  echo "    total: ${CURRENT["$name|TOTAL"]:-0}" >&2
done

# ---------------------------------------------------------------------------
# --update: rewrite the baselines file with current counts and exit.
# ---------------------------------------------------------------------------

if [[ "$UPDATE" -eq 1 ]]; then
  if [[ "${#FAILED_CORPORA[@]}" -gt 0 ]]; then
    echo "" >&2
    echo "refusing to update baselines: corpora failed to run: ${FAILED_CORPORA[*]}" >&2
    exit 1
  fi

  tmp_file="$WORKDIR/new-baselines.txt"
  {
    # Preserve everything up to and including the CORPUS lines / header comments.
    awk '
      /^CORPUS[[:space:]]/ { print; next }
      /^[[:space:]]*$/ { print; next }
      /^#/ { print; next }
      { exit }
    ' "$BASELINES_FILE"
    for name in "${CORPUS_NAMES[@]}"; do
      for key in "${!CURRENT[@]}"; do
        [[ "$key" == "$name|"* ]] || continue
        code="${key#"$name|"}"
        echo "$name $code ${CURRENT[$key]}"
      done | sort -k2,2
    done
  } >"$tmp_file"

  echo ""
  echo "=== changes ==="
  diff -u "$BASELINES_FILE" "$tmp_file" || true
  cp "$tmp_file" "$BASELINES_FILE"
  echo ""
  echo "baselines updated: $BASELINES_FILE"
  exit 0
fi

# ---------------------------------------------------------------------------
# Compare current vs. baseline, per code, per corpus.
# ---------------------------------------------------------------------------

regression=0
echo ""
echo "=== per-corpus deltas (code | baseline | current | delta) ==="

for name in "${CORPUS_NAMES[@]}"; do
  echo ""
  echo "-- $name --"

  if [[ -z "${HAS_RESULT[$name]:-}" ]]; then
    echo "   FAILED TO RUN"
    continue
  fi

  # Union of codes seen in baseline and current for this corpus.
  codes=()
  for key in "${!BASELINE[@]}"; do
    [[ "$key" == "$name|"* ]] || continue
    codes+=("${key#"$name|"}")
  done
  for key in "${!CURRENT[@]}"; do
    [[ "$key" == "$name|"* ]] || continue
    codes+=("${key#"$name|"}")
  done
  # Dedup + sort, TOTAL last.
  mapfile -t codes < <(printf '%s\n' "${codes[@]}" | sort -u | grep -v '^TOTAL$')
  codes+=("TOTAL")

  any_delta=0
  for code in "${codes[@]}"; do
    base="${BASELINE["$name|$code"]:-0}"
    cur="${CURRENT["$name|$code"]:-0}"
    delta=$((cur - base))
    if [[ "$delta" -ne 0 ]]; then
      any_delta=1
      marker=""
      if [[ "$code" != "TOTAL" && "$delta" -gt 0 ]]; then
        marker="  <- REGRESSION"
        regression=1
      fi
      printf '   %-10s %8s %8s %+8d%s\n' "$code" "$base" "$cur" "$delta" "$marker"
    fi
  done
  if [[ "$any_delta" -eq 0 ]]; then
    echo "   (no change)"
  fi
done

echo ""
if [[ "${#FAILED_CORPORA[@]}" -gt 0 ]]; then
  echo "RESULT: FAIL — corpora failed to run: ${FAILED_CORPORA[*]}"
  regression=1
fi

if [[ "$regression" -eq 1 ]]; then
  echo "RESULT: FAIL — per-code regression(s) detected (see '<- REGRESSION' lines above), or a corpus failed to run."
  exit 1
fi

echo "RESULT: PASS — no per-code regressions across ${#CORPUS_NAMES[@]} corpora."
exit 0
