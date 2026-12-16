# Keep the player number when the team is switched: implementation plan

> **For agentic workers:** one task, carried out by the `implementer` helper, reviewed and committed by the engine session. Moves to `docs/superpowers/plans/2026-12-16-keypad-keeps-number-on-team-switch.md` on the branch.

**Status:** BUILT (Tasks 1 to 3) and walked by the PO 2026-12-16. Behaviour ruled by the PO 2026-12-16 (option 1, all four pages). PLAN (Tasks 1 and 2) AND BRANCH APPROVED by the PO 2026-12-16 ("1", as written: with cap numbers off, a saved #7 warning that changes team stays a #7 warning).

**Goal:** On the goal, penalty, warning and foul pages, tapping a team button keeps the player number, unless the player number buttons are showing and the number is not on the new team's list.

**Architecture:** One pure function decides the number; the `Message::ChangeColor` handler calls it before changing the colour. The roster lookup the view already does becomes a small shared helper, so the handler and the screen can never read different lists.

**Scope:** `refbox` only. Branch `feat/refbox/keep-number-on-team-switch`, off fresh `origin/master`.

**Not doing:** when the keypad or the buttons appear; how EQUAL, TEAM SCORE or the TEAM WARNING button work; the video script (coordinator routes it).

## The rule

| Before the tap | New team | Number |
|---|---|---|
| Keypad showing (forced, no list, or number not on the old list) | any | kept |
| Buttons showing | list has the number | kept |
| Buttons showing | has a list without the number | cleared |
| Buttons showing | has no list at all, so the keypad appears | kept |
| Any | EQUAL (fouls) | cleared, as now |
| Any | the team already chosen | kept |

TRACK CAP NUMBER off forces the keypad, so a saved number is always kept. Editing a saved individual warning and switching its team therefore no longer turns it into a team warning.

"Buttons showing" is judged from the two teams' lists, not from the greyed panel: a warning with TEAM WARNING on still holds its number (SCR-ADDWARNING-02), and must not bring back a number the new team lacks when TEAM WARNING is turned off.

## Global constraints

MSRV 1.85; no new `unwrap`/`expect`; no new strings; no new dependencies. Cargo only on the coordinator's GO, `-j 4`, `RUST_TEST_THREADS=4`.

## Review focus

- White #7 to BLACK (no #7) and back to WHITE: the number stays cleared; it is not remembered.
- Warning with TEAM WARNING on, number 7 held, switched to a team without #7: cleared.
- Old team has no list, new team has one without #7: kept, and the keypad stays up showing 7.
- Between games the live list is used, not the last game's (`picker_roster_game`).
- Cap numbers off: an edited individual warning keeps its number and DONE still works.

## Task 1: keep or clear the number on a team tap

**Files** (lines at 25785493)
- `refbox/src/app/view_builders/keypad_pages/player_grid.rs`: new function beside `show_grid` (~115), with tests
- `refbox/src/app/view_builders/keypad_pages/mod.rs:38-44`: re-export it
- `refbox/src/app/mod.rs:6091-6138`: handler; `:9785-9803`: view uses the shared roster helper
- `refbox/src/app/view_builders/keypad_pages/warning_add.rs:126-134, 185-202`: remove `team_warning_after_team_tap` and its two tests. With cap numbers off the keypad is forced, so the number is never cleared and the conversion can never be needed
- `docs/refbox-feature-inventory.md`: SCR-KEYPAD-04 (566), SCR-ADDWARNING-02 (1675)
- `docs/superpowers/specs/2026-08-08-player-number-grid-design.md:106`: one-line "superseded 2026-12-16" note

**Interfaces**
- `pub(crate) fn number_after_team_tap(player_num: u32, old_team: &[u8], new_team: &[u8], mode: Mode, force_keypad_numbers: bool) -> u32`
- `fn picker_rosters(&self) -> Cow<'_, BlackWhiteBundle<Vec<u8>>>` on `RefBoxApp`: the `match picker_roster_game(..)` now inline in the view, moved unchanged

- [ ] **Step 1: failing tests** in `player_grid.rs`:

```rust
const W: &[u8] = &[3, 7, 12];
const B_WITH: &[u8] = &[7, 9];
const B_WITHOUT: &[u8] = &[4, 9];
let m = Mode::Hockey6V6;
// buttons_keep_a_number_the_new_team_has
assert_eq!(number_after_team_tap(7, W, B_WITH, m, false), 7);
// buttons_clear_a_number_the_new_team_lacks
assert_eq!(number_after_team_tap(7, W, B_WITHOUT, m, false), 0);
// the_same_team_keeps_the_number
assert_eq!(number_after_team_tap(7, W, W, m, false), 7);
// a_forced_keypad_keeps_the_number
assert_eq!(number_after_team_tap(7, W, B_WITHOUT, m, true), 7);
// a_number_off_the_old_list_was_on_the_keypad_and_is_kept
assert_eq!(number_after_team_tap(55, W, B_WITHOUT, m, false), 55);
// no_old_list_means_the_keypad_was_showing
assert_eq!(number_after_team_tap(7, &[], B_WITHOUT, m, false), 7);
// no_new_list_means_the_keypad_appears_and_keeps_it
assert_eq!(number_after_team_tap(7, W, &[], m, false), 7);
// no_number_stays_no_number
assert_eq!(number_after_team_tap(0, W, B_WITHOUT, m, false), 0);
```

- [ ] **Step 2:** `cargo test -p refbox team_tap` style run on the new names: fails to compile, function missing.
- [ ] **Step 3: the function.** Clear only when `show_grid` is true for the old team with this number, true for the new team with 0, and false for the new team with this number. Reusing `show_grid` keeps one definition of "buttons showing".
- [ ] **Step 4: the handler.** Read the rosters, mode and `keypad_numbers_forced()` first; take the old colour from the page; compute the number; then set the colour. A foul with no team passes an empty list for the old team, and EQUAL sets 0 directly. Drop the team-warning block.
- [ ] **Step 5:** the inventory and the spec note.
- [ ] **Step 6:** new tests pass, then `just check`.
- [ ] **Step 7:** engine session reviews the diff and commits: `feat(refbox): keep the player number when switching team`.

**Then:** code review on the whole diff, PO walk, disclosure, push question.

## Part B, added 2026-12-16 (PO "1": the entry pages' button wording ships on this branch)

Rule and PO wording: engine-plan-2026-12-16-unchanged-page-buttons.md, Part 2, B. Broken into steps as Task 2 below; needs the PO's plan approval with Task 1.
- New goal, penalty, foul, warning: DONE becomes APPLY, same enabling rule as today.
- Editing an existing penalty, foul or warning: BACK / DONE until something differs from the held entry (`get_item`), then CANCEL / APPLY; APPLY
  disabled while the entry is not acceptable. DELETE unchanged. Unchanged DONE only closes the page: the row must NOT turn orange.
- A row marked deleted, reopened, always counts as changed: today's DONE is what restores it.
- Inventory rows for all four pages, and the notes that say "pressing DONE counts as an edit even when nothing was changed".
- Makes the "Tap Done" lines in videos C, D and D2 wrong.

## Task 2: BACK / DONE and CANCEL / APPLY on the four entry pages (written 2026-12-16 evening, at a854e3bf, #6161)

**Files:** `refbox/src/app/mod.rs` (`Message::KeypadPage` handler, the keypad arm of the view); `refbox/src/penalty_editor.rs`;
`view_builders/keypad_pages/{mod,score_add,penalty_edit,foul_add,warning_add}.rs`; the four pages' inventory rows.

**Interfaces**
- `ListEditor::is_deleted(&self, color: C, index: usize) -> Result<bool>` beside `get_item` (:223); same errors as `get_item`
- `RefBoxApp.entry_opened_with: Option<(KeypadPage, u32)>`: set on EVERY `Message::KeypadPage`, to the page and number as opened for an existing
  penalty, foul or warning that is not marked deleted; `None` for everything else
- `pub(crate) fn entry_unchanged(opened: Option<&(KeypadPage, u32)>, page: &KeypadPage, player_num: u32) -> bool` in keypad_pages/mod.rs:
  true only when `opened` is `Some` and both parts are equal
- each page takes `unchanged: bool` and draws its footer with `cancel_or_back_label` and `confirm_button(!unchanged, <today's DONE message, None while
  refused>, Some(<the page's own CANCEL message>))`. A new goal always passes `unchanged = false`

- [ ] **Step 1: failing tests**: new entry (`None`) is never unchanged; same page and number is unchanged; each of colour, infraction, penalty
  length, team warning and number differing alone is a change, and setting it back is unchanged again; `is_deleted` is false, then true after
  `delete_item`, then false after `edit_item`.
- [ ] **Step 2:** they fail to compile. **Step 3:** implement. **Step 4:** inventory. **Step 5:** tests, then `just check`.
- [ ] **Step 6:** engine session reviews and commits: `feat(refbox): show apply on the entry pages`.

Review focus: unchanged DONE must not turn the row orange or drop an earlier unapplied edit of the same row; a row added in this visit and reopened is an
existing entry (BACK / DONE); DELETE unchanged; the sudden-death goal still goes to the score confirmation.

## Task 3: CANCEL / APPLY on the Portal login page (added 2026-12-16 17:18, PO ruling "1" in the coordinator's chat)

The login is a new entry: always CANCEL / APPLY, APPLY disabled until a code is typed, and it always means "send this code". Replaces "the Portal login
keeps CANCEL / DONE". Both instruction texts say APPLY instead of DONE in all 15 languages, spelled as the button is.

- "A code is typed" = a number above 0. The Portal's codes are six digits and never begin with 0.
- The "Loading..." label is left as it was: the page closes in the same step, so it is never seen.
- Files: `portal_login.rs` (with its test), its call in `keypad_pages/mod.rs`, the 15 `refbox.ftl` files, the login rows of the inventory.

## PO walk (draft)

Needs two teams with lists sharing a #7, one number only White has, and one page with FORCE KEYPAD on: buttons keep a shared number; buttons clear an unshared one; keypad keeps it; EQUAL clears it; each on at least one page, and all four pages for the first.

## Deviations

- Task 1 also corrected inventory rows SCR-ADDWARNING-01 and SCR-ADDFOUL-01, which stated the old rule.
- The failing-test runs were skipped: they would only have shown that the new function did not exist yet.
- Task 2 groups arguments to stay inside clippy's limit of seven: `build_keypad_page` takes `KeypadOriginals`, and the penalty and warning pages take `EntryFooter` instead of `origin`.
- A team warning switched off, given a number and switched on again reads CANCEL / APPLY, though it would save the same warning.
- After the code review: the goal page no longer takes `unchanged` (it was always false), and the choice of which entries are compared moved into `entry_to_compare`, with a test.
