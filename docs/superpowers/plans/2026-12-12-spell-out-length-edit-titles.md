# Spell out the length-edit page titles — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The length-edit page (opened by tapping a time on Game Options) titles itself in full words in all 15 languages.

**Architecture:** The title is picked by a `match` in `build_game_parameter_editor` (refbox/src/app/view_builders/configuration.rs ~2148).
Lift that match into a small pure function so a test can pin it, point the two top-bar-shared titles at the existing full
period-name keys, and rewrite the six length-page-only keys' values in the .ftl files.

**Tech Stack:** Rust 2024, iced 0.13, Fluent (`fl!`) translations in `refbox/translations/<lang>/refbox.ftl`.

**Spec:** docs/superpowers/specs/2026-12-12-spell-out-length-edit-titles-design.md

## Global Constraints

- Scope: `refbox` only. Files: `refbox/src/app/view_builders/configuration.rs` and `refbox/translations/*/refbox.ftl`.
- Top-bar keys `pre-ot-break-abreviated` and `pre-sd-break` (used in shared_elements.rs ~705-709) must NOT change value.
- English titles, literal: HALF LENGTH · GAME LENGTH · HALF TIME LENGTH · MINIMUM BREAK · PRE OVERTIME BREAK ·
  OVERTIME HALF LENGTH · OVERTIME HALF TIME LENGTH · PRE SUDDEN DEATH BREAK · GAME BLOCK.
- Do not rename any key (the `half-time-lenght` misspelling stays; renaming touches all 15 files for no visible gain).
- MSRV 1.85; clippy `-D warnings`; no `unwrap()`/`expect()` in production code.

## Review Focus

- Spanish values are two lines (Fluent continuation = a newline + indentation). The edited es values must keep that form,
  or the title silently becomes one long line.
- The top bar must still read "PRE OT BREAK" / "PRE SD BREAK" during those breaks: test pins both keys' English values.
- 1-period mode titles the Half editor "GAME LENGTH", not "HALF LENGTH": test covers `single_half = true`.
- refbox draws a missing glyph BLANK. Every new word uses only letters the same .ftl file already contains (Ä, Ç, Ã, Í...).
- A too-long title wraps onto a second line (the title is a shrink-wrapped `text` in a centred row); Task 2 pictures prove it.

---

### Task 1: Full-word titles (code + all 15 languages)

**Files:**
- Modify: `refbox/src/app/view_builders/configuration.rs` (title `match` ~2148-2170; its test module)
- Modify: `refbox/translations/{en-US,de-DE,es,id-ID,it-IT,nl-NL,pt-PT,tl-PH}/refbox.ftl`

**Interfaces:**
- Produces: `fn length_editor_title(param: LengthParameter, single_half: bool) -> String` (private to configuration.rs),
  used by `build_game_parameter_editor` in place of the inline `match`.

- [ ] **Step 1: Write the failing test** in configuration.rs's existing `#[cfg(test)]` module:

```rust
#[test]
fn length_editor_titles_are_spelled_out() {
    use LengthParameter::*;
    assert_eq!(length_editor_title(Half, false), "HALF LENGTH");
    assert_eq!(length_editor_title(Half, true), "GAME LENGTH");
    assert_eq!(length_editor_title(HalfTime, false), "HALF TIME LENGTH");
    assert_eq!(length_editor_title(GameBlock, false), "GAME BLOCK");
    assert_eq!(length_editor_title(MinimumBetweenGame, false), "MINIMUM BREAK");
    assert_eq!(length_editor_title(PreOvertime, false), "PRE OVERTIME BREAK");
    assert_eq!(length_editor_title(OvertimeHalf, false), "OVERTIME HALF LENGTH");
    assert_eq!(length_editor_title(OvertimeHalfTime, false), "OVERTIME HALF TIME LENGTH");
    assert_eq!(length_editor_title(PreSuddenDeath, false), "PRE SUDDEN DEATH BREAK");
    // The top bar keeps its short names (PO 2026-12-12).
    assert_eq!(fl!("pre-ot-break-abreviated"), "PRE OT BREAK");
    assert_eq!(fl!("pre-sd-break"), "PRE SD BREAK");
}
```

Match the module's existing way of comparing `fl!` output (Fluent may wrap values in Unicode isolation marks only for
placeables; these have none). If another test in the module already sets or assumes a language, follow it.

- [ ] **Step 2: Run it; it fails** (function not defined). Command: see "Commands" below, test filter `length_editor_titles_are_spelled_out`.

- [ ] **Step 3: Implement.** Move the `match` into `length_editor_title`; change two arms:
  `PreOvertime => fl!("pre-ot-break-full")`, `PreSuddenDeath => fl!("pre-sudden-death-break")`. Call it from the view.

- [ ] **Step 4: Edit the .ftl values** (key = new value; keep each key's position; `\n` = Fluent continuation line
  indented with 4 spaces exactly like the current es entries):

| lang | key | new value |
|---|---|---|
| en-US | half-length | HALF LENGTH |
| en-US | game-len | GAME LENGTH |
| en-US | half-time-lenght | HALF TIME LENGTH |
| en-US | min-break | MINIMUM BREAK |
| en-US | ot-half-len | OVERTIME HALF LENGTH |
| en-US | ot-half-tm-len | OVERTIME HALF TIME LENGTH |
| de-DE | half-length | HALBZEITDAUER |
| de-DE | min-break | MINDESTPAUSE |
| de-DE | ot-half-len | VERLÄNGERUNG HALBZEITDAUER |
| de-DE | ot-half-tm-len | VERLÄNGERUNG PAUSENDAUER |
| es | ot-half-len | DURACIÓN DE LA `\n` MITAD DEL TIEMPO EXTRA |
| es | ot-half-tm-len | DURACIÓN DEL MEDIO TIEMPO `\n` DEL TIEMPO EXTRA |
| id-ID | half-length | DURASI BABAK |
| id-ID | half-time-lenght | DURASI JEDA BABAK |
| id-ID | ot-half-len | DURASI BABAK PERPANJANGAN WAKTU |
| id-ID | ot-half-tm-len | DURASI JEDA PERPANJANGAN WAKTU |
| it-IT | half-length | DURATA TEMPO |
| it-IT | half-time-lenght | DURATA INTERVALLO |
| it-IT | min-break | PAUSA MINIMA |
| it-IT | ot-half-len | DURATA TEMPO SUPPLEMENTARE |
| it-IT | ot-half-tm-len | DURATA INTERVALLO SUPPLEMENTARI |
| nl-NL | min-break | MINIMALE PAUZE |
| nl-NL | ot-half-len | DUUR HELFT VERLENGING |
| nl-NL | ot-half-tm-len | DUUR RUST VERLENGING |
| pt-PT | half-length | DURAÇÃO DO TEMPO |
| pt-PT | half-time-lenght | DURAÇÃO DO INTERVALO |
| pt-PT | min-break | PAUSA MÍNIMA |
| pt-PT | ot-half-len | DURAÇÃO DO TEMPO DA PRORROGAÇÃO |
| pt-PT | ot-half-tm-len | DURAÇÃO DO INTERVALO DA PRORROGAÇÃO |
| tl-PH | ot-half-len | HABA NG KALAHATI SA OVERTIME |
| tl-PH | ot-half-tm-len | HABA NG PAHINGA SA OVERTIME |

fr, ja-JP, ko-KR, ms-MY, th-TH, tr-TR, zh-CN: no change (already full words).

- [ ] **Step 5: Run the test; it passes.** Then `cargo clippy -p refbox --all-targets -- -D warnings` (expect only the
  3 pre-existing master lints in player_grid.rs / game_info_table.rs / mod.rs test code, none in configuration.rs) and
  `cargo fmt --all -- --check`.

- [ ] **Step 6: Leave changes uncommitted** — the lead reviews the diff and commits
  `fix(refbox): spell out the length-edit page titles`.

**Commands** (heavy job: only after the lead has the coordinator's GO):
`CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 cargo test -p refbox length_editor_titles_are_spelled_out`

### Task 2: Fit pictures (lead, no helper)

Needs the coordinator's heavy-job GO (rebuild) and a refbox booking (or an isolated `XDG_CONFIG_HOME`), sound off first.
One picture per language of its LONGEST title at the normal window size (PO 2026-12-12: "pictures only on the longest words"):

| lang | title to open | longest text |
|---|---|---|
| en-US | OT half time | OVERTIME HALF TIME LENGTH |
| de-DE | OT half | VERLÄNGERUNG HALBZEITDAUER |
| es | pre-OT break | DESCANSO PREVIO AL TIEMPO EXTRA |
| fr | OT half time | DURÉE DE LA PAUSE A LA PROLONGATION |
| id-ID | OT half | DURASI BABAK PERPANJANGAN WAKTU |
| it-IT | OT half time | DURATA INTERVALLO SUPPLEMENTARI |
| ja-JP | OT half time | 延長ハーフタイム時間 |
| ko-KR | OT half time | 연장 하프타임 시간 |
| ms-MY | OT half time | PANJANG REHAT SEPARUH MASA TAMBAHAN |
| nl-NL | pre-SD break | PAUZE VOOR PLOTSELINGE DOOD |
| pt-PT | OT half time | DURAÇÃO DO INTERVALO DA PRORROGAÇÃO |
| th-TH | OT half time | พักครึ่งต่อเวลาพิเศษ |
| tl-PH | OT half | HABA NG KALAHATI SA OVERTIME |
| tr-TR | pre-SD break | ANİ ÖLÜM ÖNCESİ ARA |
| zh-CN | pre-SD break | 突然死亡前休息 |

(Overtime and sudden death must be ALLOWED on Game Options for those buttons to open.) Pass = whole title visible,
on one line or wrapped onto two. A cut-off title: drop one word in that language, note it for the item 30 sheet, re-shoot.
The method (Xvfb capture vs the PO's walk) is settled with the coordinator when the GO is asked; the PO's leg-2 walk of
the English page is owed either way.

## Result of Task 2 (2026-12-12)

All 15 languages PASS: every title on one line, nothing cut off, every script drawn (no blank glyphs).
Taken headlessly (Xvfb, the docs lane's rcore.py, display :95, ports 29540/29541, private config, sound off) at the
standard 945x691 window. All four long titles (pre-OT, pre-SD, OT half, OT half time) were shot per language and the
editor box measured; the widest is ms-MY "PANJANG REHAT SEPARUH MASA TAMBAHAN" (box 835 of 945 px), then pt-PT (807),
fr (757). ja/ko/th/tr/zh titles are narrower than the keypad row.

## Deviations

- Task 2 shot all four long titles per language instead of one: character count is a poor guide to pixel width
  (e.g. id-ID pre-OT is wider than its OT half). Same launch, no extra cost.
