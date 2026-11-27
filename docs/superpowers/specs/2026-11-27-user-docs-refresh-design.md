# Design — Refbox user documentation refresh (v0.5.6) + desktop feature inventory

- **Date:** 2026-11-27
- **Status:** Approved; Phase 1 done
- **Lane:** docs (session uwh-refbox-rs-f1)
- **Source of truth for app behaviour:** `origin/master` @ `7ecf3fad`, read in the detached worktree
  `~/projects/uwh-refbox-rs-docs`. Never the main checkout (frozen and stale). Re-fetch and note the
  commit again before the inventory is published.

## 1. Intent

The PO opened two projects: refresh the user documentation, and restart the audit that compares the
WEB refbox (in uwh-portal) against the desktop app. Docs come first. The docs work produces a complete,
checked list of everything the desktop refbox does today, and the Portal side then uses that same list
as the checklist for its web-refbox audit.

The current manuals are far behind: the published ones predate v0.4.2, a June 2026 catch-up draft was
never assembled, and five releases (through v0.5.5) have shipped since. The PO also wants them
**more thorough**: today's manual says what each button does, but not what order to do things in
during a live game.

**Readers:**
- The person running the refbox at the pool-side table during a tournament (the operator).
- The tournament organiser who installs the app, links it to the Portal and sets it up.
- English-, Spanish- and French-speaking operators and organisers (the three CMAS languages): every
  user document exists in all three.
- The Portal-side sessions running the web-refbox audit (the feature inventory only).

## 2. What gets made (PO decisions, 2026-11-27)

| # | Deliverable | Where it lives |
|---|---|---|
| D1 | **Feature inventory** of the desktop refbox | `docs/refbox-feature-inventory.md` in this repo, through a normal PR |
| D2 | **One manual for everyone**: finish the PO's in-progress rewrite "Refbox user manual (v0.4.3)" | Draft copy of that Google Doc |
| D3 | **Ten walkthroughs** (A–J below), a new section after the screen reference in D2 | Same Doc |
| D4 | **Getting Started**: check and fix the English guide; rewrite the Spanish guide to match it | Draft copies of both Docs |
| D5 | **Providing App Credentials**: check against the current Portal-linking flow and fix | Draft copy of that Doc |
| D6 | **Screenshots** for D2–D5, taken by automatic capture if the trial works | Inserted into the draft Docs |

Decisions the PO made, in order:
1. "More thorough" = the complete screen-by-screen reference **plus** short how-to walkthroughs.
2. Keep the Google Docs → PDF route; Claude writes into the Docs (shared with the AI account).
3. Build on the v0.4.3 rewrite as a single manual; the old two-manual Doc ("Refbox user manual") is
   retired. Optional features carry the rewrite's existing note style ("Optional feature, activated if
   … is enabled on the … page").
4. Version number in the manual's title and cover matches the release it describes (v0.5.6).
5. All three guides are in scope (Getting Started EN + ES, Providing App Credentials EN).
6. Walkthrough list A–J approved as proposed.
7. Portal screenshots for D5 come from a Portal session, requested through the coordinator.
8. Refbox screenshots: automatic capture, trial first.
9. Order of work: inventory first (Approach A).
10. No deadline (see 6.5).
11. **Every user document (D2–D5) in English, Spanish and French** — the three CMAS languages
    (PO, 2026-11-27, at approval). See 6.8. The inventory (D1) stays English only: it is a working
    checklist for the Portal side, not a user document.

### Walkthroughs (D3)

Each about one page, steps in order, linking back to the reference pages for detail.

| | Walkthrough | Covers |
|---|---|---|
| A | Set up for a tournament day | Game mode and options, Portal or manual, check panel and sound |
| B | Run a game start to finish | Pre-game countdown, halves, half-time, final whistle, score confirmation |
| C | Record a goal (and fix a wrong one) | Score with cap number, edit score |
| D | Give a penalty | Add, edit, delete, total dismissal |
| E | Timeouts and penalty shots | Team / referee / penalty-shot timeouts; switch and cancel |
| F | Fix the clock | Time edit during play and during a timeout |
| G | Warnings and fouls | Record, edit, equal puck |
| H | Overtime and sudden death | What the app does on a tie |
| I | Portal trouble | Status light, activity log, results not sending |
| J | Update the app | Built-in update and manual download |

## 3. Goals, non-goals, anti-goals

**Goals**
- Every screen, button, setting and message an operator can reach in v0.5.6 is documented.
- Every behaviour claim is traced to code (engine and UI) or explicitly marked unconfirmed.
- The inventory is usable on its own as the web-refbox audit checklist, without the manual.
- Re-doing screenshots at the next release is cheap (a replayable capture script).

**Non-goals**
- No change to the refbox app's code, translations or behaviour. If documenting something reveals a
  bug, it is reported (coordinator / backlog), not fixed here.
- Web refbox, the Portal repo, and schedule-processor (mothballed) are out.
- Languages beyond English, Spanish and French (the app itself has 15; the documents do not).
- The release workflow is not changed here. It still downloads two manual PDFs
  ("Refbox User Manual" and "… with Fouls"); how to handle that with one manual is raised with the PO
  at the end as its own decision.

**Anti-goals (a failure even if it "works")**
- A manual that describes what the app *should* do, or what an older version did. A plausible wrong
  sentence is worse than a gap marked "to confirm".
- Writing straight into the PO's live Docs. All writing goes into draft copies; the PO promotes them.
- Shipping a Spanish or French document without a speaker of that language checking it.
- A translated document whose button names differ from what the app shows in that language.
- Screenshots containing real people's names or real events.

## 4. Constraints and traps

- **Code source:** only the `~/projects/uwh-refbox-rs-docs` worktree at `origin/master`. Searching or
  building the main checkout gives stale answers.
- **Heavy jobs** (any cargo build, test or check) wait for the coordinator's GO, run with
  `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4`, and the worktree's first build (empty `target/`) is
  announced to the coordinator before it starts. Tell the coordinator "heavy done" afterwards.
- **Launching refbox:** own `XDG_CONFIG_HOME` (the default config dir is shared by every worktree),
  and never without `UWH_PORTAL_URL_OVERRIDE` (otherwise it talks to the production Portal and can
  wipe the saved Portal link). Never stop a refbox by process name; match `/proc/<pid>/exe`.
- **Google Docs:** load `anthropic-skills:google-workspace` before the first edit. The AI account has
  writer access to all five Docs. Make copies; do not edit originals.
- **Rules about asking:** product and wording questions go to the PO in this chat, one at a time.
  Cross-repo requests (Portal screenshots) go to the coordinator, never to a Portal session.
- **Existing material to reuse, but re-verify** (all were written against older versions):
  - June 2026 catch-up draft + shot list + design (`docs/superpowers/specs/2026-06-16-warnings-fouls-
    manual-catchup-{design,DRAFT,SHOTLIST}.md`), untracked, main checkout only — read in place, do not
    move or delete. Written against v0.4.2; 36 screen entries.
  - Time/score behaviour catalogue (`docs/testing/time-score-behaviour-catalogue.md` +
    `catalogue-sections/`), untracked, main checkout only.
  - The PO's "Refbox Change Log" Google Doc: user-facing changes per release.
  - The v0.4.3 Doc's finished pages (Main Page through Display Options) — checked, not trusted.

## 5. Approaches considered (for the order of work)

- **A — inventory first, then manual from it (chosen).** Unblocks the Portal audit soonest; the
  manual rests on a checked list. Cost: manual pages appear about a day later.
- **B — manual first, inventory extracted after.** Faster visible manual progress, but the Portal
  waits to the end and the inventory comes out screen-shaped, missing the hidden rules the audit most
  needs.
- **C — both together, screen by screen.** Steady progress on both, but nothing usable for the audit
  until every screen is done.

## 6. The design

### 6.1 Feature inventory (D1)

A Markdown file, English, written for someone who knows underwater hockey but not this code.

Two parts:
1. **Screens.** One section per screen: how you reach it, every element on it (label as shown in the
   en-US translation → what it does), when it is shown/hidden/disabled (app mode, settings, Portal
   linked or not, game state), and where each button goes.
2. **Behaviours.** Cross-cutting rules not visible on any one screen: game progression (periods,
   breaks, game block, half-time, between games), timeouts and penalty shots, penalties (timing,
   expiry, carry-over), overtime and sudden death, scoring and score confirmation, warnings and fouls,
   Portal sync (what is sent when, what happens offline, queued results), sounds and buzzers, wireless
   remotes, LED panel and display layouts, self-update, app modes (Hockey 6v6, Hockey 3v3, Rugby,
   Beep Test), languages.

Every entry carries a **source** (file:line on `origin/master`) or the tag **UNCONFIRMED** with what
could not be checked. Each item gets a stable ID (e.g. `SCR-SETTINGS-03`, `BEH-TIMEOUT-07`) so the
Portal audit can record pass/fail against it. The header states the commit it was checked against.

Delivery: committed on a `docs/refbox/...` branch and opened as a PR (the PO approves branch, commit,
push and PR in the usual way). As soon as the PR is open, the coordinator is told "inventory ready"
with the path and PR number — the Portal side may read it from the branch before merge.

### 6.2 Manual (D2 + D3)

- Start from a **copy** of "Refbox user manual (v0.4.3)", titled "Refbox user manual (v0.5.6) — DRAFT".
- Keep the rewrite's structure and voice: a heading per screen, a screenshot with numbered callouts, a
  numbered list explaining each callout, terse instructional sentences, links to other pages, and the
  "Optional feature, activated if …" note for anything that depends on a setting.
- Fill every placeholder ("T") page; check the finished pages against the inventory and correct them;
  add every screen in the inventory that the rewrite lacks (expected: Updates, Portal login and status
  pages, Portal action-required, Manage Remotes, Score Confirmation, confirmation dialogs, sudden-death
  edit, Beep Test screens, among others — the inventory is the list).
- Replace the cover's version and the Table of Contents.
- Walkthroughs A–J go in a new section after the screen reference.
- Labels in the text use the exact English wording on screen.

### 6.3 Guides (D4, D5)

- **Getting Started (EN):** check installation steps against the current release assets (zip layout,
  folder names, Mac/Windows steps). Fix what drifted. Probably small.
- **Getting Started (ES):** rewrite from the corrected English guide, under the rules in 6.8. The
  existing Spanish Doc is the base (it is stale, 2024-10).
- **Providing App Credentials (EN):** walk the current Portal-linking flow in the code (screen names,
  button labels, status colours) and rewrite where it differs. The Portal-side steps (Manage Event →
  Referee management → add a refbox) need Portal screenshots; the list of exact pages is sent to the
  coordinator once this guide is drafted.

### 6.4 Screenshots (D6)

**Trial first** (one heavy-job GO for the build): run refbox on a virtual X display (`Xvfb`, which is
installed) with software rendering (the `lavapipe` Vulkan driver is installed), simulate clicks
through `libXtst` (present; called from Python via `ctypes`, no installs), and read the screen from
Xvfb's framebuffer file into a PNG with Pillow (present). Pass = 3–4 different screens render
correctly and match the real app's look. If it fails, fall back to a shot list the PO works through.

**If it passes:** one replayable script (kept under the coordination `tools/` folder or the scratch
space — the builder decides) drives the app through every screen, saves each PNG, and draws the
numbered callout circles with Pillow from the click positions it already knows. The full run is done
by a helper session with a fresh context, so the main session does not carry 40 images. Default
light view mode, default window size, dev/test data only.

Screens that need a Portal state (login, status, action-required) use the dev Portal or a local mock;
never production.

### 6.5 Assembly and hand-over

- Text and images go into the draft Docs. The PO reviews, then promotes each draft (replaces the
  original's content or swaps names) and re-exports the PDFs to the same Drive files the release
  downloads.
- **Target (PO, 2026-11-27): no deadline.** Do everything properly; publish with whichever release
  follows completion. The version in the title is set to that release at promotion time (v0.5.6 only
  if it is finished before that release is cut). The inventory goes to the Portal side as soon as it
  is ready, independent of this.
- At the end, raise the two-manual-PDF question with the PO (drop one download from the release
  workflow in a small separate PR, or upload the same PDF to both Drive files).

### 6.8 Spanish and French versions (PO decision 11)

Scope: the manual (with walkthroughs), Getting Started, and Providing App Credentials, each in
English, Spanish and French — nine documents. Today only Getting Started has a Spanish version and
nothing exists in French.

Claude's calls:
- **English first, then translate.** Each English document is finished and approved by the PO before
  its Spanish and French versions are written, so corrections are made once, not three times.
- **On-screen labels come from the app's own translations** (`refbox/translations/es/refbox.ftl`,
  `refbox/translations/fr/refbox.ftl`; both have all 364 keys that en-US has, checked 2026-11-27). The
  documents name each button exactly as the app shows it in that language.
- **Screenshots per language.** The capture run is repeated with the app set to Spanish and to French,
  so each version shows the screens its readers will see. (This is cheap only if the automatic capture
  trial passes; with the fallback shot list, the PO decides whether translated versions reuse the
  English screenshots.)
- **Speaker check before shipping.** Each Spanish and French draft is marked at the top "needs review by
  a Spanish / French speaker" until the PO confirms a speaker has checked it. Finding reviewers is the
  PO's; Claude supplies a short list of what to check (terminology, rules wording, label matches).
- **Each language is its own Google Doc** (copies of the English draft, then translated), so each
  exports to its own PDF.
- **Release downloads:** the release currently fetches five PDFs; nine documents means new Drive files
  and new download lines in `.github/workflows/release.yml`. That is a shared-infrastructure change,
  raised with the PO at the end together with the two-manual-PDF question, as its own small PR.

### 6.6 Source Docs (all shared to the AI account as writer, checked 2026-11-27)

| Doc | Drive ID | State |
|---|---|---|
| Refbox user manual (v0.4.3) — the base for D2 | `1l2DNeZcGaZW6ox09Pbys-8C0GizJ2-r3zqce68k8JVg` | Written: cover, intro, Main Page Features, Main Page, Timeout Ribbon, Settings, Game Options, App Options, User Options, Display Options. Placeholder "T" only: Sound Options (listed twice), Language, Time Edit, New Score, Edit Scores, Activity Log, New Foul, New Warning, Add/Edit Penalties, Fouls and Warnings List, New Penalty (has an infraction-icon table) |
| Refbox user manual (old, both variants back to back) — retired, reference only | `153FNBFQIER1C9JSMOKmkcJCKDs9mMTgAMovgE3f6SC8` | Pre-v0.4.2 wording |
| Getting Started Guide - English | `1qVB10PRLZJaLpLcN9ormEs7dM7_Byrj_C6lXt1_-w4A` | Edited 2026-09; Windows + detailed Mac steps |
| Getting Started Guide - Spanish (Guía de Inicio) | `1ujROE4qozSd1qcq32IrPGnRK-iy8reKj020-6ALM8bA` | Edited 2024-10; stale |
| (English) Providing App Credentials | `1lVd1eTmZVRwlMYiJmT64_8xlSThjOfhfY6ij_Zgw854` | Step list for Portal linking |

The PDFs the release downloads sit in the same Drive folders (IDs in `.github/workflows/release.yml`,
job `fetch-docs`).

### 6.7 Calls made after the builder check (Claude's calls — correct if wrong)

- **Manual structure is fixed** to the rewrite's order. New screens are inserted where they belong in
  that order (e.g. Updates after App Options, Manage Remotes after Sound Options, Portal pages after
  Game Options, Beep Test as its own section before the walkthroughs). The inventory adds pages; it
  does not reorder the manual. Manual writing still starts after the inventory (Approach A).
- **Inventory coverage:** everything an operator can see or trigger in the refbox app, including Beep
  Test mode, the LED panel / panel-simulator layouts, wireless-remote pairing and what remote presses
  do, sounds, self-update and languages. Command-line options and developer/hidden settings get a short
  section marked "not for operators" and stay out of the manual. Out: the overlay and overlay-bridge
  apps (separate programs, not refbox screens) and the wireless-remote firmware itself. Items that
  depend on hardware (panel brightness, remotes) are tagged so the web audit can skip them.
- **No GO needed for reading.** The inventory starts at once. The screenshot trial's build waits for
  the coordinator's GO and runs alongside the inventory work.
- **Portal-dependent pieces go last** and may carry placeholders: Portal-state refbox screens use the
  dev Portal (`UWH_PORTAL_URL_OVERRIDE`, URL in memory `reference_dev_portal_url.md`) or a local mock;
  the Portal-side screenshots for D5 come via the coordinator. Nothing else waits on them.
- **Trial pass bar:** Claude compares the trial images with the screenshots already in the v0.4.3
  Doc, then shows the PO 3–4 trial images; the PO says whether they are good enough. That is a gate.
- **UNCONFIRMED items** are resolved before the manual is promoted: first by the capture run (which
  sees the real screens), then by grouped questions to the PO. Anything still unconfirmed is left out of
  the manual, not guessed, and stays tagged in the inventory.
- **Moving master:** the inventory is pinned to one commit, named in its header. Before the manual is
  promoted, the commits since then that touch any path the inventory cites (`refbox/src`,
  `refbox/build.rs`, `refbox/i18n.toml`, `refbox/resources`, `refbox/translations/en-US`,
  `uwh-common/src`, `matrix-drawing/src`, `led-panel-sim/src`, `wireless-modes/src`, `led-panel`) are
  reviewed, and affected entries are updated. "v0.5.6" means what master holds when the release is cut
  (the tag does not exist yet).

## 7. Left to the builder

- Exact inventory ID scheme and section order within the two parts.
- How to split the inventory reading across helpers (one per screen group is natural).
- Where the capture script lives and its internals.
- Wording of each manual entry and walkthrough, within the existing voice.
- Which Portal mock or dev setup to use for Portal-state screenshots.
