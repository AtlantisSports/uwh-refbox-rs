# Spell out the length-edit page titles — design

**Status:** APPROVED by the PO, 2026-12-12 (design lane, KEEP item 3). Branch `fix/refbox/spell-out-length-edit-titles`.

## Intent

When an operator taps a time on Game Options, the length-edit page opens with a title such as
"OT HLF TM LEN". The PO asked (2026-12-01, while reviewing the v0.5.6 manual pictures) why the app
shortens these words. The titles should read in full words, so an operator never has to decode them.

## Goals

- Every title on the length-edit page reads in full words, in all 15 languages.
- Nothing is cut off on the smallest supported screen. Wrapping onto a second line is acceptable.

## Non-goals

- The top-bar period names ("PRE OT BREAK", "PRE SD BREAK", shared_elements.rs) stay short (PO 2026-12-12).
- The Game Options button labels (e.g. "MINIMUM BRK BTWN GAMES") are not part of this change.
- The user-manual picture re-take (SCR-LENGTHEDIT) is the docs lane's job after the release that carries this.
  The length help page no longer exists (removed 2026-12-06, f7caf4a6).

## Approaches considered

1. **Chosen:** edit the six length-page-only keys in place (`half-length`, `game-len`, `half-time-lenght`,
   `min-break`, `ot-half-len`, `ot-half-tm-len`), and point the two titles that share their key with the top
   bar at the full period names the app already has (`pre-ot-break-full`, `pre-sudden-death-break`, already
   translated in all 15 languages). Smallest change; the top bar keeps its own short keys.
2. Rejected: a new key for each of the 8 titles. Every language would need 8 new entries and nothing on screen
   would differ from approach 1.

## English titles (PO approved, literal)

HALF LENGTH · GAME LENGTH · HALF TIME LENGTH · MINIMUM BREAK · PRE OVERTIME BREAK · OVERTIME HALF LENGTH ·
OVERTIME HALF TIME LENGTH · PRE SUDDEN DEATH BREAK · GAME BLOCK (unchanged).

## Other languages (PO approved: all 15)

Rule: expand only the abbreviations the translator used (dotted or cut-short words, and initials such as OT,
PW, T/E). Keep the translator's own wording otherwise. Languages whose titles are already in full words are
left alone. The exact values are in the plan. Every changed phrase goes on the item 30 per-language review
sheets, so a native speaker checks it.

## Fit check (PO 2026-12-12: "pictures only on the longest words")

One picture per language, of that language's longest title, on the smallest supported screen. If the longest
fits (whole, or wrapped onto two lines), the shorter ones fit too. A cut-off title is shortened by one word.

## Left to the builder

The exact translation strings (the plan gives them; the item 30 sheets catch mistakes), and how the pictures
are taken (it depends on what screenshot tooling is available when the check runs).
