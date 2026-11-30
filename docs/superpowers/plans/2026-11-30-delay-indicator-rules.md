# DELAY Indicator Rules Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the operator's DELAY figure follow the PO's nine rules: up for the whole break, shown before the first game and after a restart, blank on a court's last game, show/hide with hysteresis, capped at -99:59, true on Windows, and shrinking to fit the banner.

**Architecture:** The engine (`TournamentManager::behind_schedule`) returns `Option<Duration>`: `None` = no next start known (blank), `Some(d)` = whole-second lateness, measured as a signed wall-clock offset so it never subtracts from an `Instant`. The app keeps one `bool` of show/hide memory, updated on the 1 Hz ticks by a pure function that the view also calls; the label caps the figure. The banner's two DELAY lines switch from plain `text` to `fit_text`.

**Tech Stack:** Rust 2024, iced 0.13, `time` 0.3 (already a refbox dependency).

**Spec:** `docs/superpowers/specs/2026-11-30-delay-indicator-design.md` (PO approved 2026-11-30). Rules 1-9 below refer to it.

**Status (2026-11-30):** Tasks 0-4 complete; the walkthrough passed (Indonesian layout and English rules). Only the on-merge memory updates remain. Progress was tracked in the SDD ledger, not these checkboxes.

## Global Constraints

- MSRV 1.85, edition 2024. **No let-chains** (`if let … && let …`): every gate passes them, and MSRV breaks.
- `cargo clippy -D warnings`, zero warnings. No `#[allow]` without discussion.
- No `unwrap()`/`expect()` in production code. No new dependencies. No new translation strings (the `delay` key exists).
- Literal values (PO): appears at **≥ 1:00**; once showing, hides only when **< 0:30** (0:30 shows, 0:29 hides); cap **-99:59** (5999 s), **no "+"**; the figure is always whole (1:30 → `-1:30`).
- Scope: `refbox` only. Never `uwh-common`, LED panel, overlay or overlay-bridge.
- Heavy jobs: every cargo build/test/clippy needs the refbox coordinator's GO first (helpers included). Run with
  `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4` (`RUST_TEST_THREADS=1` for `just check`). Before EVERY cargo run, from the
  worktree: `find refbox stream-manager uwh-common overlay overlay-bridge matrix-drawing fonts led-panel-sim wireless-modes -name '*.rs' -path '*src*' -exec touch {} +`
  (the shared target dir can hand you another worktree's build). refbox is a BIN crate: `cargo test -p refbox --bin refbox <filter>`.
- Helpers leave changes uncommitted; the main session reviews and commits.

## Review Focus

1. **A test event weeks old, refbox left open before kickoff** → DELAY reads `-99:59`, no crash. Pinned by Task 1 `…portal_start_older_than_uptime` and Task 2 `delay_label_capped_at_99_59`.
2. **Sub-second figures at the edges** (portal starts carry milliseconds) → 0:29.9 counts as 0:29 and hides; 59.9 s does not appear. Pinned by Task 1 `…before_first_game_on_time_is_zero_not_a_leak` and Task 2 `delay_hides_at_twenty_nine_seconds`.
3. **SHOW BEHIND TIME switched off and on while 0:45 late** → stays hidden until 1:00. Pinned by Task 2 `delay_memory_resets_when_blank` and the `current_behind_schedule` setting check.
4. **A "last game" court coming back to life** (next game info arrives after `set_no_next_game`) → DELAY measures again. Pinned by Task 1 `test_behind_schedule_returns_when_next_game_arrives_after_last`.
5. **An edit (TIME EDIT, START NOW) just after DELAY appears** → the figure follows on the next 1 Hz tick at the latest (≤ 1 s lag is engine's accepted call). Engine immediacy stays pinned by the existing `…edit_up/edit_down…` tests.

---

### Task 0 (main session): Worktree and branch

- [ ] Fetch master; create worktree `~/projects/uwh-refbox-rs-delay-rules` on new branch `fix/refbox/delay-indicator-rules` from `origin/master` (PO approval of this plan covers the branch). Never branch in the shared checkout.
- [ ] Copy the spec to `docs/superpowers/specs/2026-11-30-delay-indicator-design.md` and this plan to `docs/superpowers/plans/2026-11-30-delay-indicator-rules.md` in the worktree; commit `docs(refbox): add delay indicator design and plan`.
- [ ] Tell the coordinator the worktree exists; first cargo job waits for its GO.

### Task 1 (implementer): Engine — rules 3, 4, 5, 9

**Files:**
- Modify: `refbox/src/tournament_manager/mod.rs` (`behind_schedule` ~3789, `own_lateness` ~3759 removed, `next_game_scheduled_start` ~1804 doc comment, tests ~5380-6500)
- Modify: `refbox/src/app/mod.rs` ~9464 (call site, to compile), `refbox/src/app/view_builders/main_view.rs` (`build_main_view` param + `delay_label` to take `Option`, to compile; single 1:00 threshold kept until Task 2)

**Interfaces:**
- Produces: `pub fn behind_schedule(&self, now: Instant) -> Option<Duration>`: `None` when no next scheduled start is known (portal `start_time` absent AND `next_scheduled_start` None); `Some(Duration::ZERO)` when on time or ahead; otherwise `Some(whole seconds)`.
- Produces (private): `fn next_start_offset(&self, now: Instant) -> Option<time::Duration>`, the signed time from now until the next game's scheduled start (positive = still ahead). Portal: `start_time - OffsetDateTime::now_utc()`. Grid: from `next_scheduled_start` vs `now`, in either direction, via `checked_duration_since`. **Never `Instant::checked_sub`.**
- `build_main_view(…, behind_schedule: Option<Duration>, …)`; `delay_label(behind: Option<Duration>) -> Option<String>`.

- [ ] **Step 1: Write / migrate the failing tests** (in the existing `mod test`, using `behind_test_config()`: reg 23 s, min break 2 s, unless stated)

New tests:
```rust
// Rule 5, the PO's example: before kickoff, break clock stopped at 3:00, portal start 10 min ago.
fn test_behind_schedule_shown_before_first_game_against_a_past_portal_start()
//   TournamentManager::new(GameConfig::default()); set_period_and_game_clock_time(BetweenGames, 180 s);
//   set_next_game(start_time: now_utc() - 10 min)
//   assert_eq!(tm.behind_schedule(now), Some(Duration::from_secs(13 * 60)));

// Rule 5's guard comment ("granularity leak"): on time to the second reads ZERO, not 0:01.
fn test_behind_schedule_before_first_game_on_time_is_zero_not_a_leak()
//   break 180 s, portal start now_utc() + 180 s  → Some(Duration::ZERO)
//   break 180 s, next_scheduled_start = now + 180 s (no portal) → Some(Duration::ZERO)

// Rule 3: the mid-break reset (update() at reset_game_time, which clears current_scheduled_start)
// must not blank DELAY. Build from test_behind_schedule_continuous_across_game_end: a late game ends
// with a GRID next start (next_scheduled_start, no portal time: deterministic) and the break clock
// RUNNING. With it running, now + break remaining is constant, so the figure is too. Sample `before`
// just after end_game; drive update() past post_game_duration so the reset fires; assert
// tm.current_scheduled_start.is_none() (proves it ran), and assert_eq!(tm.behind_schedule(t), before)
// with before > Some(ZERO). Fails on master: the old guard returns ZERO after the reset.
fn test_behind_schedule_stays_up_through_the_mid_break_reset()

// Rule 4: blank on the last game, in game and after it ends.
fn test_behind_schedule_blank_on_last_game()
//   start a game, set_no_next_game(); assert_eq!(tm.behind_schedule(t), None);
//   end_game; assert_eq!(tm.behind_schedule(t2), None);

// Review Focus 4.
fn test_behind_schedule_returns_when_next_game_arrives_after_last()
//   as above to None, then set_next_game(start_time: now_utc() - 60 s) → is_some() and > Some(ZERO)

// Rule 9: a published start older than the computer's uptime. On Windows an Instant cannot precede
// boot, so the old checked_sub(..).unwrap_or(now) collapsed this to ~the break. Fails on the Windows
// CI runner before the fix.
fn test_behind_schedule_portal_start_older_than_uptime()
//   before first game, break 180 s, start_time now_utc() - 30 days
//   assert!(tm.behind_schedule(now) >= Some(Duration::from_secs(30 * 24 * 3600)));
//   same with now_utc() - 365 * 1000 days: no panic, is_some()
```
Migrations (say so in the commit body; delete none silently):
- `test_behind_schedule_zero_before_first_game` → rename `test_behind_schedule_before_first_game_measures_against_the_grid`; same setup; assert `Some(Duration::from_secs(15))`; rewrite its comment (rule 5 reverses the old one).
- `test_behind_schedule_zero_before_first_game_and_when_ahead` → rename `test_behind_schedule_blank_with_no_schedule_before_first_game`; assert `None` (manual mode, nothing known: never invent).
- Remove `test_behind_schedule_last_game_shows_its_own_lateness`, `…_last_game_lateness_reduced_by_skipping_half_time`, `…_last_game_projects_through_remaining_overtime` along with `own_lateness`; `test_behind_schedule_blank_on_last_game` replaces them. Overtime projection stays covered by `test_behind_schedule_projects_through_remaining_overtime`.
- Every other `behind_schedule` assertion: wrap the expected value in `Some(…)`. Its meaning is unchanged.
- `main_view.rs` label tests: pass `Some(…)`; add `assert_eq!(delay_label(None), None)`.

- [ ] **Step 2: Run, expect FAIL** — `cargo test -p refbox --bin refbox behind_schedule` (after GO + touch): compile errors / failures in the new tests.

- [ ] **Step 3: Implement.** Remove the first guard (`BetweenGames && current_scheduled_start.is_none()`) and `own_lateness`. `behind_schedule` = `projected_offset − next_start_offset`, where `projected_offset` is the existing projection (break clock between games; `remaining_play + minimum_break` in game) expressed as a duration from `now`. Floor to whole seconds; clamp below at zero. Rewrite the doc comment: rules 3/4/5/9, and that showing/hiding is the app's job. Update `next_game_scheduled_start`'s doc comment to say it remains only for `start_game`'s anchor and why the past branch cannot be exact on Windows. Call site in `app/mod.rs`: setting off → `None`.

- [ ] **Step 4: Verify the RESTART claim** (rule 9's leftover). Read `app/mod.rs` ~2166: does the `NextGameInfo` passed to `restart_game` carry the portal `start_time` in portal mode? If yes, `current_scheduled_start`'s Windows fallback has no visible effect: note that in the plan's Deviations. If no, stop and report: the main session decides.

- [ ] **Step 5: Run, expect PASS** — the same filter, then `cargo test -p refbox --bin refbox main_view`.

- [ ] **Step 6 (main session): review the diff, commit** `fix(refbox): keep delay up all break, show it pre-game, blank on last game`, then the per-task review.

### Task 2 (implementer): App — hysteresis and cap (rules 6, 7)

**Files:**
- Modify: `refbox/src/app/view_builders/main_view.rs` (constants, `delay_visible`, `delay_label`, `build_main_view` param, tests)
- Modify: `refbox/src/app/mod.rs` (field `delay_showing: bool`; `current_behind_schedule`; `refresh_delay_state`; calls in `Message::PortalUiTick` ~6173 and `apply_tick` ~1936; view call ~9464)

**Interfaces:**
- Consumes: `behind_schedule(&self, now) -> Option<Duration>` (Task 1).
- Produces: `const DELAY_SHOW_AT: Duration = 60 s` (rename of `DELAY_DISPLAY_THRESHOLD`), `const DELAY_HIDE_BELOW: Duration = 30 s`, `const DELAY_CAP: Duration = 5999 s` in `main_view.rs`.
- `pub(in super::super) fn delay_visible(was_showing: bool, behind: Option<Duration>) -> bool`: `None` → false; `was_showing` → `d >= 30 s`; else `d >= 60 s`.
- `fn delay_label(was_showing: bool, behind: Option<Duration>) -> Option<String>`: when visible, `format!("-{}", time_string(min(d, DELAY_CAP)))`.
- `build_main_view(…, behind_schedule: Option<Duration>, delay_was_showing: bool, …)`.
- `App::current_behind_schedule(&self) -> Option<Duration>`: `None` when `show_behind_schedule_time` is off, else `tm.behind_schedule(Instant::now())`. Used by both the view and `refresh_delay_state`.
- `App::refresh_delay_state(&mut self)`: `self.delay_showing = delay_visible(self.delay_showing, self.current_behind_schedule())`.

A timeout does NOT touch `delay_showing` (spec call c): the timeout hide stays in `shared_elements.rs` ~884, unchanged.

- [ ] **Step 1: Write the failing tests** (`main_view.rs` tests; migrate the four existing ones to the new signature)
```rust
fn delay_hidden_below_one_minute_when_not_showing()   // delay_label(false, Some(59 s)) == None; (false, Some(500 ms)) == None
fn delay_appears_at_one_minute()                        // (false, Some(60 s)) == Some("-1:00")
fn delay_stays_down_to_thirty_seconds_once_showing()    // (true, Some(30 s)) == Some("-0:30"); (true, Some(45 s)) == Some("-0:45")
fn delay_hides_at_twenty_nine_seconds()                 // (true, Some(29 s)) == None
fn delay_shows_the_whole_figure()                       // (false, Some(90 s)) == Some("-1:30")
fn delay_capped_at_99_59()                              // (true, Some(100 min)) == Some("-99:59"); (true, Some(70 days)) == Some("-99:59")
fn delay_memory_resets_when_blank()                     // !delay_visible(true, None); then !delay_visible(false, Some(45 s))
```
- [ ] **Step 2: Run, expect FAIL** — `cargo test -p refbox --bin refbox delay_` (GO + touch).
- [ ] **Step 3: Implement** per the Interfaces above. The view passes `self.delay_showing` and `self.current_behind_schedule()`, and the view applies `delay_visible` itself, so a figure that has just dropped to 0:29 never shows between ticks.
- [ ] **Step 4: Run, expect PASS** — the same filter.
- [ ] **Step 5 (main session):** review, commit `fix(refbox): hide delay below 0:30 once shown and cap it at 99:59`, per-task review.

### Task 3 (implementer): Banner — both DELAY lines shrink to fit ((b))

**Files:**
- Modify: `refbox/src/app/view_builders/shared_elements.rs` (`make_delay_line` ~819, its call ~884)

**Interfaces:** `make_delay_line(label: String, value: String, style, labels: &[String], values: &[String])`. The call site passes `labels = [period_text, fl!("delay")]` and `values = [time_text, delay_value]`.

- [ ] **Step 1: Implement.** Label: `fit_text(label).no_wrap().size(SMALL_PLUS_TEXT).min_size(BANNER_MIN_TEXT).shared_with(labels.to_vec()).style(style).align_x(Horizontal::Right)`. Value: the same with `MEDIUM_TEXT`, `values`, `Horizontal::Left`. Keep the row/column geometry, so the banner looks unchanged when there is room (mirror `make_time_view_row` ~765). No unit test is possible for layout; the walkthrough's before/after screenshots are the proof (spec (b)).
- [ ] **Step 2: Verify** — `cargo clippy -p refbox --all-targets -- -D warnings` (GO + touch): clean.
- [ ] **Step 3 (main session):** review, commit `fix(refbox): shrink the delay lines to fit the banner`, per-task review.

### Task 4 (main session): Branch close-out

- [ ] Windows proof (rule 9): with the PO's OK, run `test_behind_schedule_portal_start_older_than_uptime` on Windows via WSL interop: once on Task 1's parent (expect FAIL) and once on HEAD (expect PASS). Without the OK, the PR's required Windows CI job shows PASS only; disclose that the failing run was not seen.
- [ ] Rebase on fresh origin/master; `cargo audit`; `just check` (GO); `code-review` skill on the full diff; fix findings.
- [ ] Walkthrough steps for the PO (leg 2), including a portal or custom site linked with a long period name: BEFORE (master build) and AFTER screenshots of the banner; DELAY up past the 2:00 point of a break; blank on a last game; the 0:30/1:00 thresholds via TIME EDIT. Book refbox with the coordinator.
- [ ] Deviations section here; PR body notes item (a) needed no engine change (rule 8).
- [ ] On merge: update memories `backlog_delay_timer_immediate_during_timeout`, `backlog_text_overflow_delay_and_buttons` (BEEP TEST stays), `project_delay_label_crash_overdue_schedule` (closed), `project_delay_indicator_redesign`; record the owed Pi/Windows tournament check in `project_recent_prs_untested`.

## Deviations

- **Task 1 Step 4 (RESTART finding):** in portal mode RESTART carries the schedule's `start_time`
  (`app/mod.rs` ~2150-2166), so `current_scheduled_start`'s Windows fallback has no visible effect; the
  `start_game` anchor was NOT switched over. A restarted game missing from the schedule falls back to
  `current_grid_slot`, then `current_scheduled_start` (the same exposure as before this branch).
- **Task 1 rule-3 test** uses minimum break 10 s and post-game 5 s, not `behind_test_config()`: with the plain
  config the mid-break reset only fires in the same step that starts the next game, so it is never mid-break.
- **Task 1:** `a_finished_court_does_not_show_a_growing_delay` now expects `None` (rule 4: a parked court is blank).
- **Rule 5 "after a mid-day restart"** means refbox relaunched mid-day: the same between-games path as before
  the first game (`current_scheduled_start` None), so the pre-first-game tests cover it. No separate test.
- **Task 1:** `--all-targets` clippy errors (player_grid.rs:126, game_info_table.rs:1802, app/mod.rs:10124)
  are outside this diff; confirm red on master at close-out.
- **Walkthrough rulings (PO, 2026-11-30):** the figure drops its "-" (reads `5:20`, not `-5:20`; cap `99:59`,
  still no "+"), overriding the literal `-1:30` above. While the banner flashes red in a break's last seconds,
  the DELAY line turns yellow (red between flashes), so it is not lost in the red.
- **Walkthrough finding:** the BEFORE build in Indonesian showed no DELAY line at all: the plain-text label
  "PERTANDINGAN BERIKUTNYA" wrapped and pushed it out of the banner. Task 3 is the fix (a temporary diagnostic
  log proved engine and app both had the figure; it was never committed).
- **Walkthrough part B (PO, 2026-11-30):** the yellow flash is approved. The banner layout is NOT: with two
  equal halves, the Indonesian "PERTANDINGAN BERIKUTNYA" overflows the label half even at the minimum size and
  spills left over the Portal tile, while the value half sits mostly empty. PO ruling: the value column is a
  FIXED width sized for the widest time `##:##` (never re-sized as the clock counts down); the label takes the
  rest and may wrap to two lines, only when both lines fit the banner height (otherwise it shrinks).
- **Layout ruling, as built:** the value column claims the width of `88:88` (a never-drawn sizing string),
  so it does not move as the clock counts down. "Both lines fit the banner height" is applied per line:
  each line is boxed to half the banner, so a wrapped label can never push the other line out. The two
  halves hug the middle, keeping the lines together as before. No unit test (layout); the re-walk is the proof.
- **Re-walk part B (PO, 2026-11-30):** layout better, but the ":" must stay in place as the time counts down
  (as everywhere else in the app), and the label needs a gap before the time. Built: the time is right-aligned
  in its fixed column (all three bundled fonts draw every digit the same width, so the colon is a fixed
  distance from the column's edge), and the label-to-time gap is doubled (16 px).
- **Close-out code-review (high, 90313536..d33fb797): 0 bugs, 6 nits.** Fixed: two stale engine doc comments,
  the stale banner-layout comment, and the wall-clock tests now accept the figure or one second more (a stalled
  runner reads later, never earlier). Kept, disclosed in the PR: (1) the show/hide memory also updates while
  DELAY is not on screen (another page or a timeout), so on return it can first appear at 0:30-0:59. The figure
  is still true and the case needs the lateness to cross 1:00 and fall back while the operator is away; the
  timeout half was already the builder's stated call. (2) a doc paragraph added to the unchanged
  `next_game_scheduled_start`, because this branch changed what reads it.
- **Windows proof (rule 9), PO 2026-11-30:** not run locally (WSL interop sets off Norton and costs ~5 GB); the PR's
  required Windows CI job is the evidence, and the PR discloses that the failing-before run was not seen.
