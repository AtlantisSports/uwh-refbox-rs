# Refbox User Documentation Refresh — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A checked feature inventory of the desktop refbox, then one up-to-date manual (with ten walkthroughs) and the Getting Started and App Credentials guides, each in English, Spanish and French, with screenshots.

**Architecture:** The inventory (Markdown, in this repo) is written first from the code at a pinned `origin/master` commit and is the single source every document is written from. Documents are written into draft copies of the PO's Google Docs. Screenshots come from an automatic capture of the app on a virtual display, if a trial passes; otherwise from a shot list the PO works through.

**Tech Stack:** Markdown; Google Drive/Docs connector (AI account, writer); `Xvfb` + lavapipe + `libXtst` via Python `ctypes` + Pillow for capture; refbox built from the docs worktree.

**Spec:** `docs/superpowers/specs/2026-11-27-user-docs-refresh-design.md` (same worktree). Executors read both.

## Global Constraints

- Code source: `~/projects/uwh-refbox-rs-docs` only (pinned to `origin/master` `7ecf3fad`). The worktree is now a branch on a newer master, so read code with `git show 7ecf3fad:<path>`, never from the worktree's files. Never search or build the main checkout.
- No refbox code, translation or behaviour change. A bug found while documenting is reported to the lead session, not fixed.
- Every inventory item has a source (`path:line` on the pinned commit) or the tag `UNCONFIRMED: <what could not be checked>`.
- On-screen labels are quoted exactly as `refbox/translations/<lang>/refbox.ftl` renders them (`en-US`, `es`, `fr`).
- Documents: English, Spanish, French. Inventory: English only.
- Write only into draft copies of the Docs; never edit the originals (IDs in spec §6.6).
- Spanish/French drafts carry "needs review by a Spanish / French speaker" at the top until the PO clears it.
- Heavy jobs (any cargo command) only after the coordinator's GO, with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`; the first build in this worktree is announced to the coordinator first. Tell it "heavy done" after.
- Running refbox: own `XDG_CONFIG_HOME`, `UWH_PORTAL_URL_OVERRIDE` always set (dev Portal or mock, never production), `WAYLAND_DISPLAY=` unset. Stop it by PID matched via `/proc/<pid>/exe`, never by name.
- Load `anthropic-skills:google-workspace` before the first Doc edit.
- Helpers never commit, push, message the coordinator, or ask the PO. The lead session does those.
- No screenshots with real people's names or real events.

## Review Focus

1. **A conditionally shown element documented as always present** (e.g. foul buttons without Track Fouls, Portal light without Portal mode, brightness only on physical systems). Expect every such element to carry its condition. → Task 1 check step.
2. **App-mode differences missed** (Hockey 6v6 vs 3v3 vs Rugby vs Beep Test: timeouts, penalty lengths, shot clock). Expect each behaviour entry to state which modes it applies to. → Task 2 check step.
3. **Old manual wording carried forward after behaviour changed** (e.g. the "15 seconds" timeout-switch window, the "35 / 20 seconds" ref-alert timings, "served penalties cleared at next half"). Expect every number in the v0.4.3 finished pages re-traced to code. → Task 6 check step.
4. **A translated label that differs from what the app shows** in that language. Expect zero mismatches. → Task 11 check step.
5. **Screens reachable only in an unusual state** (score confirmation, portal action-required, sudden-death edit, update available, confirmation dialogs) missing from capture. Expect every screen in inventory Part 1 to have a screenshot or a listed reason why not. → Task 5 check step.

---

## Phase 1 — Feature inventory (D1)

### Task 1: Inventory Part 1 — screens

**Files:**
- Create: `docs/refbox-feature-inventory.md` (header + Part 1)
- Read: `refbox/src/app/view_builders/**`, `refbox/src/app/{mod.rs,message.rs}`, `refbox/translations/en-US/refbox.ftl`, `refbox/src/config.rs`, `uwh-common/src/config.rs`

**Interfaces:**
- Produces: the inventory file; header states pinned commit `7ecf3fad`. Item IDs `SCR-<SCREEN>-NN` (e.g. `SCR-MAIN-03`). Each item line: ID · on-screen label (en-US text + its ftl key in backticks) · what it does · shown when · goes to · source or UNCONFIRMED. Hardware-only items tagged `[hardware]`. A closing subsection "Not for operators" lists command-line options and developer settings.

Work in five screen groups (one helper each is fine, run one at a time):
(a) main/game: `main_view`, `shared_elements`, `time_edit`, `score_edit`, `sudden_death_edit`, `penalties`, `game_info`, `game_info_table`, `confirmation`, `power`, keypad pages `score_add`, `penalty_edit`, `team_timeout_edit`, `game_number_edit`, `player_grid`;
(b) settings: `configuration`, `list_selector` (all settings pages, Updates page, display/sound/remotes/language);
(c) warnings and fouls: `warnings`, `fouls`, `warnings_fouls_summary`, keypad `warning_add`, `foul_add`;
(d) Portal: keypad `portal_login`, `portal_detail`, `portal_attention_action`;
(e) Beep Test: `beep_test`, `beep_test_settings`.

- [ ] **Step 1:** Write the header (purpose, pinned commit, ID scheme, how to read an entry, legend for `[hardware]` and UNCONFIRMED).
- [ ] **Step 2:** Write group (a)–(e) sections, one screen per section: how it is reached, then its items.
- [ ] **Step 3: Coverage check.** Every translation key used under `refbox/src/app` (339 keys at the pinned commit) appears in the inventory, or in a short "keys not shown as labels" list with a reason:
  ```bash
  cd ~/projects/uwh-refbox-rs-docs
  grep -rhoE 'fl!\([a-z_]*,? *"[a-z0-9-]+"' refbox/src/app | sed -E 's/.*"([^"]+)"/\1/' | sort -u > /tmp/keys.txt
  while read k; do grep -q "\`$k\`" docs/refbox-feature-inventory.md || echo "MISSING $k"; done < /tmp/keys.txt
  ```
  Expected: no `MISSING` lines. (Use the session scratchpad instead of `/tmp` if one is named in the brief.)
- [ ] **Step 4: Condition check (Review Focus 1).** For every `if`/`match` in the view builders that decides whether an element is drawn or enabled, the matching item states that condition. List any that were not covered and fix them.
- [ ] **Step 5:** Lead session reviews the diff (spot-check 10 random sources against the code).

### Task 2: Inventory Part 2 — behaviours

**Files:**
- Modify: `docs/refbox-feature-inventory.md` (add Part 2)
- Read: `refbox/src/tournament_manager/**`, `refbox/src/penalty_editor.rs`, `refbox/src/sound_controller/**`, `refbox/src/portal_manager/**`, `refbox/src/live_updates/**`, `refbox/src/updater/**`, `refbox/src/beep_test/**`, `refbox/src/sim_app/**`, `uwh-common/src/**` (game types, config); seed only: `docs/testing/time-score-behaviour-catalogue.md` + `catalogue-sections/` in the MAIN checkout (re-verify everything against the docs worktree)

**Interfaces:**
- Consumes: Task 1 ID scheme.
- Produces: IDs `BEH-<AREA>-NN`. Areas, in order: GAME-FLOW, TIMEOUT, PENALTY, OVERTIME, SCORE, WARN-FOUL, PORTAL, SOUND, REMOTE, PANEL, UPDATE, MODE, BEEP, LANGUAGE. Each item: ID · rule in plain English · modes it applies to (6v6 / 3v3 / Rugby / Beep Test / all) · related `SCR-` IDs · source or UNCONFIRMED.

- [ ] **Step 1:** Write each area. Every timing value is stated with its unit and source.
- [ ] **Step 2: Mode check (Review Focus 2).** Grep for mode branches (`Mode::`, `Hockey3V3`, `Rugby`, `BeepTest` or the equivalents found in `uwh-common`) and confirm each branch's effect appears in a `BEH-` item with its mode list. Expected: none unlisted.
- [ ] **Step 3:** Count check: `grep -c UNCONFIRMED docs/refbox-feature-inventory.md` reported to the PO with the list (grouped questions later in Task 10).
- [ ] **Step 4:** Lead session reviews; then asks the PO for branch `docs/refbox/user-docs-refresh`, commits the spec, this plan and the inventory (`docs(refbox): add desktop refbox feature inventory`), and — on the PO's yes — pushes and opens the PR with the pre-PR disclosure. Then tells the coordinator "inventory ready" with path and PR number.

## Phase 2 — Screenshots

### Task 3: Capture trial (gate)

**Files:**
- Create: `~/.claude/projects/-home-estraily-projects-uwh-refbox-rs/tools/refbox-capture/` — `xcapture.py` (start Xvfb, click, save PNG), `README.md`

**Interfaces:**
- Produces: `xcapture.py` functions `start_display(width: int, height: int) -> Display`, `click(x: int, y: int) -> None`, `snap(path: str) -> None` (reads Xvfb `-fbdir` XWD framebuffer, crops to the refbox window, writes PNG via Pillow), `stop() -> None`.

- [ ] **Step 1:** Coordinator GO (announce: fresh worktree build), then `CARGO_BUILD_JOBS=4 cargo build -p refbox` in the docs worktree. "heavy done" to the coordinator.
- [ ] **Step 2:** Launch `target/debug/refbox` on `DISPLAY=:<n>` from `Xvfb -fbdir`, with lavapipe (`VK_ICD_FILENAMES` → the `lvp` ICD JSON), own `XDG_CONFIG_HOME`, `UWH_PORTAL_URL_OVERRIDE` set, `WAYLAND_DISPLAY=` unset.
- [ ] **Step 3:** Capture 4 screens: main (pre-game), Settings, Time Edit, a keypad page. Compare with the images in the v0.4.3 Doc.
- [ ] **Step 4: PO gate.** Show the PO the 4 PNGs. Pass → Task 5. Fail (blank, wrong rendering, or PO says no) → Task 4 instead.

### Task 4 (only if Task 3 fails): Shot list for the PO

- [ ] Write one entry per inventory screen: app state to set up, exact clicks, callout numbers. File: `docs/superpowers/specs/2026-11-27-user-docs-SHOTLIST.md`. PO captures.

### Task 5: Full capture script and English run

**Files:**
- Create: `tools/refbox-capture/run_all.py` (screen list → click path → PNG + callout overlay), `shots/en-US/*.png`

**Interfaces:**
- Consumes: `xcapture.py`.
- Produces: `run_all.py --lang <en-US|es|fr> --out <dir>`; one PNG per `SCR-` screen named by screen ID, plus a `*-callouts.png` with numbered circles at the item positions; a `manifest.csv` (screen ID, file, callout number → `SCR-` item ID).

- [ ] **Step 1:** Coordinator GO for the run (it launches refbox). Run in a helper with fresh context.
- [ ] **Step 2: Coverage check (Review Focus 5).** Every screen section in inventory Part 1 has a PNG in the manifest or a listed reason. Expected: none missing without a reason.
- [ ] **Step 3:** Lead spot-checks 5 images; "refbox free" / "heavy done" to the coordinator.

## Phase 3 — English documents

### Task 6: Manual reference pages (EN)

**Files:** Google Doc copy of `1l2DNeZcGaZW6ox09Pbys-8C0GizJ2-r3zqce68k8JVg`, titled "Refbox user manual (v0.5.6) — DRAFT".

- [ ] **Step 1:** Copy the Doc (Drive `copy_file`), share with the PO's account as writer, record the new ID in the spec §6.6.
- [ ] **Step 2:** Fill each placeholder page, correct each finished page, and add the missing screens in the rewrite's order (spec §6.7), all from inventory items. Keep the voice and the "Optional feature, activated if …" notes. Update the cover version and the Table of Contents.
- [ ] **Step 3: Carry-forward check (Review Focus 3).** Every number and timing in the finished pages is traced to an inventory item; list each with its ID. Expected: none untraced.
- [ ] **Step 4:** Screenshots inserted with callouts (from Task 5 or PO's shots).

### Task 7: Walkthroughs A–J (EN)

- [ ] **Step 1:** New section after the reference in the same draft Doc; ten walkthroughs per spec §2 table; each step cites the reference page it uses.
- [ ] **Step 2:** Each step traced to an `SCR-`/`BEH-` ID (kept in a lead-session checklist, not in the Doc).

### Task 8: Getting Started (EN) and Providing App Credentials (EN)

- [ ] **Step 1:** Draft copies of `1qVB10PRLZJaLpLcN9ormEs7dM7_Byrj_C6lXt1_-w4A` and `1lVd1eTmZVRwlMYiJmT64_8xlSThjOfhfY6ij_Zgw854`.
- [ ] **Step 2:** Getting Started: check zip layout and folder names against the latest release assets (`gh release view --json assets`) and `release.yml`; fix drift.
- [ ] **Step 3:** App Credentials: rewrite the refbox-side steps from inventory group (d); list the Portal pages needed; lead sends that list to the coordinator for Portal-side screenshots (dev Portal, test data). Placeholders until they arrive.

### Task 9: PO review of the English set (gate)

- [ ] Lead hands the PO the three draft links; PO comments; fixes applied; PO approves the English set.

## Phase 4 — Unconfirmed items and drift

### Task 10: Resolve UNCONFIRMED and check master drift

- [ ] **Step 1:** Resolve what the capture run showed; ask the PO the rest, grouped, one message per group.
- [ ] **Step 2:** `git log 7ecf3fad..origin/master -- refbox/src refbox/build.rs refbox/i18n.toml refbox/resources refbox/translations/en-US uwh-common/src matrix-drawing/src led-panel-sim/src wireless-modes/src led-panel` — update affected inventory items and English pages; re-pin the inventory header.
- [ ] **Step 3:** Anything still unconfirmed is removed from the documents (kept tagged in the inventory).

## Phase 5 — Spanish and French

### Task 11: Translate the three documents (ES, FR)

- [ ] **Step 1:** Copy each approved English draft to "… (Español) — DRAFT" and "… (Français) — DRAFT"; for Getting Started ES, base on the existing Spanish Doc `1ujROE4qozSd1qcq32IrPGnRK-iy8reKj020-6ALM8bA`.
- [ ] **Step 2:** Translate; every label taken from the `es` / `fr` ftl by key (the inventory lists keys).
- [ ] **Step 3: Label check (Review Focus 4).** For every quoted label in each translated Doc, the text equals the ftl value for its key in that language. Expected: zero mismatches.
- [ ] **Step 4:** Reviewer banner at the top of each; a one-page "what to check" note for the speakers.

### Task 12: Spanish and French screenshots

- [ ] `run_all.py --lang es` and `--lang fr` (coordinator GO each); insert into the translated drafts. If Task 4's fallback was used, ask the PO whether translated versions reuse the English shots.

## Phase 6 — Promotion

### Task 13: Hand-over to the PO

- [ ] **Step 1:** PO confirms speakers have checked ES and FR.
- [ ] **Step 2:** Ask the PO, as two separate questions: how to handle the two manual PDFs the release downloads, and adding download lines for the new ES/FR PDFs to `.github/workflows/release.yml` (its own `chore(ci)` or `docs` PR).
- [ ] **Step 3:** PO promotes drafts and re-exports PDFs; version in titles set to the release they ship with.

## Deviations

Recorded 2026-11-27, at the end of Phase 1.

- **Task 1 ran in five groups (1a–1e)**, each with its own implementer, review and one fix round,
  instead of one pass. The whole-file key check (Step 3) and the Step 4 sweep ran in group 1e.
- **Task 2 ran in five groups (2a–2e)**: 2a GAME-FLOW, TIMEOUT, OVERTIME; 2b PENALTY, SCORE,
  WARN-FOUL; 2c PORTAL, UPDATE; 2d SOUND, REMOTE, PANEL; 2e MODE, BEEP, LANGUAGE. Group 2a wrote the
  Part 2 intro and all 14 area headings first, so the areas sit in the order above whatever group
  filled them. The mode check (Step 2) and the UNCONFIRMED count (Step 3) ran once, in group 2e, over
  the whole file.
- **Part 1 corrections were made inside the Part 2 fix rounds.** Where writing a behaviour showed a
  Part 1 screen item to be wrong, the reviewer confirmed it and that group's fix round corrected it.
- **Commits are one per group and one per fix round**, not the single
  `docs(refbox): add desktop refbox feature inventory` commit in Task 2 Step 4. The spec and this
  plan went in with group 1a.
- **App bugs found while writing the inventory were not fixed here.** Each crash or game-losing one
  was reported to the refbox coordinator for the investigation lane; the rest are listed for the PO.
- **UNCONFIRMED after Phase 1: 13 real items** (18 matches of the word, 5 of them in the header and
  legend). They go to Task 10 as planned.
- **Capture tools** (Tasks 3 and 5) live in the coordination tools folder named in Task 3, not in this
  repository; Task 5's `tools/refbox-capture/` means that folder.
- **Task 3 starts after Task 2's pull request**, not alongside Phase 1.
- **Code source changed (pre-PR review):** the Global Constraints line no longer says the worktree is detached at `7ecf3fad`; code is read with `git show 7ecf3fad:<path>`, because the worktree sits on a newer master (54d023cc moved `score_edit.rs` lines after line 115 by one).
