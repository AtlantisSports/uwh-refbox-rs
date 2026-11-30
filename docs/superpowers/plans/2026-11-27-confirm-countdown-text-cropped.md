# Confirm-Countdown Line Cropped — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On the score-confirmation page, the line "Note: The unchanged score will be automatically confirmed in 0:xx" shows in full and leaves no stray marks on later screens.

**Architecture:** The line is a `text(...).align_x(Horizontal::Center).width(Length::Fill)`. iced 0.13 mis-clips centre-anchored paragraphs: a long one loses both ends permanently, and one whose text changes (this one changes every second) leaves stale pixels half a text-width away. The fix the rest of the app already uses: leave the paragraph Left-anchored and centre it with its parent, `container(text(...)).center_x(Length::Fill)` (precedent: `beep_test.rs`, `beep_test_settings.rs`).

**Tech Stack:** Rust 2024, iced 0.13.

**Spec:** seen at 945x691: the countdown line read "nchanged score will be automatically confir" (both ends cut), and leaving the page mid-countdown left stray `|` and `.....` marks on later screens. The same iced 0.13 behaviour is measured and explained at the custom-site rejection message in `refbox/src/app/view_builders/configuration.rs` (~line 2586). PO approved the item as A of the v0.5.6 list, 2026-11-27.

## Scope Card

Task: fix the cropped auto-confirm countdown line on the score-confirmation page, including its stray marks.
Explicitly not doing: other overflow or repaint issues on other pages (the DELAY text-fit items are v0.5.6 item D); changing the wording or any translation; the static "Please enter the final score" line above it (same pattern, but static and short; raise separately if the walk shows it clipped in a long language).

## Global Constraints

- Crate scope: `refbox` only, one file: `refbox/src/app/view_builders/score_edit.rs`. No `uwh-common`, no dependency changes, no translation changes.
- MSRV 1.85 (no let-chains). Clippy `-D warnings`.
- Every cargo command needs the refbox coordinator's GO first, with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4` (`=1` for `just check`).
- Branch `fix/refbox/confirm-countdown-text-cropped`, in a NEW worktree off fresh `origin/master`. Branch creation, commit and push each need the PO's OK.

## Review Focus

1. **A long translation wraps.** A Left-anchored paragraph inside a centring container wraps at the container's width; the wrapped lines read left-aligned inside a centred block. Acceptable; check one long language in the walk (German or Indonesian).
2. **Stray marks after leaving the page** (the second symptom in the note). Pinned by the walk: leave the page mid-countdown and look at TIME EDIT and the main screen.
3. **The window at its configured 945x691**, where it was seen. Walk at that size.
4. **The line's vertical position must not move**: it sits between "final score" and the spacer. The container must not take `height(Fill)`.
5. **No unit test can see a rendering defect** (no font-measuring harness on master; see backlog `font-measuring-label-fit-test`). The walk is the check. Say so in the PR.

---

### Task 1: Centre the countdown line with its parent

**Files:**
- Modify: `refbox/src/app/view_builders/score_edit.rs:117-121` (re-find `confirmation-count-down` on the fresh branch)

- [x] **Step 1:** Replace the countdown `text(...).align_x(Horizontal::Center).width(Length::Fill)` with `container(text(fl!("confirmation-count-down", countdown = time))).center_x(Length::Fill)`. Add `container` to the file's `iced::widget` imports if it isn't already reachable through `use super::*;`. Drop the `Horizontal` import only if nothing else in the file uses it.
- [x] **Step 2:** Build and lint (coordinator GO first): `CARGO_BUILD_JOBS=4 cargo clippy -p refbox --all-targets -- -D warnings`. Expected: no warnings.
- [x] **Step 3:** `just check` (GO first). Expected: green.
- [x] **Step 4:** PO walk (book the refbox app with the coordinator): reach the score-confirmation page with the auto-confirm countdown running, at 945x691. Check that the line is whole, then that leaving mid-countdown leaves no `|` / `.....` marks on TIME EDIT or the main screen. Repeat in one long language.
- [x] **Step 5:** Commit (PO OK): `fix(refbox): stop the auto-confirm countdown line being cropped`.

## Deviations

None. Walk 2026-11-30 (PO, 945x691, English then Indonesian): the line is whole, no stray marks after leaving mid-countdown, the Indonesian line wraps to two left-anchored lines inside the centred block (accepted, as planned). Out-of-scope findings recorded in backlog: `time-edit-note-cropped` (also `confirmation.rs` header, same pattern), `dark-mode-helper-text-contrast`.

**Added after the PR opened (PO, 2026-11-30):** the countdown line now uses `SMALL_TEXT` (19), the size every other "Note:" line in the app uses (TIME EDIT's paused note, both update-screen notes); it was the only standalone "Note:" line at the default size (29). The same note text still shows at 29 inside the YES/NO popup before this page, because there it is part of the one `confirm-score` message; matching it would mean splitting that message in every language, so it is left for a separate decision (recorded in backlog `time-edit-note-cropped`). The PO chose this in #4976 rather than as a separate item. Walk 2026-11-30 (PO, 945x691, English and Indonesian): the line is smaller than the heading and matches TIME EDIT's note, whole, steady while ticking, no stray marks after leaving mid-countdown; in Indonesian it now fits on ONE line (screenshot), so the earlier wrap no longer happens. The project standard for notes did not need to change.
