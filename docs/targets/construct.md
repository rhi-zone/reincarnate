# Construct 2 / Construct 3

**Status: Planned** — No implementation started.

## Format

Construct games use an **event sheet** programming model: logic is condition/action blocks. Construct 3 can also contain JavaScript or TypeScript, as script actions inside event sheets and as script files.

### Construct 2 (`.capx`)
A ZIP; whether its contents match the folder-project layout below is unverified. A C2 folder project (e.g. [Jcw87/c2-smb1](https://github.com/Jcw87/c2-smb1)) contains:
- `<name>.caproj` — project file
- `Event sheets/*.xml` — event sheets (root `<c2eventsheet>`, events under `<events>`)
- `Layouts/`, `Files/`, `Textures/`, `Animations/`

There is no `project.xml`.

Condition element as it appears in a C2 event sheet:
```xml
<condition id="-1" name="Every tick" type="System" />
```

### Construct 3 (`.c3p`)
A ZIP of a folder project ([Construct's project format](https://www.construct.net/en/tutorials/constructs-project-format-3275)):
- `project.c3proj` — main project file (JSON)
- `eventSheets/` — event sheets as JSON; each event has an `"eventType"` (`"block"`, `"group"`, `"comment"`, ...)
- `layouts/`, `objectTypes/` — JSON descriptors
- script files (JavaScript/TypeScript)

Expressions inside conditions and actions use Construct's expression language (object property access via `Object.Variable`). The earlier claim that it is typed and side-effect-free is unverified.

**OPEN: JavaScript/TypeScript as a source language.** C3 script actions and script files need lowering to IR. This joins the "JavaScript as a source language" question in TODO.md; it is not decided.

## Runtime

Event-driven game loop. Ordinary events are evaluated top-to-bottom each tick. Two parts of the model are not a plain per-tick `if`:

- **Instance picking.** Conditions filter object instances; the event's actions then run only on the picked instances, and each further condition filters the previous result. Sub-events start from their parent's picked set ([How events work](https://www.construct.net/en/animation-software/manual/project-primitives/events/how-events-work)).
- **Triggers.** Trigger conditions (e.g. "On collision") run when their event happens instead of on the per-tick pass.

**OPEN (instance picking and triggers):** how the IR represents picked-instance sets and trigger dispatch is not designed.

Sub-events nest conditionally. The model is closer to a rule engine than a procedural language.

Behaviors (like Platform, Bullet, Sine) are composable components that run per-tick automatically.

## Lifting Strategy

Full recompilation (Tier 2). The event-sheet model maps to IR as follows:

1. Parse event sheets (XML for C2, JSON for C3)
2. Each event sheet becomes an IR function called once per tick
3. Each event block: conditions → IR branch; actions → IR ops
4. Sub-events → nested IR branches
5. Object variables → `Op::GetField`/`Op::SetField` on typed instances
6. Behaviors → IR functions registered per behavior type
7. Expressions → lifted to IR ops (typed, straightforward)

For events without picking or triggers, the condition/action structure is `if (cond) { action; }` chains. Picking and triggers do not reduce to that (see **OPEN** under Runtime); steps 2–4 cover only the plain case.

## What Needs Building

- [ ] `.capx` / `.c3p` parser (ZIP extraction + XML/JSON reader)
- [ ] Event sheet → IR lowering: conditions → branches, actions → ops
- [ ] Expression language → IR ops
- [ ] Object/instance model → IR struct types + `Op::GetField`/`Op::SetField`
- [ ] Behavior registry (Platform, Bullet, etc.) → IR function stubs
- [ ] Replacement runtime (`runtime/construct/ts/`) — game loop, renderer stubs

## References

- [Construct 2 manual](https://www.construct.net/en/make-games/manuals/construct-2)
- [Construct 3 manual](https://www.construct.net/en/make-games/manuals/construct-3)
- [Construct 3 project format](https://www.construct.net/en/make-games/manuals/construct-3/project-primitives/projects)
