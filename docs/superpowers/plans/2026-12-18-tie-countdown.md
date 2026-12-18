# One confirm countdown for tied and not tied: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In a period where extra time can follow, the score-confirmation countdown is the same length whether the score is tied or not, so no score edit ever moves it.

**Architecture:** `TournamentManager::confirm_pause_duration` stops looking at the score: it always returns today's not-tied length. With the length now score-independent, `lengthen_confirm_pause` (the "edits may lengthen, never shorten" rule) has nothing to do and is deleted. The golden scenario that pinned the 35-second tie length is renamed and re-blessed.

**Tech Stack:** Rust 2024, MSRV 1.85, crate `refbox` only.

**Spec:** `coordination/design-design-2026-12-18-tie-countdown.md` (copied into the repo by Task 2 as `docs/superpowers/specs/2026-12-18-tie-countdown-design.md`).

**Branch / worktree:** `fix/refbox/tie-confirm-countdown` from a freshly fetched `origin/master`, worktree `~/projects/uwh-refbox-rs-tie-countdown` (made with `git worktree add`, not `EnterWorktree`).

## Global Constraints

- The rule, verbatim from the spec: `b` = the shorter of the coming break (before overtime / before sudden death) and the minimum break between games; countdown = half of `b`, but never more than `b` minus 35 s (when `b` is 1:00 or more); half of `b` when `b` is under 1:00.
- No extra time to come, and sudden death: half the minimum break, unchanged.
- The countdown and the break are both counted from the final buzzer, unchanged. No change to screens, text, translations, CONFIRM TIE or the 0:30 whistle.
- The "under 1:00 = half" branch stays (safety net). The 1:00 settings floor is a SEPARATE later item: do not touch `MIN_PERIOD_LENGTH` or the settings editor.
- Every cargo command goes through `~/.local/bin/uwh-heavy`, in the background, one job per call, with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4` in front, run from the worktree with absolute paths (`cd ~/projects/uwh-refbox-rs-tie-countdown && ...`). No sound card here: if ALSA tests fail randomly, re-run with `-- --test-threads=1`.
- Helpers leave changes uncommitted; the lead reviews and commits.

## Review Focus

- A score edit during the window, in either direction, must leave `duration_of_pause` and `pause_began` exactly as they were (pinned in Task 1).
- `b` between 1:00 and 1:09 still gets the 35-second cap (`b` = 65 s → 30 s; pinned in Task 1's table).
- `b` worked out from a minimum break shorter than the coming break (180/90 → 45 s for a tie too; pinned in Task 1's table).
- Sudden death, tied again: still half the minimum break (existing row, keep it passing).
- No golden trace other than the renamed one may change (checked in Task 1, step 6).

---

### Task 1: One countdown length, whatever the score

**Files:**
- Modify: `refbox/src/tournament_manager/mod.rs` — constants at ~:75-80, `set_scores` ~:528-539, `confirm_pause_duration` ~:3577-3601, `lengthen_confirm_pause` ~:3602-3609, tests `confirm_countdown_lengths` ~:17066, `an_edit_to_a_tie_lengthens_the_countdown` ~:17150, `an_edit_never_shortens_the_countdown` ~:17175
- Modify: `refbox/src/tournament_manager/golden/scenarios.rs` ~:309-320 and ~:941-951
- Delete: `refbox/src/tournament_manager/golden_traces/tied_second_half_leaves_35_seconds.trace`
- Create (by blessing): `refbox/src/tournament_manager/golden_traces/tied_second_half_confirms_at_half_the_break.trace`

**Interfaces:** Produces nothing new. `confirm_pause_duration(&self) -> Duration` keeps its signature; `lengthen_confirm_pause` is removed.

- [ ] **Step 1: Change the tests to the new rule**

In `confirm_countdown_lengths`, the table becomes (break to come, minimum break, level, length):
```rust
(s(180), s(600), true, s(90)),
(s(180), s(600), false, s(90)),
(s(70), s(600), true, s(35)),
(s(70), s(600), false, s(35)),
(s(65), s(600), true, s(30)),
(s(65), s(600), false, s(30)),
(s(60), s(600), true, s(25)),
(s(60), s(600), false, s(25)),
(s(45), s(600), true, Duration::from_millis(22_500)),
(s(45), s(600), false, Duration::from_millis(22_500)),
(s(180), s(90), true, s(45)),
(s(180), s(90), false, s(45)),
```
and the "sudden death only" assertion at its end expects `s(90)`, not `s(145)`.

Replace `an_edit_to_a_tie_lengthens_the_countdown` with `an_edit_never_changes_the_countdown`, using `confirm_window_after_second_half(2-1)`:
- `window_length == s(90)`;
- `set_scores(2-2, opened + s(10))` → `window_length == s(90)`, `pause_began == opened`, `confirm_outcome() == Some(ExtraTime)`;
- `set_scores(2-1, opened + s(20))` → `window_length == s(90)`, `confirm_outcome() == Some(GameEnds)`;
- `set_scores(2-2, opened + s(30))`; `!pause_has_ended(opened + s(89))`; `updater_tick(opened + s(90))` → `TickKind::AutoConfirmScores`, `snap.current_period == PreOvertime`, `snap.secs_in_period == 90`.

In `an_edit_never_shortens_the_countdown`: opened at 2-2, both `s(145)` become `s(90)`; rename it `a_tie_gets_the_same_countdown`.

- [ ] **Step 2: Run them and watch them fail**

Run: `cd ~/projects/uwh-refbox-rs-tie-countdown && CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 ~/.local/bin/uwh-heavy cargo test -p refbox countdown` (background)
Expected: FAIL — `confirm_countdown_lengths` (145 vs 90) and `an_edit_never_changes_the_countdown`.

- [ ] **Step 3: Implement**

- `confirm_pause_duration`: after `usable_break`, return `min(usable_break / 2, usable_break - BREAK_LEFT_AT_AUTO_CONFIRM)` when `usable_break >= MIN_BREAK_TO_LEAVE_TIME`, else `usable_break / 2`. No reference to `self.scores`. Doc comment: same length whatever the score, so no score edit moves it.
- Rename `BREAK_LEFT_AFTER_TIE` → `BREAK_LEFT_AT_AUTO_CONFIRM` (value 35 s unchanged); its doc: how much of the coming break is always left when the window closes on its own, so the 0:30 warning whistle sounds. Update `MIN_BREAK_TO_LEAVE_TIME`'s doc to name the new constant.
- Delete `lengthen_confirm_pause` and its call at the end of `set_scores`.

- [ ] **Step 4: Run them and watch them pass**

Same command. Expected: PASS.

- [ ] **Step 5: Rename and re-bless the golden scenario**

In `scenarios.rs`: `TIED_SECOND_HALF_LEAVES_35_SECONDS_ACTIONS` → `TIED_SECOND_HALF_CONFIRMS_AT_HALF_THE_BREAK_ACTIONS` (actions unchanged); scenario name `tied_second_half_confirms_at_half_the_break`; config unchanged; `run_secs: 160` unchanged with comment `// SecondHalf 5s + conf_pause 90s + 65s of the break, past the 0:30 whistle`. Header comment: a tied second half left to confirm itself with a 3:00 pre-overtime break; the pause runs 1:30 from t=5, the same as a non-tied score, so PreOvertime appears with 1:30 left and passes 0:30, where the warning whistle sounds.
`git rm` the old trace, then bless: `cd ~/projects/uwh-refbox-rs-tie-countdown && UPDATE_GOLDEN=1 CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 ~/.local/bin/uwh-heavy cargo test -p refbox golden_traces_match_baseline` (background).

- [ ] **Step 6: Check the blessed traces**

`git status --short refbox/src/tournament_manager/golden_traces/` must show ONLY the deleted old trace and the new one (any other modified trace = stop and report). In the new trace, `conf_pause` ends at t=95 s, the next row is `PreOvertime` with 90 s left, and the trace reaches below 30 s left.

- [ ] **Step 7: Run the whole refbox suite and clippy**

`... uwh-heavy cargo test -p refbox` then `... uwh-heavy cargo clippy -p refbox --all-targets -- -D warnings` (each in the background). Expected: green, zero warnings.

- [ ] **Step 8: Commit (lead)** `fix(refbox): give a tie the same confirm countdown as any other score`

### Task 2: Docs (lead, in session)

**Files:**
- Modify: `docs/refbox-feature-inventory.md` — SCR-SCORECONFIRM-05 (~:494-502) and BEH-SCORE-05 (~:3114-3125)
- Create: `docs/superpowers/specs/2026-12-18-tie-countdown-design.md` (copy of the spec), `docs/superpowers/plans/2026-12-18-tie-countdown.md` (copy of this plan)

- [ ] **Step 1:** SCR-SCORECONFIRM-05: replace "A tied score leaves 35 seconds … never longer than a tie would get." with "Half of it, tied or not, but always leaving at least 35 seconds of it (half of it when it is shorter than 1:00)." and replace "A change to the score can lengthen a countdown already running, never shorten it" with "A change to the score never changes a countdown already running". BEH-SCORE-05: "2:25 (145 s) on a tie (all but 35 seconds of the 3:00 pre-overtime break) and 1:30 (90 s) otherwise" → "1:30 (90 s), tied or not (half the 3:00 pre-overtime break)"; keep the 0:25 / 2:00 sentences; "The 35 seconds let…" → "The countdown always leaves at least 35 seconds of the break, so the 30-second whistle (BEH-SOUND-06) sounds before extra time". Refresh only the `mod.rs` line refs this branch moved.
- [ ] **Step 2:** Commit `docs(refbox): record the single confirm countdown`.

## After the tasks (lead)
Rebase on fresh `origin/master`; `just audit`; `just check` through uwh-heavy; `code-review` skill on the branch diff; PO walkthrough (book the refbox with the coordinator; sound off; a 3:00 pre-overtime break, tie at the final buzzer → 1:30, + / − on the page never moves it). Tell the coordinator: golden trace renamed (Portal web refbox follows the traces), video C3 step stale, docs lane to check guides for the tie countdown.

## Deviations
(none yet)
