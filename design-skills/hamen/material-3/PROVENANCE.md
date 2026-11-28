# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/hamen/material-3-skill |
| Path upstream | `skills/material-3` |
| Commit | `14385f2bf3804d8779f8b4db2604211f1e70b4c1` |
| Licence | MIT |
| Retrieved | 2026-11-28 |
| Status | verbatim (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `SKILL.md`, `references/typography-and-shape.md`, `references/color-system.md`, `references/layout-and-responsive.md`, `references/component-catalog.md`, `references/theming-and-dynamic-color.md`, `references/navigation-patterns.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
