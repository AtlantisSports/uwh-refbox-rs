# Game number in MANUAL GAMES: implementation plan

> **For agentic workers:** one task, carried out by the `implementer` helper, reviewed and committed by the engine session. Moves to `docs/superpowers/plans/2026-12-16-manual-game-number.md` on the branch. Heavy process (game state): task review, then whole-branch code-review.

**Status:** BUILT 2026-12-16, rebased on offline recovery (#6230) and the keypad change (#6232). PO walk passed the same day, all 7 steps. PLAN APPROVED by the PO 2026-12-16 ("1", as written, incl. KEEP GAME renames the running game).

**Goal:** In MANUAL GAMES the number the operator typed is the one used, and a number they never touched is never wiped.

**Architecture:** Two small functions in `refbox/src/app/mod.rs` hold the rule (fill a blank from the live game; hand a typed number to the engine). The four places that commit manual games, and the MANUAL GAMES button, call them. No engine (`tournament_manager`) change.

**Scope:** `refbox` only. Branch `fix/refbox/manual-game-number`, worktree `~/projects/uwh-refbox-rs-manual-number`, off `origin/master` AFTER #6161 merges (it changes the same file and the Game Number page).

**Scope Card**
Task: make the next game's number survive in MANUAL GAMES: a number typed while switching to manual is used on APPLY, and a number nobody changed is left alone.
Explicitly not doing: the keypad team-switch work; how CUSTOM or UWH PORTAL pick games, or bringing back a custom event after two taps; building on the parked source-switch branch.

## The faults (line numbers at a854e3bf)

- **A.** `apply_game_options` (mod.rs:3993) and END GAME in `apply_switch_to_manual_confirmation` (:4575) call `reset_to_manual_break` and never read `edited.game_number`. Next game is 1. Seen in the 12-16 walk log. KEEP GAME drops it too.
- **B.** `SelectGameSource` (:7716) blanks the number on remote -> manual even when the LIVE source is already Manual. APPLY then stores a blank next game; `no_startable_next_game` is true, the break holds at 0:00 and START NOW is grey. Code read, not run.
- **C.** Found while planning. Switch to manual with no number typed, APPLY, go back into GAME OPTIONS in the same Settings visit, change any length, APPLY. The editor still holds the blank, so the config branch of `apply_game_options` stores it. Same result as B. Code read, not run.

## The rule

| Situation | Number typed | Nothing typed |
|---|---|---|
| Switch to manual, between games | becomes the next game | next game is 1, as now |
| Switch to manual during a game, END GAME | becomes the next game | next game is 1, as now |
| Switch to manual during a game, KEEP GAME | renames the running game, as GAME already does in manual | running game keeps its number, as now |
| Already in manual, MANUAL GAMES off then on | back to the number in use | back to the number in use |
| Already in manual, any APPLY with the number blank | n/a | the number in use is kept |

After a switch is applied, the GAME tile shows the number now in use, not a blank.

## Global constraints

MSRV 1.85; no new `unwrap`/`expect`/`#[allow]`; no new strings or dependencies. Cargo only on the coordinator's GO, `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`.

## Review focus

- The game ends by itself while the KEEP GAME question is up: the typed number must become the NEXT game, not count on to number + 1. `use_manual_number` reads the period when it runs, so it covers this; tested.
- Already in manual, mid-game, MANUAL GAMES off then on, APPLY: no "game number changed" question.
- A non-numeric number ("G27") kept by KEEP GAME with nothing typed: kept.
- Courts set to 3, 12 typed while switching: 12, then 15.
- CUSTOM or PORTAL live, MANUAL GAMES on then off: still blank, still blocked until a game is picked.

## Task 1

**Files:** `refbox/src/app/mod.rs`; `docs/refbox-feature-inventory.md` (SCR-GAMEOPTS-01, -19, -20); one sentence in ADR 017 (docs/decisions/017-portal-data-lifecycle.md:161-168, which says the switch resets the number): a number typed before APPLY is used.

**Interfaces** (beside `game_number_after_edit`, :1122)
- `fn live_game_number(tm: &TournamentManager) -> GameNumber`: `next_game_number()` in `BetweenGames`, otherwise `game_number()`
- `fn staged_or_live_number(staged: &str, live: &str) -> GameNumber`: live when staged is blank, otherwise staged
- `fn use_manual_number(tm: &mut TournamentManager, typed: &str)`: blank does nothing; `BetweenGames` calls `set_next_game` with no timing and no start; otherwise `set_game_number`

- [ ] **Step 1: failing tests**
```rust
// staged_or_live_number
assert_eq!(staged_or_live_number("", "12"), "12");
assert_eq!(staged_or_live_number("15", "12"), "15");
// a_number_typed_while_switching_is_the_next_game: 180 s nominal break, linked engine,
// reset_to_manual_break(now), then use_manual_number(&mut tm, "12")
assert_eq!(tm.next_game_number(), "12");
assert!(tm.clock_is_running());
assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(180)));
// run the break out with update(): the game that starts is 12, and live_game_number is "12"
// nothing_typed_leaves_game_one_next: as above with ""
assert_eq!(tm.next_game_number(), "1");
// courts_step_on_from_the_typed_number: step 3, play game 12 out
assert_eq!(tm.next_game_number(), "15");
// keep_game_renames_the_running_game: game "11" running, "12" typed
assert_eq!(tm.game_number(), "12");
// keep_game_with_nothing_typed_keeps_the_number: "G27" running, ""
assert_eq!(tm.game_number(), "G27");
// a_game_that_ended_first_gives_the_number_to_the_next_game: between games, "12"
assert_eq!(live_game_number(&tm), "12");
```
- [ ] **Step 2:** run them: they fail to compile, functions missing.
- [ ] **Step 3:** write the three functions.
- [ ] **Step 4: the MANUAL GAMES button.** In `SelectGameSource`, remote -> manual: the number becomes `live_game_number` when `self.source` is `Manual`, blank otherwise.
- [ ] **Step 5: APPLY.** In `apply_game_options`, after the blocked check and only when live AND edited source are Manual, write `staged_or_live_number` back into `edited_settings.game_number`. Both later branches and the confirmation handlers then read a real number. In the `switching_to_manual` branch call `use_manual_number` after `reset_to_manual_break`.
- [ ] **Step 6: the mid-game question.** Call `use_manual_number` in END GAME after `reset_to_manual_break`, and in KEEP GAME after `clear_portal_next_game`. Before any snapshot is generated.
- [ ] **Step 7:** after each of the three switches, write `live_game_number` into `edited_settings.game_number`.
- [ ] **Step 8:** inventory rows. Refresh `path:line` only in rows rewritten.
- [ ] **Step 9:** new tests pass, then `just check`.
- [ ] **Step 10:** engine session reviews the diff, commits `fix(refbox): keep the game number in manual games`, then task review.

No test can build `RefBoxApp`, so steps 4-7 are proved only by the walk.

## PO walk (draft; each step fails on today's build)

1. Custom site live, between games: MANUAL GAMES on, type 12, APPLY. Next game reads 12 (today 1).
2. Same visit: back into GAME OPTIONS. GAME shows 12. Change HALF LENGTH, APPLY. Still 12.
3. MANUAL GAMES off, then on. GAME still shows 12. Change a length, APPLY. START NOW is lit and starts game 12.
4. Custom site live again: MANUAL GAMES on, type nothing, APPLY, back in, change a length, APPLY. Next game 1, START NOW lit (today blank and grey).
5. During a custom-site game: MANUAL GAMES on, type 20, APPLY, KEEP GAME. The running game reads 20 and its clock does not stop.

## Before the walk

Test-merge with `fix/refbox/offline-recovery` (edits the same confirmation handler); whichever lands second re-checks.

## Deviations

- Step 7 is one small method, `stage_live_game_number`, called in all three places.
- Inventory rows BEH-GAME-FLOW-22 and -23 were also corrected: they stated the old numbering.
- The failing-test run was skipped: it would only have shown that the new functions did not exist yet.
