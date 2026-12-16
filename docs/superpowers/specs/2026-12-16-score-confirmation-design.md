# Score Confirmation redesign: design

**Status:** APPROVED by the PO 2026-12-16 ("1", design chat). Built on `feat/refbox/score-confirmation-page`; see the plan for what changed on the way.
**Crate:** `refbox` only (screens, game engine, translations) plus its feature inventory.
**Process:** heavy (the game engine's end-of-game steps change).
Entries marked **[call]** are the design lane's choices, not PO rulings. Everything else was ruled by the PO on 2026-12-15 or 2026-12-16.

## Why
At the end of a game the operator confirms the score with the Chief Referee. Today that takes two pages, shows only BLACK and WHITE, and
gives no way to enter a last-second goal with its scorer: + and - change the total, but the goal never reaches the goal list sent to the
Portal. A tied game is confirmed with a plain YES that does not say overtime is about to start. A one-period game gets no page when its only period runs out.

## Goals
1. One page at the end of the game, showing the team names.
2. A last-second goal can be added there with its scorer.
3. On a tie with extra time to come, the operator sees what comes next and confirms it on purpose.
4. One-period games get the page in the same cases as two-half games.

## Not changing
- The EDIT SCORES page used during play, and the add-goal page itself (only what is selected when it opens from here is new).
- The CONFIRM SCORE setting. **[call]** With it off, everything stays exactly as today: no page when a period runs out, but still a page
  after a goal or score edit that decides sudden death, and after END TIMEOUT on a rugby penalty shot that ends the game.
  The PO asked on 2026-12-16 for the setting-off behaviour on ties to be fixed; the coordinator owns that as a SEPARATE item. This redesign
  does not change it. Check what that item decided before building.
- Who wins, when extra time is played, and how the next game's start is worked out.
- No pause button (the PO considered it and dropped it).

## The page

```
+--------------------------------------------------------------+
| [portal]   SECOND HALF                              0:00     |
|                                                              |
|        Confirm final score with the Chief Referee            |
|  The indicated score will be automatically confirmed in 2:25 |
|                      [ ADD NEW GOAL ]                        |
|       #########################                              |
|       #  Brisbane Barracudas  #   [ - ]   3   [ + ]          |
|       #########################                              |
|       +-----------------------+                              |
|       |   Wellington Whales   |   [ - ]   3   [ + ]          |
|       +-----------------------+                              |
|     Confirming a tie proceeds to extra time  [ CONFIRM TIE ] |
+--------------------------------------------------------------+
```

It replaces both "Is this score correct?" (YES / NO) and "Please enter the final score".

**Wording (the PO's literal text)**
- Title: `Confirm final score with the Chief Referee`
- Countdown line: `The indicated score will be automatically confirmed in <time>`
- Buttons: `ADD NEW GOAL` (blue) and ONE confirm button at the bottom right. It reads `CONFIRM TIE` whenever the score shown is tied, with
  or without extra time to come, and `CONFIRM` when it is not (PO, 2026-12-16). There is no CANCEL.
- Note, shown only while the button reads CONFIRM TIE and extra time is to come: `Confirming a tie proceeds to extra time`
  **[call]** The same note is used when sudden death carries on after its deciding goal is taken away.

**Layout:** one row per team as in the mockups `design-mockups/score-confirm/v3/` (app sizes, colours and font; they replace `a-rows.png` and
`v2/`, except `v2/4-goal-page.png`), built from the app's existing theme and button styles; the theme wins wherever the two differ.
- The black or white box covers the team name only; -, the score and + sit beside it on the page background.
- With team names known the box shows only the name. Without them it shows BLACK or WHITE. **[call]** This is decided for each team, so a
  game with one name still missing shows that name and one colour word.
- **[call]** A long team name wraps to two lines, then shrinks to fit.
- No "Connection issue detected" message: the Portal icon alone shows the connection. The message goes away with the old page, and its
  text and its display rule are removed.
- **[call]** The confirm button is green with either label, in the same place and size. **[call]** The note sits just left of it, so nothing
  on the page moves when an edit makes or breaks the tie.
- Everything fits the default window (checked in the mockup at 945x691).
- All new text is translated into every language the app has; the old text is removed.

## When it opens
When the last scheduled period runs out (second half, overtime second half, or the only period of a one-period game), whatever the score;
when a goal or a score edit decides sudden death; when a sudden death with a maximum runs out.
- Two-half games already do this on a tie. New: **one-period games**.
- **[call]** Also new: END TIMEOUT on a rugby penalty shot at 0:00 with the score tied and extra time to come. Today that skips the page,
  although the same shot running out on its own opens it.
- **[call]** The end-of-period buzzer still sounds exactly once in a one-period game.

## Changing the score
Every change goes to the game engine at once, so this page, the scoreboard, the stream and the live updates always agree.
- **+ and -** change the total by one. + never adds a goal to the goal list.
- **ADD NEW GOAL** opens the same add-goal page as during play, whether TRACK CAP NUMBER is on or off. Its CANCEL and APPLY both come back
  here (APPLY replaces DONE on this page: PO's footer button standard, 2026-12-16, built by engine); APPLY adds the goal to the score and to the goal list.
  **It opens with nothing selected: no team, and TEAM SCORE off** (PO, 2026-12-17, on the walk; it first opened with TEAM SCORE selected). The
  operator taps the team, then the cap number or TEAM SCORE; APPLY is greyed out until both are chosen. Opened during play, the page still starts as today (team known, TEAM SCORE off).
  **[call]** With TEAM SCORE off and no team tapped yet, the number panel stays greyed out: a cap number means nothing without a team.
- **[call]** On that page, when opened from here, the time bar at the top does nothing (no time edit, no rugby play/pause), as on this page.
  Starting the clock there would end the game without a confirmed score.
- **[call]** The timeout buttons along the bottom of that page are greyed out when it is opened from here. Today the engine would accept a
  timeout during the confirm pause.
- **Goal time:** 0:01 left in the period that just ended. In sudden death, the time the sudden death clock stopped at. If a
  sudden death with a maximum ran out, 0:01 (PO ruling 2026-12-16).
- **- and + change the total only, as everywhere else in the app.** Neither ever adds to or removes from the goal list, including a goal added
  on this page, and neither touches the scorer's name on the stream (it goes when the page is confirmed, as today).

## Confirming
| Score | Extra time to come? | Button | Note | What confirming does |
|---|---|---|---|---|
| Not tied | any | CONFIRM | no | ends the game |
| Tied | no | CONFIRM TIE | no | ends the game as a tie |
| Tied | overtime or sudden death | CONFIRM TIE | yes | starts that break |
| Tied again in sudden death, time left to play | yes, the same sudden death | CONFIRM TIE | yes | the sudden death clock restarts at once from where it stopped, as today |

**[call]** A tap counts only for the label the operator saw. If the score changes between CONFIRM TIE and CONFIRM just before the tap lands, the
tap does nothing and the button shows its new label.

## The countdown
It keeps running on this page and on the add-goal page. When it runs out, the score on the page is confirmed exactly as if the confirm button
had been pressed, and the app goes to the main page.
- **Not tied, or no extra time to come:** as long as today. **[call]** One exception: when extra time is possible it is never longer than the
  tie countdown below, so a tie made by an edit still leaves 35 seconds. This only trims breaks of 1:00 to 1:09, by 5 seconds at most.
- **Tied, with a break to come:** it leaves 35 seconds of the break, so the 0:30 warning whistle still sounds. A 3:00 break gives 2:25 and
  a 1:00 break gives 0:25. A break shorter than 1:00 is split in half, and has no 0:30 whistle.
- **[call]** If the minimum break between games is shorter than the overtime or sudden death break, the countdown is worked out from the
  shorter one, as today. Otherwise a tie broken late could leave the next game no break at all.
- **Sudden death tied again:** as long as today; there is no break to leave time for.
- **[call]** An edit that makes a tie can lengthen the countdown. No edit ever shortens it, so the page never closes suddenly after a tap.
- **[call]** A goal still being typed on the add-goal page when time runs out is not added. A tap that arrives after that changes nothing.
- The break is still counted from the final buzzer, as today. The scoreboard shows 0:00 until the score is confirmed, also as today; after a
  goal in a sudden death with a maximum it keeps showing the time that was left, because 0:00 would set off the buzzer.
- **[call]** Tapping the Portal tile still opens the Portal page. Its BACK returns here while the countdown is running, and to the main page
  once the score is confirmed. Today it always goes to the main page, which would leave no way to fix the score.

## Approaches considered
1. **Every change goes to the engine at once (picked by the PO).** The countdown runs out inside the engine, which only knows its own score;
   this way that score is always the one on the page.
2. **The page holds the changes until DONE.** Picked first, then dropped: it would confirm the original score when time ran out, and the PO
   ruled that whatever is on the page is confirmed.
3. **The engine holds a separate draft.** More change to the engine for nothing the operator would see.

## For the builder
- **Today's two confirm handlers differ:** YES only ends the pause; the edit page's DONE also restarts the clock and updates the game. Find
  out why before merging them into one path.
- **One-period games:** every place that decides or runs the confirm pause needs the first half of a one-period game, not only
  `check_time_remaining` and `end_confirm_pause`. `confirm_pause_duration` and `pause_for_confirm` currently crash for it. Test the
  one-period setting, never "first half" alone, or ordinary games would stop at half time.
- **A direct `update` call** on a tied rugby shot at 0:00 also skips the page today; make it match.
- **The add-goal page always has a team today** (`KeypadPage::AddScore { color }` is not optional). "No team yet" needs a new state there;
  `score_add_can_commit`, `panel_role` and both team button styles must handle it.
- **Build on top of the engine lane's "switching team keeps the player number" branch** (PO ruling 2026-12-16, in `rulings.md`); it changes the
  same goal page. This design adds no rule of its own there.
- **The page is raised in five places** in `app/mod.rs`; all must raise the new one.
- **Score changes outside an open confirm pause** must be refused by the new engine calls (`set_scores` alone would change a finished game).
- **Tests that pin today's behaviour and must change:** `rugby_shot_ending_a_decided_single_half_game_ends_it_without_panicking`,
  `rugby_shot_ending_a_level_single_half_game_moves_on_without_a_window`, the level-score tests for a rugby shot ended by hand or through
  `update` (the one for a shot running out in `updater_tick` already matches), and any stored game trace whose tie countdown changes. Tell the coordinator about trace changes: the Portal's web refbox follows the same traces.
- Code facts and the full history of rulings: `coordination/design-score-confirmation-redesign-draft.md` (later entries win).

## How we will know it works
**Automated tests:** every row of the confirming table, for two-half and one-period games; countdown lengths for 3:00, 1:00 and 0:45 breaks
and for a short minimum break; countdown lengthened but never shortened; time running out with edits made; goal added, then - pressed (total drops, goal list unchanged); goal
times in each period; taps after time runs out; one buzzer in a one-period game.
**The PO's walk:** a decided game; a tie into overtime by button and by waiting (whistle heard at 0:30); a tie made and broken on the page; a
last-second goal; a disallowed sudden death goal; a one-period game; a manual game with no names; a game with long team names.

## When it ships
Video C3 and the guides go out of date: guide H step 5, guide B step 7, and every picture of the two old pages. The coordinator is told when
this design is approved, so the video and docs lanes can plan.
