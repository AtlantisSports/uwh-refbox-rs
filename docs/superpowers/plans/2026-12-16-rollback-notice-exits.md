# Rollback Notice Exits Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**STATUS:** APPROVED by the PO 2026-12-16 (reply "1"), including the branch. Tasks 1 and 2 built 2026-12-16; checks (Task 3) done, PO walk passed 2026-12-16. A check on a Raspberry Pi is owed for the crash.

**Goal:** Every way out of the startup rollback notice lands on a screen that exists for the mode, and none stops the app.

**Architecture:** One pure function decides "Settings page, or the start screen" for the Updates page's exits. The existing
pure function `portal_tile_shown` gains the mode and answers false for Beep Test.

**Tech Stack:** Rust 2024, iced 0.13, refbox crate only.

**Spec:** docs/superpowers/specs/2026-12-16-rollback-notice-exits-design.md (approved 2026-12-16)

## Scope Card
Task: fix the crash and the wrong-screen exits of the startup rollback notice.
Explicitly not doing: notice wording/layout; "re-login" wording; score confirmation redesign; any other crate.

## Global Constraints
- Starts only after PR #5979 is merged: branch `fix/refbox/rollback-notice-exits` from a freshly fetched origin/master, in
  its own worktree `~/projects/uwh-refbox-rs-rollback-exits`. If the branch is made by `EnterWorktree`, rename it at once.
- Every cargo job: the coordinator's GO first, `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`; announce the fresh-worktree build.
- No new dependency, translation key, `unwrap` or `expect`.
- Executed in the main session (two edits the plan spells out), no helper. Commits under the PO's standing approval.

## Files
- `refbox/src/app/mod.rs`: both fixes and their tests.
- `refbox/src/app/view_builders/confirmation.rs`: the doc comment on `tenant_switch_text` only.
- `docs/refbox-feature-inventory.md`: the entries the change makes wrong.
- `docs/superpowers/specs/` and `docs/superpowers/plans/`: copies of the design and this plan.

## Review Focus
1. Updates opened from App Options, then BACK: still App Options, staged edits intact. (Task 1 test, settings open)
2. Notice, CHECK FOR UPDATES, CANCEL, BACK in Beep Test: the Beep Test page. (Task 1 test, every mode)
3. Install refused because a game started, reached from the notice: OK goes to the main page. (Task 1, same function)
4. Beep Test with results still queued for MANUAL: no tile. (Task 2 test)
5. Hockey / Rugby tile: unchanged for every combination. (Task 2 test)

---

### Task 1: exits with Settings closed go to the start screen

**Files:** Modify and test `refbox/src/app/mod.rs`

**Interfaces:** Consumes `home_page(mode: Mode) -> AppState` (from #5979).
Produces `fn settings_page_or_home(page: ConfigPage, settings_open: bool, mode: Mode) -> AppState`.

- [ ] **Step 1: reproduce the crash in the running app.** On unchanged code, make `self_update_supported()` in
  `refbox/src/updater/release.rs` return `true` (TEMPORARY, never committed), build, and launch on a hidden Xvfb screen with
  its own `XDG_CONFIG_HOME`, sound off, Hockey 6v6, and an empty `update_rolled_back.marker` in that config folder. Tap CHECK
  FOR UPDATES, wait for the result or tap CANCEL, then BACK. Expected: the process ends with a panic at the
  `edited_settings` unwrap in `view()`. If it does not, STOP and report. Keep the log and a screenshot.
- [ ] **Step 2: failing tests**, in a new `mod settings_page_or_home_tests` beside `home_page_tests`:

```rust
#[test]
fn with_settings_open_the_page_is_returned() {
    for mode in [Mode::Hockey6V6, Mode::Hockey3V3, Mode::Rugby] {
        assert!(matches!(
            settings_page_or_home(ConfigPage::App, true, mode),
            AppState::EditGameConfig(ConfigPage::App)
        ), "{mode:?}");
    }
}

#[test]
fn with_settings_closed_no_settings_page_is_opened() {
    for mode in [Mode::Hockey6V6, Mode::Hockey3V3, Mode::Rugby] {
        assert!(matches!(
            settings_page_or_home(ConfigPage::App, false, mode),
            AppState::MainPage
        ), "{mode:?}");
    }
    assert!(matches!(
        settings_page_or_home(ConfigPage::App, false, Mode::BeepTest),
        AppState::BeepTestPage
    ));
}
```

- [ ] **Step 3:** `cargo test -p refbox settings_page_or_home`. Expected: does not compile, function not found.
- [ ] **Step 4:** add the function next to `portal_detail_close_target`. Use it, with `self.edited_settings.is_some()` and
  `self.config.mode`, in (a) the `UpdatesBack` arm that now sets `EditGameConfig(ConfigPage::App)`, and (b) the
  `RestartLockedByGame` close, replacing its own is-none check. Update the comment at (b). The `RolledBack` arm keeps
  `home_page`. Leave `power_page_close_target` alone.
- [ ] **Step 5:** same test command. Expected: 2 passed.
- [ ] **Step 6:** repeat Step 1 on the new code, in Hockey 6v6 and in Beep Test. Expected: main page, then Beep Test page, no
  panic. Then revert the temporary line; `git diff --stat` must not list `release.rs`.
- [ ] **Step 7:** commit `fix(refbox): keep back from the rollback notice out of settings`.

### Task 2: no Portal tile in Beep Test

**Files:** Modify and test `refbox/src/app/mod.rs`; comment in `view_builders/confirmation.rs`; the inventory; docs copies

**Interfaces:** Produces
`fn portal_tile_shown(mode: Mode, uses_remote: bool, event_linked: bool, results_waiting: bool) -> bool`.

- [ ] **Step 1: failing tests.** Wrap the existing `portal_tile_shown_table` assertions in a loop over the three game modes,
  passing `mode` first and changing nothing else, and add:

```rust
#[test]
fn beep_test_never_shows_the_tile() {
    for remote in [false, true] {
        for linked in [false, true] {
            for waiting in [false, true] {
                assert!(!portal_tile_shown(Mode::BeepTest, remote, linked, waiting));
            }
        }
    }
}
```

- [ ] **Step 2:** `cargo test -p refbox portal_tile`. Expected: does not compile, wrong argument count.
- [ ] **Step 3:** add the parameter, answer false for `Mode::BeepTest`, pass `self.config.mode` at the one caller in `view()`,
  and say in the doc comment why: the Beep Test has no portal pages to lead to.
- [ ] **Step 4:** same test command. Expected: 2 passed.
- [ ] **Step 5: docs.** `tenant_switch_text` comment: drop the exception, a switch out of Beep Test no longer gets there.
  Inventory: rewrite BEH-MODE-07 (no route is left), SCR-UPDATES-06 (BACK after a check), and every line that cites
  BEH-MODE-07 as an exception (`grep -n "BEH-MODE-07\|rollback notice"`). Refresh only line references in text rewritten
  here. Copy the design and plan into `docs/superpowers/`.
- [ ] **Step 6:** commit `fix(refbox): hide the portal tile in beep test mode`.

### Task 3: checks before the PR
- [ ] Rebase on origin/master, `cargo audit`, `just check`, `cargo build -p refbox`.
- [ ] `code-review` on the diff against origin/master; answer every finding.
- [ ] PO walk on this PC, isolated config, marker file placed before each launch: (1) Beep Test with a custom site linked: the
  notice has NO Portal tile, BACK opens the Beep Test screen; (2) Hockey with the same site: the notice HAS the tile, BACK
  opens the main screen. The crash cannot be walked on a PC (CHECK FOR UPDATES is not drawn), so Task 1's before/after
  run is its evidence.
- [ ] Disclosure, the PO's push OK, PR. Record in memory: "Pi check owed: rollback notice, CHECK FOR UPDATES, BACK".

## Deviations
- Task 1 Step 6 (running the fixed app) was done after Task 2, so one rebuild covered both. The old build stopped with the
  predicted error; the fixed build went to the main page (Hockey 6v6) and the Beep Test page (Beep Test).
- Added check: in Beep Test the notice's time banner opens Time Edit, and BACK there returns to the notice.
