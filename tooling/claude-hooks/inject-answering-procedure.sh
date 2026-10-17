#!/usr/bin/env bash
# UserPromptSubmit hook — inject the answering procedure into every prompt.
#
# Like inject-style-rules.sh, this fires unconditionally (main session AND
# subagents): the procedure governs how any response is formed.
#
# cat answering-procedure.md to stdout so the harness includes it as
# additionalContext for the prompt.
#
# No jq, python, or node — pure bash (matches the other hooks' pattern).

set -euo pipefail

dir="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"

cat "$dir/answering-procedure.md"
