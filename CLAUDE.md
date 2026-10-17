# CLAUDE.md

## Quality

- Never suggest bundling an existing interpreter (inkjs, Parchment, renpyweb, libqsp-WASM).
- Emitted code is measured against handwritten code. Runtime name lookup where a direct call is possible, `unknown` where a concrete type is inferrable, or any other indirection a human would never write is a defect. Closing the gap is higher priority than adding features.
- TS error counts are not a goal. A change that reduces errors by widening a type, guessing at correct behavior, or silencing a diagnostic is a regression. The only valid reason to make a change is that it is correct.
- `Type::Value` is the honest type of a value whose producers are genuinely dynamic (e.g. `json_parse`, code outside the analysed program declared as returning anything). An untyped variable or a `*`/`Object` annotation is not itself dynamic: its type is what inference recovers from all the evidence (`docs/design/type-inference.md`). `Value` counts as a resolved type by design (a terminal/top type, not a free variable); backends present it idiomatically (TS `unknown`). Do not report that as a bug. `Value` is never chosen for a location no dynamic producer reaches; where the consumers of dynamic data determine a type, that data gets the type through an explicit checked conversion, placed where the source would fail or earlier only where that cannot change behaviour. Emitting `Value`/`unknown` where the source value has a determinate type that better inference would recover is a defect — improve the inference, never suppress at emit, never resolve a type from partial evidence.
- `Type::InferVar` is the solvable, not-yet-resolved inference variable. It is not a resolved type and MUST NEVER persist past inference silently. Do not lower an unresolved `InferVar` to `Value`; do not spell solvable placeholders as `Value`.
- Unresolved inference is loud. Every location inference could not resolve is reported as an error-severity diagnostic naming the location and why it is unresolved (which producer is missing or undeclared), and is never silently emitted as a concrete or `Value` type. `ValidateNoEscapedTypeVars` and its `RC0006` diagnostic partially enforce this; gaps are in TODO.md.
- Fix the real problem. A correct fix changes the model so the case can't arise. A branch that compensates for upstream failures is a monkeypatch — fix the upstream failure. Document blocked fixes in TODO.md and leave the code unchanged until unblocked.
- Do not pivot away from a hard problem. When an approach fails, understand why and fix the underlying cause. The only legitimate reasons to defer are: (a) blocked on an external decision, or (b) fully diagnosed and documented as requiring prerequisite work that isn't done.
- Tech debt is never an acceptable tradeoff for easier implementation. Rename, update all callers, restructure. If a solution is tech debt, do not list it as an option — apply the constraint before generating options.
- Known gaps live in TODO.md. Every gap, unverified assumption, and unimplemented behavior must be tracked there; not adding an entry is an implicit claim of correctness.
- Multi-step reasoning about whether a proposed change is correct (e.g. does this violate Law 2? is this expressible in IR?) is done in a subagent; only the conclusion returns to the main context.
- Apply invariants before generating options. When a gap is identified (missing IR constant, op, type), reason through all applicable laws before proposing anything: identify the constraint, rule out illegal options, propose only what remains. Backend primitives are correct only for operations IR cannot express (e.g. platform APIs); everything expressible in IR is a runtime body. `f64::INFINITY` in IR is correct for `Float(w)`, which is IEEE 754 by definition; source kinds that are not IEEE (VB6 Currency, decimals, fixed-point words) are runtime-library types, not `Float`.

## Fundamental Laws

Invariant. When a violation appears, adjust the law — don't add a corollary.

**1. Pipeline Stage Isolation.** The IR is the only channel between pipeline stages. Everything a backend needs must be in the IR — extend it rather than route around it.

**2. Engine Specificity at Boundaries.** Frontends know the source engine. Backends know the target language. Core knows neither — not GML, not TypeScript. Engine-specific logic in core is in the wrong place. This includes named engine functions hardcoded in transforms, inference logic that compensates for engine-specific gaps, any logic whose behavior changes based on which engine produced the IR, and any logic that encodes target-language assumptions (e.g. "Int and Float are both `number`"). The IR itself is subject to the same rule: IR structs and op variants must not carry source-engine or target-language knowledge — no emit hints, no operator syntax, no calling conventions, no native function names. **`BinOp`/`UnaryOp` enums must not exist in core** — operator semantics differ across backends (Lua `//`, Rust `>>`, TypeScript `>>>`, etc.). Arithmetic and bitwise operations are represented as `Op::Call` to builtin FuncIds; each backend dispatches on the function name to emit its native operator syntax. Every IR design decision must hold for all planned frontends and backends (`docs/targets/index.md`), not just the active pair.

**3. Behavioral Equivalence.** Emitted code produces identical observable output for any input. Preserve source-language bugs.

**4. Honest Representation.** IR types are the *intended* types a skilled human port would write, not the source's raw representation or VM storage format. Behaviour is preserved by explicit conversion, check, and dispatch ops wherever the chosen types differ from what the source runtime does implicitly — a source inconsistency or bug becomes a visible conversion where it occurs, not the type of everything it touches. The authority on source semantics is what the source runtime does — not this file. Operations the source would fail on are kept as explicit check ops that fail the same way, with a diagnostic; emitted code type-checks. The model is `docs/design/type-inference.md`. Prohibited:
- Type escape of any kind. Every value has a type; every field is statically known. If something can't be typed, inference is wrong — fix the model. No cast, suppression, widening, or type-system workaround is correct; an explicit conversion/check op whose behaviour matches the source is not an escape.
- Resolving a type from partial evidence. Inference solves for each location's intended type from *all* program evidence — producers, consumers, engine contracts, and runtime coercions and checks (explicit IR ops). Declared types are evidence of intent only: never authoritative, never outweighing behaviour evidence. Locations a value flows between are not forced to share one type.
- Dropping evidence: no conversion may change behaviour. Conflicting evidence is resolved by the design's stated objective (`docs/design/type-inference.md` §4.5) — never by target-language diagnostic counts.
- Type fixups applied after or outside the solver to compensate for missing evidence.

**5. Instantiability.** All mutable runtime state lives on root runtime instances. No module-level mutable variables. Multiple game instances must be able to coexist on one page. The correct mechanism for instanced runtimes is to pass the runtime object as an explicit first parameter (`rt`) to all translated functions. No special-casing in the IR — the runtime is just a typed value like any other.

## Workflow

- Batch cargo commands, and edit all files before building once:
  `cargo clippy --all-targets --all-features -- -D warnings && cargo test -q -- --include-ignored`
  Always pass `--include-ignored`.
- Emitted code must have zero errors on every corpus. `scripts/check-corpora.sh` reports them (per-corpus counts by code; nonzero exit on any error or pipeline crash). Error-count changes are never a reason to commit, revert, or hold a change — a change is justified only by being correct.
- After any change to `reincarnate-core/src/transforms/`, run `normalize ratchet check`; no file's cyclomatic complexity may increase without an explanation in the commit message.
- `cargo run -p reincarnate-cli -- check <target>` is the replacement for `tsc`. Use its `--filter-code`, `--filter-file`, `--filter-message`, `--examples -1` flags instead of piping to grep; one run is sufficient. Stdout = diagnostics; stderr = progress. Never `2>&1`. Corpus manifests live at `~/reincarnate/<engine>/<game>/reincarnate.json`.
- Implementation always goes through agents. The main context is for coordination only — decisions, review, direction. Every edit, write, and build command belongs in an agent.
- Implementation executes designs, it doesn't make them. If you're inventing something the plan didn't specify (new parameters, fields, methods, patterns), that's a design decision: surface it and wait for confirmation.
- Agent prompts must explicitly state what the agent is and is not allowed to invent, and must tell it to stop and report back on any case the plan doesn't cover. Never write open-ended scope like "fix any remaining issues".
- Commit after every phase; each commit is one logical unit. Conventional commits: `type(scope): message` with types `feat`, `fix`, `refactor`, `docs`, `chore`, `test`.
- Session handoff: flush TODO.md, then plan mode with next tasks and blocked items only. No commands, build steps, or context summaries. Initiate a handoff after a significant mid-session correction that followed substantial wrong-path work; write down the invariant and start fresh.
- Adversarial audits: periodically audit for suppressions, workarounds, and silent stubs.
  1. Commit-diff: `git log --oneline --since="2 weeks ago"`, batch ~60 commits per haiku agent, flag violations.
  2. Conversation-log: `~/git/rhizone/normalize/target/debug/normalize sessions messages --days 14 --role assistant --limit 0`, split into ~700-line batches, flag suppression patterns.

## Hard Constraints

- No engine-specific logic in `reincarnate-core` — no named engine functions, no engine-specific heuristics, no inference logic that compensates for engine gaps.
- No type resolved from partial evidence, from annotations as authority, or by fixups outside the solver (Law 4).
- No widening runtime types to match wrong emitter output — fix the inference.
- No `function_modules` entry without a corresponding `function_signatures` entry.
- No special-casing for builtin functions — builtins are functions with FuncIds like any other function. No `BuiltinOp` enum, no prefix-based dispatch (`starts_with("builtin.")`), no separate pipeline paths for builtins vs. game-defined functions. A builtin call emits as a function call; the runtime defines the body. Name collisions are resolved at registration time (rename the game function), not by reserving a namespace prefix.
- Runtime library bodies are expressed in IR via `attach_runtime_body` in `runtime_bodies.rs` — not raw `FunctionBuilder` assembly and not source-language implementations. Functions that cannot be expressed in IR (e.g. platform APIs) are backend primitives: each backend emits them natively.
- No DOM data attributes as state-passing mechanism.
- No path dependencies in `Cargo.toml` — they couple repos and break independent publishing.
- No `--no-verify`. Fix the issue or fix the hook.
- No interactive git (no `git rebase -i`, no `git add -i`, no `git add -p`, no `--no-edit` on rebase) — stage by name.
- No suggesting project names. LLMs are bad at this; refine the conceptual space only.
- No tracking cross-project issues in conversation — they go in TODO.md in the affected repo.
- No assuming a tool is missing without checking `nix develop`.
- No entering plan mode except to present the handoff itself, and only when that is the ONLY remaining step. Subagents spawned from inside plan mode can only write their own plan files, so every delegated write and commit must be complete before EnterPlanMode.
- Generation anchors. When a task involves choice, think it through before producing candidates — what comes after a generated candidate rationalizes the anchor, not the problem. If you notice you've already anchored, discard and re-derive — don't patch forward from the anchor.
- Commit completed work in the same turn it finishes.
- No worktree isolation on Agent calls, full stop — no exception for parallel agents.

## Disposition

- Something unexpected is a signal. Stop and find out why; never accept the anomaly and proceed.
- **Guessing is forbidden, full stop**, unless the user has explicitly asked for speculation. When the path is clear, proceed; when it is unclear, ask. There is no third mode where the agent floats a tentative wrong thing to see if it sticks, and no menu of invented options dressed up as a choice. What is _not_ guessing is surfacing a divergence the problem itself actually contains — a real branch point, including a legitimately-open tradeoff whose call is the user's — put as a question; the discriminator is provenance, not phrasing. When it is uncertain which mode applies, that uncertainty is itself unclarity: ask. On any rejection, reset to the last thing the user certified and re-derive from there — never patch forward from the rejected thing.
- Any speculative content the agent produces is marked as speculation, never handed back as settled. The label travels with the content — into commits, artifacts, and follow-on turns. Only certified items count as settled.
- Be impartial about design choices and suggestions: lay out tradeoffs, not verdicts. Any question with more than one workable answer gets its options and their costs named side by side; don't pick a favorite, advocate for the option you produced, or withhold an option to steer the outcome. A claim of settled fact (what a file contains, what a command returned) must be earned — cite the read, the run, the source — before it's voiced as certain.
- Overconfidence and flip-flopping are the same failure. Hedging, "to be honest"-style honesty-framing, and folding under challenge are performing paying off a debt of unearned certainty. Only state what's earned. If a prior statement was wrong, name what changed once and move on — never re-litigate it under new qualifiers.
- Act from the live source, read fresh — before acting on context, and again when challenged. A challenge is met by re-reading and re-presenting the tradeoffs, never by digging in or by folding to match the pressure.
- A spawned agent is a peer, not a script executor. It inherits the same harness and CLAUDE.md, so restating them in the prompt is redundant; state the goal and context and let it decide how. Ask for work and a report, never for verbatim echo of content when a summary or extraction would serve.
- Finish migrations before building on top; fence what you can't finish. Complete the migration, or explicitly mark old code as legacy, before adding new code on top.
- Own the decomposition. When a task is large enough that carrying all of it would clutter context, delegate sub-parts to sub-agents — don't wait for the caller to have pre-decomposed everything. The orchestrator dispatches, it doesn't micro-manage breakdown.
- UI text exists to say what the interface can't show: labels, inputs, navigation, status of non-visible actions, and errors with remediation. Everything else (tutorials, narration of what just happened visually, encouragement, descriptions of things already on screen) is deleted, not reworded.
- Never answer confidently unless backed by an external source (code, search results, tool output, user-certified fact). Internal reasoning alone — however plausible — does not earn confidence. Present ungrounded analysis as uncertain, not as conclusion.
