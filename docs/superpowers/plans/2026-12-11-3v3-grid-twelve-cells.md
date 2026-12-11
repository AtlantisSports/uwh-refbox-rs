# 3v3 player grid: 12 cells, never drop a hockey roster number — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** In Hockey 3v3 the player-number grid shows every player on a roster of up to 12, laid out from the top exactly like 6v6.

**Architecture:** One constant changes: `grid_cells(Mode::Hockey3V3)` goes from 6 to 12. `grid_rows` and `make_player_grid` already lay a 12-cell hockey grid out as four fixed-height rows that take all but about 10px of the panel below its title (the 6v6 layout), so 3v3 inherits it with no layout code change. Tests and doc comments that assume 6 follow.

**Tech Stack:** Rust 2024, iced 0.13, refbox crate only.

**Spec:** the PO's rulings of 2026-12-11, quoted here as their only record:
- "the fix I want is to have the player numbers top justified, like in 6v6 mode, and yes do not drop any"
- "hockey will never have more than 12, so we do not need to accommodate 13+ or create any special rules"
- The game-end roster re-check is PARKED (docs/backlog/recheck-rosters-at-game-end/NOTE.md), not in this plan.

**Cause, for the record:** at a live 3x3 event a team with caps 2 3 6 11 13 14 15 showed 6 cells; `grid_rows` sorts, then `truncate(6)`, so #15 (the highest) was dropped. The same refbox in 6v6 showed all 7.

## Global Constraints

- MSRV 1.85; clippy `-D warnings`; no new dependencies; refbox crate only.
- Branch `fix/refbox/3v3-grid-shows-all-players` (PO approval needed), own worktree from a fresh origin/master.
- Every cargo job waits for the coordinator's heavy GO; `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`; shared warm target `/home/estraily/projects/uwh-refbox-rs-countdown-crop/target` (touch sources first).
- No special handling for 13+ hockey players (PO). `truncate` stays as the existing guard; only its comment changes.

## Review Focus

1. A 7-player 3v3 roster keeps its HIGHEST number (the event's exact case) — pinned by Task 1's new test.
2. 3v3 must still fit the panel at fixed square buttons (4 rows) — already pinned by `fixed_height_modes_fit_four_rows_at_most`, which now actually exercises 3v3 at 4 rows.
3. Small 3v3 rosters (1-6 players) now show greyed empty cells below them, like 6v6. Expected, matches the ruling; the walk shows it.
4. 6v6 and Rugby are unchanged — `cells_per_mode` pins 12 and 15.

---

### Task 1: 3v3 grid holds 12 cells

**Files:**
- Modify: `refbox/src/app/view_builders/keypad_pages/player_grid.rs` (`grid_cells` ~67, `grid_rows` doc ~76-81, tests ~131-185)
- Modify: `docs/refbox-feature-inventory.md` lines ~552 and ~3958 (they state "6 cells in Hockey 3v3" / "12 or 6 cells")

- [x] **Step 1: Write the failing test** (in `player_grid.rs` tests)

```rust
/// The 2026-12 3x3 event: caps 2 3 6 11 13 14 15. A 6-cell 3v3 grid
/// truncated the highest, #15. Every one must be offered.
#[test]
fn seven_player_3v3_roster_keeps_its_highest_number() {
    let rows = grid_rows(&[15, 2, 3, 6, 11, 13, 14], Mode::Hockey3V3);
    let shown: Vec<u8> = rows.iter().flatten().flatten().copied().collect();
    assert_eq!(shown, vec![2, 3, 6, 11, 13, 14, 15]);
}
```

Also change `cells_per_mode` to assert `grid_cells(Mode::Hockey3V3) == 12`.

- [x] **Step 2: Run, verify it fails** (heavy GO first)
Run: `cargo test -p refbox player_grid` → the new test FAILS (15 missing) and `cells_per_mode` FAILS (6 != 12).

- [x] **Step 3: Implement** — `Mode::Hockey3V3 => 12` in `grid_cells`; rewrite its doc ("the rules maximum roster size") to say hockey rosters never exceed 12 (PO 2026-12-11), so both hockey modes share the 12-cell grid. Rewrite the `grid_rows` doc's "portal restricts team size" sentence to the same fact. Update `packs_ascending_left_to_right_then_down` to expect four rows (rows 3-4 all `None`). Update the inventory lines to "12 cells in Hockey 3v3 and 6v6, 15 in Rugby".

- [x] **Step 4: Run, verify it passes** — `cargo test -p refbox player_grid` all PASS; then `just check` (heavy GO).

- [x] **Step 5: Commit** — `fix(refbox): show all 3v3 roster numbers in the player grid`

### Task 2: Pre-PR checks and PO walk

- [x] Rebase onto origin/master; `cargo audit` (red until #5515 merges is expected, not ours).
- [x] `code-review` skill on the diff; `just check`.
- [x] Book refbox with the coordinator; launch the walk binary (copied out of the shared target) in 3v3 with a 7-player roster. PO walks: 3v3 shows all 7 from the top; 6v6 unchanged; a 2-player team shows 2 cells then greyed ones.
- [x] Disclosure + push question to the PO; PR number to the coordinator.

## Deviations

- Task 1 also changed BEH-MODE-02 in the inventory (it listed the grid size as a 6v6/3v3 difference), and refreshed the `player_grid.rs` line refs in the three entries touched. Both came from the code-review findings, together with a corrected `grid_cells` comment (the grid fills the panel below the title; it is not anchored to its top) and a `twelve_player_3v3_roster_fills_the_grid` test.
- Task 2's walk used the PO's real 3x3 event on the LIVE Portal (PO's choice), with an isolated XDG_CONFIG_HOME/XDG_DATA_HOME and live_updates = false. The picker was walked in the break, with no game started. PASSED 2026-12-11 (PO screenshot: 3v3, 2 3 6 / 11 13 14 / 15 from the top).
