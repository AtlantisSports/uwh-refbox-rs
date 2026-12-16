# Rollback notice exits: design

STATUS: APPROVED by the PO 2026-12-16 (design chat, reply "1"). Plan: docs/superpowers/plans/2026-12-16-rollback-notice-exits.md

## Why
After an update that will not start, the refbox goes back to the old version and opens on the Updates page with a
notice ("...please try again"). Settings was never opened on that route, and two exits assume it was:
- A. CRASH (Pi only, any mode): CHECK FOR UPDATES, then BACK from the result or after CANCEL. `UpdatesBack` opens
  `EditGameConfig(App)`, whose view unwraps `edited_settings`, which is None.
- B. WRONG SCREEN (Beep Test, saved custom site linked): the notice draws the Portal tile. Closing the detail page goes to
  the game main page; its "Access token expired" row opens Game Options. Only a restart returns to Beep Test.
A was reproduced before the fix (2026-12-16); B was read from the code.

## Approved behaviour
1. BACK on the Updates page, and OK on the "game in progress" refusal raised from it: to the Settings page it came from
   when Settings is open; otherwise to the start screen for the mode (Beep Test page, or the main page).
2. The Portal tile is never drawn in Beep Test mode. Hockey 6v6, 3v3 and Rugby are unchanged.

## Approaches for B
1. PICKED: hide the tile in Beep Test. No other Beep Test screen draws it, and it closes every route at once.
2. Keep the tile and fix its targets. Rejected: the token row needs Game Options, which Beep Test does not have.

## Not doing
Wording or layout of the notice; the Updates steps themselves; the "tap to re-login" wording of the token row (the PO
pointed out there are no login screens; noted as a possible separate text item); the score confirmation redesign.

## Constraints
refbox crate only. Built after #5979 merges (uses its `home_page(mode)`). A Pi check is owed for A.
