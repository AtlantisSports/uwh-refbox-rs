# Score Confirmation Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Helpers leave changes uncommitted; the session reviews and commits.

**Status:** APPROVED by the PO 2026-12-16 ("1", design chat), the three planning details included. BUILT: tasks 1-5, the walk, the rebase and the final review are done on this branch; not yet on a Raspberry Pi. Code read at master `65b09fe9`; names are given, not line numbers.

**Goal:** One page at the end of the game where the operator corrects the score, adds a last-second goal with its scorer, and confirms a win or a tie on purpose.

**Architecture:** The game engine gets one rule for "what happens if this score is confirmed"; the page label, the note, the countdown and the confirm step all read it. Every change on the page goes to the engine at once. The app's two old pages become one, and the goal page learns to open with no team.

**Tech Stack:** Rust 2024 (MSRV 1.85), iced 0.13, Fluent translations.

**Spec:** `design-design-2026-12-16-score-confirmation.md` (copied to `docs/superpowers/specs/2026-12-16-score-confirmation-design.md` on the branch). Read both.

**Branch / worktree (need the PO's OK):** `feat/refbox/score-confirmation-page`, `~/projects/uwh-refbox-rs-score-confirm`.

## Prerequisites: check before Task 1

1. Engine's "switching team keeps the player number" is merged (PR #6232, open and set to auto-merge 2026-12-16 evening). Build on it: its `ChangeColor` handler and `number_after_team_tap` touch the goal page.
2. Footer button standard: DECIDED (PO, 2026-12-16). The goal page reads CANCEL / APPLY, built by engine on the same branch as item 1. Where this plan says the goal page's DONE, read APPLY; this plan never sets that label.
3. Item O (ties with CONFIRM SCORE off): DECIDED, MOTHBALLED by the PO 2026-12-16, today's behaviour stays (confirmed final by the coordinator). This plan keeps that path separate: `timeout_end_would_end_game` and the `else` arm of `Message::ConfirmScores` are not edited.
4. Re-read the goal page and the `EndTimeout` handler on fresh master; correct this plan if they moved.

## Global Constraints

- `refbox` only, plus `docs/refbox-feature-inventory.md`. No new dependencies, no new `unwrap`/`expect` without a reason, no `#[allow]`.
- Literal English: `Confirm final score with the Chief Referee` / `The indicated score will be automatically confirmed in { $countdown }` / `ADD NEW GOAL` / `CONFIRM` / `CONFIRM TIE` / `Confirming a tie proceeds to extra time`.
- CONFIRM SCORE off behaves exactly as today, one-period games included.
- The in-play EDIT SCORES page does not change. `+` and `-` never touch the goal list.
- Styles come from `app/theme/`; the mockups (`design-mockups/score-confirm/v3/`) are geometry.
- Cargo only through `~/.local/bin/uwh-heavy` (lane rule 9): `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`, one job per call, no coordinator GO.
- Every changed golden trace is listed with its reason in the PR body, and the coordinator is told (the Portal's web refbox follows the same traces).

## Found while planning (approved by the PO with this plan)

- **Clock stopped by hand, then a goal decides sudden death:** the page waits for the operator and never confirms itself (PO ruling 2026-08-28, kept). The countdown line would be false there, so it is hidden.
- **END TIMEOUT on a rugby penalty shot at 0:00:** today the page opens but its countdown never moves. Nobody stopped that clock, so here it now counts down and confirms like every other case.
- **Portal page opened from the confirm page:** its time bar and timeout buttons do nothing while the window is open, as on the goal page.

## Review Focus

1. Double tap on CONFIRM TIE / CONFIRM: the second tap changes nothing. (Task 4, tap table)
2. A tap on `-`, `+` or the goal page's DONE landing after the countdown ended: the finished game's score does not change. (Tasks 3, 4)
3. An ordinary two-half game reaching 0:00 of the FIRST half: no page, half time starts. (Task 2)
4. The last game on a court confirmed from the page: the clock stays stopped at 0:00. (Task 4)
5. One team name known, the other still "winner of game 12": one name, one colour word. (Task 4)

---

### Task 1: one rule for what confirming does, and the countdown built on it

**Files:** Modify and test `refbox/src/tournament_manager/mod.rs`.

**Interfaces, produces:**
- `pub enum ConfirmOutcome { GameEnds, EndsTied, ExtraTime }` (derive `Debug, Clone, Copy, PartialEq, Eq`)
- `fn extra_time_after_period(&self) -> Option<GamePeriod>`: after `SecondHalf`, or `FirstHalf` when `config.single_half`: `PreOvertime` if overtime is allowed, else `PreSuddenDeath` if sudden death is, else `None`. After `OvertimeSecondHalf`: `PreSuddenDeath` or `None`. Any other period: `None`.
- `pub fn confirm_outcome(&self) -> Option<ConfirmOutcome>`: `None` with no confirm pause open. In sudden death, level scores give `ExtraTime` when `sudden_death_resumes_after_confirm` says so, else `EndsTied`.
- `fn lengthen_confirm_pause(&mut self)`: sets the open pause to the longer of its present length and `confirm_pause_duration()`. Called at the end of `set_scores` when a pause is open.

**Countdown rule (`confirm_pause_duration`), `half(x)` = `x / 2`:**
- Sudden death, or no extra time possible: `half(minimum_break)`, as today.
- Otherwise `b = min(length of the coming break, minimum_break)`, `tie = if b >= 60 s { b - 35 s } else { half(b) }`. Level: `tie`. Not level: `min(half(b), tie)`.

- [ ] **Step 1: failing tests.** Table test `confirm_countdown_lengths`, second half, overtime allowed, `(pre_overtime_break, minimum_break, level) -> seconds`:

```rust
[(180, 600, true, 145), (180, 600, false, 90), (60, 600, true, 25), (60, 600, false, 25),
 (45, 600, true, 22.5), (45, 600, false, 22.5), (180, 90, true, 55), (180, 90, false, 45)]
```

  The same rows hold for `OvertimeSecondHalf` with the pre-sudden-death break, and for a one-period `FirstHalf`. Plus: no extra time, minimum break 600 → 300 whatever the score; sudden death → 300.
  - `an_edit_to_a_tie_lengthens_the_countdown`: 180/600, opened at 2-1, `set_scores` 2-2 at +10 s → duration 145 s, `pause_began` unchanged.
  - `an_edit_never_shortens_the_countdown`: opened at 2-2, edited to 3-2 → still 145 s.
  - `confirm_outcome_table`: each row of the spec's "Confirming" table, for `SecondHalf`, one-period `FirstHalf` and `OvertimeSecondHalf`; sudden death level with time left → `ExtraTime`; sudden death level after its maximum ran out → `EndsTied`; no pause → `None`.
- [ ] **Step 2:** `cargo test -p refbox confirm_` → fails to compile (names missing).
- [ ] **Step 3: implement.** `end_confirm_pause` takes its next period from `confirm_outcome` + `extra_time_after_period` in place of its own match. Keep the "unexpected period" warning arm, reached for every period that is not a last scheduled period or sudden death. `confirm_pause_duration` loses its `unreachable!()`.
- [ ] **Step 4:** update existing tied-window tests to the new lengths only (`test_tied_pause_score_confirm_*`, and any whose break the rule trims). A test that changes for any other reason is a stop-and-report.
- [ ] **Step 5:** `cargo test -p refbox tournament_manager` passes except `golden_traces_match_baseline`. Re-bless with `UPDATE_GOLDEN=1`; only `conf_pause=` values and the length of the tied window may differ. Write the list of changed traces, one reason each, into this plan's Deviations.
- [ ] **Step 6: commit** `feat(refbox): leave 35 seconds of the break after confirming a tie`

### Task 2: one-period games and the rugby shot open the page like any other ending

**Files:** Modify and test `refbox/src/tournament_manager/mod.rs`; modify `refbox/src/app/mod.rs` (`Message::EndTimeout`), `refbox/src/tournament_manager/golden/mod.rs` (`Action::EndTimeout`), `golden_traces/`.

**Interfaces**
- Consumes: Task 1's rule.
- Produces: `pub fn in_last_scheduled_period(&self) -> bool` (`SecondHalf`, `OvertimeSecondHalf`, or `FirstHalf` with `single_half`); `pub fn timeout_end_opens_confirm(&self, now: Instant) -> Result<bool>` = as `timeout_end_would_end_game` but whatever the score, using `in_last_scheduled_period`.

- [ ] **Step 1: failing tests**
  - `one_period_game_opens_the_window_at_zero`: single half, decided and level → `updater_tick` at 0:00 gives `TickKind::ConfirmScores`, period still `FirstHalf`; after the window `BetweenGames` / `PreOvertime`.
  - `first_half_of_a_two_half_game_opens_no_window`: tick at 0:00 → `NewSnapshot`, `HalfTime`.
  - `one_period_game_reaches_zero_once`: tick every 100 ms from 3 s before 0:00 until the break has run 2 s; the snapshots' `secs_in_period` changes to 0 exactly once while the period is `FirstHalf` (that change is what sounds the buzzer).
  - `a_goal_in_a_one_period_window_then_confirm_ends_the_game`.
  - `ending_a_level_rugby_shot_by_hand_opens_the_window`: second half, overtime second half and one-period; `timeout_end_opens_confirm` is true, `timeout_end_would_end_game` unchanged (false).
  - `ending_a_shot_by_hand_starts_the_countdown`: after `end_game_ending_timeout`, `*get_start_stop_rx().borrow()` is true.
  - `update_leaves_an_expired_shot_to_the_tick`: level and decided; after `update` the period is unchanged and no window is open; the next `updater_tick` gives `ConfirmScores` with `pause_began` at the shot's end.
- [ ] **Step 2:** run them → fail.
- [ ] **Step 3: implement**
  - `check_time_remaining` and `pause_for_confirm` (both period matches) use `in_last_scheduled_period`.
  - `handle_rugby_pen_shot_end`, clock stopped at 0:00, in a last scheduled period or a sudden death with a maximum: return `Ok(())` and change nothing. The tick that follows opens the window through `could_end_game`, so there is one place that opens it, and it respects the CONFIRM SCORE setting.
  - `end_game_ending_timeout` sends clock-running `true` after the halt.
  - App `EndTimeout`: `let opens = if self.config.confirm_score { tm.timeout_end_opens_confirm(now) } else { tm.timeout_end_would_end_game(now) }`. The golden driver uses `timeout_end_opens_confirm`.
- [ ] **Step 4: tests that pin the old behaviour.** Replace with the new rule: `rugby_shot_ending_a_decided_single_half_game_ends_it_without_panicking`, `rugby_shot_ending_a_level_single_half_game_moves_on_without_a_window`, `rugby_shot_end_handler_on_a_level_second_half_goes_to_overtime_without_a_window`, `rugby_shot_end_handler_opens_the_window_after_a_decided_overtime_second_half`, `rugby_shot_end_handler_does_not_panic_after_a_decided_second_half`, `rugby_shot_ending_in_update_at_sd_expiry_opens_window`. Keep `test_deciding_goal_with_clock_stopped_is_recorded_and_waits` unchanged.
- [ ] **Step 5:** `cargo test -p refbox`; re-bless. Expected changes: the `single_half*` traces gain a confirm window, plus any trace that ends a shot by hand. Record them in Deviations.
- [ ] **Step 6: commit** `feat(refbox): confirm the score at the end of one-period games`

### Task 3: the goal page can open with no team and return to the confirm page

**Files:** Modify and test `refbox/src/app/message.rs`, `app/mod.rs`, `app/view_builders/keypad_pages/mod.rs`, `keypad_pages/score_add.rs`, `app/view_builders/shared_elements.rs`, `tournament_manager/mod.rs`.

**Interfaces, produces:**
- `KeypadPage::AddScore { color: Option<GameColor>, team_score: bool, confirming: bool }`. During play: `Some(color)`, `false`, `false`.
- `fn score_add_can_commit(color: Option<GameColor>, team_score: bool, player_num: u32) -> bool`
- `pub fn add_goal_in_confirm(&mut self, color: Color, player_num: u8, now: Instant) -> bool` on the engine: `false` and no change with no pause open. Goal time 1 s; in sudden death the pause's `clock_time`, or 1 s when that is zero. Uses `add_score_at`.

- [ ] **Step 1: failing tests**

```rust
assert!(!score_add_can_commit(None, true, 0));
assert!(!score_add_can_commit(None, false, 7));
assert!(score_add_can_commit(Some(GameColor::Black), true, 0));
```

  - `panel_role` for `AddScore { color: None, team_score: false, .. }` is `TeamEntry` (grey).
  - `confirm_goal_is_stamped_one_second_before_the_end` (second half, overtime second half, one-period); `confirm_goal_in_sudden_death_takes_the_stopped_time`; `confirm_goal_after_a_maximum_ran_out_is_stamped_one_second`; each checks score, goal list entry and scorer.
  - `confirm_goal_after_the_window_closed_changes_nothing`: returns `false`; score and last game's goals unchanged.
  - `lowering_the_total_keeps_the_goal_record`: add a goal, then `set_scores` one lower → total drops, `goals().len()` unchanged.
- [ ] **Step 2:** run → fail.
- [ ] **Step 3: implement**
  - No team: both team buttons in their unselected style.
  - `ChangeColor` sets `Some(color)`. From no team there is no number to keep, so engine's rule needs no exception.
  - `AddScoreComplete`: when `confirming`, DONE calls `add_goal_in_confirm` (never `add_deciding_goal`), applies a snapshot, then DONE and CANCEL both go to the confirm page while `in_score_confirm_pause()`, else the main page.
  - While `snapshot.conf_pause_time.is_some()`: `build_timeout_ribbon` draws every button greyed with nothing to press, and `make_game_time_button` ignores taps on the time and on play/pause. Keyed on the window, not on this page, so the Portal page opened from the confirm page is covered too.
- [ ] **Step 4:** `cargo test -p refbox` passes; `just lint` clean.
- [ ] **Step 5: commit** `feat(refbox): let the goal page open with no team chosen`

### Task 4: the new confirm page

**Files:** Modify and test `app/mod.rs`, `app/message.rs`, `app/view_builders/confirmation.rs`, `app/view_builders/score_edit.rs`, `app/view_builders/shared_elements.rs`, `tournament_manager/mod.rs`, all 15 `refbox/translations/*/refbox.ftl`.

**Interfaces**
- Consumes: `ConfirmOutcome`, `confirm_outcome`, `AddScore { confirming }`.
- Produces:
  - Engine: `pub fn change_score_in_confirm(&mut self, color: Color, increase: bool, now: Instant) -> bool` (saturating; `false` and no change with no pause open); `pub fn confirm_countdown_running(&self) -> bool` (pause open and the start/stop latch is true).
  - `AppState::ConfirmScores` with no payload. `AppState::ScoreEdit { scores }` and `ScreenKind::ScoreEdit` lose `is_confirmation`.
  - `Message::ConfirmFinalScore { tie: bool }` replaces `ScoreConfirmation`. `Message::AddGoalInConfirm` opens `AddScore { color: None, team_score: true, confirming: true }`. Both are taps in `may_drop_when_late`.
  - `fn known_side_name(team: &ScheduledTeam, partner: Option<&ScheduledTeam>, teams: Option<&TeamList>) -> Option<String>` in `shared_elements.rs`: `Some` only when every team on the side is assigned and in the list; text from `side_name(.., 80)`.
  - `enum PortalDetailReturn { Settings(ConfigPage), ConfirmScores }` in `portal_detail_return`; `fn portal_detail_close_target(ret: Option<PortalDetailReturn>, confirm_open: bool) -> AppState`.

- [ ] **Step 1: failing tests**
  - Engine: `change_score_in_confirm` raises and lowers by one, stops at 0, leaves the goal list alone, does not end sudden death, refuses after the window closed; `confirm_countdown_running` is false for a goal scored with the clock stopped by hand and true in every other way the page opens.
  - `known_side_name`: assigned and listed → name; assigned and not listed, winner-of, seeded → `None`; pod side with both known → `"A + B"`, with one known → `None`.
  - `portal_detail_return_on_open` from `ConfirmScores` and from a `confirming` goal page → `Some(ConfirmScores)`; close target: confirm page when `confirm_open`, else main page; the Settings cases unchanged.
  - Tap table: `ConfirmFinalScore` passes on `ConfirmScores` and is dropped on `MainPage`; both goal page endings are dropped on `ConfirmScores`.
  - `fn confirm_tap_matches(tie: bool, scores: BlackWhiteBundle<u8>) -> bool`: true only when `tie` equals "scores level".
- [ ] **Step 2:** run → fail.
- [ ] **Step 3: the view**, `build_score_confirmation_page(data, scores, names: BlackWhiteBundle<Option<String>>, outcome: Option<ConfirmOutcome>, show_countdown: bool)`. Top to bottom: locked time bar; title; countdown line at `SMALL_TEXT` (absent when `show_countdown` is false, its space kept); ADD NEW GOAL (blue); a black row and a white row, each a name box (`fit_text`, two lines then shrink; colour word when `None`), `-`, the score at `LARGE_TEXT`, `+`; bottom right the green confirm button, with the note to its left only when `outcome == Some(ExtraTime)`. No timeout ribbon. The view arm reads scores, outcome and countdown under one lock.
- [ ] **Step 4: the handlers**
  - All five places that raised the old page raise `AppState::ConfirmScores`.
  - `ChangeScore` on this page → `change_score_in_confirm`, then apply a snapshot.
  - `ConfirmFinalScore { tie }`: ignore with a log line unless `confirm_tap_matches`; else `end_confirm_pause(now)` (an already-ended pause is not an error), apply a snapshot taken at the same `now`, go to the main page. This one path replaces both old ones. First find in git history why the old DONE also called `start_clock` and `update(+2 ms)`. `end_confirm_pause` already sets the clock and wakes the updater, so neither is expected to be needed; if history shows a case it does not cover, stop and report.
  - Add test `confirming_the_last_game_on_a_court_leaves_the_clock_stopped` (engine: confirm, then `updater_tick` → still `Stopped`, 0:00).
  - `AutoConfirmScores` still goes to the main page from any page.
- [ ] **Step 5: remove** the old confirmation builder body, `score_edit.rs`'s confirmation mode, `game_end_advisory_shown` and its tests, and keys `confirm-score`, `final-score`, `confirmation-count-down`, `portal-advisory-at-game-end` in all 15 files.
- [ ] **Step 6: text.** Keys `confirm-final-score`, `confirm-final-score-countdown`, `add-new-goal`, `confirm`, `confirm-tie`, `confirm-tie-extra-time`. English as in Global Constraints; `{c}` below stands for `{ $countdown }`:

| | title | countdown | add | confirm | tie | note |
|---|---|---|---|---|---|---|
| de-DE | Endstand mit dem Hauptschiedsrichter bestätigen | Der angezeigte Spielstand wird in {c} automatisch bestätigt | NEUES TOR HINZUFÜGEN | BESTÄTIGEN | UNENTSCHIEDEN BESTÄTIGEN | Nach bestätigtem Unentschieden folgt die Verlängerung |
| es | Confirma la puntuación final con el árbitro principal | La puntuación indicada se confirmará automáticamente en {c} | AÑADIR NUEVO GOL | CONFIRMAR | CONFIRMAR EMPATE | Al confirmar un empate se pasa al tiempo extra |
| fr | Confirmer le score final avec l'arbitre en chef | Le score indiqué sera automatiquement confirmé dans {c} | AJOUTER UN NOUVEAU BUT | CONFIRMER | CONFIRMER L'ÉGALITÉ | Confirmer une égalité mène aux prolongations |
| id-ID | Konfirmasi skor akhir dengan wasit kepala | Skor yang ditampilkan akan dikonfirmasi secara otomatis dalam {c} | TAMBAH GOL BARU | KONFIRMASI | KONFIRMASI SERI | Mengonfirmasi hasil seri akan berlanjut ke perpanjangan waktu |
| it-IT | Conferma il punteggio finale con il capo arbitro | Il punteggio indicato sarà confermato automaticamente tra {c} | AGGIUNGI NUOVO GOL | CONFERMA | CONFERMA PAREGGIO | Confermando il pareggio si passa ai supplementari |
| ja-JP | 最終スコアを主審に確認してください | 表示中のスコアは {c} 後に自動的に確定されます | 新しい得点を追加 | 確定 | 同点を確定 | 同点を確定すると延長に進みます |
| ko-KR | 주심과 최종 점수를 확인하세요 | 표시된 점수는 {c} 후 자동으로 확인됩니다 | 새 득점 추가 | 확인 | 동점 확인 | 동점을 확인하면 연장전으로 진행됩니다 |
| ms-MY | Sahkan markah akhir dengan ketua pengadil | Markah yang ditunjukkan akan disahkan secara automatik dalam {c} | TAMBAH GOL BARU | SAHKAN | SAHKAN SERI | Mengesahkan seri akan diteruskan ke masa tambahan |
| nl-NL | Bevestig de eindstand met de hoofdscheidsrechter | De aangegeven score wordt automatisch bevestigd over {c} | NIEUW DOELPUNT TOEVOEGEN | BEVESTIGEN | GELIJKSPEL BEVESTIGEN | Na een bevestigd gelijkspel volgt de verlenging |
| pt-PT | Confirme o resultado final com o árbitro principal | O resultado indicado será confirmado automaticamente em {c} | ADICIONAR NOVO GOLO | CONFIRMAR | CONFIRMAR EMPATE | Confirmar um empate avança para a prorrogação |
| th-TH | ยืนยันคะแนนสุดท้ายกับหัวหน้าผู้ตัดสิน | คะแนนที่แสดงจะได้รับการยืนยันโดยอัตโนมัติใน {c} | เพิ่มประตูใหม่ | ยืนยัน | ยืนยันผลเสมอ | เมื่อยืนยันผลเสมอจะเข้าสู่ช่วงต่อเวลาพิเศษ |
| tl-PH | Kumpirmahin ang panghuling puntos sa punong referee | Ang ipinapakitang puntos ay awtomatikong makukumpirma sa loob ng {c} | MAGDAGDAG NG BAGONG GOAL | KUMPIRMAHIN | KUMPIRMAHIN ANG TABLA | Kapag nakumpirma ang tabla, tutuloy sa extra time |
| tr-TR | Final skorunu başhakem ile onaylayın | Gösterilen skor {c} içinde otomatik olarak onaylanacaktır | YENİ GOL EKLE | ONAYLA | BERABERLİĞİ ONAYLA | Beraberlik onaylanırsa uzatmaya geçilir |
| zh-CN | 请与主裁判确认最终比分 | 显示的比分将在 {c} 后自动确认 | 添加新进球 | 确认 | 确认平局 | 确认平局后将进入加时 |

- [ ] **Step 7:** `cargo test -p refbox` and `just lint` pass.
- [ ] **Step 8: commit** `feat(refbox): confirm the final score on one page`

### Task 5: the inventory and the full gate

**Files:** `docs/refbox-feature-inventory.md`; spec and plan copies under `docs/superpowers/`.

- [ ] **Step 1:** rewrite SCR-SCORECONFIRM; cut final-score mode from SCR-SCOREEDIT (02, 03 and 06 go; 04 loses that half); update SCR-ADDSCORE-01 to 04, BEH-SCORE-06 and 07, BEH-PORTAL-11's red-message sentence, and every other line found by `grep -n 'Score Confirmation\|score.confirmation\|final-score'`. Refresh only the code references in lines this step rewrites.
- [ ] **Step 2:** `just check` and `just audit` pass.
- [ ] **Step 3: commit** `docs(refbox): describe the new score confirmation page`

## After the build

1. Claude's quick check in the running app, sound off: page fits at 945x691 in English, German and Thai (the longest text), with long team names.
2. PO walk, numbered steps written against the built screen: a decided game; a tie confirmed by button; a tie left to run out (whistle at 0:30); a tie made and broken on the page; a last-second goal, team and named scorer; a disallowed sudden death goal; a one-period game; a manual game; long names; the Portal tile and BACK; CONFIRM SCORE off.
3. Rebase, `just audit`, built-in `code-review` on the final diff, fixes, the PR-readiness disclosure, then the push question.
4. Tell the coordinator: changed traces; video C3, guide H step 5, guide B step 7 and pictures of the two old pages are stale.

## Deviations

- 2026-12-16, prerequisites re-checked on master `19c0ac06`: all four met. #6232 merged; `tournament_manager/mod.rs` is unchanged since `65b09fe9`;
  `EndTimeout`, `ConfirmScores` and `ScoreConfirmation` still read as the plan assumes (`EndTimeout` has a TIME EDIT hold in its non-ending arm: leave it alone).
  The goal page's APPLY now comes from `confirm_button(true, .., None)`: keep that call, change only what `score_add_can_commit` is given.
  Engine's unpushed fix/refbox/manual-game-number edits `app/mod.rs` too, but only the Settings apply and source-switch code, not these handlers.

- Task 1: `in_last_scheduled_period` was added here, not in Task 2. No traces changed.
- Task 2: `end_timeout` itself ends a shot stopped at 0:00 that the operator ends by hand; the plan's handler change alone would have made END TIMEOUT do nothing with CONFIRM SCORE off.
  An expired timeout countdown reads 0 in the snapshot (it read 65535, which cannot be drawn). With CONFIRM SCORE off, a one-period game running out leaves the open page alone, as before
  (the `else` arm of `Message::ConfirmScores` was edited for this, against the plan, because the spec says setting-off behaviour does not change).
  After END TIMEOUT the countdown now runs with CONFIRM SCORE off too.
- Changed traces: `single_half`, `single_half_decided`, `single_half_drawn`, `single_half_to_overtime` (confirm window after the only period); `game_ending_rugby_penalty_shot` (the countdown moves after END TIMEOUT).
  New: `tied_second_half_leaves_35_seconds` (no existing trace had a break of 1:00 or more).
- Task 4: the old DONE's `start_clock` and `update(+2 ms)` were leftovers from before a3bb6b72 and are gone. `WqyZenHei-Subset.ttf` was regenerated for three new characters.
- PO walk, 2026-12-17: ADD NEW GOAL opens with nothing selected (`team_score: false`), not with TEAM SCORE on as Task 4 says.
- Added 2026-12-17 (PO): in a sudden death without a maximum, the deciding scorer now stays on the stream until the score is confirmed. A goal more than 15 s in used to lose it at once, because its age was
  judged against the 10 ms placeholder clock. Reproduced in the app before the fix. Same commit: one stale comment in `uwh-common/src/uwhportal/live.rs`, against the plan's "refbox only" (PO "1").
- Added 2026-12-17 (final review): a rugby penalty shot that ran out on the same tick as the last period left the game stuck at 0:00, because the window refused to open while the shot was set.
  Already possible in two-half games; this branch had extended it to one-period games. Fixed in `pause_for_confirm`, with a test.
