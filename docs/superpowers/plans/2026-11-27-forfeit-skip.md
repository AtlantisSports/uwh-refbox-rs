# Skip a forfeited game (#152 Part 1) Implementation Plan

**Status (2026-11-27):** built on `feat/uwh-common/forfeit-skip`. The game-info "Game N forfeited, skipped" line
this plan describes was removed by PO ruling the same day — see Deviations; everything else is as written there.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Between games, the refbox steps past any game the portal has marked forfeited (or "not played"), counting
down to the next playable game on its court, with no clock run and nothing sent for the skipped game.

**Architecture:** One rule in `uwh-common` decides "is this game skipped" and "what is the next playable game on this
court"; every place the refbox chooses a next game goes through it (guard the class). The refbox app adds one record
— which next game the OPERATOR picked by hand — so a hand pick survives while an automatic pick yields to a forfeit.
Display: a FORFEITED label in the Settings game picker and a "Game N forfeited, skipped" line on the INFORMATION page.

**Tech Stack:** Rust 2024, MSRV 1.85, serde, iced 0.13, Fluent translations.

**Spec:** `docs/superpowers/specs/2026-11-02-forfeit-skip-and-colour-swap-design.md` — "Part 1", "Agreement"
(Forfeit and Not played bullets), "Constraints", "Left to the builder". Part 2 (colour swap) is NOT in this plan.

**Branch:** `feat/uwh-common/forfeit-skip`, fresh worktree `~/projects/uwh-refbox-rs-forfeit-skip` off
`origin/master` (208b38bd at planning). The spec exists only on the parked `feat/uwh-common/colour-swap` branch;
Task 1 copies it in unchanged (`git checkout feat/uwh-common/colour-swap -- <spec path>`) together with this plan.

## Global Constraints

- MSRV 1.85: no let-chains (`if let … && …`) — nothing here compiles at 1.85, so no gate catches them.
- `uwh-common` keeps compiling without std where it does today (the `uwhportal` module is already std-gated).
- No new dependencies. No `unwrap()`/`expect()` in production code without a "why this cannot panic" comment.
- Every new English key goes into all 15 `refbox/translations/*/refbox.ftl` files (`just check` fails otherwise).
- Every cargo command: `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`, and only after the coordinator's GO (lane rule 9).
  The FIRST build in the fresh worktree is announced to the coordinator and waits for its clear.
- Copy, verbatim: info line `Game { $game } forfeited, skipped` (spec sketch) and `Game { $game } not played, skipped`
  (R9); picker label `FORFEITED` (R3). `NOT PLAYED` for the picker is this plan's choice (spec silent) — flagged to PO.
- Wire facts (portal source, `origin/main` 85d6d6084a, `EventGame.Score` / `EventGameScoreSide`): each game in
  `/schedule/privileged` may carry `"score": {"dark": {"value": int|null, "forfeit": bool}, "light": {...}}`;
  `score`, `dark`, `light` may each be null/absent. Forfeited = either side's `forfeit` is true.
- `notPlayed` (agreement, R9) is NOT on portal main yet. We read it per the agreement: optional string; ANY present
  non-null value skips, including an unknown reason. Absent/null = played.

## Review Focus

1. **A forfeit learned while the engine already holds that game** (set automatically at the previous kickoff) — must
   be replaced on the next schedule receipt. Pinned in Task 2 (`held_auto_pick_yields_to_forfeit`).
2. **A forfeited game the operator picked by hand** — must be kept and run as an ordinary game. Task 2
   (`hand_pick_is_kept_even_when_forfeited`).
3. **Every remaining game on the court forfeited** — the court must go to the existing finished state, not hold the
   forfeited game. Task 2 (`all_remaining_forfeited_is_court_finished`) and Task 1 (`next_playable_none_when_rest_skipped`).
4. **Forfeit undone on the portal** — the game returns only if its scheduled start is still in the future. Task 2
   (`unforfeited_game_returns_only_before_its_start`).
5. **A restored (remembered) game that is now forfeited** at start-up — must be skipped like any automatic pick.
   Task 2 (`restored_game_that_is_forfeited_is_skipped`).

---

### Task 1: The skip rule in `uwh-common`

**Files:**
- Modify: `uwh-common/src/uwhportal/schedule.rs` (`Game` ~L226, `Schedule::next_game_on_court` ~L593, tests ~L1828)
- Modify: every struct-literal construction of `uwhportal::schedule::Game` in the workspace (the compiler lists them:
  refbox, schedule-processor, stream-manager, uwh-common tests). Add the two new fields as `None`; nothing else.
- Modify: `docs/third-party-integration.md` — the schedule section gains the optional `score.{dark,light}.forfeit` and
  `notPlayed` fields, what each means to the refbox, and that leaving them out keeps today's behaviour.
- Create: `docs/superpowers/plans/2026-11-27-forfeit-skip.md` (this file) and the spec (copied, see Branch).

**Interfaces — Produces:**
- `pub struct GameScore { #[serde(default)] pub dark: Option<GameScoreSide>, #[serde(default)] pub light: Option<GameScoreSide> }`
- `pub struct GameScoreSide { #[serde(default)] pub value: Option<i32>, #[serde(default)] pub forfeit: bool }`
  (both `Clone, Debug, PartialEq, Eq, Serialize, Deserialize`)
- On `Game`: `#[serde(default)] pub score: Option<GameScore>` and `#[serde(default, rename = "notPlayed")] pub not_played: Option<String>`
- `pub enum SkipReason { Forfeited, NotPlayed }` (`Clone, Copy, Debug, PartialEq, Eq`)
- `impl Game { pub fn skip_reason(&self) -> Option<SkipReason> }` — `NotPlayed` if `not_played.is_some()`, else
  `Forfeited` if either side's `forfeit`, else `None`.
- `Schedule::next_playable_game_on_court(&self, court: &str, after: OffsetDateTime) -> Option<&Game>` — REPLACES
  `next_game_on_court` (delete the old name so every caller is revisited by the compiler); same rules plus skipped games
  are passed over.
- `Schedule::skipped_games_on_court_between(&self, court: &str, after: OffsetDateTime, before: OffsetDateTime) -> Vec<&Game>`
  — games on `court` with `after < start < before` and a `skip_reason`, in start order.

- [ ] **Step 1: Copy in the spec, add the plan file, commit** (`docs(uwh-common): add forfeit-skip spec and plan`).
- [ ] **Step 2: Write the failing tests** in the existing `schedule.rs` test module:
  - `score_forfeit_true_on_either_side_is_forfeited` — JSON game with `"score":{"dark":{"value":null,"forfeit":false},"light":{"value":null,"forfeit":true}}` → `Some(SkipReason::Forfeited)`; mirror for dark.
  - `played_score_is_not_skipped` — `{"dark":{"value":3,"forfeit":false},"light":{"value":1,"forfeit":false}}` → `None`.
  - `null_or_absent_score_is_not_skipped` — `"score": null`, `"score": {"dark": null, "light": null}`, and no key → `None`.
  - `any_not_played_reason_skips` — `"notPlayed":"BothTeamsWithdrew"` and `"notPlayed":"SomethingNew"` → `Some(NotPlayed)`; `"notPlayed": null` → `None`.
  - Rename the five `next_game_on_court_*` tests to `next_playable_*` (same assertions), then add
    `next_playable_passes_over_consecutive_skipped_games` (court 1: 9 forfeited, 11 not-played, 13 plain → from before 9 gives 13)
    and `next_playable_none_when_rest_skipped` (every later game on the court skipped → `None`).
  - `skipped_between_lists_only_this_courts_skipped_games_in_order` — includes a skipped game on another court and a
    skipped game outside the window; asserts exactly the in-window, same-court ones in start order.
- [ ] **Step 3: Run, expect compile failure:** `cargo test -p uwh-common --lib uwhportal::schedule` (after GO).
- [ ] **Step 4: Implement** the Interfaces above; fix every `Game { … }` literal the compiler reports with
  `score: None, not_played: None`; switch the two refbox callers (`refbox/src/app/mod.rs` `handle_game_start` and
  `next_game_from_schedule`) to `next_playable_game_on_court` with no other change (Task 2 changes their logic).
- [ ] **Step 5: Run** `cargo test -p uwh-common` then `cargo build --workspace --all-targets` — both PASS.
- [ ] **Step 6: Write the third-party doc section.**
- [ ] **Step 7: Commit** `feat(uwh-common): read the portal's forfeit and not-played marks`.

### Task 2: Every automatic next-game choice skips; a hand pick is kept

**Files:**
- Modify: `refbox/src/app/mod.rs` — `next_game_from_schedule` (~L10909) and its tests (`refresh_next_game_tests`),
  its caller in the schedule-receipt handler (~L8162), `court_schedule_for` (~L1604), the three Settings APPLY paths
  that set a picked game (~L3794 `apply_picked_game`, ~L3864, ~L3975), `handle_game_start` (~L3177), app state.

**Interfaces:**
- Consumes: Task 1's `next_playable_game_on_court`, `Game::skip_reason`.
- Produces: app field `next_game_picked_by_hand: Option<GameNumber>`; new signature
  `fn next_game_from_schedule(schedule, restore_num, engine_next, picked_by_hand: Option<&GameNumber>, last_played, last_played_start, court, now: time::OffsetDateTime) -> NextGameFromSchedule`.

Rules (replace the doc comment's numbered list to match):
1. **Restore:** the restored game is returned as today UNLESS it is in the schedule and skipped; then search
   `next_playable_game_on_court(court, its start)` (`None` → `CourtFinished`).
2. **Held game:** if `engine_next == picked_by_hand` → keep it, even if skipped (R3 "picked by hand").
   Else if it is in the schedule and skipped → search after its start, as in rule 1.
   Else (an automatic, playable hold) → if an anchor start is known and `next_playable_game_on_court(court, anchor_start)`
   gives a game that starts BEFORE the held game AND after `now`, return that game (a forfeit undone on the portal
   comes back only before its start, R3); otherwise keep the held game.
3. and 4. unchanged (they already use the playable search after Task 1).

- [ ] **Step 1: Write the failing tests** in `refresh_next_game_tests` (extend `game_at` with a forfeited variant;
  existing tests gain `None` for `picked_by_hand` and a fixed `now`):
  - `held_auto_pick_yields_to_forfeit` — engine holds 11 (forfeited), not hand-picked, 13 playable → `Game("13")`.
  - `hand_pick_is_kept_even_when_forfeited` — engine holds 11 (forfeited), `picked_by_hand = Some("11")` → `Game("11")`.
  - `all_remaining_forfeited_is_court_finished` — engine holds 11 (forfeited), 13 forfeited, nothing after → `CourtFinished`.
  - `unforfeited_game_returns_only_before_its_start` — anchor 9, engine holds 13, 11 now playable: `now` before 11's
    start → `Game("11")`; `now` after 11's start → `Game("13")`.
  - `restored_game_that_is_forfeited_is_skipped` — `restore_num = Some("11")` (forfeited), 13 playable → `Game("13")`.
  - `held_playable_game_is_kept_with_no_earlier_candidate` — today's behaviour, pinned.
  - `court_schedule_leaves_out_skipped_games` — `court_schedule_for` on a schedule with a forfeited game omits it
    from BOTH returned lists (the engine's catch-up must never land on it).
- [ ] **Step 2: Run, expect FAIL:** `cargo test -p refbox --bin refbox refresh_next_game_tests` (after GO; add
  `-- --test-threads=1` if ALSA tests flake — memory: no sound card here).
- [ ] **Step 3: Implement.** `next_game_picked_by_hand` is set to the picked number at the three Settings APPLY
  sites, cleared in `handle_game_start` (a started game ends the hand pick) and whenever the current event changes.
  The receipt handler passes it plus `time::OffsetDateTime::now_utc()`. `court_schedule_for` filters
  `game.skip_reason().is_none()`. Log one `info!` line per skip, naming the game and reason.
- [ ] **Step 4: Run** the tests above → PASS, then `cargo test -p refbox` → PASS.
- [ ] **Step 5: Commit** `feat(refbox): skip a game the portal marks forfeited`.

### Task 3: Show what was skipped

**Files:**
- Modify: `refbox/src/app/view_builders/game_info_table.rs` (`Row` enum ~L64, `game_info_rows` ~L84, tests),
  the view that renders `Row` (find it from `Row::Referee`'s renderer), `list_selector.rs` (~L120, `ListableParameter::Game`),
  all 15 `refbox/translations/*/refbox.ftl`.

**Interfaces:**
- Consumes: Task 1's `skipped_games_on_court_between`, `Game::skip_reason`, `SkipReason`.
- Produces: `Row::Note(String)`.

- [ ] **Step 1: Failing tests** in `game_info_table.rs`:
  - `between_games_lists_skipped_games_under_the_upcoming_block` — last game 9, next 13, 11 forfeited and 12
    not-played on the same court → rows contain `Row::Note("Game 11 forfeited, skipped")` then
    `Row::Note("Game 12 not played, skipped")`, directly after the Current block.
  - `no_note_during_a_game_or_without_a_last_game` — in-game snapshot, and between games with `last_game = None` → no `Row::Note`.
- [ ] **Step 2: Run, expect FAIL.**
- [ ] **Step 3: Implement.** Between games only, when uses_remote and both the last game's and the upcoming game's
  starts are in the schedule, push one `Row::Note` per `skipped_games_on_court_between(upcoming.court, last.start,
  upcoming.start)`. Render `Row::Note` as one plain text line in the table's existing text style (no new styling).
  Picker: append ` · FORFEITED` / ` · NOT PLAYED` (keys below) to `game_string_long`'s text for a skipped game;
  the button still picks it (R3).
- [ ] **Step 4: Translations.** Keys: `gi-game-forfeited-skipped = Game { $game } forfeited, skipped`,
  `gi-game-not-played-skipped = Game { $game } not played, skipped`, `game-forfeited = FORFEITED`,
  `game-not-played = NOT PLAYED`. All 15 files; non-English text marked in the PR as machine-translated, owing a check.
- [ ] **Step 5: Run** `cargo test -p refbox` and `just check` → PASS.
- [ ] **Step 6: Commit** `feat(refbox): show which games were skipped as forfeited`.

---

## Acceptance (the PO's walk, against the dev portal, after the final review)

1. Mark the next game on the walk court forfeited on the dev portal, press REFRESH between games: NEXT GAME counts to
   the following game's scheduled start; INFORMATION shows "Game N forfeited, skipped".
2. Forfeit two in a row: both skipped, two lines.
3. Forfeit every remaining game: the court shows its finished state.
4. Pick the forfeited game by hand in Settings: it is kept and plays normally.
5. Untick the forfeit before that game's start, REFRESH: it comes back as the next game.
"Not played" cannot be walked until the portal ships `notPlayed`; covered by Task 1 tests only.

## Deviations

- **Task 2 signature:** `next_game_from_schedule` takes 7 arguments, not 8 — `last_played` and `last_played_start`
  became one `Anchor { game, remembered_start }`, so no `#[allow(clippy::too_many_arguments)]` was needed (rust.md).
- **Task 2 test location:** `court_schedule_leaves_out_skipped_games` sits in `court_schedule_for_tests`, which has
  the rule helpers it needs.
- **Task 2 hand-pick rule (final-review fix):** a Settings APPLY records a hand pick only when the chosen game
  differs from the game the engine held when APPLY began. As first built, every Game-page APPLY between games marked
  the automatic next game as picked by hand, so its later forfeit would not have been skipped.
- **Task 3 picker label:** the ` · FORFEITED` / ` · NOT PLAYED` suffix is added in the picker only, not inside the
  shared `game_string_long`, which other screens use.
- **Task 3 skipped-games note removed (PO ruling 2026-11-27):** the "Game N forfeited, skipped" lines in the
  game-info table are gone entirely, with their two translation keys. The info table is shared with the main
  screen, where the notes could squeeze other rows to nothing. The picker's ` · FORFEITED` / ` · NOT PLAYED`
  marks and the "Skipping game" log line remain.
- **Task 3 CJK wording:** ja-JP, ko-KR and zh-CN text uses only characters already in the bundled CJK font subset.
- **Known limit:** a hand pick is not remembered across a restart. After a restart, a restored out-of-order pick is
  treated as automatic, and an earlier playable game that has not started yet takes its place on the next refresh.
