# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/cuellarfr/design-skills |
| Path upstream | `skills/ux-writing` |
| Commit | `7e25e66e87f64f9d3dea22198f9e29937e7c48f5` |
| Licence | MIT |
| Retrieved | 2026-11-28 |
| Status | verbatim (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `SKILL.md`, `references/patterns-detailed.md`, `references/voice-chart-template.md`, `references/accessibility-guidelines.md`, `references/content-usability-checklist.md`, `docs/figma-integration.md`, `examples/real-world-improvements.md`, `templates/empty-state-template.md`, `templates/error-message-template.md`, `templates/onboarding-flow-template.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
