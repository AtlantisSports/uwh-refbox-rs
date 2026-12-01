# Remove the Length Help page — design

**Date:** 2026-12-01
**Status:** approved by the PO 2026-12-01
**Branch:** `chore/refbox/remove-length-help-page`

## Intent

The Length Edit page (Game Options, Manual Games = Yes, tap a length) has a blue "?" in its top-right
corner that opens a Length Help page with one sentence about that length. The PO (2026-12-01): "it
doesn't do much". Five of the eight texts only restate the length's name. The three that add something
(Min Break catching up, Pre OT Break, Pre SD Break) now live in the user manual's Game Options items,
and the manual is dropping its description of the help page.

## Goals

- The Length Edit page has no "?" button; the help page no longer exists.
- The 9 help texts that only that page used are gone from all 15 language files.
- Docs that describe the page are brought up to date in the same change.

## Non-goals

- The Length Edit page's editor, its warnings (`game-block-too-short`, `game-block-tight`), and its
  Cancel/Back/Apply behaviour are unchanged.
- The user manual (the docs lane owns it; manual Length Edit item (3) goes at release time).
- The foul list's "?" picture for the Unknown foul (an icon, not a help button).

## Anti-goals

- Leaving the help texts in the language files with nothing showing them (clutter for translators).
- Bringing the help text back inline under the editor: that is the overflow bug ADR 007 fixed
  (long translations pushed Cancel/Apply off the bottom of the screen).

## Approaches

1. **Remove the button, page and texts (picked by the PO).** Cleanest; the manual covers what was
   worth explaining.
2. Keep the "?" only on Min Break, Pre OT Break and Pre SD Break. Rejected by the PO: inconsistent
   button, and the manual already covers those three.
3. Leave it as is. Rejected: the page mostly repeats the length's name.

## What changes

- `refbox/src/app/view_builders/configuration.rs`: drop the "?" button from the editor row (keeping
  the time editor centred) and delete `build_parameter_help_page`.
- `refbox/src/app/message.rs`: drop `ShowParameterHelp`, `CloseParameterHelp`, and
  `ScreenKind::ParameterEditorHelp`, with every match arm that names them.
- `refbox/src/app/mod.rs`: drop `AppState::ParameterEditorHelp`, its `ScreenKind` mapping, the two
  message handlers, the view dispatch, and the `same_kind` test lines for it.
- `refbox/translations/*/refbox.ftl` (15 files): delete `length-of-game-during-regular-play`,
  `length-of-half-during-regular-play`, `length-of-half-time-period`, `game-block-help`,
  `min-time-btwn-games`, `pre-sd-brk`, `time-during-ot`, `len-of-overtime-halftime`, `pre-sd-len`.
- `docs/decisions/007-help-text-layout.md`: a dated note that the page was removed on 2026-12-01 and why.
- `docs/refbox-feature-inventory.md`: drop SCR-LENGTHEDIT-05 and the "Length help page" section.

## Left to the builder

- Whether the editor row needs its left balancing spacer once the "?" is gone (the time editor must
  stay centred).
- Whether any other inventory entry or test refers to the removed page or messages.

## Verification

- `just check` green (no dead variants, every language file consistent).
- PO walkthrough: Game Options → Manual Games = Yes → open each length: no "?", editor centred, a
  changed value still applies.
