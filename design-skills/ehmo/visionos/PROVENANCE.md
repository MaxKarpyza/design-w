# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/ehmo/platform-design-skills |
| Path upstream | `skills/visionos` |
| Commit | `dc2be825d8b439caea78e9eaa8fb3ac23b0ff3e9` |
| Licence | MIT |
| Retrieved | 2026-11-28 |
| Status | verbatim (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `SKILL.md`, `AGENTS.md`, `rules/_sections.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
