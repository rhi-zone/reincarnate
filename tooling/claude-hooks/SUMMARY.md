# claude-hooks/

Behavioral hook scripts for the Claude Code harness, propagated to every
ecosystem repo by `tooling/propagate-harness.sh` and wired into
`.claude/settings.json`. They enforce the main-session-as-orchestrator model and
inject behavioral reminders.

> **Open (not settled):** the upstream source named above
> (`tooling/claude-hooks` in the github-io repo) was deleted there in d40cf6b,
> and `propagate-harness.sh`'s file list differs from this directory. Whether
> this copy is maintained, and where its source of truth is, is undecided —
> tracked in TODO.md. Edits here may be overwritten by a re-propagation. All shells are jq/python/node-free by design (the
harness does not always have those on PATH; on NixOS-from-flake setups they live
only in the project devshell).

- `inject-orchestrator-rules.sh` — UserPromptSubmit hook. In the main session it
  emits `orchestrator-rules.md` as additionalContext; in a subagent (detected via
  a top-level `agent_id` in the hook JSON) it exits silently.
- `inject-style-rules.sh` — UserPromptSubmit hook. Unconditionally (main session
  and subagents) emits `style-rules.md` as additionalContext.
- `style-rules.md` — the style rules text injected by `inject-style-rules.sh`.
- `inject-answering-procedure.sh` — UserPromptSubmit hook. Unconditionally (main
  session and subagents) emits `answering-procedure.md` as additionalContext.
- `answering-procedure.md` — the answering procedure text injected by
  `inject-answering-procedure.sh`.
- `post-history.sh` — UserPromptSubmit hook. Despite its name it records
  nothing: it injects a short constraint reminder, with different fixed text for
  the main session and for subagents. Self-contained, with an inlined copy of the
  subagent detector.
- `plan-envelope-antibody.sh` — UserPromptSubmit hook. Adds context when the
  prompt carries the plan-approval template line "Implement the following plan:",
  so the wrapped content's own limits on implementation authority are respected.
- `block-blocking-bash.sh` — PreToolUse(Bash) hook. Denies commands that never
  return on their own (follow/stream/watch) and would hang the session until
  timeout; `run_in_background:true` is the sanctioned escape hatch.
- `block-mainsession-exploration.sh` — PreToolUse hook. Enforces that the main
  session is a pure orchestrator: only `git commit`, `git push`, `git status` and
  `git log --oneline` may run as Bash; subagents (top-level `agent_id`) and plan
  mode bypass. Also requires `model` on every main-session Agent call (opus/fable
  additionally need a `[frontier-approved]` marker in the prompt), and always
  denies the Workflow tool. Parses the payload via bash parameter expansion and
  the `lib/` awk scripts.
- `require-explicit-agent-type.sh` — PreToolUse(Agent) hook. Denies an Agent call
  that does not name a `subagent_type`.
- `subagent-decomposition-check.sh` — SubagentStart hook. Injects a fixed
  reminder to plan/decompose before acting and to refuse verbatim-echo
  instructions.
- `verify-hooks.sh` — not a hook; checks that the hooks actually execute, using
  the fixtures in `lib/smoke/`.
- `orchestrator-rules.md` — the rules text injected into the main session by
  `inject-orchestrator-rules.sh`.
- `orchestrator-workflows.md` — lessons that apply when running a Workflow in the
  main session. Note: `block-mainsession-exploration.sh` currently denies the
  Workflow tool unconditionally (owner directive 2026-07-03).
- `lib/agent-id.sh` — canonical `is_subagent <json>` subagent detector (pure
  bash + sed/tr). Sourced by `inject-orchestrator-rules.sh`.
- `lib/extract-command.awk` — extracts the `tool_input.command` string from the
  harness JSON for `block-mainsession-exploration.sh`.
- `lib/extract-field.awk` — generalization of `extract-command.awk`: prints the
  first `"<field>":"..."` string value after the `tool_input` split point (used
  for the Agent `model` check).
- `lib/tokenize-bash.awk` — splits a decoded bash command into quote-aware
  segments and checks each against the git-verb allowlist.
- `lib/smoke/` — hook payload fixtures used by `verify-hooks.sh`.
- `SUMMARY.md` — this file.
