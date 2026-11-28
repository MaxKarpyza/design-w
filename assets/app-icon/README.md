# DESIGN-W app icon

The product icon: a white gradient **W** on a deep green field, with a coral dot at the end
of the last stroke. The palette is inherited from the owner's earlier DESIGN-S icon; the
letter changes with the product. Master source: `design-w.svg` (512-unit viewBox).

## Palette

| Colour | Hex | Used for |
|---|---|---|
| Field | `#1a6b00` | full-bleed background |
| Letter | `#ffffff` → `#dfe9d8` | the W, vertical gradient stroke |
| Accent | `#f2606a` | the dot |

## Geometry

Full-bleed 512-unit square, no rounded corners of its own: the Windows tile uses the edge.
The W is a round-capped polyline through (106,148), (196,372), (256,220), (316,372), (406,148)
with a 54-unit stroke; the dot is a 28-unit-radius circle at (406,148).

## Files

- `design-w.svg`: the master.
- `design-w-<size>.png` (16–1024): renders of the master.
- `design-w.ico`: Windows icon, 16–256 px (PNG-compressed entries), embedded in the `.exe`
  by `apps/design-w/build.rs` and used by the MSI.

The inherited FigCraft chameleon and the owner's engraved-S PNG source were removed with the
DESIGN-W rename; their licence records stay in `LICENSE.txt` and `ATTRIBUTION.md`.

## Regenerate

Rasterize the master with `resvg` (`cargo install resvg --locked`):
`resvg design-w.svg design-w-<size>.png --width <size> --height <size>` for each size,
then build `design-w.ico` from the PNG entries 16–256 (PNG-compressed ICO directory).
