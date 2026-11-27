# Refbox feature inventory

## About this inventory

**Purpose.** A written list of everything the desktop refbox app shows an operator, and of the rules
that decide what it does. It has two uses: it is the source for the refbox user manual, and it is the
checklist for comparing the web refbox against the desktop app. It is written for someone who knows
underwater hockey but not this code.

**Checked against:** commit `208b38bd` on `origin/master`. Every source reference below is a
`path:line` at that commit, relative to the repository root. Later commits are not covered; before the
manual is promoted, commits since `208b38bd` that touch `refbox/src/app/` or
`refbox/translations/en-US/` must be reviewed and the affected entries updated.

**Two parts.**
- **Part 1, Screens.** One section per screen: how you reach it, then every element on it.
- **Part 2, Behaviours.** Rules that cut across screens (game progression, timeouts, penalties, Portal
  sync and so on).

**Item IDs.** Each item has a stable ID so the web-app comparison can record pass or fail against it:
- `SCR-<SCREEN>-NN` for an element on a screen (for example `SCR-MAIN-03`).
- `BEH-<AREA>-NN` for a behaviour in Part 2.

IDs are never reused or renumbered. A removed item keeps its ID with a note saying it was removed.

**How to read an entry.** Each item is one bullet with six parts, separated by ` · `:

1. **ID**
2. **On-screen label**: the en-US text exactly as `refbox/translations/en-US/refbox.ftl` renders it, in
   quotes, followed by its translation key in backticks. Where a button has two lines, the lines are
   joined with ` / ` and both keys are given. Where an element has no text (an icon, a number, a
   coloured dot) it is described in plain words with no key. A label that fills in a value is written
   with a short description of that value in braces, for example "Game: { number }"; the braces name
   what appears there, not the exact name of the value in the translation file.
3. **What it does**
4. **Shown when**: the condition from the code that decides whether the element is drawn, whether it
   can be pressed (enabled), and whether its label changes. "Always" means no condition.
5. **Goes to**: the screen it opens. Screens described in a later group are named, not numbered.
6. **Source**: `path:line`, or `UNCONFIRMED: <what could not be checked>`.

**Settings named in conditions.** Conditions name a setting by its on-screen label and key, for
example TRACK FOULS `track-fouls-and-warnings`. Two of them combine: fouls and warnings are tracked
only when both TRACK FOULS and TRACK CAP NUMBER `track-cap-number` are on (`refbox/src/config.rs:544`);
this is written "fouls tracked" below. Likewise the number pad is forced in place of the player grid
when FORCE KEYPAD `force-keypad-numbers` is on or TRACK CAP NUMBER is off (`refbox/src/config.rs:549`);
this is written "keypad forced" below.

**Game source.** "Remote source" means the game source is the Portal or a custom site (anything but
MANUAL); see `uses_remote` at `refbox/src/app/mod.rs:2493`.

**Legend.**
- `[hardware]`: the item depends on hardware the web app does not have (Raspberry Pi power control,
  LED panel, wireless remotes). The web comparison may skip it.
- `UNCONFIRMED: <what>`: the item, or one part of it, could not be traced in the code. It is to be
  checked against the running app or asked of the product owner, and is left out of the manual until
  then. Nothing marked UNCONFIRMED is a guess presented as fact.

---

# Part 1: Screens

## Group (a): Main and game screens

Most game screens share two pieces: the **time banner** across the top and the **timeout ribbon**
across the bottom. They are described once here, and each screen below says whether it shows them.

### Time banner (shared, top of most screens)

How you reach it: it is drawn at the top of every Hockey and Rugby screen in this group, and on the
settings screens. On the Main screen it is the tall version; everywhere else it is the short version.
Some screens draw it "locked": it does not flash red, tapping it does nothing, and the Rugby play/pause
button does not respond. The locked screens are Time Edit, Score Edit when entering the final score,
Score Confirmation, the Confirmation page and the Power page.

- **SCR-BANNER-01** · Period name, one of: "NEXT GAME" `next-game`, "END" `schedule-end`, "FIRST HALF"
  `first-half`, "HALF TIME" `half-time`, "SECOND HALF" `second-half`, "PRE OVERTIME BREAK"
  `pre-ot-break-full`, "OVERTIME FIRST HALF" `overtime-first-half`, "OVERTIME HALF TIME"
  `overtime-half-time`, "OVERTIME SECOND HALF" `overtime-second-half`, "PRE SUDDEN DEATH BREAK"
  `pre-sudden-death-break`, "SUDDEN DEATH" `sudden-death` · Names the current period. Break periods are
  yellow, playing periods green · Always. Between games it reads "END" instead of "NEXT GAME" when the
  selected court has no further games (between games and the next game number is blank) · — ·
  `refbox/src/app/view_builders/shared_elements.rs:673`; court-finished test
  `uwh-common/src/game_snapshot.rs:161`
- **SCR-BANNER-02** · Short period names during a timeout, on the Main screen only: "PRE OT BREAK"
  `pre-ot-break-abreviated`, "OT FIRST HALF" `ot-first-half`, "OT HALF TIME" `ot-half-time`, "OT 2ND
  HALF" `ot-2nd-half`, "PRE SD BREAK" `pre-sd-break` · Replace the long overtime and pre-sudden-death
  names so the period and the timeout fit side by side · Main screen (tall banner) while any timeout is
  running, in those five periods · — · `refbox/src/app/view_builders/shared_elements.rs:700`
- **SCR-BANNER-03** · Game clock (the time left in the period, as m:ss) · Shows the game clock. Reads
  "--:--" (a fixed symbol, not translated) when the selected court has no further games · Always · — ·
  `refbox/src/app/view_builders/shared_elements.rs:871`
- **SCR-BANNER-04** · Timeout readout, one of: "WHT T/O" `white-timeout-short` or "WHITE TIMEOUT"
  `white-timeout-full`; "BLK T/O" `black-timeout-short` or "BLACK TIMEOUT" `black-timeout-full`; "REF
  TMOUT" `ref-timeout-short`; "PNLTY SHT" `penalty-shot-short`; each with the timeout's time left ·
  Shows which timeout is running and how long is left · While a timeout is running. The team-timeout
  labels use the short form on the Main screen and the full form everywhere else · — ·
  `refbox/src/app/view_builders/shared_elements.rs:848`
- **SCR-BANNER-05** · "DELAY" `delay` and a time such as "-1:30" · Shows how far behind schedule the
  next game is projected to start. The banner then stacks the period/clock and the delay on two lines ·
  Main screen only, when SHOW BEHIND TIME/DELAY `show-behind-schedule-time` is on, no timeout is
  running, and the projected lateness is 1 minute or more (below 1 minute it stays blank) · — ·
  `refbox/src/app/view_builders/main_view.rs:20`, `refbox/src/app/view_builders/shared_elements.rs:884`,
  setting read at `refbox/src/app/mod.rs:9312`
- **SCR-BANNER-06** · Red flash (the whole banner turns red, text black) · Warns the operator the clock
  is about to run out · Not on the locked screens. During a team timeout: on the even seconds of its
  last 10 seconds, and at 15 seconds left. During a referee timeout or penalty shot: never. With no
  timeout: on the even seconds of the last 10 seconds of a playing period, and at exactly 30 seconds
  left in a break. A sudden death with no maximum time counts up and never flashes; one with a maximum
  counts down and flashes · — · `refbox/src/app/view_builders/shared_elements.rs:609`,
  `refbox/src/app/view_builders/shared_elements.rs:650`
- **SCR-BANNER-07** · The banner itself (tap target) · Stops the game clock and opens the time editor ·
  Pressable on every screen except the locked ones (there a tap does nothing) · Time Edit
  (SCR-TIMEEDIT) · `refbox/src/app/view_builders/shared_elements.rs:962`, `refbox/src/app/mod.rs:5101`
- **SCR-BANNER-08** · Portal health tile (a logo above a coloured dot) · Shows the connection to the
  game site: the dot is green, yellow or red. The logo is the UWR logo in Rugby, the UWH Portal logo in
  Hockey, and a globe when the site is a custom (third-party) site. Tapping it opens the Portal detail
  page · Shown when the game source is remote and an event is linked, or when the source is MANUAL and
  game results are still waiting to be sent; hidden otherwise · Portal detail page (group d) ·
  `refbox/src/app/view_builders/shared_elements.rs:478`, `refbox/src/app/view_builders/shared_elements.rs:977`,
  rule `refbox/src/app/mod.rs:1214`, emblem choice `refbox/src/app/mod.rs:9292`
- **SCR-BANNER-09** · Play/pause button (a play triangle or a pause icon, no text) · Starts or stops the
  game clock. Shows pause while the clock runs (tap stops it) and play while it is stopped (tap starts
  it) · Rugby mode only. Does not respond on the locked screens · — ·
  `refbox/src/app/view_builders/shared_elements.rs:987`

### Timeout ribbon (shared, bottom of most screens)

How you reach it: it is a row of four buttons drawn at the bottom of every screen in this group and on
the settings screens, except: Score Edit when entering the final score, Score Confirmation, the Power
page, and the Beep Test screens. Left to right: Black timeout, referee timeout, penalty shot, White
timeout. Source for where it is drawn: `refbox/src/app/mod.rs:9616`.

"Team timeout grace" below means the first 15 seconds after a team timeout starts
(`refbox/src/app/view_builders/shared_elements.rs:185`).

- **SCR-RIBBON-01** · "BLACK / TIMEOUT" `dark-timeout-line-1` + `dark-timeout-line-2` (and the White
  mirror "WHITE / TIMEOUT" `light-timeout-line-1` + `light-timeout-line-2`) · Starts a team timeout for
  that team · No timeout running. Enabled only in the first or second half, while the team has
  timeouts left; greyed otherwise (overtime, sudden death and breaks included) · — ·
  `refbox/src/app/view_builders/shared_elements.rs:250`, rule
  `refbox/src/tournament_manager/mod.rs:1005`
- **SCR-RIBBON-02** · Hold to give back a used timeout: the greyed "BLACK / TIMEOUT" button; while held
  it turns red "HOLD TO / RESTORE" `revive-hold-line-1` + `revive-hold-line-2`, then after 3 seconds
  yellow "TIMEOUT / RESTORED" `timeout` + `revive-deciding-line-2` (same for White) · Pressing and
  holding for 3 seconds gives the team back one used timeout; it is given back at the 3-second mark.
  Letting go before then gives nothing back; letting go after it only clears the yellow RESTORED face · No timeout running, first or second half, and the team has used
  all its allowed timeouts (at least one) · — ·
  `refbox/src/app/view_builders/shared_elements.rs:217`, rule
  `refbox/src/tournament_manager/mod.rs:1247`, hold handling `refbox/src/app/mod.rs:8592`, give-back
  `refbox/src/app/mod.rs:8631`
- **SCR-RIBBON-03** · "CANCEL / TIMEOUT" `cancel-timeout-line-1` + `cancel-timeout-line-2` (orange) ·
  Cancels the team timeout as if it never happened and resumes play · On the button of the team whose
  timeout is running, during its first 15 seconds · — ·
  `refbox/src/app/view_builders/shared_elements.rs:260`, `refbox/src/app/mod.rs:7918`
- **SCR-RIBBON-04** · "END / TIMEOUT" `end-timeout-line-1` + `end-timeout-line-2` (red) · Ends the
  team timeout. If ending it ends the game, the score confirmation opens · On the button of the team
  whose timeout is running, after its first 15 seconds · Score Confirmation (SCR-SCORECONFIRM) when the
  game ends; otherwise stays · `refbox/src/app/view_builders/shared_elements.rs:270`,
  `refbox/src/app/mod.rs:7863`
- **SCR-RIBBON-05** · "SWITCH TO / BLACK" `switch-to` + `dark-team-name-caps` (or "SWITCH TO / WHITE"
  `switch-to` + `light-team-name-caps`) · Turns the other team's running timeout into this team's
  timeout · On the other team's button while a team timeout is in its first 15 seconds and this team
  has timeouts left; otherwise that button is greyed for the rest of the timeout · — ·
  `refbox/src/app/view_builders/shared_elements.rs:276`, rule
  `refbox/src/tournament_manager/mod.rs:1091`
- **SCR-RIBBON-06** · "REF / TIMEOUT" `ref-timeout-line-1` + `ref-timeout-line-2` (yellow) · Starts a
  referee timeout · No timeout running: always enabled, between games included. During a team timeout
  it is greyed. During a penalty shot it changes to SCR-RIBBON-08 · — ·
  `refbox/src/app/view_builders/shared_elements.rs:372`, rule
  `refbox/src/tournament_manager/mod.rs:1032`
- **SCR-RIBBON-07** · "CANCEL REF / TIMEOUT" `cancel-ref-timeout-line-1` + `cancel-ref-timeout-line-2`
  (orange) · Ends the referee timeout · While a referee timeout is running · Score Confirmation if
  ending it ends the game; otherwise stays · `refbox/src/app/view_builders/shared_elements.rs:380`,
  `refbox/src/app/mod.rs:7863`
- **SCR-RIBBON-08** · "SWITCH TO / REF" `switch-to` + `ref` · Turns the running penalty shot into a
  referee timeout · While a penalty shot is running · — ·
  `refbox/src/app/view_builders/shared_elements.rs:388`, rule
  `refbox/src/tournament_manager/mod.rs:1108`
- **SCR-RIBBON-09** · "PENALTY / SHOT" `penalty-shot-line-1` + `penalty-shot-line-2` (red) · Starts a
  penalty shot · No timeout running: enabled in the first half, second half, both overtime halves and
  sudden death; greyed in breaks. During a team timeout it is greyed; during a referee timeout it
  changes to SCR-RIBBON-11 · — · `refbox/src/app/view_builders/shared_elements.rs:399`, rule
  `refbox/src/tournament_manager/mod.rs:1043`
- **SCR-RIBBON-10** · "CANCEL / PEN SHOT" `cancel-pen-shot-line-1` + `cancel-pen-shot-line-2` (orange)
  · Ends the penalty shot · While a penalty shot is running · Score Confirmation if ending it ends the
  game; otherwise stays · `refbox/src/app/view_builders/shared_elements.rs:407`
- **SCR-RIBBON-11** · "SWITCH TO / PEN SHOT" `switch-to` + `pen-shot` · Turns the running referee
  timeout into a penalty shot · While a referee timeout is
  running in the first half, second half, an overtime half or sudden death; greyed in a break · — ·
  `refbox/src/app/view_builders/shared_elements.rs:412`, rules
  `refbox/src/tournament_manager/mod.rs:1119`, `refbox/src/tournament_manager/mod.rs:1140`

### Main screen

How you reach it: it is the screen the app opens on in Hockey 6v6, Hockey 3v3 and Rugby (Beep Test has
its own screen, group e). Most screens return to it when closed. It has no title. Built by
`refbox/src/app/view_builders/main_view.rs:34`; called from `refbox/src/app/mod.rs:9310`.

Layout: a Black column on the left, a centre column, a White column on the right, the time banner (tall
version) at the top of the centre column, and the timeout ribbon along the bottom.

- **SCR-MAIN-01** · "START NOW" `start-now` (green) · Ends the current break and starts play at once.
  Plays the start-of-play buzzer when AUTO SOUND `auto-sound-start-play` is on and the period being left
  would have buzzed at its end · No timeout running, and the period is a break: between games, half
  time, pre-overtime break, overtime half time or pre-sudden-death break. Greyed when the selected court
  has no further games · — · `refbox/src/app/view_builders/main_view.rs:128`, handler
  `refbox/src/app/mod.rs:5205`, buzzer rule `refbox/src/app/mod.rs:1523`
- **SCR-MAIN-02** · "ADD WARNING" `add-warning` (blue) · Opens the page for recording a warning ·
  Fouls tracked, and either: a break with no timeout (beside START NOW); a playing period with no
  timeout (beside ADD FOUL); or any timeout running (beside ADD FOUL) · Add Warning page (group c) ·
  `refbox/src/app/view_builders/main_view.rs:71`, placements at `main_view.rs:96`, `main_view.rs:148`,
  `main_view.rs:159`
- **SCR-MAIN-03** · "ADD FOUL" `add-foul` (orange) · Opens the page for recording a foul · Fouls
  tracked, and either a playing period (first or second half, an overtime half, sudden death) with no
  timeout, or any timeout running · Add Foul page (group c) ·
  `refbox/src/app/view_builders/main_view.rs:84`, placements at `main_view.rs:97`, `main_view.rs:159`
- **SCR-MAIN-04** · Timeout stop button in the centre column, one of: "CANCEL TIMEOUT" `cancel-timeout`
  (orange), "END TIMEOUT" `end-timeout` (red), "CANCEL REF TIMEOUT" `cancel-ref-timeout` (orange),
  "CANCEL PEN SHOT" `cancel-pen-shot` (orange) · Same actions as the matching ribbon buttons: cancel a
  team timeout in its first 15 seconds, end it after that, end a referee timeout, end a penalty shot ·
  A timeout is running and fouls are NOT tracked (when fouls are tracked, ADD FOUL and ADD WARNING take
  this place) · Score Confirmation if ending the timeout ends the game; otherwise stays ·
  `refbox/src/app/view_builders/main_view.rs:101`
- **SCR-MAIN-05** · Alarm button, two faces: red "ALARM" `alarm` over "Or Press Spacebar"
  `or-press-spacebar`; or blue "HOLD TO TEST" `hold-to-test` over "Or Hold Spacebar" `or-hold-spacebar`
  · Sounds the manual alarm while held, and stops it on release. During active play it sounds after a
  short press (150 ms); at any other time it must be held for 1 second, so it can be tested without
  sounding by accident. The spacebar does the same · Shown when SOUND `sound-enabled` and ALARM
  `alarm-button` are both on. Red face during a playing period with no timeout; blue face otherwise.
  Darker while held · — · `refbox/src/app/view_builders/main_view.rs:174`, setting read
  `refbox/src/app/mod.rs:9324`, hold times `refbox/src/app/mod.rs:4954`, press/release
  `refbox/src/app/mod.rs:8504`
- **SCR-MAIN-06** · "INFORMATION" `game-info` · Opens the game information screen · Shown only when
  the alarm button is shown and fouls are tracked (it replaces the game information table, which has
  no room) · Game Information (SCR-GAMEINFO) · `refbox/src/app/view_builders/main_view.rs:229`
- **SCR-MAIN-07** · Game information table (see SCR-GITABLE) inside a button · Shows the current, prior
  and next game details. Tapping anywhere on it opens the game information screen · Shown when either
  the alarm button is shown and fouls are not tracked, or the alarm button is not shown and no team has
  4 or more warnings · Game Information (SCR-GAMEINFO) · `refbox/src/app/view_builders/main_view.rs:272`,
  `refbox/src/app/view_builders/main_view.rs:301`
- **SCR-MAIN-08** · One line of game numbers in place of the table: between games "Last Game: { prior
  },  Next Game: { next }" `two-games`; during a game "Game: { number }" `one-game`. The prior game
  reads "None" `none` when it is game 0; a game the Portal schedule does not contain reads "Error ({
  number })" `error`; the next game reads "-" when the court has no further games · Same as SCR-MAIN-07,
  in less space · Shown when the alarm button is not shown and some team has 4 or more warnings · Game
  Information (SCR-GAMEINFO) · `refbox/src/app/view_builders/main_view.rs:326`,
  `refbox/src/app/view_builders/shared_elements.rs:1191`
- **SCR-MAIN-09** · "FOULS AND WARNINGS" `fouls-and-warnings` panel · Lists each team's most recent
  warnings, newest first, up to 10 per team, in the team's colour. Each row shows the infraction's short
  name and the player ("#7") or "T" `team-warning-abreviation` for a team warning. The infraction names
  are "Unknown" `unknown`, "Stick Foul" `stick-foul`, "Illegal Advance" `illegal-advance`, "Sub Foul"
  `sub-foul`, "Illegal Stoppage" `illegal-stoppage`, "Out Of Bounds" `out-of-bounds`, "Grabbing The
  Wall" `grabbing-the-wall`, "Obstruction" `obstruction`, "Delay Of Game" `delay-of-game`,
  "Unsportsmanlike" `unsportsmanlike`, "Free Arm" `free-arm`, "False Start" `false-start`. Tapping the
  panel opens the warnings and fouls summary. Note: the rows are built from the warnings list only;
  fouls are not drawn here despite the title · Fouls tracked. Sits beside the alarm button when the
  alarm is shown, otherwise below the game information · Warnings and fouls summary (group c) ·
  `refbox/src/app/view_builders/main_view.rs:238`, `refbox/src/app/view_builders/main_view.rs:341`,
  rows `refbox/src/app/view_builders/shared_elements.rs:1960`, names
  `refbox/src/app/view_builders/shared_elements.rs:1998`
- **SCR-MAIN-10** · Team score button: "BLACK" `dark-team-name-caps` (or "WHITE" `light-team-name-caps`)
  over the team's score · Opens the score editor · Pressable in every period except between games
  (greyed between games) · Score Edit (SCR-SCOREEDIT) · `refbox/src/app/view_builders/main_view.rs:428`,
  enable rule `main_view.rs:462`
- **SCR-MAIN-11** · "SCORE / BLACK" `dark-score-line-1` + `dark-score-line-2` (or "SCORE / WHITE"
  `light-score-line-1` + `light-score-line-2`) · Records a goal for that team. With TRACK CAP NUMBER
  `track-cap-number` on it first opens the scorer page; with it off the goal is added at once with no
  scorer. A goal in sudden death ends the game and opens the score confirmation, whatever CONFIRM SCORE
  is set to · Pressable in every period except between games · Add Score page (SCR-ADDSCORE) when
  TRACK CAP NUMBER is on; otherwise stays, or Score Confirmation in sudden death ·
  `refbox/src/app/view_builders/main_view.rs:441`, handler `refbox/src/app/mod.rs:5239`
- **SCR-MAIN-12** · "PENALTIES" `penalties` with the team's penalty list below it. Each line reads
  "#7 - 1:23" (time left), "#7 - Served" `served`, or "#7 - TD" `total-dismissal` · Shows the team's
  penalties. Tapping opens the penalty list for both teams. The button turns red on the even seconds
  when the team's shortest running penalty has 10 seconds or less left · Always pressable. Red flash
  only with no timeout running · Penalties (SCR-PENALTIES) ·
  `refbox/src/app/view_builders/main_view.rs:374`, list text
  `refbox/src/app/view_builders/shared_elements.rs:1108`

### Game information table (shared by Main and Game Information)

How you reach it: it is part of the Main screen (SCR-MAIN-07) and the Game Information screen
(SCR-GAMEINFO-02). It has no buttons of its own; the whole table is one tap target on each screen. Rows
are built by `refbox/src/app/view_builders/game_info_table.rs:85` and drawn by
`game_info_table.rs:510`.

- **SCR-GITABLE-01** · "Prior Game" `gi-prior-game` with the game number, both team names and the final
  scores · Shows the last game that actually finished · Between games only. Every value is "-" when no
  game has finished since the app started · — · `refbox/src/app/view_builders/game_info_table.rs:245`,
  `game_info_table.rs:527`
- **SCR-GITABLE-02** · "Current Game" `gi-current-game` with its number, and "Game Block" `gi-game-block`
  with the game block length; beside them the White and Black team names, plus the live scores during a
  game · Between games this block describes the upcoming game (no scores); during a game, the game in
  play. Team names come from the Portal schedule on a remote source, read "White" `gi-team-light` and
  "Black" `gi-team-dark` on MANUAL, and are blank when the game is not in the schedule · Always. Every
  value is "-" when the selected court has no further games · — ·
  `refbox/src/app/view_builders/game_info_table.rs:119`, `game_info_table.rs:454`,
  `game_info_table.rs:547`
- **SCR-GITABLE-03** · "Half Length" `gi-half-length`, or "Game Length" `gi-game-length` when the game is
  one period; beside it "Half-Time Length" `gi-half-time-length` · Shows those settings · Always. Half-Time
  Length is greyed when the game is one period · — · `refbox/src/app/view_builders/game_info_table.rs:144`
- **SCR-GITABLE-04** · "Timeouts" `gi-timeouts`, value "0", or the number allowed
  followed by "/HALF" or "/GAME" (`half`, `game`), for example "1/HALF";
  beside it "Timeout Duration" `gi-timeout-duration` · Shows the team timeout settings · Always.
  Timeout Duration is greyed when no team timeouts are allowed · — ·
  `refbox/src/app/view_builders/game_info_table.rs:163`, `game_info_table.rs:286`
- **SCR-GITABLE-05** · "Overtime" `gi-overtime` "YES" `yes` / "NO" `no`; beside it "Sudden Death"
  `gi-sudden-death`, value "NO", "YES", or the maximum time when one is set · Shows whether overtime and
  sudden death are allowed · Always · — · `refbox/src/app/view_builders/game_info_table.rs:171`
- **SCR-GITABLE-06** · "Pre-Overtime Break" `gi-pre-overtime-break`; beside it "Pre-Sudden Death Break"
  `gi-pre-sudden-death-break` · Shows those break lengths · Always. Pre-Overtime Break is greyed when
  overtime is not allowed; Pre-Sudden Death Break when sudden death is not allowed · — ·
  `refbox/src/app/view_builders/game_info_table.rs:182`
- **SCR-GITABLE-07** · "Overtime Half Length" `gi-overtime-half-length`; beside it "Minimum Game Break"
  `gi-minimum-game-break` · Shows those lengths · Always. Overtime Half Length is greyed when overtime is
  not allowed · — · `refbox/src/app/view_builders/game_info_table.rs:194`
- **SCR-GITABLE-08** · "Overtime Half-Time Length" `gi-overtime-half-time-length`; beside it "Stop Clock
  in Last 2 Min" `gi-stop-clock-last-2`, value "YES" / "NO" from the Portal's timing rule for the game,
  or "???" `gi-unknown` when there is no rule (for example on MANUAL) · Shows those settings · Always.
  Overtime Half-Time Length is greyed when overtime is not allowed. The Stop Clock cell is empty in
  Rugby (Rugby always stops the clock) · — · `refbox/src/app/view_builders/game_info_table.rs:205`,
  `game_info_table.rs:296`
- **SCR-GITABLE-09** · Settings values dashed · Every settings value (SCR-GITABLE-03 to -08) shows "-"
  and nothing is greyed · When the selected court has no further games · — ·
  `refbox/src/app/view_builders/game_info_table.rs:222`
- **SCR-GITABLE-10** · Referee rows. Team assignment: "Assistant Chief" `gi-ref-assistant-chief`,
  "Deck Referees" `gi-ref-deck-referees`, "Water Referees" `gi-ref-water-referees`. Individual
  assignment: "Chief Referee" `gi-ref-chief`, "Assistant Chief" `gi-ref-assistant-chief`, "Time/Score
  Keeper" `gi-ref-timekeeper`, "Time/Score Helper" `gi-ref-timekeeper-helper`, "Water Referee 1"
  `gi-ref-water-1`, "Water Referee 2" `gi-ref-water-2`, "Water Referee 3" `gi-ref-water-3` · Shows who
  referees the current game, by person or team name ("-" when a person's name is missing) · Remote
  source only, and not when the court has no further games. A row appears only for a role the Portal
  has assigned. The team layout is used when the Portal assigns a "Referees" team role; otherwise the
  individual layout · — · `refbox/src/app/view_builders/game_info_table.rs:263`,
  `game_info_table.rs:374`
- **SCR-GITABLE-11** · "Next Game" `gi-next-game` with its number, "Game Block" `gi-game-block`, and the
  team names (no scores) · Shows the game after the one in play · During a game only (not between
  games). Every value is "-" when there is no next game · — ·
  `refbox/src/app/view_builders/game_info_table.rs:267`

### Game Information screen

How you reach it: tap the game information table, the game number line or "INFORMATION" on the Main
screen (SCR-MAIN-06/07/08), or "BACK" on the Power page. No title. Built by
`refbox/src/app/view_builders/game_info.rs:39`. Shows the time banner (short) and the timeout ribbon.

- **SCR-GAMEINFO-01** · Time banner (short version) · See SCR-BANNER · Always · — ·
  `refbox/src/app/view_builders/game_info.rs:114`
- **SCR-GAMEINFO-02** · Game information table (SCR-GITABLE) inside a button · Tapping it opens the
  game settings page · Always · Settings, Game page (group b) ·
  `refbox/src/app/view_builders/game_info.rs:101`
- **SCR-GAMEINFO-03** · "BACK" `back` (red) · Returns to the Main screen · Always · Main screen ·
  `refbox/src/app/view_builders/game_info.rs:117`, handler `refbox/src/app/mod.rs:6790`
- **SCR-GAMEINFO-04** · "REFRESH" `refresh` · Fetches the schedule from the game site again · Remote
  source, between games, no refresh already running. Greyed when the saved login for the site has
  expired · — · `refbox/src/app/view_builders/game_info.rs:75`, rule `game_info.rs:27`, handler
  `refbox/src/app/mod.rs:6127`
- **SCR-GAMEINFO-05** · "REFRESHING..." `refreshing` · Shows that a refresh is running; does nothing
  when tapped · Remote source while a refresh is running (any period) · — ·
  `refbox/src/app/view_builders/game_info.rs:71`
- **SCR-GAMEINFO-06** · "RESTART" `restart` · Asks whether to abandon the game in play and put the
  court back between games, ready to start it again · Remote source, any period other than between
  games, no refresh running. Greyed when the saved login for the site has expired · Confirmation page,
  restart variant (SCR-CONFIRM-13) · `refbox/src/app/view_builders/game_info.rs:80`, handler
  `refbox/src/app/mod.rs:6119`
- **SCR-GAMEINFO-07** · Middle slot empty · No REFRESH or RESTART button · Game source is MANUAL · — ·
  `refbox/src/app/view_builders/game_info.rs:70`
- **SCR-GAMEINFO-08** · "SETTINGS" `settings` · Opens the settings · Always · Settings, main page
  (group b) · `refbox/src/app/view_builders/game_info.rs:122`

### Time Edit screen

How you reach it: tap the time banner on any screen where it is not locked (SCR-BANNER-07). Opening it
stops the game clock; closing it restarts the clock if it was running. No title. Built by
`refbox/src/app/view_builders/time_edit.rs:9`; handlers `refbox/src/app/mod.rs:5101` (open) and
`refbox/src/app/mod.rs:5152` (close). Shows the time banner (locked) and the timeout ribbon.

- **SCR-TIMEEDIT-01** · "GAME TIME" `game-time` editor: the time, "+" and "-" buttons for minutes on
  the left, for seconds on the right, and "= 0" `zero` below the time · Changes the game clock by one
  minute or one second at a time, or sets it to zero. Nothing changes until APPLY · Always · — ·
  `refbox/src/app/view_builders/time_edit.rs:26`, editor
  `refbox/src/app/view_builders/shared_elements.rs:1017`
- **SCR-TIMEEDIT-02** · "TIMEOUT" `timeout` editor (same controls) · Changes the running timeout's
  clock · Only while a timeout is running · — · `refbox/src/app/view_builders/time_edit.rs:32`
- **SCR-TIMEEDIT-03** · "Note: Game time is paused while on this screen" `Note-Game-time-is-paused` ·
  Tells the operator the clock is stopped · Always · — · `refbox/src/app/view_builders/time_edit.rs:50`
- **SCR-TIMEEDIT-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Closes without changing the clocks
  and returns to the screen it was opened from · Always pressable. Reads CANCEL once either time differs
  (in whole seconds) from when the screen opened, BACK otherwise · The previous screen ·
  `refbox/src/app/view_builders/time_edit.rs:56`, label rule
  `refbox/src/app/view_builders/shared_elements.rs:1273`
- **SCR-TIMEEDIT-05** · "APPLY" `apply` (green) · Sets the clocks to the edited times and returns to the
  previous screen · Greyed until either time differs (in whole seconds) from when the screen opened · The
  previous screen · `refbox/src/app/view_builders/time_edit.rs:61`

### Score Edit screen

How you reach it: two ways. (1) Tap a team score on the Main screen (SCR-MAIN-10): edit mode. (2)
Answer "NO" on the Score Confirmation: final-score mode. No title. Built by
`refbox/src/app/view_builders/score_edit.rs:9`; handlers `refbox/src/app/mod.rs:5230` and
`refbox/src/app/mod.rs:5287`. In edit mode it shows the time banner (tappable) and the timeout ribbon;
in final-score mode the banner is locked and there is no ribbon.

- **SCR-SCOREEDIT-01** · Black panel: "BLACK" `dark-team-name-caps`, the score, and "+" / "-" buttons
  (White panel the same with "WHITE" `light-team-name-caps`) · Raises or lowers that team's score by one
  · Always · — · `refbox/src/app/view_builders/score_edit.rs:30`, `score_edit.rs:62`
- **SCR-SCOREEDIT-02** · "Please enter the final score" `final-score` · Prompts for the final score ·
  Final-score mode only · — · `refbox/src/app/view_builders/score_edit.rs:109`
- **SCR-SCOREEDIT-03** · "Note: The unchanged score will be automatically confirmed in { countdown }"
  `confirmation-count-down` · Warns that the score will be confirmed automatically when the countdown
  runs out · Final-score mode, while a confirmation countdown is running · — ·
  `refbox/src/app/view_builders/score_edit.rs:115`
- **SCR-SCOREEDIT-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Edit mode: closes without changing
  the score · Edit mode: pressable; reads CANCEL once a score differs from when the screen opened, BACK
  otherwise. Final-score mode: always reads CANCEL and is greyed (the final score must be entered) ·
  Main screen · `refbox/src/app/view_builders/score_edit.rs:24`, `score_edit.rs:145`, `score_edit.rs:165`
- **SCR-SCOREEDIT-05** · "APPLY" `apply` (green) · Edit mode: saves the edited score. In sudden death,
  an edit that leaves the scores unequal ends the game and opens the score confirmation · Edit mode only;
  greyed until a score differs from when the screen opened · Main screen, or Score Confirmation in
  sudden death · `refbox/src/app/view_builders/score_edit.rs:134`, handler
  `refbox/src/app/mod.rs:5287`
- **SCR-SCOREEDIT-06** · "DONE" `done` (green) · Final-score mode: saves the final score, ends the game
  and moves to between games · Final-score mode only; always pressable · Main screen ·
  `refbox/src/app/view_builders/score_edit.rs:130`, handler `refbox/src/app/mod.rs:5297`

### Score Confirmation screen

How you reach it: opens by itself at the end of a game when CONFIRM SCORE `confirm-score-at-game-end`
is on; also after a goal or score edit that ends a game in sudden death, and when ending a timeout ends
the game. No title. Built by `refbox/src/app/view_builders/confirmation.rs:266`; raised at
`refbox/src/app/mod.rs:7705`, `refbox/src/app/mod.rs:5239`, `refbox/src/app/mod.rs:7863`. Shows the time
banner (locked) and no timeout ribbon.

- **SCR-SCORECONFIRM-01** · "Connection issue detected. Score will still be queued — find an admin to
  resolve." `portal-advisory-at-game-end` (white on red) · Warns that the result could not be sent yet
  · Only when this game's result will be queued (remote source with a linked event) and the connection
  indicator is red. Never on MANUAL · — · `refbox/src/app/view_builders/confirmation.rs:259`,
  `confirmation.rs:306`, queued test `refbox/src/app/mod.rs:9461`
- **SCR-SCORECONFIRM-02** · "Is this score correct? / Confirm with chief referee." `confirm-score`, with
  the Black and White scores and a countdown · Asks the operator to confirm the final score with the
  chief referee · Always · — · `refbox/src/app/view_builders/confirmation.rs:282`
- **SCR-SCORECONFIRM-03** · "YES" `yes` (green) · Confirms the score and finishes the game · Always ·
  Main screen · `refbox/src/app/view_builders/confirmation.rs:291`, handler `refbox/src/app/mod.rs:7758`
- **SCR-SCORECONFIRM-04** · "NO" `no` (red) · Opens the score editor in final-score mode · Always ·
  Score Edit, final-score mode (SCR-SCOREEDIT) · `refbox/src/app/view_builders/confirmation.rs:294`
- **SCR-SCORECONFIRM-05** · Automatic confirmation (no label of its own; the countdown is shown in
  SCR-SCORECONFIRM-02 and SCR-SCOREEDIT-03) · When the countdown runs out, the game ends with the score
  as it stood, and the app goes to the Main screen from whatever page is showing (final-score Score Edit
  included; scores typed there but not saved with DONE are not kept). The countdown is half of the
  shorter of the coming break and MINIMUM BREAK: after the second half, the pre-overtime break (if
  overtime is allowed), else the pre-sudden-death break (if sudden death is allowed), else the minimum
  break alone; after the overtime second half, the pre-sudden-death break or the minimum break; after
  sudden death, half the minimum break · Whenever a game-end confirmation is up · Main screen ·
  countdown `refbox/src/tournament_manager/mod.rs:3360`, expiry
  `refbox/src/tournament_manager/mod.rs:2709`, app `refbox/src/app/mod.rs:7789`

### Penalties screen (penalty list for both teams)

How you reach it: tap "PENALTIES" on either team's column of the Main screen (SCR-MAIN-12). Changes
made here are held until APPLY. No title. Built by `refbox/src/app/view_builders/penalties.rs:11`;
handlers `refbox/src/app/mod.rs:5340` (open) and `refbox/src/app/mod.rs:5431` (close). Shows the time
banner and the timeout ribbon.

- **SCR-PENALTIES-01** · "BLACK PENALTIES" `black-penalties` and "WHITE PENALTIES" `white-penalties`
  lists · One scrolling list per team, three rows visible. Each row reads, for example, "#7 - 1:23
  (1m)", "#7 - Pending (1m)", "#7 - Served (1m)" or "#7 - Dismissed" `penalty` (the length is
  `penalty-kind`: "30s", "1m", "2m", "4m", "5m", "TD"). Tapping a row opens it for editing. Unsaved
  changes are coloured: new green, edited orange, deleted red · Always · Penalty edit page
  (SCR-PENALTYEDIT) · `refbox/src/app/view_builders/penalties.rs:85`, row text `penalties.rs:115`,
  colours `penalties.rs:126`
- **SCR-PENALTIES-02** · Empty row below the last penalty · Opens a new penalty for that team with the
  default length (30s in Hockey 3v3, 1m in Hockey 6v6, 2m in Rugby) · Every empty row among the
  three visible ones (up to three when the list is short) · Penalty edit page (SCR-PENALTYEDIT) ·
  `refbox/src/app/view_builders/penalties.rs:146`, empty rows `penalties.rs:111`, defaults
  `penalties.rs:24`
- **SCR-PENALTIES-03** · Up and down arrows with a scroll bar (icons, no text) · Scroll a team's list ·
  Each arrow is greyed when there is nothing further in that direction · — ·
  `refbox/src/app/view_builders/shared_elements.rs:47`
- **SCR-PENALTIES-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away unsaved changes ·
  Always pressable. Reads CANCEL once anything has been added, edited or deleted, BACK otherwise · Main
  screen · `refbox/src/app/view_builders/penalties.rs:58`
- **SCR-PENALTIES-05** · "NEW" `new` (blue) · Opens a new penalty for Black with the default length ·
  Always · Penalty edit page (SCR-PENALTYEDIT) · `refbox/src/app/view_builders/penalties.rs:62`
- **SCR-PENALTIES-06** · "APPLY" `apply` (green) · Saves all the changes. If a team then has more than
  8 penalties still running, or the save fails part-way, the Confirmation page error variant opens
  instead of the Main screen · Greyed until something has been added, edited or deleted · Main screen,
  or the Confirmation page error variant (SCR-CONFIRM-03) ·
  `refbox/src/app/view_builders/penalties.rs:71`, handler `refbox/src/app/mod.rs:5431`, limit
  `refbox/src/penalty_editor.rs:425`

### Keypad panel (shared by the number-entry pages)

How you reach it: it is the left-hand panel of the Add Score page, the Penalty edit page, the Game
Number page, and (in other groups) the Add Foul, Add Warning and Portal login pages. The right-hand side
belongs to each page. The Team Timeouts page does not use it. Built by
`refbox/src/app/view_builders/keypad_pages/mod.rs:44`. Every keypad page shows the time banner and the
timeout ribbon.

- **SCR-KEYPAD-01** · Title row: the page's label on the left, the value on the right. Labels: "PLAYER /
  NUMBER:" `player-number` (Add Score, Penalty, Add Foul, Add Warning), "GAME / NUMBER:" `game-number`
  (Game Number) · Shows what is being entered and the number so far. On the player pages it shows "-"
  (a fixed symbol) when no player is chosen · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/mod.rs:296`, labels `refbox/src/app/message.rs:1098`,
  value `keypad_pages/mod.rs:235`
- **SCR-KEYPAD-02** · Number pad: "7" "8" "9" / "4" "5" "6" / "1" "2" "3" / "0" and a backspace icon
  (digits are fixed symbols, not translated) · Each digit adds to the end of the number; backspace
  removes the last digit. A digit that would go past the page's maximum is ignored (player 99, game
  number 9999) · Shown when the player grid is not shown (SCR-KEYPAD-03). Greyed and not pressable when
  the entry names no player: a team goal, an "equal" foul, or a team warning · — ·
  `refbox/src/app/view_builders/keypad_pages/mod.rs:353`, greying `keypad_pages/mod.rs:255`, digit
  handling `refbox/src/app/mod.rs:5750`, maximums `refbox/src/app/message.rs:1086`
- **SCR-KEYPAD-03** · Player grid: the team's cap numbers as buttons in the team's colour, in rows of
  three, lowest first, each number once (6 cells in Hockey 3v3, 12 in Hockey 6v6, 15 in Rugby; leftover
  cells blank). On a roster larger than that, the highest numbers are left off and can only be entered
  with FORCE KEYPAD on · Tap a
  number to choose that player; tap the chosen number again to clear it · Player pages only, in place of
  the number pad, when all of these hold: keypad not forced; the chosen team has a roster from the
  game site (between games the roster for the next game is read live; during a game the copy taken at
  kick-off is used); and the number already entered, if any, is on that roster. Otherwise the number
  pad is shown · — · `refbox/src/app/view_builders/keypad_pages/player_grid.rs:108`,
  `player_grid.rs:360`, size limit `player_grid.rs:82`, roster choice `refbox/src/app/mod.rs:9365`
- **SCR-KEYPAD-04** · Tapping a team button clears the number · Tapping either team button on a player
  page (the chosen one included) resets the number to none, because a number means a different person
  on each roster · Player pages · — ·
  `refbox/src/app/mod.rs:5818`, reset `refbox/src/app/mod.rs:5835`

### Add Score page (scorer entry)

How you reach it: "SCORE / BLACK" or "SCORE / WHITE" on the Main screen when TRACK CAP NUMBER
`track-cap-number` is on (SCR-MAIN-11). It opens with that team chosen and no player. Built by
`refbox/src/app/view_builders/keypad_pages/score_add.rs:13`; close handler
`refbox/src/app/mod.rs:5851`. Left panel: the keypad panel (SCR-KEYPAD).

- **SCR-ADDSCORE-01** · "BLACK" `dark-team-name-caps` and "WHITE" `light-team-name-caps` · Choose which
  team scored; the chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/score_add.rs:33`
- **SCR-ADDSCORE-02** · "TEAM / SCORE" `team-score-line-1` + `team-score-line-2` (between the two team
  buttons) · Marks the goal as the team's, with no individual scorer (an unknown scorer, or a penalty
  goal). Turning it on clears any player number and greys the keypad panel; tap again to turn it off ·
  Always · — · `refbox/src/app/view_builders/keypad_pages/score_add.rs:36`, handler
  `refbox/src/app/mod.rs:7175`
- **SCR-ADDSCORE-03** · "CANCEL" `cancel` (red) · Closes without adding a goal · Always · Main screen ·
  `refbox/src/app/view_builders/keypad_pages/score_add.rs:46`
- **SCR-ADDSCORE-04** · "DONE" `done` (green) · Adds the goal for the chosen team and scorer. In sudden
  death the goal ends the game and opens the score confirmation · Greyed until a player number is
  chosen or TEAM SCORE is on · Main screen, or Score Confirmation in sudden death ·
  `refbox/src/app/view_builders/keypad_pages/score_add.rs:50`, rule `score_add.rs:71`

### Penalty edit page

How you reach it: from the Penalties screen (SCR-PENALTIES-01, -02, -05): a row to edit an existing
penalty, the empty row or "NEW" for a new one. Built by
`refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:13`; close handler
`refbox/src/app/mod.rs:5536`. Left panel: the keypad panel (SCR-KEYPAD). Changes made here are held on
the Penalties screen until its APPLY.

- **SCR-PENALTYEDIT-01** · "BLACK" `dark-team-name-caps` and "WHITE" `light-team-name-caps` · Choose the
  team; the chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:124`
- **SCR-PENALTYEDIT-02** · Infraction picker: two rows of six picture buttons, one per infraction (a
  "?" picture for none; in High Contrast display mode the "?" is drawn as text) · Records which
  infraction the penalty was for; the chosen one is highlighted. Optional: a penalty can be saved
  without one · Only when fouls are tracked. On this page the picker has no name bar above it · — ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:136`, picker
  `refbox/src/app/view_builders/shared_elements.rs:1885`
- **SCR-PENALTYEDIT-03** · Penalty length buttons from `penalty-kind`: Hockey 6v6 "1m" "2m" "5m"; Hockey
  3v3 "30s" "1m" "2m"; Rugby "2m" "4m" "5m"; then "TD" `total-dismissal` in every mode · Choose the
  penalty length, or total dismissal; the chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:27`, `penalty_edit.rs:118`,
  `penalty_edit.rs:153`
- **SCR-PENALTYEDIT-04** · "CANCEL" `cancel` (red) · Closes without changing the list · Always ·
  Penalties screen · `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:83`
- **SCR-PENALTYEDIT-05** · "DELETE" `delete` (orange) · Marks the penalty for deletion · Only when
  editing an existing penalty (not for a new one) · Penalties screen ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:93`
- **SCR-PENALTYEDIT-06** · "DONE" `done` (green) · Adds the new penalty, or saves the edit, to the list
  · Greyed until a player number is chosen. Nothing else is required · Penalties screen ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:106`, rule `penalty_edit.rs:185`

### Team Timeouts page

How you reach it: the team timeouts tile on the Settings, Game page (group b). Changes go back to that
page and are saved by its APPLY. No title. Built by
`refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:16`; drawn without the keypad panel at
`refbox/src/app/view_builders/keypad_pages/mod.rs:68`; reached from
`refbox/src/app/view_builders/configuration.rs:1157`. Shows the time banner and the timeout ribbon.

- **SCR-TEAMTIMEOUTS-01** · "TEAM TIMEOUT / COUNT:" `team-timeout-count` with "0" and "1" buttons (fixed
  symbols) · Choose whether each team gets no team timeouts or one; the chosen button is highlighted. A
  stored count above 1 shows "1" highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:38`
- **SCR-TEAMTIMEOUTS-02** · "TIMEOUTS / COUNTED PER:" `timeouts-counted-per` with "HALF" `half` and
  "GAME" `game` · Choose whether the allowance is per half or per game · Greyed (choice still shown) when
  the count is 0 · — · `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:79`
- **SCR-TEAMTIMEOUTS-03** · "TEAM TIMEOUT / LENGTH:" `timeout-length` with "0:30", "1:00", "1:30" (fixed
  symbols) · Choose the team timeout length; the matching one is highlighted (none is when the stored
  length is something else) · Greyed when the count is 0 · — ·
  `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:14`, `team_timeout_edit.rs:102`
- **SCR-TEAMTIMEOUTS-04** · "CANCEL" `cancel` (red) · Returns without keeping the choices · Always (does
  not change to BACK) · Settings, Game page (group b) ·
  `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:143`, return
  `refbox/src/app/mod.rs:7022`
- **SCR-TEAMTIMEOUTS-05** · "APPLY" `apply` (green) · Returns and keeps the choices for the Game page ·
  Always pressable (no has-changes check on this page) · Settings, Game page (group b) ·
  `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:148`

### Game Number page

How you reach it: the game tile on the Settings, Game page (group b), when the game source is MANUAL.
Changes go back to that page and are saved by its APPLY. No title. Built by
`refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:23`; reached from
`refbox/src/app/view_builders/configuration.rs:765`. Left panel: the keypad panel (SCR-KEYPAD) with
"GAME / NUMBER:" `game-number`.

- **SCR-GAMENUMBER-01** · "1 COURT", "2 COURTS", "3 COURTS", "4 COURTS" `court-count` · Choose how many
  courts the event runs on (in MANUAL the game number advances by this many after each game); the
  chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:28`, meaning
  `refbox/src/config.rs:437`
- **SCR-GAMENUMBER-02** · "CANCEL" `cancel` (red) · Returns without keeping the changes · Always ·
  Settings, Game page (group b) · `refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:54`,
  return `refbox/src/app/mod.rs:7019`
- **SCR-GAMENUMBER-03** · "APPLY" `apply` (green) · Returns and keeps the number and court count for the
  Game page · Greyed until the number or the court count differs from when the page opened ·
  Settings, Game page (group b) · `refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:58`,
  rule `game_number_edit.rs:76`

### Sudden Death page

How you reach it: the SUDDEN DEATH tile on the Settings, Game page (group b). Choices go back to that
page and are saved by its APPLY. No title. Built by
`refbox/src/app/view_builders/sudden_death_edit.rs:125`; reached from
`refbox/src/app/view_builders/configuration.rs:1053`; opened at `refbox/src/app/mod.rs:6852`. Shows
the time banner and the timeout ribbon.

- **SCR-SUDDENDEATH-01** · "SUDDEN DEATH" `sudden-death` with "NO" `no` and "YES" `yes` · Choose whether
  sudden death is played; the chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/sudden_death_edit.rs:151`
- **SCR-SUDDENDEATH-02** · "MAXIMUM TIME" `maximum-time` with "NONE" `sd-max-none` and "SET" `sd-max-set`
  · Choose whether sudden death has a time limit · Greyed when sudden death is NO · — ·
  `refbox/src/app/view_builders/sudden_death_edit.rs:162`
- **SCR-SUDDENDEATH-03** · "MAXIMUM TIME" `maximum-time` time editor ("+" / "-" for minutes and seconds,
  "= 0" `zero`) · Sets the time limit. The time turns red when SET is chosen with 0:00, which APPLY
  refuses. With no stored limit the editor starts at 5:00 · Greyed unless sudden death is YES and
  MAXIMUM TIME is SET · — · `refbox/src/app/view_builders/sudden_death_edit.rs:175`, refusal
  `sudden_death_edit.rs:56`, start value `sudden_death_edit.rs:19`
- **SCR-SUDDENDEATH-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping the
  choices · Always. Reads CANCEL once anything differs from when the page opened (the time counts only
  under SET) · Settings, Game page (group b) · `refbox/src/app/view_builders/sudden_death_edit.rs:189`,
  return `refbox/src/app/mod.rs:7013`
- **SCR-SUDDENDEATH-05** · "APPLY" `apply` (green) · Returns and keeps the choices for the Game page ·
  Greyed until something changed, and while SET with 0:00 is chosen and sudden death is YES · Settings,
  Game page (group b) · `refbox/src/app/view_builders/sudden_death_edit.rs:194`, rule
  `sudden_death_edit.rs:61`

### Confirmation page

How you reach it: it is raised by an action that needs a decision, mostly a settings APPLY (group b)
and RESTART on the Game Information screen. It shows one message and one to four buttons; which ones
depend on what raised it. No title. Built by `refbox/src/app/view_builders/confirmation.rs:12`;
choices handled at `refbox/src/app/mod.rs:7515`. Shows the time banner (locked) and the timeout ribbon.
The button labels used across the variants are: "GO BACK TO EDITOR" `go-back-to-editor`, "DISCARD
CHANGES" `discard-changes`, "END CURRENT GAME AND APPLY CHANGES" `end-current-game-and-apply-changes`,
"END CURRENT GAME AND APPLY CHANGE" `end-current-game-and-apply-change`, "KEEP CURRENT GAME AND APPLY
CHANGE" `keep-current-game-and-apply-change`, "OK" `ok`, "CANCEL" `cancel`, "RESTART TO APPLY"
`restart-to-apply`, "SWITCH AND CLEAR SELECTION" `switch-and-clear-selection`, "GO BACK" `go-back`,
"RESTART GAME" `restart-game`, "SEE QUEUED RESULTS" `see-queued-results`, "SWITCH ANYWAY"
`switch-anyway`.

"Go back" options on the settings variants return to the Settings, Game page (group b) unless stated.

- **SCR-CONFIRM-01** · "The game configuration can not be changed while a game is in progress."
  `game-configuration-can-not-be-changed` · Buttons: GO BACK TO EDITOR, DISCARD CHANGES, END CURRENT
  GAME AND APPLY CHANGES · Raised by the Game page APPLY when game settings change during a game · GO
  BACK TO EDITOR: Settings, Game page. DISCARD CHANGES: Settings, main page. END CURRENT GAME AND
  APPLY CHANGES: Settings, main page · `refbox/src/app/view_builders/confirmation.rs:25`, raised
  `refbox/src/app/mod.rs:3771`, choices `refbox/src/app/mod.rs:3902`, END landing
  `refbox/src/app/mod.rs:4030`
- **SCR-CONFIRM-02** · "How would you like to apply this game number change?"
  `apply-this-game-number-change` · Buttons: GO BACK TO EDITOR, DISCARD CHANGES, KEEP CURRENT GAME AND
  APPLY CHANGE, END CURRENT GAME AND APPLY CHANGE · Raised by the Game page APPLY when the game number
  changes during a game · GO BACK TO EDITOR: Settings, Game page. DISCARD CHANGES: Settings, main page.
  KEEP CURRENT GAME AND APPLY CHANGE and END CURRENT GAME AND APPLY CHANGE: Settings, main page ·
  `refbox/src/app/view_builders/confirmation.rs:28`, raised `refbox/src/app/mod.rs:3837`, landings
  `refbox/src/app/mod.rs:4030`, `refbox/src/app/mod.rs:4077`
- **SCR-CONFIRM-03** · An error message (English text, not from the translation file) · Button: OK ·
  Raised after APPLY on the penalty, warning or foul list when (a) a team has more than 8 penalties
  still running: the changes ARE saved, and the message only warns that some penalties will not show
  on the Main screen (penalty list only); or (b) applying the changes failed part-way: the message says
  some of the changes may have been applied · OK: Main screen · `refbox/src/app/view_builders/confirmation.rs:29`, raised
  `refbox/src/app/mod.rs:5450`, `mod.rs:5472`, `mod.rs:5494`, OK `refbox/src/app/mod.rs:7659`; saved
  then warned `refbox/src/penalty_editor.rs:363`, too-long text `refbox/src/app/mod.rs:5437`, part-way
  text `refbox/src/app/mod.rs:5441`
- **SCR-CONFIRM-04** · "When { UWH or UWR }PORTAL is enabled, all fields must be filled out."
  `portal-enabled` · Buttons: GO BACK TO EDITOR, DISCARD CHANGES · Raised by the Game page APPLY when
  the Portal is on but the event, court or game is not all chosen · As SCR-CONFIRM-01 ·
  `refbox/src/app/view_builders/confirmation.rs:30`, raised `refbox/src/app/mod.rs:3709`
- **SCR-CONFIRM-05** · "Invalid code entered. / Please try again." `uwhportal-token-invalid-code`, or
  "The connection is not expecting communication. / Please try again."
  `uwhportal-token-no-pending-link` · Button: OK · Raised when linking to the game site fails with that
  reply · OK: Portal login page (group d) · `refbox/src/app/view_builders/confirmation.rs:33`, raised
  `refbox/src/app/mod.rs:8454`, OK `refbox/src/app/mod.rs:7660`
- **SCR-CONFIRM-06** · "The site sent an access key this refbox cannot use. / Ask the site for the key
  again." `uwhportal-token-unusable-key` · Button: OK · Raised when the site's access key cannot be
  used · OK: Portal login page (group d) · `refbox/src/app/view_builders/confirmation.rs:40`, raised
  `refbox/src/app/mod.rs:8379`
- **SCR-CONFIRM-07** · "Switching to manual will clear the loaded schedule and reset the time before the
  next game. A game is in progress." `apply-switch-to-manual` · Buttons: GO BACK TO EDITOR, DISCARD
  CHANGES, KEEP CURRENT GAME AND APPLY CHANGE, END CURRENT GAME AND APPLY CHANGE · Raised by the Game
  page APPLY when the Portal is turned off during a game · GO BACK TO EDITOR: Settings, Game page.
  DISCARD CHANGES, KEEP CURRENT GAME AND APPLY CHANGE and END CURRENT GAME AND APPLY CHANGE: Settings,
  main page · `refbox/src/app/view_builders/confirmation.rs:41`, raised `refbox/src/app/mod.rs:3721`,
  landings `refbox/src/app/mod.rs:4276`, `mod.rs:4301`, `mod.rs:4305`, `mod.rs:4307`
- **SCR-CONFIRM-08** · "Changing the app mode will disable the link to { UWH } Portal and you must
  re-connect to { UWR } Portal." `mode-switch-portal-tenant`, or, when the source is a custom site,
  "Changing the app mode needs a restart. Your custom site stays connected." `mode-switch-custom-site` ·
  Buttons: CANCEL (red), RESTART TO APPLY (blue) · Raised by the App page APPLY when the mode changes
  between Hockey and Rugby, or to or from Beep Test (not between Hockey 6v6 and 3v3). When Beep Test is
  one side, its portal name is blank, so the message reads "...re-connect to  Portal." (see the
  possible-bug list in the task report) · CANCEL: Settings, App page. RESTART TO APPLY: restarts the
  app · `refbox/src/app/view_builders/confirmation.rs:46`, raised `refbox/src/app/mod.rs:3492`
  (`crosses_portal`, `refbox/src/app/view_builders/shared_elements.rs:459`), CANCEL landing
  `refbox/src/app/mod.rs:3939`
- **SCR-CONFIRM-09** · "The game source can not be changed while a game is in progress."
  `source-locked-game` · Button: GO BACK TO EDITOR · Raised when an APPLY or source tap would change the
  site during a game · The settings page it came from, with your unsaved changes kept ·
  `refbox/src/app/view_builders/confirmation.rs:57`, return `refbox/src/app/mod.rs:7520`
- **SCR-CONFIRM-10** · "Game results are still waiting to be sent. If you switch now, they will be
  discarded and lost." `results-waiting-switch` · Buttons: GO BACK, SEE QUEUED RESULTS, SWITCH ANYWAY ·
  Raised when a source switch would leave results waiting to be sent · SEE QUEUED RESULTS: Portal detail
  page (group d). GO BACK: the settings page it came from, with your unsaved changes kept. SWITCH
  ANYWAY: checks again first; if a game has started, SCR-CONFIRM-09. Otherwise it discards the waiting
  results, then: after a source button tap, Settings, Game page with the switch made; after an APPLY,
  back to that settings page and the APPLY runs again, which may raise its own confirmation. If the
  results cannot be discarded, nothing changes and the page stays ·
  `refbox/src/app/view_builders/confirmation.rs:58`, choices `refbox/src/app/mod.rs:2643`, re-check
  `refbox/src/app/mod.rs:2674`, discard failure `refbox/src/app/mod.rs:2682`, tap
  `refbox/src/app/mod.rs:2689`, apply `refbox/src/app/mod.rs:2694`, GO BACK `refbox/src/app/mod.rs:2706`
- **SCR-CONFIRM-11** · "You can not connect to the game source while a game is in progress."
  `link-locked-game` · Button: GO BACK TO EDITOR · Raised when linking is tried during a game · Settings,
  Game page · `refbox/src/app/view_builders/confirmation.rs:59`, return `refbox/src/app/mod.rs:7541`
- **SCR-CONFIRM-12** · "Switching to { source } will clear the event, court and game you have
  selected." `source-switch-clears-selection`, where { source } is "UWH PORTAL" / "UWR PORTAL"
  `source-portal` or "CUSTOM" `source-custom` (`manual-games` "MANUAL GAMES:" exists in the same
  helper but is never a switch target) · Buttons: GO BACK TO EDITOR, SWITCH AND CLEAR SELECTION ·
  Raised by a source button tap that would clear a fully linked game · GO BACK TO EDITOR: Settings,
  Game page. SWITCH AND CLEAR SELECTION: Settings, Game page after switching, or SCR-CONFIRM-09 / -10
  if a game or waiting results block it · `refbox/src/app/view_builders/confirmation.rs:60`, names
  `refbox/src/app/view_builders/shared_elements.rs:468`, choices `refbox/src/app/mod.rs:7553`
- **SCR-CONFIRM-13** · "Restart this game? The score, fouls and penalties will be lost and nothing is
  sent to the Portal." `restart-game-confirm` · Buttons: GO BACK (green), RESTART GAME (red) · Raised by
  RESTART on the Game Information screen · GO BACK: Game Information. RESTART GAME: Main screen.
  One exception: if the game source is no longer remote when RESTART GAME is pressed, nothing happens
  and the page stays · `refbox/src/app/view_builders/confirmation.rs:64`, choices
  `refbox/src/app/mod.rs:7626`, landings `refbox/src/app/mod.rs:2046`, `mod.rs:2059`, `mod.rs:2086`,
  `mod.rs:2098`, `mod.rs:2112`, exception `refbox/src/app/mod.rs:2044`

### Power page `[hardware]`

How you reach it: the power icon button on the Settings, main page (group b), which is shown only on a
Raspberry Pi (or with the `--force-power-controls` option, see "Not for operators"). No title. Built by
`refbox/src/app/view_builders/power.rs:7`; entry button `refbox/src/app/view_builders/configuration.rs:527`;
visibility `refbox/src/app/mod.rs:4520`. Shows the time banner (locked) and no timeout ribbon.

- **SCR-POWER-01** · "SHUT DOWN" `shut-down` (orange) `[hardware]` · Powers the Raspberry Pi off ·
  Always on this page. Off a Pi (forced on) it only writes a log line · — ·
  `refbox/src/app/view_builders/power.rs:22`, handler `refbox/src/app/mod.rs:5899`
- **SCR-POWER-02** · "RESTART PI" `restart-pi` (yellow) `[hardware]` · Reboots the Raspberry Pi · Always
  on this page. Off a Pi it only writes a log line · — · `refbox/src/app/view_builders/power.rs:26`
- **SCR-POWER-03** · "RESTART REFBOX" `restart-refbox` (blue) · Closes and restarts the refbox app ·
  Always on this page · — · `refbox/src/app/view_builders/power.rs:30`
- **SCR-POWER-04** · "BACK" `back` (red) · Leaves the page · Always · Game Information (not the Settings
  page it was opened from) · `refbox/src/app/view_builders/power.rs:41`

## Group (b): Settings

_To be written (settings pages, Updates page, display, sound, remotes, language)._

## Group (c): Warnings and fouls

_To be written (warnings, fouls, warnings and fouls summary, Add Warning and Add Foul pages)._

## Group (d): Portal

_To be written (Portal login, Portal detail, Portal attention action)._

## Group (e): Beep Test

_To be written (Beep Test screen and Beep Test settings)._

## Not for operators

Command-line options and developer settings. These stay out of the manual.

- **SCR-DEV-01** · `--force-power-controls` (hidden command-line option, no on-screen label) · Shows the
  power button and the Power page on a machine that is not a Raspberry Pi, for testing. SHUT DOWN and
  RESTART PI then only write a log line · Only when the app is started with this option · Power page ·
  `refbox/src/main.rs:191`, `refbox/src/app/mod.rs:4520`

_Other groups add their entries here._

## Keys not shown as labels

Translation keys used in the code covered so far that never appear on screen as written, with the
reason. Other groups add their entries here.

- `num-tos-per-half`, `num-tos-per-game`: the title-row labels for the Team Timeouts page
  (`refbox/src/app/message.rs:1105`), but that page is drawn without the keypad panel
  (`refbox/src/app/view_builders/keypad_pages/mod.rs:68`), so neither is ever shown.
- `infraction`, `select-infraction`: the name bar above the infraction picker
  (`refbox/src/app/view_builders/shared_elements.rs:2024`). The Penalty edit page draws the picker
  without the bar (`penalty_edit.rs:137`); the bar is shown on the Add Foul and Add Warning pages
  (group c), where these keys belong.
- `sd-max`: the "MAX" word over the sudden-death maximum on the SUDDEN DEATH tile
  (`refbox/src/app/view_builders/shared_elements.rs:1759`, used at
  `refbox/src/app/view_builders/configuration.rs:1050`). The helper lives in a shared file, but the
  tile is on the Settings, Game page (group b), where this key belongs.

---

# Part 2: Behaviours

_To be written._
