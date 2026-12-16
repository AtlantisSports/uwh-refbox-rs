# Player Numbers Directly Under The Title: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** BUILT 2026-12-16. PLAN APPROVED by the PO the same day ("1", as written, Rugby's number pad included). PO walk passed the same day, 6v6 and 3v3.

**Goal:** On the player pages (goal, foul, warning, penalty) the number buttons sit directly under "PLAYER NUMBER:", and spare height goes below them.

**Architecture:** The left panel holds either the player grid or the number pad. Both put a fill spacer between the title and the buttons, which pushes the buttons to the bottom. Remove both spacers and use one `SPACING` gap, as Rugby's grid already does. Grid and pad still start at the same height, so nothing moves when the operator switches teams.

**Tech Stack:** Rust 2024, iced 0.13. Crate: `refbox` only.

**Spec:** PO ruling 2026-12-16, engine chat: option 1, "Move both to the top". Background: `docs/backlog/player-grid-top-anchored/NOTE.md`. Its stated cause is WRONG: the panels are the same height on every page; the two screenshots came from windows of different heights (about 70 px apart).

## Scope Card
Task: put the player number buttons (grid and number pad) directly under the title on the player pages, with spare space below them.
Explicitly not doing: Rugby's grid (already fills the panel); button sizes, cell counts or which numbers appear; the game number and portal login pages; anything design's branch changes on the goal page.

## Global Constraints
- Branch `fix/refbox/number-panel-top` from `origin/master`, worktree `~/projects/uwh-refbox-rs-number-panel-top`.
- No new text, so no translation changes. No new dependency. MSRV 1.85. Clippy with zero warnings.
- Height budget at the default 945x691 window: 465 px of panel content. Title 75 + gap 8 + four rows 380 = 463. One gap only: a second `SPACING` (for example a trailing spacer in a spaced column) overflows it.
- Every cargo job: `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 ~/.local/bin/uwh-heavy cargo ...`, in the background.
- Design's unpushed `feat/refbox/score-confirmation-page` also edits `keypad_pages/mod.rs`. Touch only the lines named here; whoever lands second rebases.

## What changes on screen
- Default window: the buttons move up about 2 px (the gap goes from 10 to 8). Practically invisible.
- Taller window or full screen: the whole gap moves from above the buttons to below them, on all four pages, in 6v6 and 3v3.
- Rugby: the grid is unchanged. Its number pad moves up too, because all modes share one pad.

## Review Focus
1. Switching between a grid and the pad in a tall window (TEAM WARNING, "=", a team with no list): the top row must not move. Walk steps 3 and 4.
2. Default window: the bottom row must not be cut off. Pictures at 691.
3. Game number and portal login pages: unchanged. Pictures at 691 and 850.
4. A window shorter than 689 px: the fixed gap can make the bottom row up to 8 px shorter than today. Accepted; the default is 691.
5. Rugby's grid still fills the panel. Picture at 850.

No unit test covers this. The repo has no way to lay out a real page in a test, and a test of the builder code would only repeat it. The evidence is before/after pictures plus the PO's walk.

---

### Task 1: Buttons under the title (`mechanical-implementer`; the inventory line by the lead)

**Files:**
- Modify: `refbox/src/app/view_builders/keypad_pages/player_grid.rs` (import line 8; docs 48-53 and 66-75; `make_player_grid` tail 500-518)
- Modify: `refbox/src/app/view_builders/keypad_pages/mod.rs` (import line 15; comments 168-171, 246, 265; `make_number_pad` tail 516-535)
- Modify: `docs/refbox-feature-inventory.md` (SCR-KEYPAD-01)

**Interfaces:** no signature changes.

- [ ] **Step 1: `make_player_grid`.** Replace everything after the row loop (the `if fills_height` early return and the spacer column) with one ending for every mode:

```rust
    // The buttons start one gap below the title in every mode. Rugby's rows then
    // share all the height that is left; the hockey rows are fixed, so any spare
    // height falls below them. One gap only: at the default window size the
    // hockey panel has 2px left after it (see `GRID_BUTTON_SIZE`).
    column![label, grid]
        .spacing(SPACING)
        .height(Length::Fill)
        .into()
```

- [ ] **Step 2: `make_number_pad`.** Replace the `if role.is_player_page() { .. } else { .. }` tail with:

```rust
    // Directly under the title, as in `make_player_grid`. The player pages swap
    // between this pad and the grid as the operator toggles teams, so both start
    // at the same height and nothing moves under their finger.
    column![label, digits].spacing(SPACING).into()
```

- [ ] **Step 3: Remove the two unused `vertical_space` imports, and correct the comments** that say the buttons sit at, or are pinned to, the bottom: `grid_fills_height`, `grid_cells` ("all but about 10px" becomes "all but about 2px, after the gap,"), the panel `.height(..)` comment, the `PanelRole` doc and the `is_player_page` doc. Leave the title row's own "Anchored to the bottom" comment (line 412): it is about the title text.
- [ ] **Step 4: Inventory.** Add to SCR-KEYPAD-01: "The buttons below it (number pad or player grid) start directly under this row; spare height is below them." Refresh only the line references in that entry.
- [ ] **Step 5: Verify.** `cargo clippy -p refbox --all-targets -- -D warnings` is clean, `cargo test -p refbox keypad_pages` passes, and `git grep -n -i "bottom" -- refbox/src/app/view_builders/keypad_pages` shows no comment still claiming bottom-placed buttons.
- [ ] **Step 6: The lead reviews the diff and commits:** `fix(refbox): put the player numbers directly under the title`

### Task 2: Pictures, checks and the PO's walk (lead)

- [ ] **Step 1: Before/after pictures, off-screen** (ask the coordinator first). Master and branch builds, window heights 691 and 850. Pages: goal, foul, warning, penalty, game number, portal login in 6v6; warning in 3v3 and Rugby. Expected: at 850 the hockey gap moves below the buttons; at 691 only the 2 px shift; game number, portal login and the Rugby grid do not change.
- [ ] **Step 2: Rebase on `origin/master`, then** `cargo audit`, `just check`, and the `code-review` skill with the worktree, base and expected diff size named. Fix or answer every finding.
- [ ] **Step 3: The PO's walk**, after the coordinator's cue. Walk rig, `screen_y = 850`, sound off, 6v6. Each step fails on the old build.
  1. ADD WARNING, tap BLACK. The numbers start right under "PLAYER NUMBER:", with the space below them.
  2. Tap WHITE. The numbers change but the top row stays where it was.
  3. Tap TEAM WARNING. The greyed number pad starts in the same place. CANCEL.
  4. ADD FOUL: tap BLACK, then "=". The same, with no jump. CANCEL.
  5. SCORE BLACK, then an empty PENALTIES row: numbers right under the title on both.
  6. The same four pages in 3v3 (relaunch with the 3v3 config).
- [ ] **Step 4: Close out.** Copy this plan to `docs/superpowers/plans/` on the branch, correct and close the backlog NOTE, give the PO the pre-PR disclosure, and push only on the PO's yes.

## Deviations

- `cargo clippy --all-targets` is red on master too (three findings in test code, none from this change). The gate used is `just check`, which is green.
- The doc comment on `fixed_height_modes_fit_four_rows_at_most` was corrected as well; the plan's list missed it.
- The portal login page was not photographed: the practice site has no login route. It is built by the same code path as the game number page, which is pixel-identical before and after.
- Measured: at 850 px the first button row moves from y=358 to y=197 on all four pages, for grid and pad alike. At 691 px it moves from 199 to 197 and nothing is cut off. Rugby's grid is pixel-identical.
