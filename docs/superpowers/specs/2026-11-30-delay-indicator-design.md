# DELAY indicator: full definition + three fixes (engine lane item D) — design

**Status:** All behaviour RULED (rule 9 added after builder check) by the PO in chat 2026-11-30 (engine lane, uwh-refbox-rs-86), one bullet at a time.
NOT YET: builder check (brainstorming's builder-check-prompt.md), then the PO's approval of THIS doc, then
superpowers:writing-plans. Code anchors read on origin/master 564cb40c (2026-11-30) — re-check line numbers.

## Intent

DELAY tells the desk, accurately and at every point of the day, how late the NEXT game on this court will start
against its published start, and it must display cleanly whatever site is linked. The PO asked to "fully define how
this whole delay feature should be working" after noting a jump may have been hidden by the text not fitting.

## The rules (PO rulings 2026-11-30; "today" = unchanged behaviour, "CHANGE" = to build)

1. **Where:** operator screen only, in the clock banner; never the LED panel or overlay. Setting SHOW BEHIND
   TIME/DELAY, default ON. Today. (PO: "correct".)
2. **During a game:** DELAY = (now + remaining play incl. half-time + minimum_break) − next game's published start.
   Stoppages push it up second for second; spare time between starts absorbs first; skipped time pulls it down.
   Today (`TournamentManager::behind_schedule`, tournament_manager/mod.rs ~3789). PO chose "keep".
3. **During the break:** same rule from the break clock (now + break remaining − published start). Today, BUT
   **CHANGE (bug c):** it must stay up for the WHOLE break. Cause: `update()` mid-break reset (~2495) calls
   `reset()` (~990) which clears `current_scheduled_start`; `behind_schedule`'s first guard returns ZERO between
   games when that is None. So ~post_game_duration (120 s) into the break DELAY blanks until kickoff.
4. **CHANGE — last game on a court: BLANK.** PO chose blank, reversing the Sept "own_lateness" fallback. Builder's
   (engine's) call, stated to the PO: blank whenever no next scheduled start is known (also the operator clearing
   next-game info mid-game — indistinguishable). `own_lateness` becomes dead → remove it and its tests honestly.
5. **CHANGE — before the first game and after a mid-day restart: SHOW it.** PO chose to show (option 2), e.g.
   refbox opened 09:10 for a 09:00 first game, min break 3:00 → **-13:00** before kickoff. So the first guard in
   `behind_schedule` (BetweenGames && current_scheduled_start None → ZERO) goes; between games, measure the break
   clock against `next_game_scheduled_start` whenever one is known. This also fixes (3). Watch: whatever the guard's
   comment says about a sub-second "granularity leak" is covered by whole-second flooring + the 1:00 threshold —
   prove it with a test, don't assume. Check manual mode before the first game: does `next_scheduled_start` exist
   there? (If none, blank — never invent one; feedback_never_invent_fallbacks.)
6. **CHANGE — show/hide with hysteresis (PO's literal values):** appears when lateness **≥ 1:00**; once showing,
   hides only when lateness **< 0:30** (0:30 still shows; 0:29 hides). Between, it keeps its previous state and shows
   the true figure (e.g. -0:45). Whole figure always (1:30 → -1:30). Builder's call, stated to the PO: any other
   reason to hide (last game, switch off) resets the state to "not showing". Today: single 1:00 threshold in
   `delay_label` (app/view_builders/main_view.rs:24) — the state must live app-side (the view is pure).
7. **CHANGE — cap at -99:59, no "+".** PO: no "+" because it would widen the text. This also closes the PARKED
   crash (project_delay_label_crash_overdue_schedule: `secs_to_long_time_string` asserts ≤ 5_999_999 s), which rule 5
   makes reachable on any >69-day-old test event before kickoff. Precedent: the LED panel already caps its clock at
   99:59 (uwh-common game_snapshot.rs ~108).
8. **During any timeout: DELAY hidden** (team, ref, penalty shot); the timeout readout takes its slot and DELAY
   returns, updated, when play resumes. Today (shared_elements.rs ~880, `overrun_label.filter(timeout.is_none())`).
   PO chose "keep". This is very likely what item (a) "jumps on a team timeout" was: hidden, then back larger.
   (a) therefore needs NO engine change — record that in the PR.

## (b) Text fit — approach chosen

`make_delay_line` (shared_elements.rs ~819) draws both stacked lines with plain `text` at fixed sizes
(SMALL_PLUS_TEXT label, MEDIUM_TEXT value). Everything else in the banner uses `fit_text` (shrink to fit, shared
sizes so pairs match). Portal/custom sites add the health tile (~954), narrowing the banner. Cause found by code
reading, NOT yet seen — get a real screenshot (portal or custom site linked, DELAY showing, long period name,
e.g. Indonesian) BEFORE and AFTER as walkthrough evidence.

Approaches put to the PO:
1. **CHOSEN — both DELAY lines shrink to fit** via `fit_text` with `shared_with` so the label pair and the value
   pair settle on one size each, `no_wrap`, `min_size(BANNER_MIN_TEXT)`. Guards the class; looks unchanged when
   there is room.
2. Drop the word DELAY, red figure only — rejected: long period names still overflow; loses the label.
3. Move the health tile out of the banner while DELAY shows — rejected: tile jumps, bigger layout change.

## Non-goals

BEEP TEST wrapping (shares the backlog note, not DELAY). Any LED panel / overlay DELAY. Freezing during timeouts or
projecting unused timeouts (PO rejected). Changing the minimum-break / Game Block semantics.

## Process

`tournament_manager` is touched → HEAVY process per .claude/rules/plan-execution.md (per-task review). Branch
suggestion: `fix/refbox/delay-indicator-rules` (scope refbox only). Tests: rewrite the `behind_schedule` tests for
rules 3–5 (the "last game" / own_lateness tests change meaning — migrate, don't delete silently); app-side tests for
hysteresis + cap (pure fns: reference_a_test_cannot_observe_an_emitted_task). Walk: needs portal/custom site for (b).
Update after build: memories backlog_delay_timer_immediate_during_timeout (resolved by rule 8),
backlog_text_overflow_delay_and_buttons (DELAY half done; BEEP TEST stays), project_delay_label_crash_overdue_schedule
(closed by rule 7), project_delay_indicator_redesign (rules 4, 5, 6 supersede parts).

## Builder check (2026-11-30, fresh subagent, read origin/master 9f5e7b20)

Confirmed: rule 4 works in portal mode (`set_no_next_game` at the court's last kickoff, app/mod.rs ~3321); a 1 Hz
`PortalUiTick` redraws even with the clock stopped, so app-side hysteresis state updates fine; manual mode before the
first game has no next start → blank (rule 5's "never invent").

- **Engine's call (minor):** a timeout does NOT reset the rule-6 memory. Rule 8 says DELAY "returns, updated" — a
  timeout is a temporary cover, not a hide reason. So 0:45 showing → short ref timeout → back at ~-0:45+. The timeout
  hide stays purely in the view (shared_elements.rs ~884); hysteresis fn does not take timeout as input.
- **PO RULED (2026-11-30, option 1 — fix properly in THIS branch):** Windows "published start before the computer was switched on" — `next_game_scheduled_start`
  (tournament_manager/mod.rs 1808) does `now.checked_sub(..).unwrap_or(now)`; on Windows `Instant` counts from boot,
  so the subtraction fails and lateness silently collapses to ~min break (e.g. -3:00 instead of -13:00). Hidden today
  by rule 5's removed guard; rule 5 makes it visible. Also feeds `start_game`'s anchor.
  **Rule 9 (build):** measure a published start as a signed offset from the WALL clock (time::OffsetDateTime), never by
  subtracting from an `Instant`, so DELAY is true on every OS. Only `next_game_scheduled_start`'s past-start branch is
  wrong (`calc_time_to_next_game` already floors a past start at minimum_break with no Instant subtraction). Its users
  after D: `behind_schedule` (fix) and `start_game`'s `current_scheduled_start` (remaining reader: `restart_game` ~968,
  where portal mode takes the time from the portal itself — confirm in planning; switch it over too if any visible
  effect is found). Proof: a test with a published start ~30 days old fails on the Windows CI runner today, passes
  after (CI's Windows job is a required check). Also makes rule 7's -99:59 cap reachable on Windows.
