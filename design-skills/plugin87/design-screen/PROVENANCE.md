# Provenance

| Field | Value |
|---|---|
| Source | https://github.com/plugin87/ux-ui-agent-skills |
| Path upstream | `.claude/skills/design-screen` |
| Commit | `d0ee2fa38edea5eba0b3d3a4a43f6b7e9ab923a6` |
| Licence | MIT |
| Retrieved | 2026-11-28 |
| Status | adapted (markdown only) |

The licence text is `../LICENSE` in this directory.

## What was copied

Markdown only: `SKILL.md`.

Not copied: scripts, binaries, fonts, images, PDFs and generated data. Upstream keeps them at the
commit above. Skills that refer to such files still read correctly as guidance; where a reference
points at an excluded file, treat the advice as prose, not as a runnable recipe.

## Changes from upstream

Rewritten for the DESIGN-S canvas (AGENTS.md rule 15): the Build section now creates frames,
layers, text styles, variables and components through the app's commands instead of HTML/CSS
files; the node/browser gate scripts are replaced by `screenshot` and `design_audit`; the kit
requirements section is removed because the skill ships as guidance. The Brief Inference block,
the banned defaults, the token rules and the eight states are kept. Frontmatter is unchanged.

## Why this copy exists

DESIGN-S embeds this skill so the agent can work offline and so the text cannot silently change
under it. See `LLM_IN_APP.md` (R3, section 8) and `design-skills/README.md`.
