# Remove the Length Help page — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove the "?" button on the Length Edit page, the Length Help page it opens, and the 9 help texts only that page used.

**Architecture:** Pure deletion inside `refbox`. The compiler proves every reference is gone; the PO's walkthrough proves the screen.

**Tech Stack:** Rust 2024, iced 0.13, Fluent (`fl!`) translations.

**Spec:** `docs/superpowers/specs/2026-12-01-remove-length-help-page-design.md`

## Global Constraints

- Refbox crate and docs only. No change to `uwh-common`, `overlay`, `wireless-remote`, or any other crate.
- MSRV 1.85, edition 2024; clippy `-D warnings`; no `#[allow]` to silence anything.
- Every cargo command runs with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`, and only after the coordinator's GO.
- Do not touch the editor's warnings (`game-block-too-short`, `game-block-tight`), Cancel/Back/Apply, or the
  foul list's Unknown "?" picture (`shared_elements.rs`, `make_penalty_dropdown`).
- Do not renumber the other SCR-LENGTHEDIT entries or fix stale line numbers elsewhere in the inventory.

## Review Focus

1. The time editor must stay horizontally centred on the Length Edit page once the "?" is gone (the left
   spacer was sized to balance the button). Checked in the PO walkthrough.
2. A late tap classified against the old help screen: `ScreenKind::ParameterEditorHelp` must leave no
   orphan arm in the late-tap classifier in `message.rs`. The compiler catches this.
3. Every one of the 15 language files loses all 9 keys, multi-line values included (`min-time-btwn-games`
   and `pre-sd-brk` continue on indented lines in en-US and may in others). A left-over continuation line
   breaks the Fluent parse. `just check` catches this via the build.rs translation check.

---

### Task 1: Remove the help button, page, states and texts

**Files:**
- Modify: `refbox/src/app/view_builders/configuration.rs` (the `help_button` and its place in `editor_row`,
  ~2242-2256; `build_parameter_help_page`, ~2424-2481)
- Modify: `refbox/src/app/message.rs` (`ShowParameterHelp`/`CloseParameterHelp` at ~150, ~489, ~630,
  ~744/747, ~1007; `ScreenKind::ParameterEditorHelp` at ~1195)
- Modify: `refbox/src/app/mod.rs` (`AppState::ParameterEditorHelp` ~377; its `ScreenKind` mapping ~536;
  the two handlers ~7007-7020; the view dispatch ~9624; the `same_kind` pair ~15031-15034)
- Modify: `refbox/translations/*/refbox.ftl` (all 15)
- Modify: `docs/decisions/007-help-text-layout.md`, `docs/refbox-feature-inventory.md`

**Interfaces:** none produced or consumed; this is the only task.

- [ ] **Step 1: Code.** Delete the items above. In `editor_row`, drop `help_button` AND the left
  `horizontal_space().width(Length::Fixed(MIN_BUTTON_SIZE))` that balanced it, so the row is
  `horizontal_space(), make_time_editor(..), horizontal_space()` and the editor stays centred. Update the
  comment above the row to match. Remove any import left unused.

- [ ] **Step 2: Translations.** In every `refbox/translations/*/refbox.ftl`, delete these 9 messages,
  including their indented continuation lines: `length-of-game-during-regular-play`,
  `length-of-half-during-regular-play`, `length-of-half-time-period`, `game-block-help`,
  `min-time-btwn-games`, `pre-sd-brk`, `time-during-ot`, `len-of-overtime-halftime`, `pre-sd-len`.
  Then confirm: `grep -rnE '^(length-of-game-during-regular-play|length-of-half-during-regular-play|length-of-half-time-period|game-block-help|min-time-btwn-games|pre-sd-brk|time-during-ot|len-of-overtime-halftime|pre-sd-len) ' refbox/translations` prints nothing, and
  `git diff --stat refbox/translations` shows 15 files.

- [ ] **Step 3: Docs.**
  - ADR 007: add under the header a line `**Superseded:** 2026-12-01 — the help page was removed (PO: "it
    doesn't do much"); the three useful explanations now live in the user manual's Game Options items. See
    docs/superpowers/specs/2026-12-01-remove-length-help-page-design.md.` Leave the rest as written.
  - Inventory: delete the SCR-LENGTHEDIT-05 entry and the whole `### Length help page` section
    (SCR-LENGTHHELP-01 and -02).

- [ ] **Step 4: Verify (after the coordinator's GO).**
  Run: `grep -rn "ParameterHelp\|ParameterEditorHelp\|build_parameter_help_page\|SCR-LENGTHHELP" refbox docs/refbox-feature-inventory.md` — expect nothing.
  Run: `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 just check` — expect green.

- [ ] **Step 5: Leave changes uncommitted.** The lead reviews the diff and commits as
  `chore(refbox): remove the length help page`.

## Deviations

- Step 3 said to delete the inventory entries; the inventory's own rule is that a removed item keeps its ID
  with a "removed" note, so SCR-LENGTHEDIT-05 and SCR-LENGTHHELP-01/-02 were restored as removed notes
  (code-review finding, 2026-12-01).
- ADR 007 is marked `deprecated` (a status the ADR README allows) rather than given a new "Superseded"
  field, and the README index row matches (code-review finding).
- `.align_y(Vertical::Top)` dropped from the editor row: it only pinned the removed "?" (code-review finding).
