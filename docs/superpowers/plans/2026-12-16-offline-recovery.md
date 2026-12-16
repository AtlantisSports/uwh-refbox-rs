# Offline Recovery Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A refbox started without internet loads its event list, schedule and team names by itself once the site can be reached, and never shows "could not reach the site" as a rejected token.

**Architecture:** The once-a-second `Message::PortalUiTick` asks small pure rules in a new file, `refbox/src/app/offline_recovery.rs`, whether a retry is due, and sends it. A failed request now sends its own message, so a retry is timed from the end of the last attempt. The token flag changes from `Option<bool>` to a four-state enum.

**Tech Stack:** Rust 1.85 / edition 2024, iced 0.13, tokio, reqwest 0.12. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-16-offline-recovery-design.md`

## Global Constraints

- `refbox` only. No change to `uwh-common`, the Portal, or how results are queued, retried or expired.
- Retry interval: 15 s after the last attempt ENDED. Reuse `portal_manager::health::DEGRADED_CADENCE`. Every request gives up after `REQUEST_TIMEOUT` (10 s), which is below 15 s.
- New label, exactly: `No Connection`, grey. Existing labels and colours do not change.
- A server error counts as a rejected token, as today.
- The launch request for the event list stays, whatever the source. So does the one on switching to the Portal.
- No new `unwrap()`/`expect()` without a comment saying why it cannot panic; no `#[allow]`.
- `update()` cannot be tested here (no test builds a `RefBoxApp`), so every decision goes in a pure function with a test.
- Cargo: only with the coordinator's GO, one command at a time, with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`, from this worktree.
- Helpers never commit. The lead reviews, then commits.

## Additions to the spec (found while planning, from the code; approved by the PO 2026-12-16)

1. **The list or schedule can arrive while Settings is open.** `RecvSchedule` stores it but does not touch the next game while `edited_settings` is `Some`, and closing Settings does nothing more. The remembered game would keep no start time and no timing rule until REFRESH. An operator watching "Loading..." is on that page, so the restore must run when Settings closes (Task 2).
2. **A login attempt that cannot reach the site** returns `NoAction` after the row was set to "Checking...", and nothing ever clears it. It must end in the right state (Task 3).

## Review Focus

1. The site answers 200 with a web page instead of data: an answer, so not asked again (Task 1).
2. REFRESH pressed with no connection: the button must stop saying "Refreshing..." (Task 1, walk step).
3. The list arrives while Settings is open: the remembered game is restored when Settings closes (Task 2).
4. A login attempted with no connection: the row does not stay on "Checking..." (Task 3).
5. Another event picked, then CANCEL, while the linked event's data is still missing: the linked event is still retried (Task 1).

---

### Task 1: The event list, schedule and team names are asked for again

**Files:**
- Create: `refbox/src/app/offline_recovery.rs` (declare it in `refbox/src/app/mod.rs` beside `mod event_store;`)
- Modify: `refbox/src/portal_manager/mod.rs` (beside `classify_error`), `refbox/src/app/message.rs`, `refbox/src/app/mod.rs`

**Interfaces, produced:**

```rust
// offline_recovery.rs
/// When the last attempt failed. `None` = nothing to repeat: never failed, or one is in flight.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetryClock(Option<Instant>);
impl RetryClock {
    pub(crate) fn failed(&mut self, now: Instant);
    pub(crate) fn issued(&mut self);
    pub(crate) fn due(&self, now: Instant) -> bool; // failed at least 15 s ago
}
pub(crate) fn event_list_retry_due(clock: RetryClock, committed: GameSource,
    staged: Option<GameSource>, list_loaded: bool, now: Instant) -> bool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventFetch { Schedule, Teams }

/// Fetches that could not reach the site, keyed by event so one event never replaces another.
#[derive(Debug, Default)]
pub(crate) struct EventFetchRetries(BTreeMap<(EventId, EventFetch), Instant>);
impl EventFetchRetries {
    pub(crate) fn unreachable(&mut self, event: EventId, fetch: EventFetch, now: Instant);
    pub(crate) fn issued(&mut self, event: &EventId, fetch: EventFetch);
    pub(crate) fn clear(&mut self);
    /// Forgets entries `wanted` rejects, then removes and returns the ones that are due.
    pub(crate) fn take_due(&mut self, now: Instant,
        wanted: impl Fn(&EventId, EventFetch) -> bool) -> Vec<(EventId, EventFetch)>;
}
/// In use (linked or staged), held by `source`, and that piece still missing.
pub(crate) fn still_wanted(events: &EventStore, source: GameSource, linked: Option<&EventId>,
    staged: Option<&EventId>, event: &EventId, fetch: EventFetch) -> bool;

// portal_manager/mod.rs
/// True only when no answer came back. False for an unusable address, any HTTP answer,
/// and an answer whose body is not the expected data.
pub(crate) fn site_did_not_answer(e: &(dyn std::error::Error + 'static)) -> bool;

// message.rs
EventListFailed,
EventFetchUnreachable(EventId, EventFetch, u64), // u64 = site generation
```

- [x] **Step 1: Write the failing tests in `offline_recovery.rs`**

Use `let t = Instant::now()` and `t + Duration::from_secs(n)`. Build events as `event_store.rs`'s test `event()` does.

```rust
// the_list_is_asked_for_again_fifteen_seconds_after_a_failure
let mut c = RetryClock::default(); c.failed(t);
assert!(!event_list_retry_due(c, Portal, None, false, t + secs(14)));
assert!(event_list_retry_due(c, Portal, None, false, t + secs(15)));
// nothing_is_asked_while_a_request_is_in_flight
assert!(!event_list_retry_due(RetryClock::default(), Portal, None, false, t + secs(60)));
c.issued();
assert!(!event_list_retry_due(c, Portal, None, false, t + secs(60)));
// a_loaded_list_is_never_asked_for_again: c failed at t, list_loaded true, t + 60 -> false
// only_the_portal_source_repeats: committed Manual or Custom, staged None -> false
// a_staged_portal_source_repeats: committed Manual, staged Some(Portal) -> true

// a_missing_schedule_is_asked_for_again_once
r.unreachable(a.clone(), Schedule, t);
assert!(r.take_due(t + secs(14), |_, _| true).is_empty());
assert_eq!(r.take_due(t + secs(15), |_, _| true), vec![(a.clone(), Schedule)]);
assert!(r.take_due(t + secs(60), |_, _| true).is_empty()); // in flight now
// an_unwanted_fetch_is_forgotten: take_due(t + 1, false) then take_due(t + 60, true) -> empty
// a_new_request_replaces_the_wait: unreachable, issued, take_due(t + 60) -> empty
// looking_at_another_event_keeps_the_linked_one_waiting
r.unreachable(linked, Teams, t); r.unreachable(other, Schedule, t);
// with still_wanted(linked = Some(linked), staged = None): returns exactly [(linked, Teams)]

// still_wanted: true when that piece is None; false once it is Some; false for an event neither
// linked nor staged; false for source Manual; a custom event is wanted under Custom, not Portal.
```

- [x] **Step 2: Write the failing tests in `portal_manager/mod.rs`**, beside `a_genuine_transport_failure_is_still_a_connectivity_failure`

```rust
// no_answer_is_worth_asking_again: GET http://127.0.0.1:1/ -> true
// an_unusable_address_is_not_worth_asking_again: GET "localhost:9099" -> false
// an_error_the_site_sent_is_an_answer: any non-reqwest boxed error (`"refused".into()`) -> false
// a_web_page_instead_of_data_is_an_answer:
//   a tokio TcpListener on 127.0.0.1:0 answers one request with
//   "HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n<html></html>";
//   the error of `.json::<serde_json::Value>()` -> false
// a_reply_cut_off_part_way_is_not_an_answer:
//   same, but "Content-Length: 500" and the socket closed after the 13 bytes -> true
```

- [x] **Step 3: Run and see them fail**

Run: `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 cargo test -p refbox offline_recovery`
Expected: does not compile, the functions do not exist.

- [x] **Step 4: Implement the pure functions.** `site_did_not_answer`: downcast to `reqwest::Error`; false if `is_builder()`; false if `is_decode()` and its `source()` is a `serde_json::Error`; otherwise true.

- [x] **Step 5: Wire it in `app/mod.rs` and `message.rs`**

- Fields `event_list_retry: RetryClock` and `event_fetch_retries: EventFetchRetries`.
- `request_event_list`, `request_teams_list` and `request_schedule` become `&mut self` and call `issued` first. Clone the event id where a caller holds a borrow of `self`. `request_event_list` failing sends `EventListFailed`; its no-client arm stays `Task::none()` (a bad address cannot cure itself).
- `request_teams_list` and the schedule half of `request_schedule`: on an error where `site_did_not_answer`, send `EventFetchUnreachable(event_id, .., issued_at)`; otherwise `NoAction`, as now. A failed referee-name fetch stays a warning.
- `EventListFailed` handler: `failed(Instant::now())`. `RecvEventList` handler: `issued()`.
- `EventFetchUnreachable` handler: for `Schedule`, first clear `is_refreshing` on `GameDetailsPage`, exactly as `PortalRefreshFinished` does (REFRESH only translates `NoAction`, so without this the button sticks). Then drop it if `!reply_is_current(..)`; otherwise record it.
- `repoint_client`: `event_fetch_retries.clear()` where `site_generation` is bumped.
- `PortalUiTick`: if `event_list_retry_due(self.event_list_retry, self.source, staged source, self.events.portal_list_loaded(), now)`, batch `request_event_list()`. If `site_serves(self.current_site.kind, self.reply_source())`, batch a request for each `take_due(now, still_wanted ..)`. Keep the two existing calls in that arm.
- `message.rs`: both messages are background messages. Put each in every list `PortalRefreshFinished` is in; add an equality arm for the one with data. Add both to the test `background_messages_are_never_ignored`.

- [x] **Step 6: Run the tests**

Run: `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 cargo test -p refbox`
Expected: all pass.

- [x] **Step 7: Lead reviews and commits:** `fix(refbox): reload event data after an offline start`. The spec and this plan go in their own commit before it: `docs(refbox): plan offline recovery`.

---

### Task 2: A restore held back by an open Settings page runs when Settings closes

**Files:** Modify `refbox/src/app/mod.rs` (`ConfigEditComplete` handler; new function and tests beside `schedule_reply_action`)

**Interfaces, produced:** `fn restore_waits_on_settings(restore_pending: bool, schedule_loaded: bool, period: GamePeriod) -> bool`

- [x] **Step 1: Write the failing test** `a_restore_held_by_settings_runs_only_between_games`

```rust
assert!(restore_waits_on_settings(true, true, GamePeriod::BetweenGames));
assert!(!restore_waits_on_settings(false, true, GamePeriod::BetweenGames)); // already used, or APPLY chose
assert!(!restore_waits_on_settings(true, false, GamePeriod::BetweenGames)); // nothing to act on yet
assert!(!restore_waits_on_settings(true, true, GamePeriod::FirstHalf));
```

- [x] **Step 2: Run it and see it fail** (same command as Task 1 Step 6; does not compile).
- [x] **Step 3: Implement.** In `ConfigEditComplete`, after `edited_settings = None` and the move to the main page: when it answers true and an event is linked, return `self.handle_message(Message::RecvSchedule(event, schedule, self.site_generation))` with clones of the linked event and `self.schedule`. No network. `handle_message`, not `update`, so the repeated-message guard still sees the tap that closed Settings. `pending_restore_game` is already cleared at kickoff and by every APPLY.
- [x] **Step 4: Run the tests.** Expected: all pass.
- [x] **Step 5: Commit:** `fix(refbox): restore the game when settings closes`

---

### Task 3: The "No Connection" state of the ACCESS TOKEN row

**Files:**
- Modify: `refbox/src/app/offline_recovery.rs`, `refbox/src/app/message.rs`, `refbox/src/app/mod.rs`, `refbox/src/app/view_builders/configuration.rs`, `refbox/src/portal_manager/mod.rs` (`classify_error` becomes `pub(crate)`), `refbox/translations/*/refbox.ftl` (all 15)

**Interfaces:**
- Consumes: `RetryClock` from Task 1.
- Produces, in `offline_recovery.rs`:

```rust
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TokenStatus { #[default] Checking, Connected, Rejected, NoConnection }
impl TokenStatus { pub(crate) fn locks_pickers(self) -> bool; } // Rejected only
pub(crate) fn token_status_after_error(e: Box<dyn std::error::Error>) -> TokenStatus;
pub(crate) fn token_status_after_failed_login(holds_key: bool,
    e: Box<dyn std::error::Error>) -> Option<TokenStatus>; // None = leave the row as it is today
pub(crate) fn token_recheck_due(clock: RetryClock, status: TokenStatus, game_page_open: bool,
    now: Instant) -> bool;
```

`EditableSettings::uwhportal_token_valid: Option<bool>` becomes `token_status: TokenStatus` (`None` → `Checking`, `Some(true)` → `Connected`, `Some(false)` → `Rejected`). `Message::RecvTokenValid(EventId, bool, u64)` becomes `RecvTokenStatus(EventId, TokenStatus, u64)`.

- [x] **Step 1: Write the failing tests**

```rust
// only_a_rejection_locks_court_and_game
assert!(TokenStatus::Rejected.locks_pickers());
for s in [Checking, Connected, NoConnection] { assert!(!s.locks_pickers()); }
// a_site_that_could_not_be_reached_is_no_connection: GET http://127.0.0.1:1/ -> NoConnection
// a_request_that_was_never_sent_is_no_connection: GET "localhost:9099" -> NoConnection
// an_error_answer_is_a_rejection: `"401".into()` -> Rejected
// a_login_that_could_not_connect:
//   holds_key true + unreachable -> Some(NoConnection); false + unreachable -> Some(Rejected);
//   either + an error answer -> None
// the_row_is_rechecked_only_while_it_is_showing_no_connection: failed at t:
//   NoConnection, open, t+14 -> false; t+15 -> true; page closed -> false; Rejected -> false;
//   after issued() -> false
```

Update `remote_switch_leaves_token_indicator_rejected_not_unknown` to the new type, same meaning.

- [x] **Step 2: Run them and see them fail** (does not compile).
- [x] **Step 3: Implement**

- Field `token_recheck: RetryClock`. `check_uwhportal_auth` becomes `&mut self`, calls `issued()`, and maps an error through `token_status_after_error`. No key held stays `Rejected`, with no request.
- `RecvTokenStatus` handler: existing guards unchanged; when it stores `NoConnection`, also `token_recheck.failed(now)`.
- `PortalUiTick`: when due and an event is staged, batch `check_uwhportal_auth`. Do NOT set `Checking` first: the row keeps saying "No Connection" during a recheck. `game_page_open` is `matches!(self.app_state, AppState::EditGameConfig(ConfigPage::Game))`.
- `request_uwhportal_token` failure: work out `holds_key` when the request is issued; `Some(status)` sends `RecvTokenStatus(event, status, issued_at)`, `None` stays `NoAction`.
- `configuration.rs`: `token_rejected` uses `locks_pickers()`. Row: `NoConnection => (fl!("access-token-no-connection"), gray_container)`. The row stays tappable.
- `access-token-no-connection`, after `access-token-checking` in each file: en-US `No Connection`; de-DE `Keine Verbindung`; es `Sin conexión`; fr `Pas de connexion`; id-ID `Tidak ada koneksi`; it-IT `Nessuna connessione`; ja-JP `接続なし`; ko-KR `연결 없음`; ms-MY `Tiada sambungan`; nl-NL `Geen verbinding`; pt-PT `Sem ligação`; th-TH `ไม่มีการเชื่อมต่อ`; tl-PH `Walang koneksyon`; tr-TR `Bağlantı yok`; zh-CN `无连接`. The refbox draws a missing glyph blank, so for ja, ko, th and zh check each character is already used elsewhere in that file, and report any that is not.

- [x] **Step 4: Run the tests.** Expected: all pass. `grep -rn "uwhportal_token_valid\|RecvTokenValid" refbox/src` prints nothing.
- [x] **Step 5: Lead reviews and commits:** `fix(refbox): show no connection apart from a bad token`

---

### Task 4: Documents, done by the lead

- [x] `docs/refbox-feature-inventory.md`: SCR-GAMEOPTS-14 (the list is asked for again), SCR-GAMEOPTS-16 (four states; COURT and GAME locked only on red), SCR-GAMEOPTS-17 if its wording goes stale, BEH-PORTAL-04 (the page's own recheck). Refresh only the line references these edits write.
- [x] `docs/decisions/017-portal-data-lifecycle.md`: an amendment dated 2026-12-16: retry rule, its limits, the restore when Settings closes.
- [x] The spec: the two additions above (done with the plan commit).
- [x] Delete `docs/backlog/event-list-never-refetched-after-offline-start/NOTE.md` (fixed here) and its mention in `docs/backlog/replayed-game-reposts-its-result-forever/NOTE.md:78`.
- [x] Commit: `docs(refbox): describe offline recovery`

---

## Finish

- [ ] Rebase on `origin/master`; `cargo audit`; `just check` (with a GO).
- [ ] `code-review` on the finished diff; answer every finding.
- [ ] The human's walk, sound off, refbox booked with the coordinator. Rig: `coordination/evidence/offline-recovery-walk-rig` (login code 1111 is refused, any other is accepted). Each step can fail:
  1. Portal off, launch with a linked event. Game info, REFRESH: the button returns to REFRESH within about 10 s.
  2. Settings, Game Options: EVENT reads "No Connection" and the token row turns grey "No Connection". Tapping EVENT tries again at once. Tapping the token row does nothing.
     Portal on, EVENT fills first, then the token row turns green. Enter code 1111: after the refusal the row settles, not "Checking...".
     Portal off, enter a code: both rows end on "No Connection" and cannot be used for a login; Portal on: EVENT returns, then the token, with COURT and GAME unchanged.
  3. Portal on, page left open: within about 25 s EVENT fills, the row turns green, COURT and GAME can be used. The bottom button still reads BACK, not CANCEL.
  4. BACK to the main page: the break counts down to the remembered game's scheduled start. Then repeat steps 1 and 3 leaving Settings by the Portal tile and its BACK instead: same result.
  5. Portal off at launch again, start a game, Portal on: game number and clock do not change.
  6. Custom site off at launch, then on: COURT and GAME fill, and team names show in the game list.

## Deviations

- Task 1: the tests were first run against finished code, because the shared build slot was taken while the code was written.
- Task 2: `handle_message` also records the last message, so the replay saves and restores it, as closing TIME EDIT does. The plan's reason for using it was wrong.
- Task 2: `adopt_custom_event` now forgets the remembered game when the event changes. Custom sites reuse game numbers, so closing Settings could have applied the old site's game to the new one.
- Task 2, from review: the Portal tile also leaves Settings, without `ConfigEditComplete`. Both now close Settings through one method.
- Task 2, from review: moving to another site always forgets the remembered game, since two custom sites can use the same event id.
- Task 2: the replay is not quite free of network: rosters still being fetched may be asked for a second time. Harmless.
- Task 4: new code is cited by function name in the inventory, because its line references are pinned to an older commit. BEH-PORTAL-05 and -06 went stale too and were updated.
- Task 3, from review: a wrong code, or any error answer to a login, also left the row on "Checking..." (older than this branch), and CANCEL back to another event kept the other event's status. Both now check the key afresh. `Message::PortalLoginFailed` replaces `token_status_after_failed_login`.
- Final code-review (built-in, high, 65b09fe9...5de45066): 6 findings. Fixed: CANCEL dropped a schedule that arrived with the page open; an APPLY elsewhere in Settings skipped the replay, so `schedule_waits_on_settings` now tests "arrived while Settings was open" in place of `restore_waits_on_settings`; a late token answer could overwrite a login; a redirecting site counted as no connection. Left: "Refreshing..." can clear early when an automatic retry fails first (cosmetic). Older than this branch, for its own branch: reloading the event list drops the linked event's team names and courts (MANUAL GAMES to YES, to NO, then CANCEL).
- Re-review of the fix commit (5de45066..5e4ab3ab): nothing serious. Fixed: moving to another site also forgets a schedule that arrived with Settings open; the redirect test gets 5 s instead of 0.5 s.
- During the walk the PO asked for EVENT to read "No Connection" in place of "Loading...", and for opening Game Options or tapping EVENT to try again at once. Built as `look_for_event_list`; the label key is now `no-connection`, shared by both rows.
- Also from the walk: the event list and the token were retried on separate timers, so the token row could read "Connected" under an EVENT row still reading "No Connection", and the login page opened for an event not on show. The token check now waits for the list, and the row cannot be tapped until then.
- Also from the walk: EVENT says "No Connection" after a lost connection even when the list had loaded. One rule (`EventStore::awaiting_list`) now covers both cases. It reloads the list after each dropout, which would have dropped the linked event's team names and courts, so `set_portal_list` keeps them. That also fixes the older fault recorded above (MANUAL GAMES to YES, to NO, then CANCEL).
- Also from the walk: COURT and GAME say "No Connection" where they would say "Loading..." or be blank for want of a connection. `EventFetchUnreachable` became `EventFetchFailed`, which also reports a refusal, so the label can end. `site_answered` makes every waiting retry due once the site has answered anything.
- Second code-review (built-in, high, 10d7c0ef...c0abd016, after the walk and a rebase): 8 findings. Fixed: a Portal that came back with an error left the token row stuck; an event picked again offline never got its schedule; a reload could drop an event in use; "No Connection" outlived a Portal answering with errors; Beep Test kept asking for the list; a stale inventory entry. Left, both older than this branch: a game ending with Settings open leaves the settings held, so a schedule arriving then waits for the next visit; CANCEL after a one-court event filled its court by itself leaves COURT empty and greyed.
- Re-review of those fixes: nothing serious, 6 minor. Left, all needing a Portal that fails, then answers with errors, then recovers: a good key can end on "Tap to Connect" until Settings is reopened (a server error counts as a rejection, by the spec); COURT and GAME can say "No Connection" under an EVENT saying "Loading..."; a missing schedule may be asked for too early and then not again until REFRESH. Also left: in Beep Test a custom site that is off at launch is still asked for its schedule every 15 s.
