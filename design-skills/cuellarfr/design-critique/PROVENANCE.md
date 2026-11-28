# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/cuellarfr/design-skills |
| Path upstream | `skills/design-critique` |
| Commit | `7e25e66e87f64f9d3dea22198f9e29937e7c48f5` |
| Licence | MIT |
| Retrieved | 2026-11-28 |
| Status | verbatim (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `SKILL.md`, `references/design-patterns-catalog.md`, `references/visual-design-principles.md`, `references/heuristics-and-laws.md`, `references/interaction-design-principles.md`, `examples/pattern-selection-walkthrough.md`, `examples/common-design-problems.md`, `examples/critique-walkthrough.md`, `templates/design-critique-template.md`, `templates/heuristic-evaluation-template.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
