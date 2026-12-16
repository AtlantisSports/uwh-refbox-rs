# Text Slips (item 15) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix four operator-visible text slips in refbox: the missing space before PORTAL, the mixed-case CHECK VERSION button, the English-only "penalty list too long" error that shows a debug string, and the blank portal name in the Hockey/Rugby <-> Beep Test mode-switch confirmation.

**Architecture:** Translation-file edits in all 15 locales, plus two small code changes: `PenaltyEditorError::ListTooLong` carries which team list(s) overflowed (not a debug string) and the app renders it through a new translated key; the confirmation page picks one of two new Beep Test sentences when either side of a mode switch is Beep Test.

**Tech Stack:** Rust 2024 (MSRV 1.85), iced 0.13, Fluent (`fl!` macro, `refbox/translations/<locale>/refbox.ftl`).

**Spec:** `docs/superpowers/specs/2026-12-12-text-slips-design.md` (PO-approved 2026-12-15). Its "English text" section is exact copy; its "Draft translations" section is the source for the other 14 locales.

## Global Constraints

- Branch `fix/refbox/text-slips`, worktree `/home/estraily/projects/uwh-refbox-rs-text-slips`. Work ONLY in that worktree, with absolute paths (relative paths from elsewhere edit the main checkout).
- Crate scope: `refbox` only. Files: the 15 `refbox/translations/*/refbox.ftl`, `refbox/src/translation_consistency.rs`, `refbox/src/penalty_editor.rs`, `refbox/src/app/mod.rs` (the `PenaltyOverviewComplete` arm only), `refbox/src/app/view_builders/confirmation.rs`. Nothing else.
- English copy is literal; do not reword it. A new key goes into ALL 15 locales (an en-US-only key fails `just check`), with the same `{ $variables }` as en-US.
- No `unwrap()`/`expect()` in production code. Clippy `-D warnings`. No new dependencies.
- **Helpers never run cargo** (lane rule: every cargo job needs the coordinator's GO, one at a time, `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`). Helpers write code and tests and leave them uncommitted; the lead runs the tests.
- Out of scope: the generic "An error occurred while applying the changes to the penalties…" branch; the `mode-switch-custom-site` wording; the Fouls and Warnings title.

## Review Focus

1. Rugby <-> Beep Test must name **UWR**, not UWH: the portal name comes from whichever side is not Beep Test. Pinned by T3's `rugby_to_beep_test_names_uwr`.
2. Both teams overflowing in one APPLY must give the "both" sentence, not two dialogs or only one team. Pinned by T2's `both_lists_too_long_names_both`. SUPERSEDED by Task 2R: the message is removed.
3. A Custom-source mode switch into or out of Beep Test must keep today's custom-site sentence. Pinned by T3's `custom_source_keeps_custom_site_text`.
4. Japanese `{ $portal } Portal` gains a space like the others (it was `}Portal`, not `}PORTAL`). Pinned by T1's scan, which matches both spellings.
5. The penalty list check still stops the editor session and still returns to a confirmation page with an OK button. This is unchanged code, so the reviewer reads the diff; it needs no new test.

---

### Task 1: Missing space and CHECK VERSION case (ftl only)

**Files:**
- Modify: all 15 `refbox/translations/*/refbox.ftl` (`portal-enabled`, `check-version` lines)
- Test: `refbox/src/translation_consistency.rs` (append two tests)

- [ ] **Step 1: Write the failing tests** in `translation_consistency.rs`. Use the existing `locales()` and `translations_dir()`:
  - `no_placeable_runs_into_portal`: for every locale, the raw file text contains neither `}PORTAL` nor `}Portal`. Failure message names the locale.
  - `check_version_is_upper_case`: for every locale, take the text after `check-version = ` on that line and `assert_eq!(value, value.to_uppercase(), "{locale}")`. (Scripts without case pass unchanged by construction.)
- [ ] **Step 2: Lead runs them (with GO) and sees both FAIL** on the current ftl files: `cargo test -p refbox translation_consistency`.
- [ ] **Step 3: Edit the ftl files.** `portal-enabled`: insert one space between `}` and `PORTAL`/`Portal`, in all 15 locales. `check-version`: change it to exactly `CHECK VERSION` / `VERSION PRÜFEN` / `COMPROBAR VERSIÓN` / `VÉRIFIER LA VERSION` / `PERIKSA VERSI` / `CONTROLLA VERSIONE` / `SEMAK VERSI` / `VERSIE CONTROLEREN` / `VERIFICAR VERSÃO` / `TINGNAN ANG BERSYON` / `SÜRÜMÜ DENETLE` (en, de, es, fr, id, it, ms, nl, pt, tl, tr). Leave ja/ko/th/zh unchanged.
- [ ] **Step 4: Lead re-runs them: PASS.**
- [ ] **Step 5: Commit** `fix(refbox): add the missing space and upper-case check version`

### Task 2: Translated "penalty list too long" message (SUPERSEDED by Task 2R)

**Files:**
- Modify: `refbox/src/penalty_editor.rs` (error enum ~line 782, `apply_changes` ~line 391, `ColorIndex` impls ~lines 19-29, test module)
- Modify: `refbox/src/app/mod.rs` (`Message::PenaltyOverviewComplete` arm, ~line 5635)
- Modify: all 15 ftl files (new key `penalty-list-too-long`)

**Interfaces:**
- Produces, in `penalty_editor.rs`: `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum TooLongLists { Dark, Light, Both }`, and `PenaltyEditorError::ListTooLong(TooLongLists)` (its `#[error]` text uses `{0:?}`).
- Produces, in `app/mod.rs`: `fn penalty_list_too_long_text(lists: TooLongLists) -> String`, which calls `fl!("penalty-list-too-long", team = "dark" | "light" | "both")`.

- [ ] **Step 1: Write the failing tests.**
  - In the `penalty_editor.rs` test module, follow the existing `apply_changes` tests. `one_list_too_long_names_that_team`: add 9 penalties for Black only, then `apply_changes` gives `Err(PenaltyEditorError::ListTooLong(TooLongLists::Dark))`. `both_lists_too_long_names_both`: add 9 for each team, which gives `TooLongLists::Both`.
  - In `app/mod.rs` tests (or the nearest existing `#[cfg(test)]` module), `penalty_list_too_long_text_is_translated`: the three outputs are pairwise different, and none contains `{`, `black:` or `white:`.
- [ ] **Step 2: Implement.** In `apply_changes`, map the overflow flags to `TooLongLists`. The team of each list is `Color::Black` → Dark and `Color::White` → Light. Add whatever small `ColorIndex` method that mapping needs (for `Option<Color>` the `None` list has no team). Raise `ListTooLong` only when the Dark or Light list overflowed. Note in a comment that fouls and warnings use `MAX_LIST_LEN = usize::MAX`, so only penalties reach this. In the `PenaltyOverviewComplete` arm, replace the `format!` with `penalty_list_too_long_text(lists)`. Keep the `error!` log and the `ConfirmationKind::Error` page as they are.
- [ ] **Step 3: Add `penalty-list-too-long` to all 15 ftl files** next to the other penalty strings. en-US is copied exactly from the spec ("English text"). The other locales come from the spec's draft translations, with this select shape:
  ```
  penalty-list-too-long = { $team ->
      [dark] <one-team sentence with { -dark-team-name }>
      [light] <one-team sentence with { -light-team-name }>
     *[both] <both-teams sentence>
  } <trailing sentence>
  ```
  Check each locale's existing word for "penalty" (e.g. its `black-penalties` line) and match it. In nl, use "straflijst".
- [ ] **Step 4: Lead runs** `cargo test -p refbox penalty_editor translation_consistency penalty_list_too_long`: PASS.
- [ ] **Step 5: Commit** `fix(refbox): translate the penalty list too long message`

### Task 2R: Remove the "penalty list too long" message (PO ruling 2026-12-16, replaces Task 2)

**Files:** `refbox/src/penalty_editor.rs`, `refbox/src/app/mod.rs` (`PenaltyOverviewComplete` arm), all 15 ftl files,
`docs/refbox-feature-inventory.md` (SCR-CONFIRM-03, BEH-PENALTY-06).

- [x] Remove `TooLongLists`, `PenaltyEditorError::ListTooLong`, `ColorIndex::team`, `penalty_list_too_long_text`, the
  `penalty-list-too-long` key and their tests. `apply_changes` accepts `TooManyPenalties` and returns `Ok`.
- [x] Keep `limit_pen_list_len` (served penalties are still dropped when over 8) and the part-way error page.
- [x] Tests: `more_unserved_penalties_than_the_limit_are_all_kept` (9 Black and 10 White, all kept, `Ok`);
  `a_served_penalty_makes_room_when_over_the_limit`.
- [x] Font: with both dropped strings gone, master's CJK font covers everything, so the branch no longer changes it.
- [x] Tests, `just check`, code-review, APPLY check.

### Task 3: Beep Test mode-switch sentences

> SUPERSEDED in part (PO ruling 2026-12-16): `mode-switch-out-of-beep-test`, its code arm and its test
> `beep_test_to_hockey_uses_out_of_text` were removed. Only `mode-switch-into-beep-test` is kept.

**Files:**
- Modify: `refbox/src/app/view_builders/confirmation.rs` (the two `PortalTenantSwitch` header arms, lines ~46-56; tests module ~line 347)
- Modify: all 15 ftl files (new keys `mode-switch-into-beep-test`, `mode-switch-out-of-beep-test`, arg `$portal`, placed after `mode-switch-custom-site`)

**Interfaces:**
- Produces, in `confirmation.rs`: `fn tenant_switch_text(source: GameSource, from_mode: Mode, to_mode: Mode) -> String`. Both `PortalTenantSwitch` header arms collapse into one call to it.

- [ ] **Step 1: Write the failing tests** in the `confirmation.rs` tests module (use `GameSource::Portal` unless stated otherwise):
  - `hockey_to_beep_test_uses_into_text`: Hockey6V6 → BeepTest == `fl!("mode-switch-into-beep-test", portal = "UWH")`.
  - `rugby_to_beep_test_names_uwr`: Rugby → BeepTest == `fl!("mode-switch-into-beep-test", portal = "UWR")`.
  - `beep_test_to_hockey_uses_out_of_text`: BeepTest → Hockey3V3 == `fl!("mode-switch-out-of-beep-test", portal = "UWH")`.
  - `hockey_to_rugby_keeps_tenant_text`: == `fl!("mode-switch-portal-tenant", from_portal = "UWH", to_portal = "UWR")`.
  - `custom_source_keeps_custom_site_text`: `GameSource::Custom`, Hockey6V6 → BeepTest == `fl!("mode-switch-custom-site")`.
- [ ] **Step 2: Implement `tenant_switch_text`** with the arms checked in this order. Custom gives `mode-switch-custom-site` (keep the existing comment). `to_mode == BeepTest` gives into, with `portal = portal_name_for_mode(from_mode)`. `from_mode == BeepTest` gives out, with `portal = portal_name_for_mode(to_mode)`. Anything else gives `mode-switch-portal-tenant` as today.
- [ ] **Step 3: Add both keys to all 15 ftl files.** en-US is copied exactly from the spec. The other locales come from the spec's draft translations.
- [ ] **Step 4: Lead runs** `cargo test -p refbox confirmation translation_consistency`: PASS.
- [ ] **Step 5: Commit** `fix(refbox): name the portal when switching to or from beep test`

### Finish (lead)

- [ ] `cargo audit` (no GO needed), then `just check` with the coordinator's GO.
- [ ] Built-in `code-review` skill on the branch diff, and every finding fixed or answered.
- [ ] Fit pictures for the new and longer strings in every locale (Xvfb driver, see the design handover), checking for overflow.
- [ ] PO walkthrough (book refbox with the coordinator, sound off): Settings > App Options > CHECK VERSION; the Portal settings with an empty field, then APPLY; App Mode Hockey → Beep Test and back; a 9th penalty for one team, then for both.
- [ ] Translations for the one new key (`mode-switch-into-beep-test`) are added to item 30's translator round.

## Deviations

- 2026-12-15: Tasks 2 and 3 were written by helpers WITHOUT a compile (build slots rationed); Task 1's two tests are
  written, but its ftl edits are deliberately not done until the tests are seen red. The first build failed in
  build.rs: the CJK font subset lacks そ (ja, Task 3 "その後") and 깁 (ko, Task 2 "깁니다"). Fix by
  `just regen-cjk-font` (adds resources/WqyZenHei-Subset.ttf to the diff) or by rewording those two drafts.
- 2026-12-15 (later): font fix = `just regen-cjk-font` (font is in Task 2's commit; it also carries Task 3's そ).
  Task 1 tests seen red as expected, then green (23/23) after the ftl edits. Committed per task: e9439211 (Task 1),
  062a1b7f (Task 2), aa00d2ba (Task 3). The helpers' Task 3 code needed `cargo fmt` (the pre-commit hook checks the
  whole working tree, unstaged files included). `cargo audit`: only advisories already on the Justfile ignore list.
- 2026-12-15 (late): `just check` GREEN (coordinator GO). Built-in code-review (high, 438d5d2b..aa00d2ba, echoed the
  right worktree and files): no bugs, 4 nits. FIXED: log the too-long error in English (was the operator's language);
  feature inventory updated for the 4 slips (SCR-CONFIRM-03/04/08, SCR-APPOPTS-10, BEH-PENALTY-06). ANSWERED: CJK
  subset dropped 19 unused glyphs, no branch uses them (scan of local + origin feat/fix), disclose in the PR; the
  None-team overflow guard declined (fouls/warnings MAX_LIST_LEN = usize::MAX). Fix commit checked with gate clippy +
  penalty tests; `clippy --all-targets` reds only on 3 pre-existing master lints (item 33+34).
- 2026-12-15 (late): FIT done. CHECK VERSION button pictured in all 15 locales (debug build of 409fafdd, headless,
  sound off): all fit, es/fr/it/nl/tl wrap cleanly to 2 lines, none cut
  (coordination/design-mockups/text-slips/check-version-15-langs.png). The 3 messages were checked by length instead of
  pictures: in every locale the Beep Test sentences are shorter than mode-switch-portal-tenant (the sentence they
  replace on the same page) and the "both teams" penalty sentence is shorter than the existing English part-way error
  on the same page (158 chars + error text); portal-enabled only gains one space.
- 2026-12-16: the walk drops the "Portal settings with an empty field, then APPLY" step: the Game page greys APPLY out
  while the portal fields are incomplete (`page_apply_enabled` takes `game_apply_blocked`), the same test that raises the
  message, so an operator cannot normally reach it. The missing space is pinned by `no_placeable_runs_into_portal`.
- 2026-12-16 WALK (debug build of 409fafdd). Part 1 by the PO, "pass": CHECK VERSION, Hockey -> Beep Test message, CANCEL,
  restart into Beep Test and back. Part 2 (penalty list too long) driven by Claude at the PO's request on a hidden Xvfb
  screen, with screenshots for the PO: 9 Black, then 9 White; both messages word for word, OK returns to the main page.
  That is Claude-driven evidence (check 3), not the PO's walk. Pictures: coordination/design-mockups/text-slips/penalty-walk/.
- 2026-12-16 FINDING: `mode-switch-out-of-beep-test` can never be shown. Leaving Beep Test uses the Beep Test settings
  page's RESTART TO APPLY (`Message::BeepTestRestartToApply`), which restarts with no confirmation page, and Beep Test
  mode has no route to App Options. So the key is dead text in 15 locales. Undecided: PO to rule.
- 2026-12-16 PO RULING (after seeing the part 2 screenshots, verbatim): "I don't think we need this page or userflow at
  all". SUPERSEDES Task 2: remove the "penalty list too long" message instead of translating it. Not built yet.
- 2026-12-16 BUILT: Task 2R. PO RULING on the dead Beep Test sentence: option 1, remove `mode-switch-out-of-beep-test`
  (15 locales, the code arm, its test). The CJK font is back to origin/master's copy, so it leaves the diff.
- 2026-12-16 CODE-REVIEW (high, 438d5d2b..36c8ae11): the "can never be shown" finding above was WRONG in one case. After
  a startup rollback in Beep Test mode, BACK on the notice went to the game main page, and App Options could then raise
  the message with a blank portal name. PO RULING (told of this): fix BACK. `home_page(mode)` now gives the page for both
  startup and that BACK. Also fixed from the review: inventory SCR-PENALTIES-06, BEH-MODE-03 and SCR-UPDATES-06, the
  CHECK VERSION label in docs/release-checklist.md, and an `info!` line when a list stays over 8. Not changed: the
  part-way error page is English only (already so on master, out of scope).
- 2026-12-16 CHECKED: `just check` green on the final code. Hidden-screen check (Claude-driven, check 3, sound off): the
  rollback notice in Beep Test mode, BACK -> game main page on the old build (409fafdd), Beep Test page on the new one;
  9 Black penalties then APPLY -> main page with no message, and the log line is written.
- 2026-12-16 CODE-REVIEW 2 (high, on the rebased branch, tip bc5cc8b7): no bug added by the branch. FIXED: the
  `tenant_switch_text` comment, inventory BEH-MODE-07, SCR-APPOPTS-11, BEH-PORTAL-19 and the settings introduction, and
  this plan's superseded items. CORRECTION: the BACK fix does not make the blank portal name unreachable. In Beep Test
  the rollback notice's Portal tile, then closing the detail page, still goes to the game main page. NOT FIXED, both
  already on master: that route, and a crash when BACK is pressed after CHECK FOR UPDATES on the rollback notice.
