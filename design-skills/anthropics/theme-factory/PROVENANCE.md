# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/anthropics/skills |
| Path upstream | `skills/theme-factory` |
| Commit | `e4bb5d960d87126ff3b3a8af1a104b7db67560ba` |
| Licence | Apache-2.0 |
| Retrieved | 2026-11-28 |
| Status | verbatim (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `SKILL.md`, `themes/sunset-boulevard.md`, `themes/tech-innovation.md`, `themes/arctic-frost.md`, `themes/modern-minimalist.md`, `themes/golden-hour.md`, `themes/midnight-galaxy.md`, `themes/forest-canopy.md`, `themes/ocean-depths.md`, `themes/desert-rose.md`, `themes/botanical-garden.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
