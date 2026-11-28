# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/emilkowalski/skills |
| Path upstream | `skills/improve-animations` |
| Commit | `64eb3deb9a5fbfa041faf783e0bc3fd635872e9c` |
| Licence | MIT |
| Retrieved | 2026-11-28 |
| Status | verbatim (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `AUDIT.md`, `SKILL.md`, `PLAN-TEMPLATE.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
