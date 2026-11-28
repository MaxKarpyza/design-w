# DESIGN-W app icon

The product icon: a white engraved **S** on a deep green field, with a coral dot at its left.
Supplied by the owner as `design-w-1024.png` (1024×1024).

## Palette

| Colour | Hex | Used for |
|---|---|---|
| Field | `#1a6b00` (sampled) | full-bleed background |
| Paper | `#ffffff` | the letter |
| Accent | `#f2606a` (sampled) | the dot |

The source is RGB (no alpha); the renders add an alpha channel so the macOS grid has a
transparent margin.

## Geometry

Full-bleed 1024-unit square, no rounded corners of its own: the macOS renders pad it onto
Apple's 824/1024 grid; Windows and Linux use the tile edge to edge.

## Files

- `design-w-1024.png`: the owner's source, unchanged.
- `design-w-<size>.png` (16–1024): macOS-grid renders (824/1024, transparent margin).
- `design-w.icns`: macOS bundle icon.
- `design-w.ico`: Windows icon, 16–256 px, embedded in the `.exe` by `apps/design-w/build.rs`.

The inherited FigCraft chameleon (`figcraft.svg`, `figcraft-*.png`, `figcraft.ico` and the
nightly frames) was removed together with the rename to DESIGN-W; its licence record stays in
`LICENSE.txt` and `ATTRIBUTION.md`.

## Regenerate

From `design-w-1024.png`, the macOS frames are
`magick design-w-1024.png -alpha set -background none -gravity center -resize 824x824 -extent 1024x1024`,
then each size is a `magick -resize` of that; `design-w.icns` comes from `iconutil` over an
iconset built from those PNGs, and `design-w.ico` from
`magick -define icon:auto-resize=256,128,64,48,32,16`.
