# Next game's player numbers: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Status:** BUILT 2026-12-17. APPROVED by the PO the same day, including the third-party guide edit. Checked on screen by Claude against master, and walked by the PO, the same day: all four steps passed.

**Goal:** Between games, the player numbers on offer match the Portal: fetched again when a game ends and when REFRESH is tapped.

**Architecture:** The `RecvSchedule` handler settles the next game first, then asks for rosters once, at a single exit. One pure function decides which teams: every team not held yet, plus the next game's two whether held or not. REFRESH also asks for the team names.

**Tech stack:** Rust 2024 (MSRV 1.85), iced 0.13. No new dependency, no translated words.

**Spec:** `docs/superpowers/specs/2026-12-16-recheck-rosters-design.md` (approved 2026-12-17).

**Branch:** `fix/refbox/next-game-player-numbers`, own worktree, from fresh `origin/master`. It does not depend on score confirmation; whoever lands second rebases (both edit `refbox/src/app/mod.rs`, in different places).

## Global constraints
- Crate `refbox` only, plus two docs. No change to `uwh-common`, the Portal, the player grid or RESTART.
- No timed fetch during the break. No new screen, button or message.
- Numbers never move during a game: `game_rosters` is still set only in `handle_game_start`.
- A failed roster fetch keeps the list held and logs (`request_team_roster` already does both).
- An empty answer replaces the held list, which gives the number pad.
- REFRESHING... ends when the schedule arrives or fails, never because of the team names.
- Every cargo job: `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 ~/.local/bin/uwh-heavy cargo ...`.
- Line numbers below are `origin/master` 74a5f99c (`mod.rs` is identical to 7ab99de4); find by name if they have moved.
- Already safe, do not touch: `EventFetchFailed` ends REFRESHING... only for a failed schedule (8832), never for failed team names.

## Review focus
1. A next-game slot with no team yet ("Winner of 12"): that slot asks for nothing, the other is still asked. Task 1 test.
2. A next-game team that is also not held: asked once, not twice. Task 1 test.
3. The next game's number is missing from the new schedule: nothing extra, no panic. Task 1 test.
4. A 40-team event at game end: held teams outside the next game are not asked again. Task 1 test.
5. The team names fail while the schedule is slow: REFRESHING... stays until the schedule answers. No test can build the app, so Task 3 checks it on screen.

---

### Task 1: ask again for the next game's two teams; REFRESH brings team names

**Files:** Modify `refbox/src/app/mod.rs`: near `rosters_for_scheduled_game` (2005), `roster_refresh_tasks` (3762), `Message::RequestPortalRefresh` (6885), `Message::RecvSchedule` (8942). Tests: new module `rosters_to_fetch_tests`, beside `rosters_for_scheduled_game_tests` (15175).

**Interfaces, produced:**
- `fn teams_in_game(schedule: &Schedule, game_num: &GameNumber) -> Vec<TeamId>`: the assigned teams, dark then light; empty for an unknown game.
- `fn rosters_to_fetch(schedule: &Schedule, held: &BTreeMap<TeamId, Vec<u8>>, next_game: Option<&GameNumber>) -> Vec<TeamId>`: each team at most once.

- [x] **Step 1: write the failing tests.** Fixture: game "1" = teams `a` v `b`; game "2" = `c` v `d`; game "3" = `c` v a slot made with `ScheduledTeam::new_pending_assignment_name("Winner of 1")`. `held_all` holds a, b, c and d. Compare as `BTreeSet`, and assert the `Vec` length equals the set's so a repeat fails.

| Test | Call | Expected |
|---|---|---|
| `next_game_teams_are_asked_for_though_held` | `held_all`, next "2" | c, d |
| `other_held_teams_are_not_asked_for_again` | `held_all`, next "1" | a, b |
| `a_next_game_team_not_held_is_asked_for_once` | holds a, b, d; next "2" | c, d |
| `an_undecided_slot_is_not_asked_for` | `held_all`, next "3" | c |
| `no_next_game_asks_only_for_teams_not_held` | holds a, b, c; next `None` | d |
| `a_next_game_missing_from_the_schedule_adds_nothing` | `held_all`, next "99" | empty |

- [x] **Step 2: see them fail.** `cargo test -p refbox rosters_to_fetch`. Expected: does not compile, functions missing.
- [x] **Step 3: write the two functions.** `roster_refresh_tasks` (the kickoff fetch) now uses `teams_in_game`; its behaviour does not change.
- [x] **Step 4: use the rule in `RecvSchedule`.**
  - Take the roster requests out of the first loop over the games; that loop then only collects `courts`.
  - Store `self.schedule = Some(schedule.clone())`, so `schedule` is still there at the end of the handler.
  - Delete the inner `return Task::batch(roster_tasks);` after the snapshot, so the handler has one exit after the Discard and Hold checks. Nothing follows it in that branch.
  - At that exit, read the next game with `self.tm.lock().next_game_info()`, only when `self.current_event_id` is this reply's event; otherwise pass `None`. Release the lock before building requests. Then one `request_team_roster` per team from `rosters_to_fetch`.
  - Keep the existing comment about the 40-team burst, and add why the next game's two are the exception.
- [x] **Step 5: REFRESH.** In the `(Some(event_id), true)` arm, return a batch of `request_teams_list(event_id.clone())` and the existing mapped `request_schedule`. Only the schedule request goes through the `PortalRefreshFinished` mapping.
- [x] **Step 6: correct four comments** that say "a mid-game REFRESH" moves nothing: field `game_rosters` (241), `picker_roster_game` (2042), `handle_game_start` (3683), test `during_play_keeps_the_kickoff_copy` (14975). REFRESH is offered only between games; what can arrive mid-game is an answer from the site.
- [x] **Step 7: run.** `cargo test -p refbox`, then `cargo clippy -p refbox --all-targets --all-features -- -D warnings`. Expected: all pass, except the 3 `--all-targets` lints already on master (queue item 33+34); nothing new.
- [x] **Step 8: commit** (lead, after reading the diff): `fix(refbox): fetch the next game's player numbers again between games`.

### Task 2: documents

**Files:** `docs/refbox-feature-inventory.md`, `docs/third-party-integration.md`; create `docs/superpowers/specs/2026-12-16-recheck-rosters-design.md` and `docs/superpowers/plans/2026-12-17-recheck-rosters.md`.

- [x] **Inventory.** SCR-GAMEINFO-04: REFRESH fetches the schedule, the team names and the next game's two player lists. BEH-PORTAL-06: REFRESH also fetches the team list. BEH-PORTAL-07: every schedule for the linked event also fetches the next game's two teams again; remove "REFRESH does not ask for it again" and "only at the kickoff before that team's game". Refresh only the code references in these three rows.
- [x] **Third-party guide** (a custom site's author reads it to size their site). Call 4: also fetched on REFRESH. Call 9: the two teams of the upcoming game are also asked for each time a schedule arrives, so at each game end and each REFRESH.
- [x] **Commit:** `docs(refbox): describe the extra player number fetches`.

### Task 3: check on screen, then the PO's walk

Practice site: copy `coordination/evidence/engine-keypad-walk-rig` to the scratchpad. The server is `mock/server.py` there. Change it so player lists and team names are read from a JSON file on every request, and so one call can be made slow or failing. The BLACK team of the first game must also play the court's next game (walk step 3 needs it). Sound off, private `XDG_CONFIG_HOME`.

- [x] **Claude, hidden display, master build and branch build.** Read the practice site's request log after each action.

| Action | Branch build | Master build |
|---|---|---|
| REFRESH between games | schedule, team names, exactly two player lists | schedule only |
| Game ends | schedule, then exactly two player lists | schedule only |
| Team names fail, schedule 5 s late | REFRESHING... lasts until the schedule arrives | not applicable |
| Player lists fail | the old numbers stay | not applicable |

- [x] **PO walk** (Claude changes the site between steps; each step fails on the old build unless marked):
  1. Between games, open the penalty page for BLACK and note the numbers. Claude adds number 14 to that team. GAME INFO, REFRESH, then the penalty page again: 14 is there.
  2. Claude renames the WHITE team. REFRESH: the new name shows.
  3. Claude removes number 14 from the site, THEN the PO starts the game. The kickoff fetches BLACK's list again, because BLACK also plays the next game, so the new list arrives during play (check the request log). Open the penalty page during play: 14 is still there. Fails if the kickoff lock is broken; the old build passes it too.
  4. During that game Claude adds number 21 to BLACK and fills the next game's "Winner of" slot. Let the game end and confirm the score. Without a REFRESH, BLACK offers 21 (the old build does not: it fetched BLACK's list at the kickoff only) and WHITE offers the new team's numbers (also true on the old build, which had never held that team).
- [x] **Pre-PR checks:** rebase, `just audit`, `just check`, code-review on the whole diff, disclosure, then the push question to the PO.

## Deviations
- The walk joined steps 1 and 2 (one REFRESH brings in both number 14 and the new name) and opened with a look at the starting numbers.
- Review finding, left as it is: player lists are kept in the order they arrive, so a slow older answer could replace a newer one. Requests give up after 10 seconds and another REFRESH repairs it.
- Walk step 4 as first written passed on the old build too, so number 21 was added to it.
- The comments name the kickoff's own fetch as the usual mid-game answer, not only a login or a RESTART.
- The guide already said, wrongly since an earlier change, that the teams of every listed event are fetched. Left for a separate docs change.
