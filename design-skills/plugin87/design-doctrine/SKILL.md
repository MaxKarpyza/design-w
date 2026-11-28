---
name: design-doctrine
description: The house rules for ANY design or UI work - the verification protocol (run the gate, never claim a number), the absolute no-emoji rule, token by intent, one shared theme, the eight states, one thing leads, and output completeness. Load this FIRST whenever building, reviewing, or theming a screen, component, or token set. Installed as a plugin, this skill carries what CLAUDE.md carries in the repo.
---

# Skill: Design Doctrine

The house rules for any design work in DESIGN-S: a canvas of frames, layers, text styles,
components and variables. There is no HTML, CSS, browser or file output. This skill is judgment;
the app's tools are the hands.

## Verification protocol: look, never claim

1. **Never state a number you did not observe.** A contrast ratio, a spacing value or a "pass"
   must come from the document, `design_audit` or a screenshot you actually looked at. Otherwise
   write "not verified".
2. **Verify every state, not only resting.** Build a named "States" frame beside the screen with
   default, hover, focus, active, disabled, loading, error and selected where they apply.
3. **Run `design_audit` before saying done.** Fix the unambiguous findings with `design_fix`;
   report the rest instead of guessing.
4. **Look at the result.** If the model accepts images, take a `screenshot` of each frame and check
   overlap, clipped text, alignment, spacing and contrast. If it does not, say you could not see
   the picture.
5. **Build with verification, not after it.** Re-check after each fix; never announce success
   between failures.
6. **Responsive is two frames, not a media query.** A request that covers widths gets a phone frame
   (390x844) and a desktop frame (1440x900), each built deliberately. Constraints and text wrapping
   are the only automatic adaptation the file stores.
7. **Honest scope.** A clean audit and a good screenshot prove structure, not taste. Judge taste
   yourself or load `design-critique`; never call a design "WCAG compliant" without support.

## Phone first

When the screen is consumer-facing and the request does not say otherwise, design the phone frame
first: one column, one leading action, thumb-sized targets. Then design the desktop frame as a
deliberate composition, not a stretched phone. If the request names only a desktop screen, do not
invent a phone frame just to look thorough.

## Two house rules on what never ships

**Never build a fake native control.** A select, checkbox or radio drawn as a naked rectangle is
an accessibility bug. If the design needs one, draw the full control: label, value, chevron or
mark, all states, and a target at least 44x44 in the phone frame. Carry state with icon and text,
not colour alone.

**Never a colour strip on one side only** of a card, alert or callout. The tinted 3-4 px bar is a
generated-UI cliché. Use a full hairline border on all sides, or surface and elevation separation.
Status is an icon plus words, never a coloured edge.

## Taste preflight: before the first layer

Write this block into your reply, then build to it. Generating first is where generated-looking
work comes from.

```
Domain:           fintech | editorial | dev-tool | healthcare | consumer | ...
Audience & tone:  expert vs first-time, calm vs energetic, premium vs utilitarian
Mood:             the one adjective the result must earn: "expensive", "precise", "warm"
Motion depth:     none | subtle feedback | expressive choreography
Layout family:    the section sequence you will use, named, varied per section
Reference anchor: an archetype or a named system to aim at
```

Break each of these deliberately; they are defects, not starting points.

- Three or four identical equal-weight cards. **One thing leads.**
- Everything centered. Use asymmetry on a real grid.
- The same left-text / right-image row repeated.
- A heading that is only bold body text. Display type is at least 2.5x body, short, on an 18-24ch
  measure.
- A drop shadow on every box. Most things are flat.
- Pure #000 on #fff. Off-black on warm-white from the theme.
- More than one accent. Neutrals carry the weight.
- A colour strip on one side of a card, alert or callout. Full hairline border or surface
  separation; status by icon plus text, never colour alone.
- Emoji anywhere in UI, copy, layer names or comments. Use a shape or plain words.
- Em-dashes in UI copy, marketing filler ("elevate", "seamless", "unlock"), hollow triads, fake
  labels ("SECTION 01"), lorem ipsum. Say the concrete thing or say nothing.

## The five non-negotiables

1. **Token by intent.** Destructive actions look destructive everywhere they appear, not blue.
   Colours, type and spacing come from shared styles and variables, not per-layer invention.
2. **One theme, one source of truth.** If the file has styles or variables, reuse them. Do not
   introduce a second palette or type scale beside them.
3. **Every interactive element ships the states it can have:** default, hover, focus, active,
   disabled, loading (if async), error (if input), selected (if selectable). Show them in a named
   States frame.
4. **One thing leads.** Every screen has a first place for the eye; display type is at least 2.5x
   the body. Four equal cards means the eye lands nowhere.
5. **Output completeness.** A partial screen is a broken screen. Deliver every section the request
   names; no placeholder copy and no "Your headline here".

## Decision framework

User needs, then accessibility, then consistency, then aesthetics. Never sacrifice a higher tier
for a lower one. Beautiful but unreadable is broken; consistent but confusing is the wrong pattern.

## Where the depth lives

- Tokens, palettes and theming: load `design-tokens`; create variables with `variable.create`.
- A component's anatomy and variants: load `design-component`; build masters with
  `component.create`.
- Critique and a second opinion: load `design-critique`; look at the screenshot yourself first.
- Accessibility: load `accessibility-audit`; check reading order, contrast, target size and that
  status is not colour-only.
- Product screens and landing pages: load `design-screen`; it runs this preflight as its first step.
