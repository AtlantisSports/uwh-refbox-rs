# Refbox feature inventory

## About this inventory

**Purpose.** A written list of everything the desktop refbox app shows an operator, and of the rules
that decide what it does. It has two uses: it is the source for the refbox user manual, and it is the
checklist for comparing the web refbox against the desktop app. It is written for someone who knows
underwater hockey but not this code.

**Checked against:** commit `7ecf3fad` on `origin/master`. Every source reference below is a
`path:line` at that commit, relative to the repository root. Later commits are not covered; before the
manual is promoted, commits since `7ecf3fad` that touch any path cited here (`refbox/src`,
`refbox/build.rs`, `refbox/i18n.toml`, `refbox/resources`, `refbox/translations/en-US`,
`uwh-common/src`, `matrix-drawing/src`, `led-panel-sim/src`, `wireless-modes/src`, `led-panel`) must be
reviewed and the affected entries updated.

**Two parts.**
- **Part 1, Screens.** One section per screen: how you reach it, then every element on it.
- **Part 2, Behaviours.** Rules that cut across screens (game progression, timeouts, penalties, Portal
  sync and so on).

**Item IDs.** Each item has a stable ID so the web-app comparison can record pass or fail against it:
- `SCR-<SCREEN>-NN` for an element on a screen (for example `SCR-MAIN-03`).
- `BEH-<AREA>-NN` for a behaviour in Part 2.

IDs are never reused or renumbered. A removed item keeps its ID with a note saying it was removed.

**Short file names.** A source that gives only a file name (for example `mod.rs:2140` or
`configuration.rs:204`) means the file of that name in the nearest full path given earlier in the same
source list.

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
5. **Goes to**: the screen it opens. Some entries name the screen instead of giving its ID.
6. **Source**: `path:line`, or `UNCONFIRMED: <what could not be checked>`.

**Settings named in conditions.** Conditions name a setting by its on-screen label and key, for
example TRACK FOULS `track-fouls-and-warnings`. Fouls and warnings are tracked when TRACK FOULS is
on, whatever TRACK CAP NUMBER `track-cap-number` says (`refbox/src/config.rs:509`); this is written
"fouls tracked" below. Two settings do combine: the number pad is forced in place of the player grid
when FORCE KEYPAD `force-keypad-numbers` is on or TRACK CAP NUMBER is off (`refbox/src/config.rs:514`);
this is written "keypad forced" below.

**Game source.** "Remote source" means the game source is the Portal or a custom site (anything but
MANUAL); see `uses_remote` at `refbox/src/app/mod.rs:2574`.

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
button does not respond. The locked screens are Time Edit, Score Confirmation, the Confirmation page
and the Power page. While the score is being confirmed, a tap on the banner or on play/pause also does
nothing on any other screen opened from there (the Add Score page, the Portal pages); the Portal tile
still works (`refbox/src/app/view_builders/shared_elements.rs:236`).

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
- **SCR-BANNER-05** · "DELAY" `delay` and a time such as "1:30" (no sign) · Shows how far behind schedule the
  next game is projected to start. The banner then stacks the period/clock and the delay on two lines; the
  times sit in a fixed-width column with the ":" held still, and a long label may wrap to two lines only
  if they fit its line, otherwise it shrinks. Red, turning yellow while the banner flashes red
  (SCR-BANNER-06). Capped at 99:59 · Main screen only, when SHOW BEHIND TIME/DELAY
  `show-behind-schedule-time` is on, no timeout is running, and a next scheduled start is known (blank
  in a court's last game). Appears at 1:00 or more; once up it stays down to 0:30 and hides below that
  (BEH-GAME-FLOW-24) · — ·
  `refbox/src/app/view_builders/main_view.rs:35`, `refbox/src/app/view_builders/main_view.rs:49`,
  `refbox/src/app/view_builders/shared_elements.rs:837`, `refbox/src/app/view_builders/shared_elements.rs:921`,
  setting read at `refbox/src/app/mod.rs:1938`
- **SCR-BANNER-06** · Red flash (the whole banner turns red, text black) · Warns the operator the clock
  is about to run out · Not on the locked screens. During a team timeout: on the even seconds of its
  last 10 seconds, and at 15 seconds left. During a referee timeout or penalty shot: never. With no
  timeout: on the even seconds of the last 10 seconds of a playing period, and at exactly 30 seconds
  left in a break. A sudden death with no maximum time counts up and never flashes; one with a maximum
  counts down and flashes · — · `refbox/src/app/view_builders/shared_elements.rs:609`,
  `refbox/src/app/view_builders/shared_elements.rs:650`
- **SCR-BANNER-07** · The banner itself (tap target) · Stops the game clock and opens the time editor ·
  Pressable on every screen except the locked ones, and not while the score is being confirmed (a tap
  then does nothing) · Time Edit (SCR-TIMEEDIT) ·
  `refbox/src/app/view_builders/shared_elements.rs:1092`, `refbox/src/app/mod.rs:5789`
- **SCR-BANNER-08** · Portal health tile (a logo above a coloured dot) · Shows the connection to the
  game site: the dot is green, yellow or red. The logo is the UWR logo in Rugby, the UWH Portal logo in
  Hockey, and a globe when the site is a custom (third-party) site. Tapping it opens the Portal detail
  page · Shown when the game source is remote and an event is linked, or when the source is MANUAL and
  game results are still waiting to be sent; hidden otherwise, and never shown in Beep Test · Portal
  detail page (SCR-PORTALDETAIL) ·
  `refbox/src/app/view_builders/shared_elements.rs:478`, `refbox/src/app/view_builders/shared_elements.rs:977`,
  rule `refbox/src/app/mod.rs:1295`, emblem choice `refbox/src/app/mod.rs:9408`
- **SCR-BANNER-09** · Play/pause button (a play triangle or a pause icon, no text) · Starts or stops the
  game clock. Shows pause while the clock runs (tap stops it) and play while it is stopped (tap starts
  it) · Rugby mode only. Does not respond on the locked screens, or on any screen while the score is
  being confirmed · — · `refbox/src/app/view_builders/shared_elements.rs:1131`

### Timeout ribbon (shared, bottom of most screens)

How you reach it: it is a row of four buttons drawn at the bottom of every screen in this group and on
the settings screens, except: Score Confirmation, the Power page, and the Beep Test screens. Left to
right: Black timeout, referee timeout, penalty shot, White timeout. While the score is being confirmed,
a screen opened from there (the Add Score page, the Portal pages) shows all four greyed, with nothing
to press. Source for where it is drawn: `refbox/src/app/mod.rs:10772`, greyed
`refbox/src/app/view_builders/shared_elements.rs:248`.

"Team timeout grace" below means the first 15 seconds after a team timeout starts
(`refbox/src/app/view_builders/shared_elements.rs:185`).

- **SCR-RIBBON-01** · "BLACK / TIMEOUT" `dark-timeout-line-1` + `dark-timeout-line-2` (and the White
  mirror "WHITE / TIMEOUT" `light-timeout-line-1` + `light-timeout-line-2`) · Starts a team timeout for
  that team · With no timeout running: enabled only in the first or second half, while the team has
  timeouts left; greyed otherwise (overtime, sudden death and breaks included). During a referee
  timeout or a penalty shot: the same label on both team buttons, greyed · — ·
  `refbox/src/app/view_builders/shared_elements.rs:250`, during a referee timeout or penalty shot
  `shared_elements.rs:290`, `shared_elements.rs:365`, rule
  `refbox/src/tournament_manager/mod.rs:1005`
- **SCR-RIBBON-02** · Hold to give back a used timeout: the greyed "BLACK / TIMEOUT" button; while held
  it turns red "HOLD TO / RESTORE" `revive-hold-line-1` + `revive-hold-line-2`, then after 3 seconds
  yellow "TIMEOUT / RESTORED" `timeout` + `revive-deciding-line-2` (same for White) · Pressing and
  holding for 3 seconds gives the team back one used timeout; it is given back at the 3-second mark.
  Letting go before then gives nothing back; letting go after it only clears the yellow RESTORED face · No timeout running, first or second half, and the team has used
  all its allowed timeouts (at least one) · — ·
  `refbox/src/app/view_builders/shared_elements.rs:217`, rule
  `refbox/src/tournament_manager/mod.rs:1247`, hold handling `refbox/src/app/mod.rs:8696`, give-back
  `refbox/src/app/mod.rs:8735`
- **SCR-RIBBON-03** · "CANCEL / TIMEOUT" `cancel-timeout-line-1` + `cancel-timeout-line-2` (orange) ·
  Cancels the team timeout as if it never happened and resumes play · On the button of the team whose
  timeout is running, during its first 15 seconds · — ·
  `refbox/src/app/view_builders/shared_elements.rs:260`, `refbox/src/app/mod.rs:8022`
- **SCR-RIBBON-04** · "END / TIMEOUT" `end-timeout-line-1` + `end-timeout-line-2` (red) · Ends the
  team timeout. A team timeout always leaves the game clock stopped, so in practice ending one never
  ends the game · On the button of the team whose timeout is running, after its first 15 seconds ·
  Stays · `refbox/src/app/view_builders/shared_elements.rs:270`,
  `refbox/src/app/mod.rs:7967`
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
  `refbox/src/app/mod.rs:7967`
- **SCR-RIBBON-08** · "SWITCH TO / REF" `switch-to` + `ref` · Turns the running penalty shot into a
  referee timeout · While a penalty shot is running · — ·
  `refbox/src/app/view_builders/shared_elements.rs:388`, rule
  `refbox/src/tournament_manager/mod.rs:1108`
- **SCR-RIBBON-09** · "PENALTY / SHOT" `penalty-shot-line-1` + `penalty-shot-line-2` (red) · Starts a
  penalty shot · No timeout running: enabled in the first half, second half, both overtime halves and
  sudden death; greyed in breaks. During a team timeout it is greyed; during a referee timeout in a
  playing period it changes to SCR-RIBBON-11 · — · `refbox/src/app/view_builders/shared_elements.rs:399`, rule
  `refbox/src/tournament_manager/mod.rs:1043`
- **SCR-RIBBON-10** · "CANCEL / PEN SHOT" `cancel-pen-shot-line-1` + `cancel-pen-shot-line-2` (orange) ·
  Ends the penalty shot · While a penalty shot is running · Score Confirmation if a Rugby shot was
  holding the game's last period at 0:00 (conditions in BEH-TIMEOUT-17); otherwise stays ·
  `refbox/src/app/view_builders/shared_elements.rs:467`, `refbox/src/app/mod.rs:8835`
- **SCR-RIBBON-11** · "SWITCH TO / PEN SHOT" `switch-to` + `pen-shot` · Turns the running referee
  timeout into a penalty shot · While a referee timeout is
  running in the first half, second half, an overtime half or sudden death. In a break the button
  is not drawn with this label: it keeps the label "PENALTY / SHOT" (`penalty-shot-line-1` +
  `penalty-shot-line-2`) and is greyed, because the fallback when the switch is not allowed is the
  greyed penalty-shot button · — ·
  `refbox/src/app/view_builders/shared_elements.rs:412`, fallback
  `refbox/src/app/view_builders/shared_elements.rs:424`, rules
  `refbox/src/tournament_manager/mod.rs:1119`, `refbox/src/tournament_manager/mod.rs:1140`

### Main screen

How you reach it: it is the screen the app opens on in Hockey 6v6, Hockey 3v3 and Rugby (Beep Test has
its own screen, SCR-BEEPTEST). Most screens return to it when closed. It has no title. Built by
`refbox/src/app/view_builders/main_view.rs:34`; called from `refbox/src/app/mod.rs:9426`.

Layout: a Black column on the left, a centre column, a White column on the right, the time banner (tall
version) at the top of the centre column, and the timeout ribbon along the bottom.

- **SCR-MAIN-01** · "START NOW" `start-now` (green) · Ends the current break and starts play at once.
  Plays the start-of-play buzzer when AUTO SOUND `auto-sound-start-play` is on and the period being left
  would have buzzed at its end · No timeout running, and the period is a break: between games, half
  time, pre-overtime break, overtime half time or pre-sudden-death break. Greyed when the selected court
  has no further games · — · `refbox/src/app/view_builders/main_view.rs:128`, handler
  `refbox/src/app/mod.rs:5305`, buzzer rule `refbox/src/app/mod.rs:1604`
- **SCR-MAIN-02** · "ADD WARNING" `add-warning` (blue) · Opens the page for recording a warning ·
  Fouls tracked, and either: a break with no timeout (beside START NOW); a playing period with no
  timeout (beside ADD FOUL); or any timeout running (beside ADD FOUL) · Add Warning page (SCR-ADDWARNING) ·
  `refbox/src/app/view_builders/main_view.rs:71`, placements at `main_view.rs:96`, `main_view.rs:148`,
  `main_view.rs:159`
- **SCR-MAIN-03** · "ADD FOUL" `add-foul` (orange) · Opens the page for recording a foul · Fouls
  tracked, and either a playing period (first or second half, an overtime half, sudden death) with no
  timeout, or any timeout running · Add Foul page (SCR-ADDFOUL) ·
  `refbox/src/app/view_builders/main_view.rs:84`, placements at `main_view.rs:97`, `main_view.rs:159`
- **SCR-MAIN-04** · Timeout stop button in the centre column, one of: "CANCEL TIMEOUT" `cancel-timeout`
  (orange), "END TIMEOUT" `end-timeout` (red), "CANCEL REF TIMEOUT" `cancel-ref-timeout` (orange),
  "CANCEL PEN SHOT" `cancel-pen-shot` (orange) · Same actions as the matching ribbon buttons: cancel a
  team timeout in its first 15 seconds, end it after that, end a referee timeout, end a penalty shot ·
  A timeout is running and fouls are NOT tracked (when fouls are tracked, ADD FOUL and ADD WARNING take
  this place) · Score Confirmation if ending a Rugby penalty shot opens it (BEH-TIMEOUT-17); otherwise
  stays · `refbox/src/app/view_builders/main_view.rs:138`
- **SCR-MAIN-05** · Alarm button, two faces: red "ALARM" `alarm` over "Or Press Spacebar"
  `or-press-spacebar`; or blue "HOLD TO TEST" `hold-to-test` over "Or Hold Spacebar" `or-hold-spacebar`
  · Sounds the manual alarm while held, and stops it on release. During active play it sounds after a
  short press (150 ms); at any other time it must be held for 1 second, so it can be tested without
  sounding by accident. The spacebar does the same · Shown when SOUND `sound-enabled` and ALARM
  `alarm-button` are both on. Red face during a playing period with no timeout; blue face otherwise.
  Darker while held · — · `refbox/src/app/view_builders/main_view.rs:174`, setting read
  `refbox/src/app/mod.rs:9440`, hold times `refbox/src/app/mod.rs:5036`, press/release
  `refbox/src/app/mod.rs:8608`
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
  alarm is shown, otherwise below the game information · Warnings and fouls summary (SCR-WFSUMMARY) ·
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
  scorer, and a second tap for the same team less than 1 second after that team's last tap is ignored
  (BEH-SCORE-01). A goal in sudden death ends the game and opens the score confirmation, whatever
  CONFIRM SCORE is set to · Pressable in every period except between games · Add Score page
  (SCR-ADDSCORE) when TRACK CAP NUMBER is on; otherwise stays, or Score Confirmation in sudden death ·
  `refbox/src/app/view_builders/main_view.rs:441`, handler `refbox/src/app/mod.rs:5339`, repeat
  `refbox/src/app/mod.rs:5354`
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
screen (SCR-MAIN-06/07/08). No title. Built by
`refbox/src/app/view_builders/game_info.rs:39`. Shows the time banner (short) and the timeout ribbon.

- **SCR-GAMEINFO-01** · Time banner (short version) · See SCR-BANNER · Always · — ·
  `refbox/src/app/view_builders/game_info.rs:114`
- **SCR-GAMEINFO-02** · Game information table (SCR-GITABLE) inside a button · Tapping it opens the
  game settings page · Always · Game Options page (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/game_info.rs:101`
- **SCR-GAMEINFO-03** · "BACK" `back` (red) · Returns to the Main screen · Always · Main screen ·
  `refbox/src/app/view_builders/game_info.rs:117`, handler `refbox/src/app/mod.rs:6897`
- **SCR-GAMEINFO-04** · "REFRESH" `refresh` · Fetches the schedule, the team names and the next game's
  two player lists from the game site again (BEH-PORTAL-06, -07) · Remote source, between games, no
  refresh already running. Greyed when the saved login for the site has expired · — ·
  `refbox/src/app/view_builders/game_info.rs:75`, rule `game_info.rs:27`, handler
  `refbox/src/app/mod.rs:6234`
- **SCR-GAMEINFO-05** · "REFRESHING..." `refreshing` · Shows that a refresh is running; does nothing
  when tapped · Remote source while a refresh is running (any period) · — ·
  `refbox/src/app/view_builders/game_info.rs:71`
- **SCR-GAMEINFO-06** · "RESTART" `restart` · Asks whether to abandon the game in play and put the
  court back between games, ready to start it again · Remote source, any period other than between
  games, no refresh running. Greyed when the saved login for the site has expired · Confirmation page,
  restart variant (SCR-CONFIRM-13) · `refbox/src/app/view_builders/game_info.rs:80`, handler
  `refbox/src/app/mod.rs:6226`
- **SCR-GAMEINFO-07** · Middle slot empty · No REFRESH or RESTART button · Game source is MANUAL · — ·
  `refbox/src/app/view_builders/game_info.rs:70`
- **SCR-GAMEINFO-08** · "SETTINGS" `settings` · Opens the settings · Always · Settings main page
  (SCR-SETTINGS) · `refbox/src/app/view_builders/game_info.rs:122`

### Time Edit screen

How you reach it: tap the time banner on any screen where it is not locked (SCR-BANNER-07). Opening it
stops the game clock; closing it restarts the clock if it was running. No title. Built by
`refbox/src/app/view_builders/time_edit.rs:9`; handlers `refbox/src/app/mod.rs:5197` (open) and
`refbox/src/app/mod.rs:5252` (close). Shows the time banner (locked) and the timeout ribbon.

- **SCR-TIMEEDIT-01** · "GAME TIME" `game-time` editor: the time, "+" and "-" buttons for minutes on
  the left, for seconds on the right, and "= 0" `zero` below the time · Changes the game clock by one
  minute or one second at a time, or sets it to zero. Nothing changes until APPLY · Always · — ·
  `refbox/src/app/view_builders/time_edit.rs:26`, editor
  `refbox/src/app/view_builders/shared_elements.rs:1017`
- **SCR-TIMEEDIT-02** · "TIMEOUT" `timeout` editor (same controls) · Changes the running timeout's
  clock. If the timeout ends while the page is open (END TIMEOUT or CANCEL TIMEOUT on the timeout
  ribbon), the page drops the timeout's time and any change made to it; a "+" or "-" tap on this editor
  that arrives after that is ignored, with a log line only. During a team timeout, a "+" tap that
  would take it past the game's team timeout length (TEAM TIMEOUT LENGTH, or the schedule's timing
  rule) stops at that length as the clock shows it, with a log line only (PO 2026-12-07); a "+" never
  lowers a team timeout that is already above that length; a ref timeout or penalty shot has no such
  limit · Only while a timeout is running · — ·
  `refbox/src/app/view_builders/time_edit.rs:32`, dropped `refbox/src/app/mod.rs:8179`,
  `refbox/src/app/mod.rs:8206`, ignored `refbox/src/app/mod.rs:5336`, team timeout limit
  `refbox/src/app/mod.rs:12128`, `refbox/src/app/mod.rs:12142`
- **SCR-TIMEEDIT-03** · "Note: Game time is paused while on this screen" `Note-Game-time-is-paused` ·
  Tells the operator the clock is stopped · Always · — · `refbox/src/app/view_builders/time_edit.rs:50`
- **SCR-TIMEEDIT-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Closes without changing the clocks
  and returns to the screen it was opened from · Always pressable. Reads CANCEL once either time differs
  (in whole seconds) from when the screen opened, BACK otherwise · The previous screen ·
  `refbox/src/app/view_builders/time_edit.rs:56`, label rule
  `refbox/src/app/view_builders/shared_elements.rs:1273`
- **SCR-TIMEEDIT-05** · "DONE" `done` or "APPLY" `apply` (green) · APPLY sets the game clock, and the
  timeout clock if the timeout is still running (SCR-TIMEEDIT-02), to the edited times and returns to the
  previous screen. DONE only closes the page, as BACK does · Always pressable. Reads APPLY once either
  time differs (in whole seconds) from when the screen opened, DONE otherwise · The previous screen ·
  `refbox/src/app/view_builders/time_edit.rs:67`, rule `time_edit.rs:86`, timeout only if held
  `refbox/src/app/mod.rs:5526`

### Score Edit screen

How you reach it: tap a team score on the Main screen (SCR-MAIN-10). No title. Built by
`refbox/src/app/view_builders/score_edit.rs:8`; handlers `refbox/src/app/mod.rs:5933` and
`refbox/src/app/mod.rs:6027`. It shows the time banner (tappable) and the timeout ribbon.

- **SCR-SCOREEDIT-01** · Black panel: "BLACK" `dark-team-name-caps`, the score, and "+" / "-" buttons
  (White panel the same with "WHITE" `light-team-name-caps`) · Raises or lowers that team's score by one
  · Always · — · `refbox/src/app/view_builders/score_edit.rs:30`, `score_edit.rs:62`
- **SCR-SCOREEDIT-02** · Removed 2026-12-16 (was the prompt "Please enter the final score"; the final
  score is now corrected on Score Confirmation).
- **SCR-SCOREEDIT-03** · Removed 2026-12-16 (was the automatic-confirmation countdown on the final-score
  page; now in SCR-SCORECONFIRM-02).
- **SCR-SCOREEDIT-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Closes without changing the score ·
  Always pressable. Reads CANCEL once a score differs from when the screen opened, BACK otherwise · Main
  screen · `refbox/src/app/view_builders/score_edit.rs:107`
- **SCR-SCOREEDIT-05** · "DONE" `done` or "APPLY" `apply` (green) · APPLY saves the edited score. In
  sudden death, an edit that leaves the scores unequal ends the game and opens the score confirmation.
  DONE only closes the page, as BACK does · Always pressable. Reads APPLY once a score differs from when
  the screen opened, DONE otherwise · Main screen, or Score Confirmation in sudden death ·
  `refbox/src/app/view_builders/score_edit.rs:88`, rule `score_edit.rs:125`, handler
  `refbox/src/app/mod.rs:6027`
- **SCR-SCOREEDIT-06** · Removed 2026-12-16 (was DONE on the final-score page; now SCR-SCORECONFIRM-03).

### Score Confirmation screen

How you reach it: it opens by itself. With CONFIRM SCORE `confirm-score-at-game-end` on, it opens at the
end of the last scheduled period (the second half, the overtime second half, or the only period of a
one-period game), whatever the score, also when the game then goes on to overtime or sudden death; when
a sudden death with a maximum time runs out; and when a Rugby penalty shot that was holding one of these
at 0:00 runs out or is ended by hand. With the setting on or off, it opens after a goal or score edit
that decides sudden death, and when ending a Rugby penalty shot by hand ends the game (BEH-TIMEOUT-17).
One page does the whole job: the score is corrected here and confirmed here, and there is no CANCEL.
Built by `refbox/src/app/view_builders/confirmation.rs:270`; raised at `refbox/src/app/mod.rs:8692`,
`refbox/src/app/mod.rs:5970`, `refbox/src/app/mod.rs:6040`, `refbox/src/app/mod.rs:6584`,
`refbox/src/app/mod.rs:8881`. Shows the time banner (locked, but the Portal tile works and its BACK
returns here, SCR-PORTALDETAIL-10) and no timeout ribbon.

- **SCR-SCORECONFIRM-01** · Removed 2026-12-16 (was the red "Connection issue detected" message; the
  Portal tile, SCR-BANNER-08, shows the connection).
- **SCR-SCORECONFIRM-02** · "Confirm final score with the Chief Referee" `confirm-final-score`, and
  under it "The indicated score will be automatically confirmed in { countdown }"
  `confirm-final-score-countdown` · Asks the operator to check the score with the Chief Referee, and
  shows how long is left before it is confirmed by itself (SCR-SCORECONFIRM-05) · The title always. The
  countdown line is hidden when the clock had been stopped by hand before the goal or score edit that
  decided sudden death: the page then waits for the operator · — ·
  `refbox/src/app/view_builders/confirmation.rs:293`, countdown `confirmation.rs:285`, hidden
  `refbox/src/tournament_manager/mod.rs:3998`
- **SCR-SCORECONFIRM-03** · "CONFIRM" `confirm` or "CONFIRM TIE" `confirm-tie` (green, bottom right) ·
  Confirms the score shown and closes the window. Not tied: the game ends. Tied: the pre-overtime or
  pre-sudden-death break starts when one is to come, a sudden death with time left to play carries on,
  and otherwise the game ends as a tie (BEH-SCORE-06) · Always pressable. Reads CONFIRM TIE whenever the
  score shown is tied, whether or not extra time is to come, and CONFIRM when it is not. If the score
  changes between the two just before a tap lands, the tap does nothing and the button shows its new
  label · Main screen · `refbox/src/app/view_builders/confirmation.rs:336`, handler
  `refbox/src/app/mod.rs:8724`, label check `refbox/src/app/mod.rs:13241`
- **SCR-SCORECONFIRM-04** · Removed 2026-12-16 (was "NO", which opened Score Edit to enter the final
  score; the score is now changed on this page, SCR-SCORECONFIRM-07 and -08).
- **SCR-SCORECONFIRM-05** · Automatic confirmation (no label of its own; the countdown is shown in
  SCR-SCORECONFIRM-02) · When the countdown runs out, the score on the page is confirmed, with the same
  outcome as the green button (SCR-SCORECONFIRM-03), and the app goes to the Main screen from whatever
  page is showing (a goal still being entered on the Add Score page is not added). Length when a break
  before overtime or sudden death could follow: take the shorter of that break and MINIMUM BRK BTWN
  GAMES. A tied score leaves 35 seconds of it, or half of it when it is shorter than 1:00; a score that
  is not tied gets half of it, but never longer than a tie would get. When no such break can follow, and
  always in sudden death: half of MINIMUM BRK BTWN GAMES. A change to the score can lengthen a countdown
  already running, never shorten it · Whenever the window is open, except when the clock had been
  stopped by hand before the goal or score edit that decided sudden death: then nothing is confirmed
  until the operator presses the button · Main screen · length
  `refbox/src/tournament_manager/mod.rs:3577`, lengthening `refbox/src/tournament_manager/mod.rs:3604`,
  expiry `refbox/src/tournament_manager/mod.rs:2897`, app `refbox/src/app/mod.rs:8761`
- **SCR-SCORECONFIRM-06** · Team name box, one row for each team: the team's name, or "BLACK"
  `dark-team-name-caps` / "WHITE" `light-team-name-caps` (the box is black or white) · Shows whose score
  is beside it. A long name wraps to two lines, then shrinks; one too long even then is cut off at the
  edge of the box · Always. The name shows when the game comes from the Portal or a custom site and the
  team is known; otherwise the colour word (a manual game, or a team still waiting on a result or a
  seeding). Each side is decided on its own; a side made up of two teams needs both to be known · — ·
  `refbox/src/app/view_builders/confirmation.rs:376`, names `refbox/src/app/mod.rs:2968`,
  `refbox/src/app/view_builders/shared_elements.rs:1290`
- **SCR-SCORECONFIRM-07** · "-", the score and "+", beside each name (fixed symbols, blue) · Lowers or
  raises that team's score by one, at once: the displays follow without waiting for the confirmation.
  Only the total changes: no goal is added to or taken off the list of goals, a goal added on this page
  included (BEH-SCORE-02) · Always · — · `refbox/src/app/view_builders/confirmation.rs:367`, handler
  `refbox/src/app/mod.rs:6008`, `refbox/src/tournament_manager/mod.rs:461`
- **SCR-SCORECONFIRM-08** · "ADD NEW GOAL" `add-new-goal` (blue) · Opens the Add Score page to add a
  last-second goal with its scorer, whether TRACK CAP NUMBER is on or off. The countdown keeps running ·
  Always · Add Score page (SCR-ADDSCORE), with no team chosen and TEAM SCORE off ·
  `refbox/src/app/view_builders/confirmation.rs:302`, handler `refbox/src/app/mod.rs:5984`
- **SCR-SCORECONFIRM-09** · "Confirming a tie proceeds to extra time" `confirm-tie-extra-time` (left of
  the green button) · Tells the operator that the game goes on after the tie is confirmed · Only while
  the score is tied and overtime or sudden death is to come, or the sudden death in play would carry on
  · — · `refbox/src/app/view_builders/confirmation.rs:321`, rule
  `refbox/src/tournament_manager/mod.rs:3551`

### Penalties screen (penalty list for both teams)

How you reach it: tap "PENALTIES" on either team's column of the Main screen (SCR-MAIN-12). Changes
made here are held until APPLY. No title. Built by `refbox/src/app/view_builders/penalties.rs:11`;
handlers `refbox/src/app/mod.rs:5447` (open) and `refbox/src/app/mod.rs:5538` (close). Shows the time
banner and the timeout ribbon.

- **SCR-PENALTIES-01** · "BLACK PENALTIES" `black-penalties` and "WHITE PENALTIES" `white-penalties`
  lists · One scrolling list per team, three rows visible. Each row reads, for example, "#7 - 1:23
  (1m)", "#7 - Pending (1m)", "#7 - Served (1m)" or "#7 - Dismissed" `penalty` (the length is
  `penalty-kind`: "30s", "1m", "2m", "3m", "4m", "5m", "TD"). Tapping a row opens it for editing. Unsaved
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
- **SCR-PENALTIES-06** · "DONE" `done` or "APPLY" `apply` (green) · APPLY saves all the changes. If the
  save fails part-way, the Confirmation page error variant opens instead of the Main screen. DONE only
  closes the page, as BACK does · Always pressable. Reads APPLY once anything has been added, edited or
  deleted, DONE otherwise · Main screen, or the Confirmation page error variant (SCR-CONFIRM-03) ·
  `refbox/src/app/view_builders/penalties.rs:77`, handler `refbox/src/app/mod.rs:5742`, limit
  `refbox/src/penalty_editor.rs:417`

### Keypad panel (shared by the number-entry pages)

How you reach it: it is the left-hand panel of the Add Score page, the Penalty edit page, the Game
Number page, and the Add Foul (SCR-ADDFOUL), Add Warning (SCR-ADDWARNING) and Portal login
(SCR-PORTALLOGIN) pages. The right-hand side belongs to each page. The Team Timeouts page does not use
it. Built by `refbox/src/app/view_builders/keypad_pages/mod.rs:44`. Every keypad page shows the time
banner and the timeout ribbon.

- **SCR-KEYPAD-01** · Title row: the page's label on the left, the value on the right. Labels: "PLAYER /
  NUMBER:" `player-number` (Add Score, Penalty, Add Foul, Add Warning), "GAME / NUMBER:" `game-number`
  (Game Number), "CODE" `portal-login-code` (Portal login) · Shows what is being entered and the
  number so far. It shows "-" (a fixed symbol) on the player pages when no player is chosen, and on the
  Game Number page when there is no number. The buttons below it (number pad or player grid) start
  directly under this row; spare height is below them · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/mod.rs:369`, labels `refbox/src/app/message.rs:1439`,
  value `keypad_pages/mod.rs:301`, Portal login label `refbox/src/app/message.rs:1443`
- **SCR-KEYPAD-02** · Number pad: "7" "8" "9" / "4" "5" "6" / "1" "2" "3" / "0" and a backspace icon
  (digits are fixed symbols, not translated) · Each digit adds to the end of the number; backspace
  removes the last digit. A digit that would go past the page's maximum is ignored (player 99, game
  number 9999, Portal login code 999999) · Shown when the player grid is not shown (SCR-KEYPAD-03).
  Greyed and not pressable when the entry names no player: a team goal, a goal with no team chosen yet,
  an "equal" foul, or a team warning; and on the Add Foul and Add Warning pages whenever TRACK CAP
  NUMBER is NO · — ·
  `refbox/src/app/view_builders/keypad_pages/mod.rs:428`, greying `keypad_pages/mod.rs:327`, digit
  handling `refbox/src/app/mod.rs:5857`, maximums `refbox/src/app/message.rs:1347`,
  Portal login `refbox/src/app/message.rs:1355`
- **SCR-KEYPAD-03** · Player grid: the team's cap numbers as buttons in the team's colour, in rows of
  three, lowest first, each number once (12 cells in Hockey 3v3 and 6v6, 15 in Rugby; leftover
  cells blank). On a roster larger than that, the highest numbers are left off and can only be entered
  with FORCE KEYPAD on · Tap a
  number to choose that player; tap the chosen number again to clear it · Player pages only, in place of
  the number pad, when all of these hold: keypad not forced; the chosen team has a roster from the
  game site (between games the roster for the next game is read live; during a game the copy taken at
  kick-off is used); and the number already entered, if any, is on that roster. Otherwise the number
  pad is shown · — · `refbox/src/app/view_builders/keypad_pages/player_grid.rs:115`,
  `player_grid.rs:394`, size limit `player_grid.rs:89`, roster choice `refbox/src/app/mod.rs:3451`
- **SCR-KEYPAD-04** · Tapping a team button keeps the number, with one exception · The number is
  cleared only when the player grid (SCR-KEYPAD-03) was showing for the old team and the new team has a
  grid without that number. It is kept when the number pad was showing, when the number is on the new
  team's grid, when the new team has no grid (the number pad appears with the number in it), and when the
  team tapped is already chosen. A cleared number is not remembered: going back to the first team does
  not bring it back. A team warning still holds its number (SCR-ADDWARNING-02), and the same rule applies
  to it. Choosing "=" on the Add Foul page always clears the number · Player pages · — ·
  `refbox/src/app/mod.rs:6181`, rule
  `refbox/src/app/view_builders/keypad_pages/player_grid.rs:143`

### Add Score page (scorer entry)

How you reach it: two ways. (1) "SCORE / BLACK" or "SCORE / WHITE" on the Main screen when TRACK CAP
NUMBER `track-cap-number` is on (SCR-MAIN-11): it opens with that team chosen, TEAM SCORE off and no
player. (2) "ADD NEW GOAL" on Score Confirmation (SCR-SCORECONFIRM-08), whatever that setting is: it
opens with nothing chosen: no team, and TEAM SCORE off. Built by
`refbox/src/app/view_builders/keypad_pages/score_add.rs:13`; close handler
`refbox/src/app/mod.rs:6584`. Left panel: the keypad panel (SCR-KEYPAD).

- **SCR-ADDSCORE-01** · "BLACK" `dark-team-name-caps` and "WHITE" `light-team-name-caps` · Choose which
  team scored; the chosen one is highlighted. Opened from Score Confirmation, neither is highlighted
  until one is tapped · Always · — · `refbox/src/app/view_builders/keypad_pages/score_add.rs:42`,
  handler `refbox/src/app/mod.rs:6516`
- **SCR-ADDSCORE-02** · "TEAM / SCORE" `team-score-line-1` + `team-score-line-2` (between the two team
  buttons) · Marks the goal as the team's, with no individual scorer (an unknown scorer, or a penalty
  goal). Turning it on clears any player number and greys the keypad panel; tap again to turn it off and
  choose a player. The panel also stays greyed until a team is chosen · Always. Off when the page
  opens · — ·
  `refbox/src/app/view_builders/keypad_pages/score_add.rs:45`, handler `refbox/src/app/mod.rs:8091`
- **SCR-ADDSCORE-03** · "CANCEL" `cancel` (red) · Closes without adding a goal · Always · Main screen,
  or back to Score Confirmation when opened from there ·
  `refbox/src/app/view_builders/keypad_pages/score_add.rs:55`, target `refbox/src/app/mod.rs:13248`
- **SCR-ADDSCORE-04** · "APPLY" `apply` (green) · Adds the goal for the chosen team and scorer. In
  sudden death the goal ends the game and opens the score confirmation. Opened from Score Confirmation,
  it adds the goal to the score and to the list of goals with its scorer (BEH-SCORE-02) · Greyed until a
  team is chosen and either a player number is chosen or TEAM SCORE is on · Main screen, or Score
  Confirmation in sudden death or when opened from there ·
  `refbox/src/app/view_builders/keypad_pages/score_add.rs:31`, rule `score_add.rs:77`, target
  `refbox/src/app/mod.rs:13248`

### Penalty edit page

How you reach it: from the Penalties screen (SCR-PENALTIES-01, -02, -05): a row to edit an existing
penalty, the empty row or "NEW" for a new one. Built by
`refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:13`; close handler
`refbox/src/app/mod.rs:5643`. Left panel: the keypad panel (SCR-KEYPAD). Changes made here are held on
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
  3v3 "30s" "1m" "3m"; Rugby "2m" "4m" "5m"; then "TD" `total-dismissal` in every mode · Choose the
  penalty length, or total dismissal; the chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:27`, `penalty_edit.rs:118`,
  `penalty_edit.rs:153`
- **SCR-PENALTYEDIT-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Closes without changing the list ·
  Always pressable. On an existing penalty it reads BACK while the team, player number, length and
  infraction are all as they were when the page opened, CANCEL once any differs. It always reads CANCEL
  on a new penalty and on one marked deleted · Penalties screen ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:77`, what it opened with
  `refbox/src/app/mod.rs:6094`
- **SCR-PENALTYEDIT-05** · "DELETE" `delete` (orange) · Marks the penalty for deletion · Only when
  editing an existing penalty (not for a new one) · Penalties screen ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:86`
- **SCR-PENALTYEDIT-06** · "DONE" `done` or "APPLY" `apply` (green) · APPLY adds the new penalty, or saves
  the edit, to the list; on a penalty marked deleted it brings the penalty back as an edit. DONE only
  closes the page, as BACK does: the row keeps its colour and any earlier unsaved edit · Reads DONE while
  SCR-PENALTYEDIT-04 reads BACK, APPLY otherwise. APPLY is greyed until a player number is chosen; nothing
  else is required. DONE is always pressable · Penalties screen ·
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:97`, rule `penalty_edit.rs:195`

### Team Timeouts page

How you reach it: the team timeouts tile on the Game Options page (SCR-GAMEOPTS). Changes go back to that
page and are saved by its APPLY. No title. Built by
`refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:16`; drawn without the keypad panel at
`refbox/src/app/view_builders/keypad_pages/mod.rs:68`; reached from
`refbox/src/app/view_builders/configuration.rs:1195`. Shows the time banner and the timeout ribbon.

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
- **SCR-TEAMTIMEOUTS-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping the
  choices · Always pressable. Reads CANCEL once the count, the period or the length differs from when the
  page opened, BACK otherwise · Game Options page (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:156`, return
  `refbox/src/app/mod.rs:7431`
- **SCR-TEAMTIMEOUTS-05** · "DONE" `done` or "APPLY" `apply` (green) · Returns and keeps the choices for
  the Game Options page; changes already held there stay held · Always pressable. Reads APPLY once the
  count, the period or the length differs from when the page opened, DONE otherwise · Game Options page
  (SCR-GAMEOPTS) · `refbox/src/app/view_builders/keypad_pages/team_timeout_edit.rs:161`, rule
  `team_timeout_edit.rs:176`

### Game Number page

How you reach it: the game tile on the Game Options page (SCR-GAMEOPTS), when the game source is MANUAL.
Changes go back to that page and are saved by its APPLY. No title. Built by
`refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:23`; reached from
`refbox/src/app/view_builders/configuration.rs:765`. Left panel: the keypad panel (SCR-KEYPAD) with
"GAME / NUMBER:" `game-number`.

- **SCR-GAMENUMBER-01** · "1 COURT", "2 COURTS", "3 COURTS", "4 COURTS" `court-count` · Choose how many
  courts the event runs on (in MANUAL the game number advances by this many after each game); the
  chosen one is highlighted · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:28`, meaning
  `refbox/src/config.rs:437`
- **SCR-GAMENUMBER-02** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping the changes ·
  Always pressable. Reads CANCEL once the number or the court count differs from when the page opened,
  BACK otherwise. A page that opened with no game number shows "-", and reads BACK while that is
  unchanged · Game Options page (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:62`, return `refbox/src/app/mod.rs:7428`
- **SCR-GAMENUMBER-03** · "DONE" `done` or "APPLY" `apply` (green) · APPLY returns and keeps the number and
  court count for the Game Options page; a number that was missing and is still missing stays blank. DONE
  only closes the page, as BACK does · Reads APPLY once the number or the court count differs from when the
  page opened, DONE otherwise. APPLY is greyed while a number the page opened with has been cleared to "-"
  (or typed as 0) · Game Options page (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/keypad_pages/game_number_edit.rs:66`, rules `game_number_edit.rs:86`,
  `game_number_edit.rs:98`, number kept `refbox/src/app/mod.rs:1122`

### Sudden Death page

How you reach it: the SUDDEN DEATH tile on the Game Options page (SCR-GAMEOPTS). Choices go back to that
page and are saved by its APPLY. No title. Built by
`refbox/src/app/view_builders/sudden_death_edit.rs:125`; reached from
`refbox/src/app/view_builders/configuration.rs:1053`; opened at `refbox/src/app/mod.rs:6959`. Shows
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
  under SET) · Game Options page (SCR-GAMEOPTS) · `refbox/src/app/view_builders/sudden_death_edit.rs:189`,
  return `refbox/src/app/mod.rs:7117`
- **SCR-SUDDENDEATH-05** · "DONE" `done` or "APPLY" `apply` (green) · APPLY returns and keeps the choices
  for the Game Options page. DONE only closes the page, as BACK does · Reads APPLY once anything differs
  from when the page opened (the time counts only under SET), DONE otherwise. APPLY is greyed while SET
  with 0:00 is chosen and sudden death is YES · Game Options page (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/sudden_death_edit.rs:200`, rules `sudden_death_edit.rs:45`,
  `sudden_death_edit.rs:61`

### Confirmation page

How you reach it: it is raised by an action that needs a decision, mostly a settings APPLY (the Settings pages)
and RESTART on the Game Information screen. It shows one message and one to four buttons; which ones
depend on what raised it. No title. Built by `refbox/src/app/view_builders/confirmation.rs:12`;
choices handled at `refbox/src/app/mod.rs:7619`. Shows the time banner (locked) and the timeout ribbon.
The button labels used across the variants are: "GO BACK TO EDITOR" `go-back-to-editor`, "DISCARD
CHANGES" `discard-changes`, "END CURRENT GAME AND APPLY CHANGES" `end-current-game-and-apply-changes`,
"END CURRENT GAME AND APPLY CHANGE" `end-current-game-and-apply-change`, "KEEP CURRENT GAME AND APPLY
CHANGE" `keep-current-game-and-apply-change`, "OK" `ok`, "CANCEL" `cancel`, "RESTART TO APPLY"
`restart-to-apply`, "SWITCH AND CLEAR SELECTION" `switch-and-clear-selection`, "GO BACK" `go-back`,
"RESTART GAME" `restart-game`, "SEE QUEUED RESULTS" `see-queued-results`, "SWITCH ANYWAY"
`switch-anyway`.

"Go back" options on the settings variants return to the Game Options page (SCR-GAMEOPTS) unless stated.

- **SCR-CONFIRM-01** · "The game configuration can not be changed while a game is in progress."
  `game-configuration-can-not-be-changed` · Buttons: GO BACK TO EDITOR, DISCARD CHANGES, END CURRENT
  GAME AND APPLY CHANGES · Raised by the Game Options page APPLY when game settings change during a game · GO
  BACK TO EDITOR: Game Options page. DISCARD CHANGES: Settings main page. END CURRENT GAME AND
  APPLY CHANGES: Settings main page · `refbox/src/app/view_builders/confirmation.rs:25`, raised
  `refbox/src/app/mod.rs:3852`, choices `refbox/src/app/mod.rs:3983`, END landing
  `refbox/src/app/mod.rs:4111`
- **SCR-CONFIRM-02** · "How would you like to apply this game number change?"
  `apply-this-game-number-change` · Buttons: GO BACK TO EDITOR, DISCARD CHANGES, KEEP CURRENT GAME AND
  APPLY CHANGE, END CURRENT GAME AND APPLY CHANGE · Raised by the Game Options page APPLY when the game number
  changes during a game · GO BACK TO EDITOR: Game Options page. DISCARD CHANGES: Settings main page.
  KEEP CURRENT GAME AND APPLY CHANGE and END CURRENT GAME AND APPLY CHANGE: Settings main page ·
  `refbox/src/app/view_builders/confirmation.rs:28`, raised `refbox/src/app/mod.rs:3918`, landings
  `refbox/src/app/mod.rs:4111`, `refbox/src/app/mod.rs:4158`
- **SCR-CONFIRM-03** · An error message (English text, not from the translation file) · Button: OK ·
  Raised after APPLY on the penalty, warning or foul list when applying the changes failed part-way: the
  message says some of the changes may have been applied. A penalty list with more than 8 penalties does
  not raise it (BEH-PENALTY-06) · OK: Main screen · `refbox/src/app/view_builders/confirmation.rs:29`, raised
  `refbox/src/app/mod.rs:5557`, `mod.rs:5579`, `mod.rs:5601`, OK `refbox/src/app/mod.rs:7763`, part-way
  text `refbox/src/app/mod.rs:5548`
- **SCR-CONFIRM-04** · "When { UWH or UWR } PORTAL is enabled, all fields must be filled out."
  `portal-enabled` · Buttons: GO BACK TO EDITOR, DISCARD CHANGES · Raised by the Game Options page APPLY when
  the Portal is on but the event, court or game is not all chosen · As SCR-CONFIRM-01 ·
  `refbox/src/app/view_builders/confirmation.rs:30`, raised `refbox/src/app/mod.rs:3790`
- **SCR-CONFIRM-05** · "Invalid code entered. / Please try again." `uwhportal-token-invalid-code`, or
  "The connection is not expecting communication. / Please try again."
  `uwhportal-token-no-pending-link` · Button: OK · Raised when linking to the game site fails with that
  reply, only if Settings is still open when the reply arrives (otherwise nothing is shown and a log line
  records it) · OK: Portal login page (SCR-PORTALLOGIN) · `refbox/src/app/view_builders/confirmation.rs:33`,
  raised `refbox/src/app/mod.rs:8604`, Settings check `refbox/src/app/mod.rs:8607`, OK
  `refbox/src/app/mod.rs:7802`
- **SCR-CONFIRM-06** · "The site sent an access key this refbox cannot use. / Ask the site for the key
  again." `uwhportal-token-unusable-key` · Button: OK · Raised when the site's access key cannot be
  used, only if Settings is still open when the reply arrives (otherwise nothing is shown and a log line
  records it) · OK: Portal login page (SCR-PORTALLOGIN) · `refbox/src/app/view_builders/confirmation.rs:40`,
  raised `refbox/src/app/mod.rs:8528`, Settings check `refbox/src/app/mod.rs:8607`, OK
  `refbox/src/app/mod.rs:7802`
- **SCR-CONFIRM-07** · "Switching to manual will clear the loaded schedule and reset the time before the
  next game. A game is in progress." `apply-switch-to-manual` · Buttons: GO BACK TO EDITOR, DISCARD
  CHANGES, KEEP CURRENT GAME AND APPLY CHANGE, END CURRENT GAME AND APPLY CHANGE · Raised by the Game Options
  page APPLY when the Portal is turned off during a game · GO BACK TO EDITOR: Game Options page.
  DISCARD CHANGES, KEEP CURRENT GAME AND APPLY CHANGE and END CURRENT GAME AND APPLY CHANGE: Settings main
  page · `refbox/src/app/view_builders/confirmation.rs:41`, raised `refbox/src/app/mod.rs:3802`,
  landings `refbox/src/app/mod.rs:4357`, `mod.rs:4382`, `mod.rs:4386`, `mod.rs:4388`
- **SCR-CONFIRM-08** · "Changing the app mode will disable the link to { UWH } Portal and you must
  re-connect to { UWR } Portal." `mode-switch-portal-tenant`, or, when the source is a custom site,
  "Changing the app mode needs a restart. Your custom site stays connected." `mode-switch-custom-site` ·
  Buttons: CANCEL (red), RESTART TO APPLY (blue) · Raised by the App Options page APPLY when the mode changes
  between Hockey and Rugby, or to Beep Test (not between Hockey 6v6 and 3v3). Into Beep Test, when the
  source is not a custom site, the message is "Changing the app mode will disable the link to { UWH or
  UWR } Portal." `mode-switch-into-beep-test`. Leaving Beep Test never raises it: RESTART TO APPLY on the
  Beep Test settings page restarts at once · CANCEL: App Options page. RESTART TO APPLY: restarts the
  app · `refbox/src/app/view_builders/confirmation.rs:46`, raised `refbox/src/app/mod.rs:3573`
  (`crosses_portal`, `refbox/src/app/view_builders/shared_elements.rs:459`), CANCEL landing
  `refbox/src/app/mod.rs:4020`
- **SCR-CONFIRM-09** · "The game source can not be changed while a game is in progress."
  `source-locked-game` · Button: GO BACK TO EDITOR · Raised when an APPLY or source tap would change the
  site during a game · The settings page it came from, with your unsaved changes kept ·
  `refbox/src/app/view_builders/confirmation.rs:57`, return `refbox/src/app/mod.rs:7624`
- **SCR-CONFIRM-10** · "Game results are still waiting to be sent. If you switch now, they will be
  discarded and lost." `results-waiting-switch` · Buttons: GO BACK, SEE QUEUED RESULTS, SWITCH ANYWAY ·
  Raised when a source switch would leave results waiting to be sent · SEE QUEUED RESULTS: Portal detail
  page (SCR-PORTALDETAIL). GO BACK: the settings page it came from, with your unsaved changes kept. SWITCH
  ANYWAY: checks again first; if a game has started, SCR-CONFIRM-09. Otherwise it discards the waiting
  results, then: after a source button tap, Game Options page with the switch made; after an APPLY,
  back to that settings page and the APPLY runs again, which may raise its own confirmation. If the
  results cannot be discarded, nothing changes and the page stays ·
  `refbox/src/app/view_builders/confirmation.rs:58`, choices `refbox/src/app/mod.rs:2724`, re-check
  `refbox/src/app/mod.rs:2755`, discard failure `refbox/src/app/mod.rs:2763`, tap
  `refbox/src/app/mod.rs:2770`, apply `refbox/src/app/mod.rs:2775`, GO BACK `refbox/src/app/mod.rs:2787`
- **SCR-CONFIRM-11** · "You can not connect to the game source while a game is in progress."
  `link-locked-game` · Button: GO BACK TO EDITOR · Raised when linking is tried during a game · Game Options
  page · `refbox/src/app/view_builders/confirmation.rs:59`, return `refbox/src/app/mod.rs:7645`
- **SCR-CONFIRM-12** · "Switching to { source } will clear the event, court and game you have
  selected." `source-switch-clears-selection`, where { source } is "UWH PORTAL" / "UWR PORTAL"
  `source-portal` or "CUSTOM" `source-custom` (`manual-games` "MANUAL GAMES:" exists in the same
  helper but is never a switch target) · Buttons: GO BACK TO EDITOR, SWITCH AND CLEAR SELECTION ·
  Raised by a source button tap that would clear a fully linked game · GO BACK TO EDITOR: Game Options
  page. SWITCH AND CLEAR SELECTION: Game Options page after switching, or SCR-CONFIRM-09 / -10
  if a game or waiting results block it · `refbox/src/app/view_builders/confirmation.rs:60`, names
  `refbox/src/app/view_builders/shared_elements.rs:468`, choices `refbox/src/app/mod.rs:7657`
- **SCR-CONFIRM-13** · "Restart this game? The score, fouls and penalties will be lost and nothing is
  sent to the Portal." `restart-game-confirm` · Buttons: GO BACK (green), RESTART GAME (red) · Raised by
  RESTART on the Game Information screen · GO BACK: Game Information. RESTART GAME: Main screen, on
  every path, including the ones where the restart is not carried out (for example when the game
  source is no longer remote) · `refbox/src/app/view_builders/confirmation.rs:64`, choices
  `refbox/src/app/mod.rs:7730`, landings `refbox/src/app/mod.rs:2127`, `mod.rs:2140`, `mod.rs:2167`,
  `mod.rs:2179`, `mod.rs:2193`
- **SCR-CONFIRM-14** · "This can not be done while a game is in progress." `restart-locked-game` ·
  Button: OK (green) · Raised during a game (any period except between games) by anything that would
  restart the app: LANGUAGE on the Settings main page, or the restart button on the Language page (RESTART
  TO APPLY, in the new language) when the new language needs a different font; APP MODE on App Options (every tap, whichever mode it would move to); RESTART TO
  APPLY on SCR-CONFIRM-08, during a game; Install or Revert on the Updates
  page; the power button on the Settings main page, and SHUT DOWN, RESTART PI or RESTART REFBOX on the
  Power page (if a game started while the page was open); and a downloaded update that has finished checking after a game started (it is dropped, nothing
  is swapped in). A refusal: nothing is changed · OK: the page it came from (Settings main page, Language
  page or App Options, with unsaved changes kept; App Options for every update refusal; the Settings main
  page for every power refusal); when Settings is not open (an update refused from the startup rollback
  notice), the Main screen, or the Beep Test screen in Beep Test · `refbox/src/app/view_builders/confirmation.rs:65`,
  rule `refbox/src/app/mod.rs:1071`, OK `refbox/src/app/mod.rs:7756`

### Power page `[hardware]`

How you reach it: the power icon button on the Settings main page (SCR-SETTINGS), which is shown only on a
Raspberry Pi (or with the `--force-power-controls` option, see "Not for operators"). Refused during a game:
the power button and its icon are greyed and a tap opens SCR-CONFIRM-14 instead (OK: the Settings main page). No title.
Built by `refbox/src/app/view_builders/power.rs:7`; entry button
`refbox/src/app/view_builders/configuration.rs:539`, refusal `refbox/src/app/mod.rs:6042`; visibility
`refbox/src/app/mod.rs:4601`. Shows the time banner (locked) and no timeout ribbon. If a game starts
while the page is open (the break clock runs out), SHUT DOWN, RESTART PI and RESTART REFBOX each open
SCR-CONFIRM-14 instead and nothing happens (`refbox/src/app/mod.rs:6056`).

- **SCR-POWER-01** · "SHUT DOWN" `shut-down` (orange) `[hardware]` · Powers the Raspberry Pi off ·
  Always on this page; refused if a game started while the page was open. Off a Pi (forced on) it only
  writes a log line · —, or SCR-CONFIRM-14 · `refbox/src/app/view_builders/power.rs:22`, handler
  `refbox/src/app/mod.rs:6056`
- **SCR-POWER-02** · "RESTART PI" `restart-pi` (yellow) `[hardware]` · Reboots the Raspberry Pi · Always
  on this page; refused if a game started while the page was open. Off a Pi it only writes a log line ·
  —, or SCR-CONFIRM-14 · `refbox/src/app/view_builders/power.rs:26`
- **SCR-POWER-03** · "RESTART REFBOX" `restart-refbox` (blue) · Closes and restarts the refbox app ·
  Always on this page; refused if a game started while the page was open · —, or SCR-CONFIRM-14 ·
  `refbox/src/app/view_builders/power.rs:30`
- **SCR-POWER-04** · "BACK" `back` (red) · Leaves the page · Always · The Settings main page it was
  opened from (the Main screen if no Settings edit is open) · `refbox/src/app/view_builders/power.rs:41`,
  handler `refbox/src/app/mod.rs:6053`

## Group (b): Settings

These pages are reached from "SETTINGS" on the Game Information screen (SCR-GAMEINFO-08) and are used
in Hockey 6v6, Hockey 3v3 and Rugby. Beep Test has its own settings (SCR-BEEPSETTINGS) and never
shows these pages (`refbox/src/app/mod.rs:6903`), except the Updates page as the startup rollback
notice (SCR-UPDATES-06, BEH-MODE-07). Every page in this group shows the time banner (short version, not locked: tapping it opens Time Edit, which returns to the same settings page) and the timeout
ribbon (`refbox/src/app/mod.rs:9748`). None of them has a title unless an item below says so.

**How changes are held.** Opening settings copies the current settings into a working copy
(`refbox/src/app/mod.rs:4493`). A change on a page is held in that copy until the page's own APPLY
saves it; the page's BACK/CANCEL throws it away. Each page compares the working copy against a
snapshot taken when the page was opened (`refbox/src/app/view_builders/configuration.rs:285`,
snapshot `refbox/src/app/mod.rs:4416`): the left footer button reads "BACK" `back` while nothing
differs and "CANCEL" `cancel` once something does
(`refbox/src/app/view_builders/shared_elements.rs:1273`). The green button reads "DONE" `done` while
nothing differs and "APPLY" `apply` once something does. On Game Options, App Options, Display Options,
Sound Options and Language DONE leaves Settings; the first four show a greyed APPLY instead while they
hold a change made earlier and not yet applied. On Site URL and Team Timeouts DONE returns to Game
Options. On the other pages it only closes the page, as BACK does.
After APPLY or CANCEL on a page, the app moves to that page's parent (Game Options, App Options, User
Options and Language go to the Settings main page; Display Options and Sound Options go to User
Options; Buzzer Sound and Remotes go to Sound Options; Site URL goes to Game Options) and takes a new
snapshot there from the settings in use, so a change still held on that parent page keeps counting as
a change (`navigate_to_parent` in `refbox/src/app/mod.rs`). Every APPLY also saves the settings file
(`refbox/src/app/mod.rs:6504`).

### Settings main page

How you reach it: "SETTINGS" on the Game Information screen (SCR-GAMEINFO-08); also APPLY, BACK or
CANCEL on Game Options, App Options, User Options and Language. Built by
`refbox/src/app/view_builders/configuration.rs:493`; opened at `refbox/src/app/mod.rs:6283`.

- **SCR-SETTINGS-01** · "GAME OPTIONS" `game-options` · Opens the game settings · Always · Game Options
  page (SCR-GAMEOPTS) · `refbox/src/app/view_builders/configuration.rs:502`
- **SCR-SETTINGS-02** · "APP OPTIONS" `app-options` · Opens the app settings · Always · App Options page
  (SCR-APPOPTS) · `refbox/src/app/view_builders/configuration.rs:505`
- **SCR-SETTINGS-03** · "USER OPTIONS" `user-options` · Opens the display and sound settings · Always ·
  User Options page (SCR-USEROPTS) · `refbox/src/app/view_builders/configuration.rs:513`
- **SCR-SETTINGS-04** · "LANGUAGE" `language` · Opens the language picker · Always pressable; faded
  during a game, when a tap opens SCR-CONFIRM-14 instead · Language page (SCR-LANGUAGE), or
  SCR-CONFIRM-14 · `refbox/src/app/view_builders/configuration.rs:521`, refusal
  `refbox/src/app/mod.rs:6349`
- **SCR-SETTINGS-05** · Power button (blue, a power icon, no text) `[hardware]` · Opens the Power page ·
  Shown only on a Raspberry Pi, or with the `--force-power-controls` option (see "Not for operators");
  otherwise the slot is empty. When shown, always pressable; faded (button and icon greyed) during a game, when a tap opens
  SCR-CONFIRM-14 instead · Power page (SCR-POWER), or SCR-CONFIRM-14 ·
  `refbox/src/app/view_builders/configuration.rs:539`, refusal `refbox/src/app/mod.rs:6042`, visibility
  `refbox/src/app/mod.rs:4601`
- **SCR-SETTINGS-06** · "BACK" `back` (red) · Leaves settings. Anything still held on a page and not
  applied is dropped · Always · Main screen · `refbox/src/app/view_builders/configuration.rs:558`,
  handler `refbox/src/app/mod.rs:6897`

### Game Options page

How you reach it: "GAME OPTIONS" on the Settings main page (SCR-SETTINGS-01); tapping the game
information table on the Game Information screen (SCR-GAMEINFO-02) opens it directly; also reached
from the Portal detail page (SCR-PORTALDETAIL) and on return from its own sub-pages. Built by
`refbox/src/app/view_builders/configuration.rs:699`.

The page has two layouts, chosen by the game source held on the page (what MANUAL GAMES shows, which
can differ from the source in use until APPLY): the **manual layout** when it is MANUAL, the **remote
layout** when it is the Portal or a custom site. Both share MANUAL GAMES at top left and the footer.

- **SCR-GAMEOPTS-01** · "MANUAL GAMES:" `manual-games` with "YES" `yes` or "NO" `no` · Shows whether
  games are entered by hand. On YES, tapping it holds the remote source last applied (the Portal or
  the custom site) and the page changes to the remote layout; when that source is the Portal, the
  Portal event list is fetched again. On NO, tapping it holds MANUAL and clears the held event, court
  and schedule; the held game number goes blank, or back to the number in use when MANUAL is still the
  source in use. Either way nothing is saved until APPLY · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:860`, handler `refbox/src/app/mod.rs:8112`

Manual layout (four rows of three tiles):

- **SCR-GAMEOPTS-02** · "OVERTIME ALLOWED:" `overtime-allowed` with YES / NO · Turns overtime on or off
  · Manual layout · — · `refbox/src/app/view_builders/configuration.rs:1038`, handler
  `refbox/src/app/mod.rs:7340`
- **SCR-GAMEOPTS-03** · "SUDDEN DEATH ALLOWED:" `sudden-death-allowed` with "NO", "YES", or "MAX"
  `sd-max` over the maximum time · Opens the sudden death page. "YES" means sudden death with no
  maximum; a stored maximum of 0:00 also shows "YES" · Manual layout · Sudden Death page
  (SCR-SUDDENDEATH) · `refbox/src/app/view_builders/configuration.rs:1049`, maximum rule
  `uwh-common/src/config.rs:228`
- **SCR-GAMEOPTS-04** · "HALF LENGTH:" `half-length-full`, or "GAME LENGTH:" `game-length` when the game
  is one period, with the time · Opens the length editor for it · Manual layout. Always pressable.
  Turns red when the length is below 1 second (0:00) · Length editor (SCR-LENGTHEDIT) ·
  `refbox/src/app/view_builders/configuration.rs:1068`, red rule `configuration.rs:2038`
- **SCR-GAMEOPTS-05** · "PRE OT BREAK LENGTH:" `pre-ot-break-length` with the time · Opens the length
  editor · Manual layout. Greyed unless OVERTIME ALLOWED is YES. Red when it is 0:00 while overtime is
  YES · Length editor (SCR-LENGTHEDIT) · `refbox/src/app/view_builders/configuration.rs:1079`
- **SCR-GAMEOPTS-06** · "PRE SD BREAK LENGTH:" `pre-sd-break-length` with the time · Opens the length
  editor · Manual layout. Greyed unless sudden death is allowed. Red when it is 0:00 while sudden
  death is allowed · Length editor (SCR-LENGTHEDIT) ·
  `refbox/src/app/view_builders/configuration.rs:1090`
- **SCR-GAMEOPTS-07** · "HALF TIME LENGTH:" `half-time-length` with the time · Opens the length editor ·
  Manual layout. Greyed when the game is one period. Red when it is 0:00 in a two-half game · Length
  editor (SCR-LENGTHEDIT) · `refbox/src/app/view_builders/configuration.rs:1107`
- **SCR-GAMEOPTS-08** · "OT HALF LENGTH:" `ot-half-length` with the time · Opens the length editor ·
  Manual layout. Greyed unless OVERTIME ALLOWED is YES. Red when it is 0:00 while overtime is YES ·
  Length editor (SCR-LENGTHEDIT) · `refbox/src/app/view_builders/configuration.rs:1118`
- **SCR-GAMEOPTS-09** · "MINIMUM BRK BTWN GAMES:" `minimum-brk-btwn-games` with the time · Opens the
  length editor · Manual layout. Always pressable. Red when it is 0:00 · Length editor (SCR-LENGTHEDIT)
  · `refbox/src/app/view_builders/configuration.rs:1129`
- **SCR-GAMEOPTS-10** · "TEAM TIMEOUTS:" `team-timeouts-label` with "0", or the number followed by
  "/HALF" or "/GAME" (`half`, `game`) over the timeout length, for example "1/HALF" over "1:00" · Opens
  the team timeouts page · Manual layout. Always pressable · Team Timeouts page (SCR-TEAMTIMEOUTS) ·
  `refbox/src/app/view_builders/configuration.rs:1193`
- **SCR-GAMEOPTS-11** · "OT HALF TIME LENGTH" `ot-half-time-length` (no colon in the en-US text) with
  the time · Opens the length editor · Manual layout. Greyed unless OVERTIME ALLOWED is YES. Red when
  it is 0:00 while overtime is YES · Length editor (SCR-LENGTHEDIT) ·
  `refbox/src/app/view_builders/configuration.rs:1162`
- **SCR-GAMEOPTS-12** · "GAME BLOCK:" `game-block-full` with the time · Opens the length editor. The
  game block is the time from the start of one game to the start of the next. The tile is red when the
  block is shorter than the playing time (two halves plus half time, or the one period) plus the
  minimum break; yellow when the time to spare beyond that is no more than the total team-timeout
  time both teams could take; grey otherwise. 0:00 is caught by the red rule, not the 1-second rule ·
  Manual layout. Always pressable · Length editor (SCR-LENGTHEDIT) ·
  `refbox/src/app/view_builders/configuration.rs:1176`, rule `configuration.rs:681`, minimum and
  allotment `uwh-common/src/config.rs:210`, `uwh-common/src/config.rs:215`

Remote layout (a row of source buttons, then three full-width rows):

- **SCR-GAMEOPTS-13** · Source buttons beside MANUAL GAMES: "UWH PORTAL" or "UWR PORTAL" `source-portal`
  ("UWH" in Hockey 6v6 and 3v3, "UWR" in Rugby), and "CUSTOM" `source-custom` · The held source is
  highlighted. Tapping one switches the refbox to that source at once, with no APPLY: the source is
  saved, the app starts talking to that site, the linked event, court, schedule and rosters are
  cleared, the between-games clock and next game number are reset, and the Portal event list is
  fetched (Portal) or the custom site's event is taken from its saved address (custom). CANCEL on
  this page does not undo it. Tapping the source already saved (not merely held) does nothing.
  Before switching, the app stops instead when: a game is in progress (SCR-CONFIRM-09); game results
  are waiting to be sent (SCR-CONFIRM-10); the held event, court and game are all chosen
  (SCR-CONFIRM-12) · Remote layout · Stays on Game Options, or the confirmation named ·
  `refbox/src/app/view_builders/configuration.rs:964`, `configuration.rs:975`, handler
  `refbox/src/app/mod.rs:7447`, order of checks `refbox/src/app/mod.rs:1275`, switch
  `refbox/src/app/mod.rs:3033`, CANCEL baseline `refbox/src/app/mod.rs:3167`
- **SCR-GAMEOPTS-14** · "EVENT:" `event` with the event's name, "None Selected" `none-selected`, or
  "Loading..." `loading`, or "No Connection" `no-connection` · Opens the event list · Remote layout,
  Portal held (a custom site shows SITE here instead). Until the Portal event list has arrived it reads
  "Loading...", or "No Connection" once an attempt could not reach the Portal. The list is asked for
  again by itself until it arrives (BEH-PORTAL-05), with the label left as it is meanwhile; opening this
  page, or tapping the row while it reads "No Connection", asks at once and reads "Loading..." until
  that attempt ends. Greyed while it reads "Loading...". A list already loaded does not change this: when
  a key check cannot reach the Portal, EVENT reads "No Connection" until the list has loaded again; the
  held event, court and game stay selected, and COURT and GAME stay usable · Select
  list, events (SCR-PICKLIST) · `refbox/src/app/view_builders/configuration.rs:1023`, label
  `configuration.rs:836`, press `configuration.rs:848`
- **SCR-GAMEOPTS-15** · "SITE:" `custom-site` with the custom site address as last applied, shown in
  full (including any user name or password typed into it), or "None Provided" `none-provided` ·
  Opens the address editor. An address being typed but not yet applied is not shown here · Remote
  layout, custom site held, in place of EVENT. Always pressable · Site URL page (SCR-SITEURL) ·
  `refbox/src/app/view_builders/configuration.rs:1012`
- **SCR-GAMEOPTS-16** · "ACCESS TOKEN:" `access-token` with a status box: "Connected"
  `access-token-connected` (green), "Tap to Connect" `access-token-tap-to-connect` (red),
  "Checking..." `access-token-checking` (grey), or "No Connection" `no-connection` (grey)
  · Shows whether the refbox holds a working access key for the held event; tapping opens the login
  page to enter a code. Red means the site rejected the key (any error answer counts, a server error
  included) or no key is held, and also greys COURT and GAME. "No Connection" means the site could not
  be reached, so nothing is known about the key: COURT and GAME stay usable, and the key is checked
  again 15 seconds after each failed check ended while this page is open, with the label left as it is
  meanwhile. After a login that brings no key, and after CANCEL brings back another event, the box is
  checked afresh for the event shown. On the Portal the key is checked only once the event list has
  arrived, at first and after every lost connection: until then the box reads "Checking...", or "No Connection" when EVENT does, and cannot be
  pressed ·
  Remote layout. Pressable, and showing a status, only when an event is held;
  otherwise the box is blank and greyed. Tapping during a game opens SCR-CONFIRM-11 instead ·
  Portal login page (SCR-PORTALLOGIN), or SCR-CONFIRM-11 · `refbox/src/app/view_builders/configuration.rs:894`,
  `configuration.rs:908`, `configuration.rs:933`, game check `refbox/src/app/mod.rs:5840`
- **SCR-GAMEOPTS-17** · "COURT:" `court` with the court name, "None Selected", "Loading..." (the
  event's courts have not arrived), "No Connection" `no-connection` (they have not, because the site
  could not be reached), or blank (no event held, or the event is not from the held source)
  · Opens the court list · Remote layout. Pressable only when the event has more than one court and
  the access key is not rejected. An event with a single court has it chosen automatically and the
  tile is greyed while showing it · Select list, courts (SCR-PICKLIST) ·
  `refbox/src/app/view_builders/configuration.rs:1026`, label `configuration.rs:852`, press
  `configuration.rs:874`, automatic court `refbox/src/app/mod.rs:7203`

Footer (both layouts):

- **SCR-GAMEOPTS-18** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away everything held on this
  page and leaves · Always pressable. Reads CANCEL once anything on the page differs from when it was
  opened: a game setting, the game number, the court count, the source, the event, the court or the
  schedule · Settings main page · `refbox/src/app/view_builders/configuration.rs:1214`, rule
  `configuration.rs:295`, handler `refbox/src/app/mod.rs:6512`
- **SCR-GAMEOPTS-19** · "GAME:" `game-select` with a game number · Manual layout: shows the number held
  on the page (when opened, and again once a switch to MANUAL is applied: the next game's number
  between games, the current game's during a game; blank after switching from a remote source in use
  to MANUAL, until a number is typed or APPLY is pressed) and opens the game number page. Remote
  layout: shows the held game's number; "None Selected" (in smaller text) when that number is not a
  game on the held court; "Loading..." while the schedule has not arrived, or "No Connection"
  `no-connection` when that is because the site could not be reached; blank when no event and court
  are held or the event is not from the held source;
  it opens the game list · Manual layout: always pressable. Remote layout: pressable only when the
  access key is not rejected, the held event belongs to the held source, and the event, court and
  schedule are all present · Game Number page (SCR-GAMENUMBER), or Select list, games (SCR-PICKLIST)
  · `refbox/src/app/view_builders/configuration.rs:1312`, label `configuration.rs:832`, press
  `configuration.rs:801`, starting number `refbox/src/app/mod.rs:4969`
- **SCR-GAMEOPTS-20** · "APPLY" `apply` (green) · Saves the page. Between games: the game settings
  (manual layout) or the chosen game's timing from the schedule (remote layout) take effect for the
  next game, the next game number is set, the court count is saved, and the event and court become
  the linked ones; switching to MANUAL between games also clears the link and restarts the break
  clock, and the next game is the number typed on the page, or game 1 when none was typed. When MANUAL
  was already in use and the number is blank, the number in use is kept. A confirmation opens instead
  when: game settings, the game number or a switch to MANUAL
  change during a game (SCR-CONFIRM-01, -02, -07); the change would move the refbox to another site
  during a game (SCR-CONFIRM-09); results are waiting and the source or site would change
  (SCR-CONFIRM-10) · Greyed until something on the page differs from when it was opened. Also greyed
  while: (remote layout) the event, court and game are not all chosen, the chosen game is not on the
  chosen court, or the event is not from the held source on the site the refbox is talking to;
  (manual layout) GAME BLOCK is red, or any length tile is red · Settings main page, or the
  confirmation named · `refbox/src/app/view_builders/configuration.rs:1329`, rules
  `configuration.rs:208`, `configuration.rs:2220`, handler `refbox/src/app/mod.rs:6994`, commit
  `refbox/src/app/mod.rs:4209`

### Length editor page

How you reach it: any time tile on the Game Options manual layout (SCR-GAMEOPTS-04 to -09, -11, -12).
It opens on the value held on Game Options. Changes go back to Game Options and are saved by its
APPLY. Built by `refbox/src/app/view_builders/configuration.rs:2117`; opened at
`refbox/src/app/mod.rs:6910`.

- **SCR-LENGTHEDIT-01** · "2 HALVES" `two-halves` and "1 PERIOD" `one-period` · Choose a game of two
  halves or one period. The chosen one is blue and does nothing when tapped; tapping the grey one
  switches · Half-length editor only · — · `refbox/src/app/view_builders/configuration.rs:2187`
- **SCR-LENGTHEDIT-02** · Time editor titled with the length being edited: "HALF LEN" `half-length` (or
  "GAME LEN" `game-len` when 1 PERIOD is chosen), "HALF TIME LEN" `half-time-lenght`, "GAME BLOCK"
  `game-block`, "MIN BREAK" `min-break`, "PRE OT BREAK" `pre-ot-break-abreviated`, "OT HALF LEN"
  `ot-half-len`, "OT HLF TM LEN" `ot-half-tm-len`, "PRE SD BREAK" `pre-sd-break`; with "+" and "-"
  for minutes on the left and seconds on the right, and "= 0" `zero` · Changes the length one minute
  or one second at a time, up to 99:59, or sets it to 0:00 · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:2132`, editor
  `refbox/src/app/view_builders/shared_elements.rs:1017`, limits `refbox/src/app/mod.rs:5234`
- **SCR-LENGTHEDIT-03** · Colour of the time · Red when APPLY will refuse it: 0:00 for any length other
  than GAME BLOCK, or a game block that is too short (rule as SCR-GAMEOPTS-12, worked out with the
  value on screen and the 2 HALVES / 1 PERIOD choice). Yellow for a tight game block. Normal
  otherwise · Always · — · `refbox/src/app/view_builders/configuration.rs:1969`,
  `configuration.rs:2154`
- **SCR-LENGTHEDIT-04** · "Too short to fit the game plus the minimum break" `game-block-too-short`
  (red) or "Tight — team timeouts could push games past their slot" `game-block-tight` (yellow) ·
  Explains the game block colour · Game block editor only, when the value is red or yellow · — ·
  `refbox/src/app/view_builders/configuration.rs:2165`
- **SCR-LENGTHEDIT-05** · Removed 2026-12-01 (was the blue "?" that opened the Length help page).
- **SCR-LENGTHEDIT-06** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping the value ·
  Always pressable. Reads CANCEL once the value differs in whole seconds from when the page opened, or
  (half-length editor) the 2 HALVES / 1 PERIOD choice changed · Game Options (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/configuration.rs:2288`, rule `configuration.rs:1886`, return
  `refbox/src/app/mod.rs:7111`
- **SCR-LENGTHEDIT-07** · "DONE" `done` or "APPLY" `apply` (green) · APPLY returns and keeps the value
  (and, on the half-length editor, the halves choice) for Game Options. DONE only closes the page, as BACK
  does · Reads APPLY once the value differs in whole seconds from when the page opened, or the halves
  choice changed, DONE otherwise. APPLY is greyed while the value is red (SCR-LENGTHEDIT-03) · Game
  Options (SCR-GAMEOPTS) · `refbox/src/app/view_builders/configuration.rs:2370`, rules
  `configuration.rs:1959`, `configuration.rs:2061`, handler `refbox/src/app/mod.rs:7306`

### Length help page

Removed 2026-12-01, with the "?" that opened it (SCR-LENGTHEDIT-05).

- **SCR-LENGTHHELP-01** · Removed 2026-12-01 (was the length's title and a one-sentence explanation).
- **SCR-LENGTHHELP-02** · Removed 2026-12-01 (was BACK, returning to the length editor).

### Select list page (event, court or game)

How you reach it: EVENT, COURT or GAME on the Game Options remote layout (SCR-GAMEOPTS-14, -17, -19).
The event and court lists open at the top. The game list opens with the held game in its top row,
worked out from the schedule held on the page, the same one it lists (`refbox/src/app/mod.rs:6992`,
`refbox/src/app/view_builders/list_selector.rs:36`). Where that would leave fewer than four rows on
screen it opens at the last full page instead, so a court with four games or fewer opens at the top;
with no held game on that court it opens at the top (`list_selector.rs:41`). Built by
`refbox/src/app/view_builders/list_selector.rs:45`; opened at `refbox/src/app/mod.rs:6985`.

- **SCR-PICKLIST-01** · Title: "SELECT EVENT" `select-event`, "SELECT COURT" `select-court` or "SELECT
  GAME" `select-game` · Names the list · Always · — ·
  `refbox/src/app/view_builders/list_selector.rs:65`
- **SCR-PICKLIST-02** · Four rows of choices (unused rows blank and not pressable). Events: the Portal's
  events by name, earliest start date first (then earliest end date). Courts: the event's courts in
  the order the site sent them. Games: the games on the held court, in schedule order, each as "{
  number } - { Black team } vs { White team }" (fixed format, not translated); a team name longer than
  15 letters is cut to its first 14 letters followed by "..."; a two-team side shows both names joined
  by " + ", each held to half that limit. A team with an assigned team shows its name from the event's
  team list, or the team's ID when the list does not have it. Otherwise it shows "W_{ game }" or "L_{
  game }" (winner or loser of that game), "Seed { n } of { group }", the site's own placeholder text,
  or "Unknown" (fixed text, not translated); with no team list loaded at all, an assigned team also
  shows "Unknown" · Tapping a row chooses it and returns.
  Choosing an event clears the held court and game, then fetches the event's teams and schedule and
  checks the access key; an event with one court has that court chosen. Choosing a court clears the
  held game · Event list: Portal events only. Every row pressable · Game Options (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/list_selector.rs:112`, sort `list_selector.rs:9`, names
  `refbox/src/app/view_builders/shared_elements.rs:1133`, `shared_elements.rs:1159`, cut
  `shared_elements.rs:1180`, handler
  `refbox/src/app/mod.rs:7149`
- **SCR-PICKLIST-03** · Up and down arrows with a scroll bar (as SCR-PENALTIES-03) · Scroll the list.
  The rows and the arrows start from the same position, so every entry can be reached · Each arrow
  greyed when there is nothing further that way · — ·
  `refbox/src/app/view_builders/shared_elements.rs:47`, shared start
  `refbox/src/app/view_builders/list_selector.rs:169`, handler `refbox/src/app/mod.rs:5513`
- **SCR-PICKLIST-04** · "CANCEL" `cancel` (red) · Returns without choosing · Always (does not change to
  BACK) · Game Options (SCR-GAMEOPTS) · `refbox/src/app/view_builders/list_selector.rs:182`, return
  `refbox/src/app/mod.rs:7136`

### Site URL page

How you reach it: "SITE:" on the Game Options remote layout when a custom site is held
(SCR-GAMEOPTS-15). Built by `refbox/src/app/view_builders/configuration.rs:2550`; opened at
`refbox/src/app/mod.rs:6300`.

Note: changes held on Game Options and not yet applied stay on screen after a visit to this page and
still count as changes: the left button there reads CANCEL, which puts back the settings in use, and
APPLY saves them under its usual conditions. Returning compares the page with the settings in use
(`snapshot_in_use` in `refbox/src/app/mod.rs`).

- **SCR-SITEURL-01** · "SITE URL" `custom-site-url-title` · Page title · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:2573`
- **SCR-SITEURL-02** · Text box, empty hint "https://your-site/api/1234-A" `custom-site-placeholder` ·
  Type the custom site's address. It is the only text box in the app. Typing removes the rejection
  message (SCR-SITEURL-03) · Always · — · `refbox/src/app/view_builders/configuration.rs:2575`,
  handler `refbox/src/app/mod.rs:7394`
- **SCR-SITEURL-03** · "That address is not usable. It must look like: https://your-site/api/1234-A"
  `custom-site-invalid` · Says the address was refused. An address is usable when it starts with
  "http://" or "https://", has a host, and has "/api/" in its path followed by an event ID long enough
  for the app to accept · After APPLY with an unusable address, until the next keystroke · — ·
  `refbox/src/app/view_builders/configuration.rs:2601`, rule `refbox/src/app/custom_site.rs:75`,
  handler `refbox/src/app/mod.rs:6330`
- **SCR-SITEURL-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping what was typed ·
  Always pressable. Reads CANCEL once the address differs from when the page opened, BACK otherwise ·
  Game Options (SCR-GAMEOPTS) · `refbox/src/app/view_builders/configuration.rs:2636`
- **SCR-SITEURL-05** · "DONE" `done` or "APPLY" `apply` (green) · Saves the address and makes the custom site
  the game source at once (without the Game Options APPLY), points the refbox at it, takes the event
  named in the address and fetches its teams and schedule. Re-applying an unchanged address is allowed; it is
  how to reconnect after coming back from MANUAL. DONE only returns to Game Options: the site is
  already in use, so nothing is fetched. Refused, with the page kept: an unusable address
  (SCR-SITEURL-03). A confirmation opens instead when the change would move the refbox to another
  site during a game (SCR-CONFIRM-09) or results are waiting (SCR-CONFIRM-10) · Always pressable. Reads
  DONE while the address is unchanged and that site is already in use, APPLY otherwise: once the address
  is changed, and also with it unchanged when coming back from MANUAL, when no event is held on Game
  Options (after MANUAL GAMES on and off again APPLY does not bring the event back; CANCEL on Game
  Options does), or when the address is unusable · Game Options (SCR-GAMEOPTS), or the confirmation named ·
  `refbox/src/app/view_builders/configuration.rs:2659`, rule `refbox/src/app/mod.rs:1104`, handler
  `refbox/src/app/mod.rs:6598`, `refbox/src/app/mod.rs:6674`, adoption `refbox/src/app/mod.rs:6751`

### App Options page

How you reach it: "APP OPTIONS" on the Settings main page (SCR-SETTINGS-02); also on return from the
countdown page and the Updates page. Built by `refbox/src/app/view_builders/configuration.rs:1263`.

- **SCR-APPOPTS-01** · "APP MODE" `app-mode` with "HOCKEY6V6" `hockey6v6`, "HOCKEY3V3" `hockey3v3`,
  "RUGBY" `rugby` or "BEEP TEST" `beep-test` · Each tap moves to the next mode in that order, wrapping
  round · Always pressable; faded during a game, when every tap opens SCR-CONFIRM-14 and the mode does not
  change · —, or SCR-CONFIRM-14 · `refbox/src/app/view_builders/configuration.rs:1310`, refusal
  `refbox/src/app/mod.rs:7587`, order
  `configuration.rs:254`, names `refbox/src/config.rs:735`
- **SCR-APPOPTS-02** · "CONFIRM SCORE AT GAME END" `confirm-score-at-game-end` with YES / NO · Whether
  the score confirmation opens at the end of the last scheduled period (the second half, the overtime
  second half, or the only period of a one-period game) and when a timed sudden death runs out, whatever
  the score (SCR-SCORECONFIRM) · Always · — · `refbox/src/app/view_builders/configuration.rs:1410`
- **SCR-APPOPTS-03** · "TRACK CAP NUMBER" `track-cap-number` with YES / NO · Whether a goal records the
  scorer's cap number (SCR-MAIN-11). It is also the master switch for FORCE KEYPAD NUMBERS · Always ·
  — · `refbox/src/app/view_builders/configuration.rs:1374`
- **SCR-APPOPTS-04** · "LAST 10 SECONDS COUNTDOWN" `last-10-seconds-countdown` with two lines, "VISUAL:
  { YES/NO }" `countdown-visual-value` and "AUDIO: { YES/NO }" `countdown-audio-value` · Shows the two
  countdown choices and opens the page that sets them · Always · Countdown page (SCR-COUNTDOWN) ·
  `refbox/src/app/view_builders/configuration.rs:1414`
- **SCR-APPOPTS-05** · "FORCE KEYPAD NUMBERS" `force-keypad-numbers` with YES / NO · Whether the number
  pad always replaces the player grid ("keypad forced") · Always shown. Shows the value in force, not
  the stored one: YES whenever TRACK CAP NUMBER is NO, and then greyed (the stored choice is kept for
  when TRACK CAP NUMBER is turned back on) · — · `refbox/src/app/view_builders/configuration.rs:1335`,
  rule `refbox/src/config.rs:507`
- **SCR-APPOPTS-06** · "SHOW BEHIND TIME/DELAY" `show-behind-schedule-time` with YES / NO · Whether the
  Main screen shows how far behind schedule play is (SCR-BANNER-05) · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:1343`
- **SCR-APPOPTS-07** · "TRACK FOULS AND WARNINGS" `track-fouls-and-warnings` with YES / NO · Whether
  fouls and warnings are recorded ("fouls tracked") · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:1356`
- **SCR-APPOPTS-08** · "LIVE UPDATES" `live-updates` with YES / NO · Whether the game is sent to the
  Portal live as it is played. YES by default · Always shown. Shows the value in force: NO and greyed
  unless the APP MODE on the page is Hockey 6v6 or Hockey 3v3 and the game source in use is the Portal
  (MANUAL and custom sites never send live updates; the stored choice is kept) · — ·
  `refbox/src/app/view_builders/configuration.rs:1364`, rule `configuration.rs:1392`,
  `refbox/src/config.rs:519`
- **SCR-APPOPTS-09** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away the page's held changes,
  including any made on the countdown page · Always pressable. Reads CANCEL once APP MODE, any switch
  or either countdown choice differs from when the page opened · Settings main page ·
  `refbox/src/app/view_builders/configuration.rs:588`, rule `configuration.rs:315`
- **SCR-APPOPTS-10** · "CHECK VERSION" `check-version` (blue) · Opens the
  Updates page. Held changes on this page are kept and are still there on return · Always pressable;
  while a game is in progress the Updates page's Install and Revert are refused · Updates page (SCR-UPDATES) ·
  `refbox/src/app/view_builders/configuration.rs:613`, handler `refbox/src/app/mod.rs:6573`
- **SCR-APPOPTS-11** · "APPLY" `apply` (green) · Saves the page. Checked in this order: (1) on the Portal
  source, a change that moves between the UWH and UWR portals (Rugby to or from any other mode; Beep
  Test uses the UWH portal's address) moves the refbox to the other portal's site, which is
  refused during a game (SCR-CONFIRM-09) and warned about when results are waiting (SCR-CONFIRM-10);
  (2) a change between Hockey and Rugby, or to Beep Test, opens SCR-CONFIRM-08 and nothing is
  saved unless RESTART TO APPLY is chosen; (3) otherwise everything is saved at once, a change
  between Hockey 6v6 and Hockey 3v3 included, even during a game · Greyed until something differs ·
  Settings main page, or the confirmation named · `refbox/src/app/view_builders/configuration.rs:593`,
  handler `refbox/src/app/mod.rs:6344`, `refbox/src/app/mod.rs:6361`, portal addresses
  `refbox/src/app/mod.rs:1353`, commit
  `refbox/src/app/mod.rs:3553`

### Countdown page

How you reach it: the LAST 10 SECONDS COUNTDOWN tile on App Options (SCR-APPOPTS-04). It opens on the
values held on App Options; its choices go back there and are saved by that page's APPLY. Built by
`refbox/src/app/view_builders/configuration.rs:2367`; opened at `refbox/src/app/mod.rs:6948`.

- **SCR-COUNTDOWN-01** · "LAST 10 SECONDS COUNTDOWN" `last-10-seconds-countdown-title` · Page title ·
  Always · — · `refbox/src/app/view_builders/configuration.rs:2389`
- **SCR-COUNTDOWN-02** · "VISUAL COUNTDOWN" `show-countdown-for-last-10-seconds` with "YES" `yes` and
  "NO" `no` · With NO, during the last 10 seconds (below 10) of a break before play (between games,
  half time, pre-overtime break, overtime half time, pre-sudden-death break), the scoreboard data sent
  out in binary form, which the LED panel uses, shows the length of the coming period instead of the
  countdown (0:00 before a sudden death with no maximum). The refbox's own screen and the JSON feed
  keep counting. The display windows (OPEN NEW DISPLAY) read the same binary data, so they show the
  coming period length too. The chosen button is blue and does nothing when tapped; tapping the grey one switches
  · Always · — · `refbox/src/app/view_builders/configuration.rs:2392`, effect
  `refbox/src/app/update_sender.rs:504`, display windows `refbox/src/main.rs:473`,
  `refbox/src/sim_app/mod.rs:278`
- **SCR-COUNTDOWN-03** · "AUDIBLE COUNTDOWN" `audible-countdown-for-last-10-seconds` with YES / NO · With
  YES, a beep plays at each second from 10 down to 1 in a break before play (same breaks as above),
  when no timeout is running · Always · — · `refbox/src/app/view_builders/configuration.rs:2397`, rule
  `refbox/src/app/mod.rs:1612`, `refbox/src/app/mod.rs:2269`
- **SCR-COUNTDOWN-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping the choices
  · Always pressable. Reads CANCEL once either choice differs from what App Options holds · App Options
  (SCR-APPOPTS) · `refbox/src/app/view_builders/configuration.rs:2404`, rule `configuration.rs:2307`
- **SCR-COUNTDOWN-05** · "DONE" `done` or "APPLY" `apply` (green) · APPLY returns and keeps the choices
  for App Options. DONE only closes the page, as BACK does · Always pressable. Reads APPLY once either
  choice differs from what App Options holds, DONE otherwise · App Options (SCR-APPOPTS) ·
  `refbox/src/app/view_builders/configuration.rs:2489`, rule `configuration.rs:2382`, handler
  `refbox/src/app/mod.rs:7383`, return `refbox/src/app/mod.rs:7427`

### Updates page

How you reach it: "CHECK VERSION" on App Options (SCR-APPOPTS-10). It also opens by itself when the app
starts after it has put back the previous version because a newly installed update did not start
correctly. Built by `refbox/src/app/view_builders/configuration.rs:2723`; opened at
`refbox/src/app/mod.rs:6517`, startup `refbox/src/app/mod.rs:4816`.

The page has two forms. The **full form** is shown only on the build that can update itself, the
64-bit ARM Linux build used on the Raspberry Pi (`refbox/src/updater/release.rs:25`). Every other
build shows the **reduced form**: the current version, the rollback notice when there is one, and
BACK (`refbox/src/app/view_builders/configuration.rs:2773`).

- **SCR-UPDATES-01** · "Current version" `updates-current-version` with the app's version number ·
  Shows the version running; not pressable · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:2757`
- **SCR-UPDATES-02** · "Check for Updates" `updates-check-for-updates` (yellow) `[hardware]` · Asks the
  release server for the latest version · Full form, in every state except while checking,
  downloading, checking the download, installing or restarting · — ·
  `refbox/src/app/view_builders/configuration.rs:2815`, handler `refbox/src/app/mod.rs:6530`
- **SCR-UPDATES-03** · Status line, one of: "Unknown" `updates-unknown`, "Checking…" `updates-checking`,
  "Up to date." `updates-up-to-date`, "Update available: { version }" `updates-available`,
  "Downloading…" `updates-downloading`, "Checking the download…" `updates-verifying`, "Installing…"
  `updates-installing`, "Restarting…" `updates-restarting`, "Revert to the previous version ({ version
  })?" `updates-confirm-revert`, "Reverted to the previous version because the update didn’t start
  correctly, please try again." `updates-rolled-back`; or an error: "Couldn’t reach the update
  server, please check your internet connection" `updates-error-no-internet`, "The update server is
  busy, please try again in a little while." `updates-error-rate-limited`, "The downloaded update
  wasn’t valid and was not installed." `updates-error-bad-download`, "Not enough free space to install
  the update." `updates-error-no-space`, "The update couldn’t be saved (permission denied)."
  `updates-error-not-writable` · Says where the update stands. It opens on "Unknown" · Full form:
  always. Reduced form: only the rollback notice, otherwise blank · — ·
  `refbox/src/app/view_builders/configuration.rs:2826`, reduced `configuration.rs:2778`
- **SCR-UPDATES-04** · Note line: "Clicking install will download, install, and restart the refbox"
  `updates-install-note`, or "Clicking revert will restore the previous version and restart the
  refbox" `updates-revert-note` · Explains the green button · Full form: the first when an update is
  available, the second while a revert is being confirmed; blank otherwise · — ·
  `refbox/src/app/view_builders/configuration.rs:2853`
- **SCR-UPDATES-05** · "Revert to Previous Version ({ version })" `updates-revert` `[hardware]` · Asks to
  confirm going back to the version installed before the last update · Full form, when a copy of the
  previous version is on the machine and the status is Unknown, Up to date or Update available · —
  (the page changes to the revert question) · `refbox/src/app/view_builders/configuration.rs:2867`,
  handler `refbox/src/app/mod.rs:6794`
- **SCR-UPDATES-06** · "BACK" `back` or "CANCEL" `cancel` (red) · CANCEL stops what is under way:
  checking returns to Unknown; downloading or checking the download returns to Update available; the
  revert question returns to Unknown. BACK leaves the page: to App Options, or, when the page was opened
  by the startup rollback notice, to the Main screen, also after a check for updates made there · Full form: reads CANCEL while checking,
  downloading, checking the download, or confirming a revert; BACK otherwise; greyed (as BACK) while
  installing or restarting. Reduced form: always BACK and pressable · App Options (SCR-APPOPTS), the
  Main screen, or stays · `refbox/src/app/view_builders/configuration.rs:2890`, reduced
  `configuration.rs:2797`, handler `refbox/src/app/mod.rs:6853`. After the startup rollback notice
  in Beep Test mode, BACK goes to the Beep Test screen instead of the Main screen
- **SCR-UPDATES-07** · "Install" `updates-install` (green) `[hardware]` · Downloads the update, checks
  it against its checksum, test-starts it (the new program must start and exit cleanly), swaps it in
  for the running program, keeping the old one as the copy Revert uses, and restarts the app. Faded during
  a game, when a tap opens SCR-CONFIRM-14 instead and nothing is downloaded · Full form, when an update is
  available · SCR-CONFIRM-14, or the app restarts · `refbox/src/app/view_builders/configuration.rs:2859`,
  handler `refbox/src/app/mod.rs:6646`, game check `refbox/src/app/mod.rs:6661`, game check after the
  download `refbox/src/app/mod.rs:6767`
- **SCR-UPDATES-08** · "Revert" `updates-do-revert` (green) `[hardware]` · Puts the previous version back
  and restarts the app. Faded during a game, when a tap opens SCR-CONFIRM-14 instead and nothing changes ·
  Full form, while the revert question is shown · SCR-CONFIRM-14, or the app restarts ·
  `refbox/src/app/view_builders/configuration.rs:2864`, handler `refbox/src/app/mod.rs:6873`, game check
  `refbox/src/app/mod.rs:6877`

### User Options page

How you reach it: "USER OPTIONS" on the Settings main page (SCR-SETTINGS-03); also APPLY, BACK or CANCEL
on Display Options and Sound Options. Built by `refbox/src/app/view_builders/configuration.rs:622`.

- **SCR-USEROPTS-01** · "DISPLAY OPTIONS" `display-options` · Opens the display settings · Always ·
  Display Options page (SCR-DISPLAYOPTS) · `refbox/src/app/view_builders/configuration.rs:630`
- **SCR-USEROPTS-02** · "SOUND OPTIONS" `sound-options` · Opens the sound settings · Always · Sound
  Options page (SCR-SOUNDOPTS) · `refbox/src/app/view_builders/configuration.rs:633`
- **SCR-USEROPTS-03** · "VIEW MODE" `view-mode` with "LIGHT" `display-mode-light`, "DARK"
  `display-mode-dark` or "HIGH CONTRAST" `display-mode-high-contrast` · Changes the colour scheme of
  the refbox screen, Light → Dark → High Contrast → Light. Takes effect and is saved at once, with no
  APPLY · Always · — · `refbox/src/app/view_builders/configuration.rs:645`, handler
  `refbox/src/app/mod.rs:6285`, order `refbox/src/app/theme/mod.rs:241`
- **SCR-USEROPTS-04** · "BACK" `back` (red) · Returns · Always (no CANCEL: nothing on this page is held) ·
  Settings main page · `refbox/src/app/view_builders/configuration.rs:661`

### Display Options page

How you reach it: "DISPLAY OPTIONS" on User Options (SCR-USEROPTS-01). Built by
`refbox/src/app/view_builders/configuration.rs:1473`. "An LED panel is connected" below means the app
was started with a serial port for the panel (`--serial-port`, see "Not for operators";
`refbox/src/app/mod.rs:4713`): the option was given, whether or not the port then opened
(BEH-PANEL-03).

- **SCR-DISPLAYOPTS-01** · Starting sides tile: "WHITE" `light-team-name-caps` and "BLACK"
  `dark-team-name-caps` either side of "STARTING SIDES" `starting-sides` · Shows which side of the pool
  each team starts on, as the referee at the console sees it; tapping swaps them · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:1489`, `configuration.rs:1508`
- **SCR-DISPLAYOPTS-02** · "DISPLAY LAYOUT" `front-display-layout` with "DEFAULT" `layout-default`,
  "CLASSIC" `layout-classic`, "BIG TIME" `layout-big-time`, "CORNERS" `layout-corners` or "SCORES ONLY"
  `layout-scores-only` · Chooses the scoreboard layout of the player display windows; each tap moves
  to the next in that order · Pressable only when no LED panel is connected; with a panel it reads
  DEFAULT and is greyed `[hardware]` · — · `refbox/src/app/view_builders/configuration.rs:1545`,
  order `refbox/src/sim_frame.rs:20`
- **SCR-DISPLAYOPTS-03** · "OPEN NEW DISPLAY" `open-new-display` · Opens another player display window on
  this computer, at once (not held for APPLY) · Greyed when an LED panel is connected `[hardware]` · —
  · `refbox/src/app/view_builders/configuration.rs:1574`, handler `refbox/src/app/mod.rs:6047`
- **SCR-DISPLAYOPTS-04** · "PLAYER DISPLAY BRIGHTNESS" `player-display-brightness` with "LOW", "MEDIUM",
  "HIGH" or "OUTDOOR" `brightness` `[hardware]` · Sets the LED panel brightness; each tap moves to the
  next in that order · Pressable only when an LED panel is connected; greyed otherwise · — ·
  `refbox/src/app/view_builders/configuration.rs:1561`, sent to the panel `refbox/src/app/mod.rs:2008`
- **SCR-DISPLAYOPTS-05** · Layout preview (a picture, no text) · Shows the held layout with the held
  starting sides; DEFAULT when an LED panel is connected · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:1585`
- **SCR-DISPLAYOPTS-06** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away the page's held
  changes · Always pressable. Reads CANCEL once the starting sides, layout or brightness differ from
  when the page opened · User Options (SCR-USEROPTS) ·
  `refbox/src/app/view_builders/configuration.rs:588`
- **SCR-DISPLAYOPTS-07** · "APPLY" `apply` (green) · Saves the starting sides, brightness and layout, and
  sends the layout to the display windows (always DEFAULT when an LED panel is connected) · Greyed
  until something differs · User Options (SCR-USEROPTS) ·
  `refbox/src/app/view_builders/configuration.rs:593`, commit `refbox/src/app/mod.rs:3666`

### Sound Options page

How you reach it: "SOUND OPTIONS" on User Options (SCR-USEROPTS-02); also on return from Buzzer Sound
and Remotes. Built by `refbox/src/app/view_builders/configuration.rs:1616`. "Sound on" below means
SOUND ENABLED is YES on the page.

Note: changes made on this page and not yet applied stay on screen after a visit to BUZZER SOUND or
MANAGE REMOTES and still count as changes: the left button reads CANCEL, which puts back the settings
in use, and APPLY saves them. Returning compares the page with the settings in use
(`snapshot_in_use` in `refbox/src/app/mod.rs`).

- **SCR-SOUNDOPTS-01** · "SOUND ENABLED:" `sound-enabled` with YES / NO · Turns all refbox sounds on or
  off · Always · — · `refbox/src/app/view_builders/configuration.rs:1640`
- **SCR-SOUNDOPTS-02** · "BUZZER SOUND:" `buzzer-sound` with the sound's name in capitals: BUZZ, WHOOP,
  CRAZY, DE DE DU, TWO TONE, AIRHORN, PIPES, KLAXON, PIP, PULSE, SIREN, TRILL (fixed names, not
  translated) · Opens the buzzer picker · Greyed unless sound is on · Buzzer Sound page (SCR-BUZZER) ·
  `refbox/src/app/view_builders/configuration.rs:1648`, names
  `refbox/src/sound_controller/sounds.rs:98`
- **SCR-SOUNDOPTS-03** · "MANAGE REMOTES" `manage-remotes` · Opens the wireless remote list · Always ·
  Remotes page (SCR-REMOTES) · `refbox/src/app/view_builders/configuration.rs:1658`
- **SCR-SOUNDOPTS-04** · "WHISTLE ENABLED:" `whistle-enabled` with YES / NO · Whether the whistle sound
  plays, on the above-water speaker only, 30 seconds before the end of a break and 15 seconds before
  the end of a team timeout · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/configuration.rs:1665`, when `refbox/src/app/mod.rs:2221`, speaker
  `refbox/src/sound_controller/mod.rs:720`
- **SCR-SOUNDOPTS-05** · "ABOVE WATER VOLUME:" `above-water-volume` with "OFF" `off`, "LOW" `low`,
  "MEDIUM" `medium`, "HIGH" `high` or "MAX" `max` · Volume of the buzzer and countdown beep on the
  above-water speaker; each tap moves to the next in that order, wrapping round · Greyed unless sound
  is on · — · `refbox/src/app/view_builders/configuration.rs:1677`, names
  `refbox/src/sound_controller/mod.rs:204`
- **SCR-SOUNDOPTS-06** · "ALARM BUTTON:" `alarm-button` with YES / NO · Whether the ALARM button is on the
  Main screen (SCR-MAIN-05) · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/configuration.rs:1687`
- **SCR-SOUNDOPTS-07** · "WHISTLE VOLUME:" `whistle-volume` with OFF / LOW / MEDIUM / HIGH / MAX · Volume
  of the whistle · Greyed unless sound is on and WHISTLE ENABLED is YES · — ·
  `refbox/src/app/view_builders/configuration.rs:1703`
- **SCR-SOUNDOPTS-08** · "UNDERWATER VOLUME:" `underwater-volume` with OFF / LOW / MEDIUM / HIGH / MAX ·
  Volume of the buzzer and countdown beep on the underwater speaker · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/configuration.rs:1713`
- **SCR-SOUNDOPTS-09** · "AUTO SOUND START PLAY:" `auto-sound-start-play` with YES / NO · Whether the
  buzzer sounds when a break ends and play starts · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/configuration.rs:1723`, use `refbox/src/app/mod.rs:2253`
- **SCR-SOUNDOPTS-10** · "AUTO SOUND STOP PLAY:" `auto-sound-stop-play` with YES / NO · Whether the
  buzzer sounds when a playing period ends · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/configuration.rs:1741`, use `refbox/src/app/mod.rs:2253`
- **SCR-SOUNDOPTS-11** · "REFRESH OUTPUT" `update-audio-output` · Makes the app switch to the computer's
  current default sound output, at once (not held for APPLY) · Shown only on the Windows and macOS
  builds; on Linux, the Raspberry Pi included, the slot is empty · — ·
  `refbox/src/app/view_builders/configuration.rs:1629`, handler `refbox/src/app/mod.rs:6043`
- **SCR-SOUNDOPTS-12** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away the page's held changes ·
  Always pressable. Reads CANCEL once any sound setting differs from the page's snapshot (see the Note
  above) · User Options (SCR-USEROPTS) · `refbox/src/app/view_builders/configuration.rs:588`
- **SCR-SOUNDOPTS-13** · "APPLY" `apply` (green) · Saves all the sound settings and puts them into use ·
  Greyed until something differs from the page's snapshot · User Options (SCR-USEROPTS) ·
  `refbox/src/app/view_builders/configuration.rs:593`, commit `refbox/src/app/mod.rs:3686`

### Buzzer Sound page

How you reach it: BUZZER SOUND on Sound Options (SCR-SOUNDOPTS-02), when sound is on. Built by
`refbox/src/app/view_builders/configuration.rs:2484`.

- **SCR-BUZZER-01** · Twelve sound buttons in three rows of four, named as in SCR-SOUNDOPTS-02 (fixed
  names) · Tap to choose a sound; the chosen one is blue · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:2510`, grid
  `refbox/src/app/view_builders/shared_elements.rs:1608`, handler `refbox/src/app/mod.rs:7563`
- **SCR-BUZZER-02** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns without keeping the choice ·
  Always pressable. Reads CANCEL once the choice differs from when the page opened, BACK otherwise ·
  Sound Options (SCR-SOUNDOPTS) · `refbox/src/app/view_builders/configuration.rs:2540`
- **SCR-BUZZER-03** · "TEST" `test` (blue) · Plays the chosen sound. It uses the saved SOUND ENABLED and
  volumes, not changes held on Sound Options · Always · — ·
  `refbox/src/app/view_builders/configuration.rs:2525`, handler `refbox/src/app/mod.rs:7569`,
  volumes `refbox/src/sound_controller/mod.rs:476`
- **SCR-BUZZER-04** · "DONE" `done` or "APPLY" `apply` (green) · APPLY saves the chosen sound at once (it
  does not wait for the Sound Options APPLY). DONE only closes the page, as BACK does · Always pressable.
  Reads APPLY once the choice differs from when the page opened, DONE otherwise · Sound Options
  (SCR-SOUNDOPTS) · `refbox/src/app/view_builders/configuration.rs:2553`, handler
  `refbox/src/app/mod.rs:6667`

### Remotes page `[hardware]`

How you reach it: MANAGE REMOTES on Sound Options (SCR-SOUNDOPTS-03). Built by
`refbox/src/app/view_builders/configuration.rs:1765`. Wireless remotes are paired with the refbox by
their ID.

- **SCR-REMOTES-01** · "REMOTES" `remotes` list, four rows visible. Each paired remote's row shows "ID: {
  code }" (fixed text), a yellow "SOUND: { sound }" `sound` button with a sound name (as
  SCR-SOUNDOPTS-02) or "DEFAULT" `default`, and a red "DELETE" `delete` button · SOUND: each tap moves
  to the next sound, DEFAULT → BUZZ → … → TRILL → DEFAULT. DELETE removes the remote from the list.
  DEFAULT means the remote plays the saved main BUZZER SOUND. Presses from a remote that is not in
  the saved list make no sound. The ID is shown as a short base-58 code of letters and digits, not a
  plain number (`refbox/src/sound_controller/button_handler/mod.rs:8`) · A row per paired remote;
  unused rows are blank and greyed · — · `refbox/src/app/view_builders/configuration.rs:1783`, sound
  order `configuration.rs:222`, handlers `refbox/src/app/mod.rs:7507`, `refbox/src/app/mod.rs:7611`, sound played
  `refbox/src/sound_controller/mod.rs:535`, unknown remotes `refbox/src/sound_controller/mod.rs:416`
- **SCR-REMOTES-02** · Up and down arrows with a scroll bar (as SCR-PENALTIES-03) · Meant to scroll the
  list · Each arrow greyed when there is nothing further that way, so both stay greyed with four
  remotes or fewer. Note: with five or more remotes the down arrow can be pressed, but the app's
  scroll handler has no case for this page and treats the press as impossible, which would stop the
  app (UNCONFIRMED: not run; whether the down arrow with five or more remotes actually stops the app) · — · `refbox/src/app/view_builders/configuration.rs:1849`, handler
  `refbox/src/app/mod.rs:5481`, no case `refbox/src/app/mod.rs:5531`
- **SCR-REMOTES-03** · "ADD" `add` (orange), which reads "WAITING" `waiting` and cannot be pressed while
  waiting · Waits for the next press of a wireless remote's button and adds that remote to the list ·
  Always. The wait works only on a Raspberry Pi whose radio-band switch read a valid position (0, 1 or
  2) at launch; a Pi with no radio board reads position 0 and tries to start a radio that is not there
  (BEH-REMOTE-01). On Windows, macOS and other Linux computers, and on a Pi whose switch is in another
  position, it ends at once with nothing added and the button stays at WAITING until the page is
  left. Note: CANCEL stays pressable while WAITING, and leaving does not stop the wait. The wait ends
  at the next press of ANY wireless remote, including ordinary buzzer presses by referees during a
  game. The press is added only if the Remotes page is showing WAITING at that moment, or sits under
  TIME EDIT opened from it by the clock tap (the remote is then in the list when TIME EDIT closes back
  to the Remotes page; if TIME EDIT is left some other way, the unsaved addition is lost). On any
  other screen, or on the Remotes page after returning to it without pressing ADD again, the press is
  logged and ignored, and one press is never added twice. Read from the code; the add rule is pinned
  by tests, but not the handler line that feeds it, and nothing was reproduced on a Pi · — · `refbox/src/app/view_builders/configuration.rs:1839`, handlers
  `refbox/src/app/mod.rs:7615`, `refbox/src/app/mod.rs:7634`, rule `refbox/src/app/mod.rs:12423`, wait
  `refbox/src/sound_controller/mod.rs:666`, every press signals the wait
  `refbox/src/sound_controller/button_handler/mod.rs:246`, CANCEL
  `refbox/src/app/view_builders/configuration.rs:588`
- **SCR-REMOTES-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away changes to the list ·
  Always pressable. Reads CANCEL once the list differs from when the page opened · Sound Options
  (SCR-SOUNDOPTS) · `refbox/src/app/view_builders/configuration.rs:588`
- **SCR-REMOTES-05** · "DONE" `done` or "APPLY" `apply` (green) · APPLY saves the remote list at once (it
  does not wait for the Sound Options APPLY). DONE only closes the page, as BACK does · Always pressable.
  Reads APPLY once the list differs from when the page opened, DONE otherwise · Sound Options
  (SCR-SOUNDOPTS) · `refbox/src/app/view_builders/configuration.rs:647`, handler
  `refbox/src/app/mod.rs:6651`

### Language page

How you reach it: LANGUAGE on the Settings main page (SCR-SETTINGS-04). It opens with the language in
use chosen. Built by `refbox/src/app/view_builders/configuration.rs:2636`; opened at
`refbox/src/app/mod.rs:6302`. Its buttons are labelled in fixed text, not from the translation file.

- **SCR-LANGUAGE-01** · Fifteen language buttons, each written in its own language: "BAHASA INDONESIA",
  "BAHASA MELAYU", "DEUTSCH", "ENGLISH" / "ESPAÑOL", "FILIPINO", "FRANÇAIS", "한국어" / "ITALIANO",
  "NEDERLANDS", "日本語", "PORTUGUÊS" / "ภาษาไทย", "TÜRKÇE", "中文". All but ENGLISH, ESPAÑOL and FRANÇAIS
  carry a small "not verified" note in that language's own words, fixed in the code (not from the
  translation files), for example "(NICHT VERIFIZIERT)" on DEUTSCH · Tap to choose; the chosen one is
  blue · Always · — · `refbox/src/app/view_builders/shared_elements.rs:1468`, notes
  `shared_elements.rs:1505`, handler
  `refbox/src/app/mod.rs:7519`
- **SCR-LANGUAGE-02** · Left footer button (red): "BACK" or "CANCEL" written in the chosen language (for
  example "ATRÁS" / "CANCELAR" when ESPAÑOL is chosen) · Returns without changing the language · Always
  pressable. Reads CANCEL once the choice differs from the language in use · Settings main page ·
  `refbox/src/app/view_builders/configuration.rs:2682`, words `refbox/src/app/languages.rs:126`,
  handler `refbox/src/app/mod.rs:7523`
- **SCR-LANGUAGE-03** · Right footer button, written in the chosen language: "APPLY" (green), or
  "RESTART TO APPLY" (blue) when the change is between languages drawn in different typefaces (one
  for Latin-alphabet languages, one shared by Korean, Japanese and Chinese, one for Thai) · APPLY
  saves the language and switches the screen to it at once. RESTART TO APPLY saves it and restarts
  the app · Greyed until the choice differs from the language in use · Settings main page, or the app
  restarts · `refbox/src/app/view_builders/configuration.rs:2694`, typefaces
  `refbox/src/app/languages.rs:49`, words `refbox/src/app/languages.rs:166`,
  `refbox/src/app/languages.rs:186`

## Group (c): Warnings and fouls

Every screen in this group is reached only from the Main screen's ADD WARNING, ADD FOUL and FOULS AND
WARNINGS controls (SCR-MAIN-02, -03, -09), which are drawn only when fouls are tracked. So none of
these screens can be opened unless TRACK FOULS `track-fouls-and-warnings` is on, and none exists in
Beep Test mode. They work the same in Hockey 6v6, Hockey 3v3 and Rugby; the only difference by mode is
the size of the player grid (SCR-KEYPAD-03). All of them show the time banner (short version, not
locked) and the timeout ribbon (banner `refbox/src/app/view_builders/warnings.rs:33`, ribbon
`refbox/src/app/mod.rs:9747`).

A foul belongs to Black, to White, or to neither team: the third case is written "equal" (the EQUAL
column, `equal`). A warning always belongs to a team, and is either for a player or a team warning
(no player). A team's warnings and fouls are its record for the current game only: both lists are
emptied when the next game is prepared, during the break or at its start, and when the game is
restarted (SCR-GAMEINFO-06) (`refbox/src/tournament_manager/mod.rs:993`, callers
`tournament_manager/mod.rs:2342`, `tournament_manager/mod.rs:2472`, restart
`tournament_manager/mod.rs:971`).

**When changes are kept.** There are two ways to record, and they save differently:
- From the Main screen (ADD WARNING, ADD FOUL), the entry page's APPLY records the entry in the game at
  once, stamped with the game clock at that moment. There is no second APPLY (`refbox/src/app/mod.rs:5939`,
  `refbox/src/app/mod.rs:5989`).
- From the Warnings and Fouls list screens (EDIT WARNINGS, EDIT FOULS), every add, edit and delete is
  held as an unsaved change until APPLY on that list screen. New entries are stamped with the game
  clock at the moment of APPLY, not when they were typed (`refbox/src/penalty_editor.rs:370`). BACK or
  CANCEL on the list screen throws all of them away (`refbox/src/app/mod.rs:5566`,
  `refbox/src/app/mod.rs:5588`). Opening the time editor from the banner and closing it returns to the
  same screen with the unsaved changes still there (`refbox/src/app/mod.rs:5291`).
- When the last scheduled period ends while any screen in this group is open, the app leaves it by
  itself: to Score Confirmation when CONFIRM SCORE `confirm-score-at-game-end` is on, otherwise to the
  Main screen; with the setting off, the end of a one-period game's only period leaves the screen open
  instead (BEH-SCORE-08). CANCEL PEN SHOT tapped on the ribbon (SCR-RIBBON-10) can open Score
  Confirmation with the setting off too (BEH-TIMEOUT-17). When the app leaves the screen, an entry being
  typed, and any unsaved changes on a list screen, are lost: nothing is saved on the way out, and the
  next EDIT WARNINGS or EDIT FOULS silently discards the changes left open
  (`refbox/src/app/mod.rs:8692`, `refbox/src/app/mod.rs:8717`, ribbon `refbox/src/app/mod.rs:8838`,
  `refbox/src/app/mod.rs:8881`, discard `refbox/src/app/mod.rs:6070`, `refbox/src/app/mod.rs:6080`).

### Warnings and fouls summary screen

How you reach it: tap the FOULS AND WARNINGS panel on the Main screen (SCR-MAIN-09). It is read-only:
nothing is changed here. No title. Built by
`refbox/src/app/view_builders/warnings_fouls_summary.rs:9`; handler `refbox/src/app/mod.rs:6278`.

Layout: the time banner at the top, then two grey panels side by side (FOULS on the left, WARNINGS on
the right), then a row of three buttons.

- **SCR-WFSUMMARY-01** · "FOULS" `fouls` panel · Lists every foul of the current game, Black's,
  White's and equal fouls together, as one list in the order they were given, oldest at the top. It
  reads across, left to right and then down: one column while the fouls fit in one, then two columns.
  When two columns cannot hold them all it scrolls with the arrows beside it (SCR-WFSUMMARY-06). In
  the standard window 10 lines fit, so that is one column up to 10 fouls, two from 11, and scrolling
  from 21. The columns together fill the width left of the arrows. A team foul row shows the infraction's
  short name and the player ("#7") in the team's colour; an equal foul row shows only the infraction's
  name, centred, on blue. Every foul name in the panel is drawn at one size, set by the longest name in
  the whole list, so the size does not change while scrolling: when one name is too long for its row,
  all the names shrink together. A name still too long at the smallest size is cut off at its end,
  never drawn under the player number or past its row. Fouls added together in one EDIT FOULS visit
  share one time, so that group shows Black's, then equal fouls, then White's. The names are those
  listed under SCR-MAIN-09 · Always · — ·
  `refbox/src/app/view_builders/warnings_fouls_summary.rs:27`, layout
  `refbox/src/app/view_builders/summary_columns.rs:66`, rows
  `refbox/src/app/view_builders/shared_elements.rs:2180`
- **SCR-WFSUMMARY-02** · "WARNINGS" `warnings` panel · Lists every warning of the current game, both
  teams together, laid out exactly as the FOULS panel (SCR-WFSUMMARY-01): oldest at the top, reading
  across, one column up to 10 warnings in the standard window, two from 11, and scrolling from 21. Each
  row shows the infraction's short name and the player ("#7"), or "T" `team-warning-abreviation` for a
  team warning, in the team's colour. The names share one size of their own, set by the longest name in
  this panel. Warnings added together in one EDIT WARNINGS visit share one time, so that group shows
  Black's, then White's. Unlike the Main screen panel there is no limit of 10 · Always · — ·
  `refbox/src/app/view_builders/warnings_fouls_summary.rs:27`, order
  `refbox/src/tournament_manager/mod.rs:1720`, rows
  `refbox/src/app/view_builders/shared_elements.rs:2180`
- **SCR-WFSUMMARY-03** · "BACK" `back` (red) · Returns to the Main screen · Always · Main screen ·
  `refbox/src/app/view_builders/warnings_fouls_summary.rs:94`, handler `refbox/src/app/mod.rs:6897`
- **SCR-WFSUMMARY-04** · "EDIT FOULS" `edit-fouls` (orange) · Opens the foul list for editing, with
  all three lists scrolled to the top · Always · Fouls screen (SCR-FOULS) ·
  `refbox/src/app/view_builders/warnings_fouls_summary.rs:98`, handler `refbox/src/app/mod.rs:5467`
- **SCR-WFSUMMARY-05** · "EDIT WARNINGS" `edit-warnings` (blue) · Opens the warning list for editing,
  with both lists scrolled to the top · Always · Warnings screen (SCR-WARNINGS) ·
  `refbox/src/app/view_builders/warnings_fouls_summary.rs:102`, handler `refbox/src/app/mod.rs:5457`
- **SCR-WFSUMMARY-06** · Up and down arrows with a scroll bar (as SCR-FOULS-03), one set in the FOULS
  panel and one in the WARNINGS panel · Scroll their own panel only. One press moves half the lines that
  fit (5 lines, 10 entries, in the standard window) and stops at the end of the list, so the last page
  stays full. An arrow that cannot move is greyed out. Both panels open at the oldest entry, also after
  EDIT FOULS or EDIT WARNINGS; coming back from TIME EDIT keeps their places · Shown in any window tall
  enough for the arrows; both are greyed while every entry fits (up to 20 in the standard window) · — ·
  `refbox/src/app/view_builders/warnings_fouls_summary.rs:86`, handler `refbox/src/app/mod.rs:6443`

### Warnings screen (warning list for both teams)

How you reach it: "EDIT WARNINGS" on the Warnings and fouls summary (SCR-WFSUMMARY-05). Changes made
here are held until APPLY. No title. Built by `refbox/src/app/view_builders/warnings.rs:11`; handlers
`refbox/src/app/mod.rs:5457` (open) and `refbox/src/app/mod.rs:5566` (close).

- **SCR-WARNINGS-01** · "BLACK WARNINGS" `black-warnings` and "WHITE WARNINGS" `white-warnings` lists
  (the title is drawn in capitals whatever the language) · One scrolling list per team, three rows
  visible, newest first. Each row reads "#7 - Stick Foul" for a player, or "T - Stick Foul" for a team
  warning (`warning`; "T" is `team-warning-abreviation`, the name is one of those under SCR-MAIN-09).
  Tapping a row opens that warning for editing. Unsaved changes are coloured: new green, edited orange,
  deleted red. Opening a row and pressing DONE with nothing changed is not an edit: the row keeps its
  colour. A row marked deleted can still be opened; APPLY on it brings the warning back as an edit, even
  with nothing changed · Always · Add Warning page (SCR-ADDWARNING) ·
  `refbox/src/app/view_builders/warnings.rs:73`, title `warnings.rs:80`, row text `warnings.rs:98`,
  colours `warnings.rs:112`, restore rule `refbox/src/penalty_editor.rs:304`
- **SCR-WARNINGS-02** · Empty row(s) after the oldest warning · Opens a new warning for that team
  (player warning, no infraction chosen) · The list always ends with one empty row, after the oldest
  warning. With fewer than three warnings it is visible at once (and any spare rows below it are empty
  too); otherwise scroll down to reach it · Add Warning page (SCR-ADDWARNING) ·
  `refbox/src/app/view_builders/warnings.rs:128`, row count `warnings.rs:157`, order
  `refbox/src/app/view_builders/fouls.rs:76`
- **SCR-WARNINGS-03** · Up and down arrows with a scroll bar (icons, no text) · Scroll a team's list ·
  Each arrow is greyed when there is nothing further in that direction · — ·
  `refbox/src/app/view_builders/shared_elements.rs:47`
- **SCR-WARNINGS-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away all unsaved changes ·
  Always pressable. Reads CANCEL once anything has been added, edited or deleted, BACK otherwise ·
  Warnings and fouls summary (SCR-WFSUMMARY) · `refbox/src/app/view_builders/warnings.rs:41`, handler
  `refbox/src/app/mod.rs:5567`
- **SCR-WARNINGS-05** · "NEW" `new` (blue) · Opens a new warning for Black (player warning, no
  infraction chosen) · Always · Add Warning page (SCR-ADDWARNING) ·
  `refbox/src/app/view_builders/warnings.rs:45`
- **SCR-WARNINGS-06** · "DONE" `done` or "APPLY" `apply` (green) · APPLY saves all the changes to the
  game. There is no limit on how many warnings a team may have. If the save fails part-way, the
  Confirmation page error variant opens instead. DONE only closes the page, as BACK does · Always
  pressable. Reads APPLY once anything has been added, edited or deleted, DONE otherwise · Warnings and
  fouls summary (SCR-WFSUMMARY), or the Confirmation page error variant (SCR-CONFIRM-03) ·
  `refbox/src/app/view_builders/warnings.rs:61`, handler `refbox/src/app/mod.rs:5764`, no limit
  `refbox/src/penalty_editor.rs:551`

### Fouls screen (foul list for both teams and equal)

How you reach it: "EDIT FOULS" on the Warnings and fouls summary (SCR-WFSUMMARY-04). Changes made here
are held until APPLY. No title. Built by `refbox/src/app/view_builders/fouls.rs:11`; handlers
`refbox/src/app/mod.rs:5467` (open) and `refbox/src/app/mod.rs:5588` (close).

- **SCR-FOULS-01** · Three lists headed "BLACK" `dark-team-name-caps`, "EQUAL" `equal` and "WHITE"
  `light-team-name-caps` (the EQUAL list on blue, between the two teams) · One scrolling list per
  column, three rows visible, newest first. A team row reads "#7 - Stick Foul"; an equal row shows the
  infraction's name only (`foul`; names as under SCR-MAIN-09). Tapping a row opens that foul for
  editing. Unsaved changes are coloured: new green, edited orange, deleted red. Opening a row and
  pressing DONE with nothing changed is not an edit: the row keeps its colour. A row marked deleted
  can still be opened; APPLY on it brings the foul back as an edit, even with nothing changed · Always ·
  Add Foul page (SCR-ADDFOUL) · `refbox/src/app/view_builders/fouls.rs:95`, titles `fouls.rs:102`, row
  text `fouls.rs:121`, colours `fouls.rs:135`, restore rule `refbox/src/penalty_editor.rs:304`
- **SCR-FOULS-02** · Empty row(s) after the oldest foul in a column · Opens a new foul for that column
  (Black, White or equal), no infraction chosen · Each column's list always ends with one empty row,
  after its oldest foul. With fewer than three fouls in the column it is visible at once (and any spare
  rows below it are empty too); otherwise scroll down to reach it · Add Foul page (SCR-ADDFOUL) ·
  `refbox/src/app/view_builders/fouls.rs:151`, row count `fouls.rs:180`, order `fouls.rs:76`
- **SCR-FOULS-03** · Up and down arrows with a scroll bar (icons, no text) · Scroll a column's list ·
  Each arrow is greyed when there is nothing further in that direction. On the blue EQUAL column the
  arrows have a border · — · `refbox/src/app/view_builders/shared_elements.rs:47`, border
  `shared_elements.rs:95`
- **SCR-FOULS-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away all unsaved changes ·
  Always pressable. Reads CANCEL once anything has been added, edited or deleted, BACK otherwise ·
  Warnings and fouls summary (SCR-WFSUMMARY) · `refbox/src/app/view_builders/fouls.rs:43`, handler
  `refbox/src/app/mod.rs:5589`
- **SCR-FOULS-05** · "NEW" `new` (blue) · Opens a new equal foul (no team, no infraction chosen) ·
  Always · Add Foul page (SCR-ADDFOUL) · `refbox/src/app/view_builders/fouls.rs:47`
- **SCR-FOULS-06** · "DONE" `done` or "APPLY" `apply` (green) · APPLY saves all the changes to the game.
  There is no limit on how many fouls a list may hold. If the save fails part-way, the Confirmation page
  error variant opens instead. DONE only closes the page, as BACK does · Always pressable. Reads APPLY
  once anything has been added, edited or deleted, DONE otherwise · Warnings and fouls summary
  (SCR-WFSUMMARY), or the Confirmation page error variant (SCR-CONFIRM-03) ·
  `refbox/src/app/view_builders/fouls.rs:62`, handler `refbox/src/app/mod.rs:5792`, no limit
  `refbox/src/penalty_editor.rs:642`

### Add Warning page

How you reach it: "ADD WARNING" on the Main screen (SCR-MAIN-02), which opens a new warning for Black
with no player and no infraction; or, from the Warnings screen, NEW, an empty row, or a row to edit an
existing warning (SCR-WARNINGS-01, -02, -05). Opened on a row, it starts with that warning's team,
player (or TEAM WARNING on) and infraction. Built by
`refbox/src/app/view_builders/keypad_pages/warning_add.rs:14`; close handler
`refbox/src/app/mod.rs:5678`, starting number `refbox/src/app/mod.rs:5800`. Left panel: the keypad
panel (SCR-KEYPAD), titled "PLAYER / NUMBER:" `player-number`; it shows the chosen team's player grid
or the number pad as SCR-KEYPAD-03 sets out, and is greyed with TEAM WARNING on or whenever TRACK CAP
NUMBER is NO.

- **SCR-ADDWARNING-01** · "BLACK" `dark-team-name-caps` and "WHITE" `light-team-name-caps` · Choose the
  team; the chosen one is highlighted. The player number is kept or cleared as SCR-KEYPAD-04 sets out ·
  Always
  · — · `refbox/src/app/view_builders/keypad_pages/warning_add.rs:81`, `warning_add.rs:92`, handler
  `refbox/src/app/mod.rs:6181`
- **SCR-ADDWARNING-02** · "TEAM / WARNING" `team-warning-line-1` + `team-warning-line-2` (blue, between
  the two team buttons) · Makes it a team warning, with no player. Turning it on greys the keypad panel;
  tap again to turn it off. Highlighted while on. Note: unlike TEAM SCORE (SCR-ADDSCORE-02), turning
  it on does not clear a number already entered: the number stays in the panel's title row, greyed,
  and comes back into use if TEAM WARNING is turned off. A team warning is saved without it · Always
  shown. When TRACK CAP NUMBER is NO it cannot be tapped (it still shows highlighted while on), and a
  new warning opens with it already on; a warning being edited keeps what it was saved as, its number
  included. Tapping a team button never turns TEAM WARNING on or off; what it does to the number is
  SCR-KEYPAD-04, so with TRACK CAP NUMBER at NO a warning saved with a number keeps it when its team is
  changed · — · `refbox/src/app/view_builders/keypad_pages/warning_add.rs:86`, style
  `warning_add.rs:31`, handler `refbox/src/app/mod.rs:7623`, no toggling without cap numbers
  `refbox/src/app/mod.rs:7634`, opens as a team warning `refbox/src/app/mod.rs:6087`, team tap
  `refbox/src/app/mod.rs:6181`, saved without a number `refbox/src/app/mod.rs:5926`
- **SCR-ADDWARNING-03** · Infraction picker with its name bar: "Infraction: { name }" `infraction`,
  reading "Infraction: Make selection" `select-infraction` until one is chosen; then two rows of six
  picture buttons, one per infraction, in the order Unknown ("?"), Stick Foul, Illegal Advance, Sub
  Foul, Illegal Stoppage, Out Of Bounds, Grabbing The Wall, Obstruction, Delay Of Game,
  Unsportsmanlike, Free Arm, False Start (pictures, no text; in High Contrast display mode the "?" is
  drawn as text) · Choose the infraction; the chosen one is highlighted and named in the bar. Choosing
  "?" sets it back to none · Always · — ·
  `refbox/src/app/view_builders/keypad_pages/warning_add.rs:88`, picker
  `refbox/src/app/view_builders/shared_elements.rs:1885`, bar `shared_elements.rs:2024`, order
  `uwh-common/src/game_snapshot.rs:423`
- **SCR-ADDWARNING-04** · "BACK" `back` or "CANCEL" `cancel` (red) · Closes without recording or changing
  anything · Always pressable. On an existing warning it reads BACK while the team, player number, TEAM
  WARNING and infraction are all as they were when the page opened, CANCEL once any differs. It always
  reads CANCEL on a new warning and on one marked deleted · Main screen when opened from the Main screen;
  otherwise the Warnings screen, scrolled back to the top ·
  `refbox/src/app/view_builders/keypad_pages/warning_add.rs:53`, what it opened with
  `refbox/src/app/mod.rs:6094`, handler `refbox/src/app/mod.rs:5956`
- **SCR-ADDWARNING-05** · "DELETE" `delete` (orange) · Marks the warning for deletion (a new, unsaved
  warning is simply removed from the list) · Only when editing an existing row from the Warnings screen
  · Warnings screen (SCR-WARNINGS), scrolled back to the top · `refbox/src/app/view_builders/keypad_pages/warning_add.rs:62`,
  rule `refbox/src/penalty_editor.rs:257`
- **SCR-ADDWARNING-06** · "DONE" `done` or "APPLY" `apply` (green) · Opened from the Main screen: APPLY
  records the warning in the game at once. Opened from the Warnings screen: APPLY adds it to the list, or
  saves the edit, as an unsaved change until APPLY on that screen; on a warning marked deleted it brings
  the warning back as an edit. DONE only closes the page, as BACK does: the row keeps its colour and any
  earlier unsaved edit · Reads DONE while SCR-ADDWARNING-04 reads BACK, APPLY otherwise. APPLY is greyed
  until an infraction other than "?" is chosen and, unless TEAM WARNING is on, a player number is entered.
  DONE is always pressable · Main screen, or the Warnings screen (SCR-WARNINGS) scrolled back to the top ·
  `refbox/src/app/view_builders/keypad_pages/warning_add.rs:74`, rule `warning_add.rs:108`, handler
  `refbox/src/app/mod.rs:5938`

### Add Foul page

How you reach it: "ADD FOUL" on the Main screen (SCR-MAIN-03), which opens a new equal foul (EQUAL
chosen, no infraction); or, from the Fouls screen, NEW, an empty row, or a row to edit an existing foul
(SCR-FOULS-01, -02, -05). Opened on a row, it starts with that foul's column, player and infraction.
Built by `refbox/src/app/view_builders/keypad_pages/foul_add.rs:15`; close handler
`refbox/src/app/mod.rs:5733`, starting number `refbox/src/app/mod.rs:5810`. Left panel: the keypad
panel (SCR-KEYPAD), titled "PLAYER / NUMBER:" `player-number`; for a team foul it shows that team's
player grid or the number pad as SCR-KEYPAD-03 sets out, and for an equal foul it is greyed. When TRACK
CAP NUMBER is NO it is greyed for every foul, so a new Black or White foul is saved with no player (a
foul being edited keeps its number).

- **SCR-ADDFOUL-01** · "BLACK" `dark-team-name-caps`, "=" (a fixed symbol, not translated, on blue) and
  "WHITE" `light-team-name-caps` · Choose who the foul is against: a team, or "=" for an equal foul
  with no player. The chosen one is highlighted. "=" clears the player number; a team button keeps or
  clears it as SCR-KEYPAD-04 sets out ·
  Always · — · `refbox/src/app/view_builders/keypad_pages/foul_add.rs:73`, `foul_add.rs:76`,
  `foul_add.rs:82`, handler `refbox/src/app/mod.rs:6181`
- **SCR-ADDFOUL-02** · Infraction picker with its name bar, exactly as SCR-ADDWARNING-03 ("Infraction:
  { name }" `infraction`, "Make selection" `select-infraction` until one is chosen) · Choose the
  infraction · Always · — · `refbox/src/app/view_builders/keypad_pages/foul_add.rs:88`
- **SCR-ADDFOUL-03** · "BACK" `back` or "CANCEL" `cancel` (red) · Closes without recording or changing
  anything · Always pressable. On an existing foul it reads BACK while the team (or "="), player number
  and infraction are all as they were when the page opened, CANCEL once any differs. It always reads
  CANCEL on a new foul and on one marked deleted · Main screen when opened from the Main screen; otherwise
  the Fouls screen, scrolled back to the top ·
  `refbox/src/app/view_builders/keypad_pages/foul_add.rs:45`, what it opened with
  `refbox/src/app/mod.rs:6094`, handler `refbox/src/app/mod.rs:6006`
- **SCR-ADDFOUL-04** · "DELETE" `delete` (orange) · Marks the foul for deletion (a new, unsaved foul is
  simply removed from the list) · Only when editing an existing row from the Fouls screen · Fouls
  screen (SCR-FOULS), scrolled back to the top · `refbox/src/app/view_builders/keypad_pages/foul_add.rs:54`, rule
  `refbox/src/penalty_editor.rs:257`
- **SCR-ADDFOUL-05** · "DONE" `done` or "APPLY" `apply` (green) · Opened from the Main screen: APPLY records
  the foul in the game at once. Opened from the Fouls screen: APPLY adds it to the list, or saves the edit,
  as an unsaved change until APPLY on that screen; on a foul marked deleted it brings the foul back as an
  edit. DONE only closes the page, as BACK does: the row keeps its colour and any earlier unsaved edit ·
  Reads DONE while SCR-ADDFOUL-03 reads BACK, APPLY otherwise. APPLY is greyed until an infraction other
  than "?" is chosen. DONE is always pressable. No player number is needed: on a
  Black or White foul it is optional (and greyed when TRACK CAP NUMBER is NO), and an equal foul has
  none · Main screen, or the Fouls screen
  (SCR-FOULS) scrolled back to the top · `refbox/src/app/view_builders/keypad_pages/foul_add.rs:66`, rule `foul_add.rs:103`,
  handler `refbox/src/app/mod.rs:5988`

## Group (d): Portal

These three pages deal with the game site: the official Portal (the UWH Portal in Hockey 6v6 and
3v3, the UWR Portal in Rugby) or a custom (third-party) site. Beep Test has no game site and none of
them. The Portal-related pieces described elsewhere are not repeated here: the Portal status tile in
the time banner (SCR-BANNER-08), the Portal confirmation pages (SCR-CONFIRM-04 to -12), and the
Portal fields on the Game Options page (SCR-GAMEOPTS-13 to -17, -19, -20). How results are queued,
retried and expired is a Part 2 behaviour (BEH-PORTAL); here each page says only what it shows and
what its buttons do.

### Portal login page

How you reach it: ACCESS TOKEN on the Game Options page (SCR-GAMEOPTS-16), which is there only when
the game source is the Portal or a custom site (MANUAL never reaches this page) and is pressable only
when an event is held. Opening it from there is refused while a game is in progress (anything but
between games), with SCR-CONFIRM-11 instead. It is also reopened by OK on SCR-CONFIRM-05 and
SCR-CONFIRM-06 after a failed login; that route does not repeat the game-in-progress check. Those two
pages appear only while Settings is still open (a login answer that arrives after Settings was left
changes nothing on screen), so this route always returns to the open settings. Built by
`refbox/src/app/view_builders/keypad_pages/portal_login.rs:8` inside the keypad page
(`refbox/src/app/view_builders/keypad_pages/mod.rs:165`); opened at `refbox/src/app/mod.rs:5872`, game
check `refbox/src/app/mod.rs:5880`, reopened `refbox/src/app/mod.rs:7802`. It uses the Keypad panel
(SCR-KEYPAD) on the left, and shows the time banner and the timeout ribbon like every keypad page.

- **SCR-PORTALLOGIN-01** · "CODE" `portal-login-code` with the code typed so far · The title row of
  the keypad panel (SCR-KEYPAD-01) on this page. The value starts at "0" and shows the digits as a
  number. Note: because it is held as a number, a code that begins with 0 loses its leading zeros
  (typing 0 then 4 shows "4" and sends 4) · Always · — ·
  `refbox/src/app/message.rs:1368`, value `refbox/src/app/view_builders/keypad_pages/mod.rs:235`,
  starting value `refbox/src/app/mod.rs:5850`, digit handling `refbox/src/app/mod.rs:5857`
- **SCR-PORTALLOGIN-02** · Number pad (SCR-KEYPAD-02) · Enters the confirmation code. A digit that
  would take the code past 999999 (six digits) is ignored · Always shown (this page never shows the
  player grid) and always pressable · — · `refbox/src/app/view_builders/keypad_pages/mod.rs:284`,
  maximum `refbox/src/app/message.rs:1355`
- **SCR-PORTALLOGIN-03** · "Please go to the { UWH or UWR } Portal >> Event Management >> Referee
  Management, click on the + button to add a new Refbox, and enter this Refbox ID: { Refbox ID } The
  { UWH or UWR } Portal will then provide a confirmation code for you to enter to the left using the
  number pad. Press APPLY once you have entered the code" `portal-login-instructions` · Tells the
  operator how to get a code from the Portal. The portal name is "UWH" in Hockey 6v6 and 3v3 and "UWR"
  in Rugby · When the game source is the Portal · — ·
  `refbox/src/app/view_builders/keypad_pages/portal_login.rs:21`, name
  `refbox/src/app/view_builders/shared_elements.rs:451`
- **SCR-PORTALLOGIN-04** · "Please provide this Refbox ID to your site: { Refbox ID } Then enter the
  confirmation code that your site provides using the number pad and press APPLY"
  `custom-login-instructions` · The same, in general words, because the app does not know a custom
  site's menus · When the game source is a custom site · — ·
  `refbox/src/app/view_builders/keypad_pages/portal_login.rs:18`
- **SCR-PORTALLOGIN-05** · The Refbox ID (a number inside the instructions) · Identifies this refbox
  to the site, which pairs it with the code. It is a random number from 1 to 999999, chosen the first
  time it is needed and kept in memory only: it changes each time the app starts and each time the
  game source moves to a different site (the connection to the site is rebuilt) · Always, inside
  SCR-PORTALLOGIN-03 or -04 · — · `refbox/src/app/mod.rs:5849`,
  `uwh-common/src/uwhportal/mod.rs:214`, rebuilt `refbox/src/app/mod.rs:2838`
- **SCR-PORTALLOGIN-06** · "CANCEL" `cancel` (red) · Leaves without sending the code · Always ·
  Game Options page (SCR-GAMEOPTS) when the settings being edited are still open, which is the
  only case in normal use; the Portal detail page (SCR-PORTALDETAIL) when they are not (no route
  reaches the login page without settings any more: SCR-CONFIRM-05 / -06 now appear only inside
  Settings) · `refbox/src/app/view_builders/keypad_pages/portal_login.rs:32`, landing
  `refbox/src/app/mod.rs:7175`
- **SCR-PORTALLOGIN-07** · "APPLY" `apply` (green), or "Loading..." `loading` · Sends the code and the
  Refbox ID to the site for the held event (or, if no settings are being edited, the linked event).
  The ACCESS TOKEN box on Game Options is set to "Checking..." `access-token-checking` while the
  answer is awaited. APPLY does not check for a game in progress itself. The label reads "Loading..."
  once the code has been sent, but the page is left in the same step, so in practice the operator
  never sees it · Greyed until a code is typed (any number above 0) · Leaves at once, like CANCEL: Game Options page (SCR-GAMEOPTS)
  normally, the Portal detail page (SCR-PORTALDETAIL) when no settings are being edited. When the
  site answers: (a) the key is accepted: it is saved at once against that site and event, ACCESS
  TOKEN turns "Connected" (only if the held event is still the one the code was sent for), yellow
  "Score not sent" results are retried on the next try (red "Score send error" and "Stats not sent"
  rows are left for the operator: Retry, or RETRY ALL), the schedule is fetched again, and the app
  opens the Game
  Options page; (b) the code is wrong, or the site was not expecting this refbox: SCR-CONFIRM-05;
  (c) the site sends a key that is empty or cannot be used: SCR-CONFIRM-06. (d) No answer within 10
  seconds, a network failure, or any other error answer from the site (any other status, or a reply
  without a key or a known reason): nothing is shown on screen (a log line only). After (b), (c) and
  (d), if the held event is still the one the code was sent for, ACCESS TOKEN checks the saved key
  afresh and shows the result, or shows "Tap to Connect" at once if there is none. (e) An
  answer from a site the refbox has since switched away from is thrown away silently and the screen
  does not change. (f) If the operator has left Settings before the answer arrives (during the
  up-to-10-second wait), nothing on screen changes, whatever the answer, and one log line says so:
  the game screen or wherever the operator is stays as it is. An accepted key is still saved against
  that site and event, results are still retried, and the schedule is still fetched again, exactly
  as in (a); reopening Settings then shows the saved key's state. Note: APPLY with no event to send
  for (none held in the settings and none linked) sends nothing, logs one line, and leaves as CANCEL
  does; no normal route reaches that case ·
  `refbox/src/app/view_builders/keypad_pages/portal_login.rs:44`, rule `portal_login.rs:62`, sent
  `refbox/src/app/mod.rs:7113`, event `refbox/src/app/mod.rs:7106`, no event
  `refbox/src/app/mod.rs:7120`, Checking `refbox/src/app/mod.rs:7115`, request
  `refbox/src/app/mod.rs:2538`, every error silent `refbox/src/app/mod.rs:2560`,
  `uwh-common/src/uwhportal/mod.rs:249`, timeout
  `refbox/src/app/mod.rs:92`, answer `refbox/src/app/mod.rs:8464`, stale answer
  `refbox/src/app/mod.rs:8465`, unusable key `refbox/src/app/mod.rs:8528`, saved
  `refbox/src/app/mod.rs:8537`, retried `refbox/src/app/mod.rs:8581`, schedule
  `refbox/src/app/mod.rs:8592`, Game Options `refbox/src/app/mod.rs:8598`, wrong code
  `refbox/src/app/mod.rs:8604`, screen left alone after Settings `refbox/src/app/mod.rs:8607`,
  re-check on entering Settings
  `refbox/src/app/mod.rs:4539`, `refbox/src/app/mod.rs:4549`, tab switch `refbox/src/app/mod.rs:6340`,
  retry rules `refbox/src/portal_manager/mod.rs:1201`, `refbox/src/portal_manager/health.rs:32`

### Portal detail page

The "CONNECTION STATUS" page: a list of every game result still waiting to be sent, the last few
that were sent, and any problem with the connection.

How you reach it: tapping the Portal status tile in the time banner (SCR-BANNER-08) on any screen
that shows it, this page included; SEE QUEUED RESULTS on SCR-CONFIRM-10; BACK and Retry / Discard
on the Portal attention page (SCR-PORTALATTN); and, rarely, CANCEL or APPLY on the Portal login page
when no settings are being edited (SCR-PORTALLOGIN-06, -07). It always opens scrolled to the top.
Built by `refbox/src/app/view_builders/portal_detail.rs:32`; drawn at `refbox/src/app/mod.rs:9579`.
Shows the short time banner (not locked: tapping it opens Time Edit) and the timeout ribbon
(`refbox/src/app/mod.rs:9732`).

- **SCR-PORTALDETAIL-01** · "CONNECTION STATUS" `portal-summary-title` · Page title, above the list ·
  Always · — · `refbox/src/app/view_builders/portal_detail.rs:46`
- **SCR-PORTALDETAIL-02** · The list: three rows visible at a time, in this fixed order: the
  connection-unavailable row (-03), the access-token row (-04), score errors (-05) oldest first,
  scores not sent (-06) oldest first, stats not sent (-07) oldest first, then recent successes (-08)
  newest first. Unused slots are blank grey bars. The list updates by itself while the page is open,
  as results are sent or age · Always. With nothing waiting, no problem and nothing sent since the
  app started, all three slots are blank · — ·
  `refbox/src/app/view_builders/portal_detail.rs:70`, blank slots `portal_detail.rs:78`, order
  `refbox/src/portal_manager/mod.rs:1336`
- **SCR-PORTALDETAIL-03** · "Connection unavailable — results will not upload"
  `portal-row-startup-failed` (red, cannot be tapped) · Says the Portal part of the app could not
  start when the app launched (the connection to the site could not be created, which happens only
  when the app's secure-connection set-up itself fails, not when the network is down or the address is
  plain http; or neither the settings folder nor the temporary folder could be read), so nothing can
  be sent until the app is
  restarted. While it shows, no row on the page responds to a tap except the access-token row, and
  RETRY ALL is greyed · When the Portal part failed to start · — ·
  `refbox/src/app/view_builders/portal_detail.rs:137`, set `refbox/src/app/mod.rs:4745`,
  `refbox/src/app/mod.rs:4760`,
  `refbox/src/app/mod.rs:4795`, taps ignored `refbox/src/app/mod.rs:6141`, cause
  `uwh-common/src/uwhportal/mod.rs:176`, http address still built `refbox/src/app/mod.rs:1426`
- **SCR-PORTALDETAIL-04** · "Access token expired — tap to re-login" `portal-row-token-expired` (red
  button) · Says the last check of the refbox's access key failed. Tapping opens Game Options, where
  ACCESS TOKEN leads to the login page. Note: a server error on the site also shows as "Access token
  expired". Note: the tap opens Settings afresh, so if this page was reached by SEE QUEUED RESULTS,
  the settings being edited there are thrown away · When the latest key check failed for a reason
  other than not reaching the site: the site refused the key, answered with an error, or the refbox
  holds no key for the linked event. Cleared by a successful login or a later check that passes. A
  check that cannot reach the site does not add this row · Game Options page (SCR-GAMEOPTS) ·
  `refbox/src/app/view_builders/portal_detail.rs:143`, set `refbox/src/portal_manager/mod.rs:1177`,
  unreachable `refbox/src/portal_manager/mod.rs:1192`, cleared `refbox/src/portal_manager/mod.rs:1201`,
  any failure `refbox/src/portal_manager/health.rs:319`, no key `refbox/src/portal_manager/mod.rs:206`,
  settings replaced `refbox/src/app/mod.rs:4553`
- **SCR-PORTALDETAIL-05** · "Game { game number } Score send error, tap to fix" `portal-row-stuck`
  (red button) · A game whose score has not been accepted and has been waiting 30 minutes or more.
  Tapping opens the attention page for that game · Score not accepted, waiting 30 minutes or more
  (counted from when the game was queued, or from the last Retry / RETRY ALL). The tap does nothing
  while SCR-PORTALDETAIL-03 shows · Portal attention page (SCR-PORTALATTN) ·
  `refbox/src/app/view_builders/portal_detail.rs:150`, 30-minute rule
  `refbox/src/portal_manager/mod.rs:513`, tap `refbox/src/app/mod.rs:6140`, outcome
  `refbox/src/app/mod.rs:1318`
- **SCR-PORTALDETAIL-06** · "Game { game number } Score not sent, tap to retry" `portal-row-pending`
  followed by "(attempt { count })" `portal-row-attempt-suffix` (yellow button) · A game whose score
  has not been accepted yet, still inside its first 30 minutes, and which the app is retrying by
  itself; the count is how many tries have been made. Tapping asks for another try straight away and
  stays on this page · Score not accepted, waiting under 30 minutes. The tap does nothing while
  SCR-PORTALDETAIL-03 shows · — · `refbox/src/app/view_builders/portal_detail.rs:162`, suffix
  `portal_detail.rs:174`, retry now `refbox/src/app/mod.rs:6167`,
  `refbox/src/portal_manager/mod.rs:1126`
- **SCR-PORTALDETAIL-07** · "Game { game number } Stats not sent, tap to fix"
  `portal-row-stats-pending` (yellow button) · A game whose score was accepted but whose game stats
  (goals, penalties) were not. It never turns red and has no attempt count. Tapping opens the
  attention page for that game · Score accepted, stats outstanding. The tap does nothing while
  SCR-PORTALDETAIL-03 shows · Portal attention page (SCR-PORTALATTN) ·
  `refbox/src/app/view_builders/portal_detail.rs:184`, never red
  `refbox/src/portal_manager/mod.rs:518`
- **SCR-PORTALDETAIL-08** · "Game { game number } · Submitted { minutes } min ago"
  `portal-row-recent` (green, cannot be tapped) · A game result that was sent. The minutes are whole
  minutes, rounded down · The last 5 results sent since the app started, one row per game: a game
  sent again (the same event and game number, played again) replaces its earlier row and shows as the
  newest. The replaced row is dropped first, so no other game's row is pushed out while that earlier
  row is still among the last 5; if it had already fallen off the list, the new row is a sixth and the
  oldest row is evicted (`refbox/src/portal_manager/mod.rs:1309`, `refbox/src/portal_manager/mod.rs:1315`). The list is held in memory only and is empty
  after a restart · — · `refbox/src/app/view_builders/portal_detail.rs:194`, cap
  `refbox/src/portal_manager/mod.rs:21`, one per game `refbox/src/portal_manager/mod.rs:1309`, minutes
  `refbox/src/portal_manager/mod.rs:1378`
- **SCR-PORTALDETAIL-09** · Scroll arrows (up and down, no text) down the right of the list · Move the
  list one row at a time · Shown always; pressable only when there are more than three rows, up when
  not at the top and down when not at the bottom · — ·
  `refbox/src/app/view_builders/portal_detail.rs:86`, rule
  `refbox/src/app/view_builders/shared_elements.rs:73`, handler `refbox/src/app/mod.rs:5521`
- **SCR-PORTALDETAIL-10** · "BACK" `back` (red, bottom left) · Closes the page · Always · Where the page
  was first opened from: the Settings page that raised SCR-CONFIRM-10, when it was reached by SEE QUEUED
  RESULTS (the settings being edited are kept, including when the operator went on to the attention page
  and back, or tapped the status tile meanwhile, but not after a tap on the access-token row, see
  SCR-PORTALDETAIL-04); Score Confirmation, when the tile was tapped there or on the Add Score page
  opened from there (a goal being entered is dropped) and the score is still waiting to be confirmed
  (a tap on the access-token row loses this way back too); otherwise the Main screen, whatever screen
  the status tile was tapped on ·
  `refbox/src/app/view_builders/portal_detail.rs:98`, handler `refbox/src/app/mod.rs:6769`, target
  `refbox/src/app/mod.rs:1203`, remembered on open `refbox/src/app/mod.rs:1248`
- **SCR-PORTALDETAIL-11** · "RETRY ALL" `portal-retry-all` (blue, bottom right) · Asks for every
  waiting result to be sent again on the next try: red rows go back to yellow with the attempt count
  at 0 and their 30-minute count restarted, and each stats-not-sent game gets one stats try. It is a
  plain resend, not the overwrite that the attention page's Retry does. Stays on this page ·
  Pressable only when the list has at least one red or yellow game row (-05, -06 or -07) and the
  Portal part started (no SCR-PORTALDETAIL-03); greyed otherwise · — ·
  `refbox/src/app/view_builders/portal_detail.rs:103`, rule `portal_detail.rs:63`, handler
  `refbox/src/app/mod.rs:6189`, effect `refbox/src/portal_manager/mod.rs:1077`

### Portal attention page

The page for one game result that needs a decision: retry it or discard it.

How you reach it: tapping a red "Score send error" row (SCR-PORTALDETAIL-05) or a yellow "Stats not
sent" row (SCR-PORTALDETAIL-07) on the Portal detail page. It opens with the discard not yet armed.
Built by `refbox/src/app/view_builders/portal_attention_action.rs:33`; drawn at
`refbox/src/app/mod.rs:9586`; opened `refbox/src/app/mod.rs:6159`. Shows the short time banner (not
locked) and the timeout ribbon (`refbox/src/app/mod.rs:9732`). Tapping the status tile in the banner,
when the tile is shown (SCR-BANNER-08), goes to the Portal detail page.

- **SCR-PORTALATTN-01** · "Game { game number } submission error" `portal-page-title-attention` ·
  Page title, naming the game · Always · — ·
  `refbox/src/app/view_builders/portal_attention_action.rs:52`
- **SCR-PORTALATTN-02** · "The game result has not been accepted" `portal-page-attention-info`, or
  "The score was accepted. Only the game stats (goals, penalties) were not sent."
  `portal-page-attention-stats-info` · First line of the grey note: what went wrong · The second
  wording when the game's score was accepted and only its stats are outstanding (a "Stats not sent"
  game); the first otherwise. The same test decides what Retry does · — ·
  `refbox/src/app/view_builders/portal_attention_action.rs:57`, test
  `refbox/src/portal_manager/mod.rs:976`
- **SCR-PORTALATTN-03** · "Stored game result: Light { white score } - Dark { black score }"
  `portal-page-attention-score` · Second line: the score the refbox holds for the game, White as
  "Light" and Black as "Dark" · Always · — ·
  `refbox/src/app/view_builders/portal_attention_action.rs:66`
- **SCR-PORTALATTN-04** · "You can Retry if connection is verified, or discard to clear the error"
  `portal-page-attention-remediation` · Third line: the two choices · Always · — ·
  `refbox/src/app/view_builders/portal_attention_action.rs:72`
- **SCR-PORTALATTN-05** · "BACK" `back` (red, left) · Leaves without changing anything · Always ·
  Portal detail page (SCR-PORTALDETAIL), scrolled to the top ·
  `refbox/src/app/view_builders/portal_attention_action.rs:102`, handler
  `refbox/src/app/mod.rs:6087`
- **SCR-PORTALATTN-06** · "Discard this game result" `portal-action-discard` (yellow, middle), then
  "TAP AGAIN TO CONFIRM DISCARD" `portal-action-discard-confirm` (red) · Removes the game result from
  the waiting list without sending it; whatever the site already holds for that game stands. The
  first tap only arms it: the button turns red and changes its label, and the page stays. A second
  tap carries out the discard. It stays armed until that second tap or until the page is left;
  reopening the page starts it unarmed again. If the removal cannot be saved, the result is kept
  (the row stays on the list) and only a log line says so · Always pressable. The red label shows
  once armed · First tap: stays on this page. Second tap: Portal detail page (SCR-PORTALDETAIL),
  scrolled to the top, whether or not the discard succeeded ·
  `refbox/src/app/view_builders/portal_attention_action.rs:84`, handler
  `refbox/src/app/mod.rs:6195`, save failure `refbox/src/portal_manager/mod.rs:1143`
- **SCR-PORTALATTN-07** · "Retry this / game result" `portal-action-force-submit` (green, right) ·
  For a score not accepted: sends the score again marked to overwrite what the site holds for the
  game, at once, with the attempt count at 0 and the 30-minute count restarted (so the row goes back
  to yellow). For a "Stats not sent" game: one more try at sending the stats only; the score is not
  sent again · Always pressable · Portal detail page (SCR-PORTALDETAIL), scrolled to the top ·
  `refbox/src/app/view_builders/portal_attention_action.rs:98`, handler
  `refbox/src/app/mod.rs:6174`, choice `refbox/src/app/mod.rs:1336`, overwrite
  `refbox/src/portal_manager/mod.rs:1043`, stats `refbox/src/portal_manager/mod.rs:967`
- **SCR-PORTALATTN-08** · The Portal detail page drawn in place of this page · If the game result
  leaves the waiting list while the page is open (it was sent in the background, or it was removed),
  the page is replaced by the Portal detail list, scrolled to the top. Its rows, BACK and RETRY ALL
  work as on the detail page. Note: the app still counts itself as on the attention page, and the
  scroll arrows' handler does not allow for that, so with more than three rows a tap on a scroll
  arrow here would stop the app (code reading only, not run) · When the game is no longer waiting ·
  — · `refbox/src/app/mod.rs:9603`, scroll handler `refbox/src/app/mod.rs:5531`

## Group (e): Beep Test

Beep Test is the app mode for running a referee or player fitness test: timed laps grouped into
levels; in the standard schedules each level's laps are shorter than the last level's. The app is put
into this mode with APP MODE on App Options (SCR-APPOPTS-01), then the confirmation page
(SCR-CONFIRM-08) and a restart, and opens on the Beep Test screen whenever it starts in this mode
(`refbox/src/app/mod.rs:4806`). The game screens and their settings (groups a to d) are not used in
this mode; the one exception is the startup rollback notice described at SCR-UPDATES-06.

None of the Beep Test screens draws the time banner or the timeout ribbon (the Beep Test builders do
not build a banner; ribbon left out at `refbox/src/app/mod.rs:9741`, `refbox/src/app/mod.rs:9746`).
The test keeps running while the Beep Test settings pages are open: the app's 10-times-a-second
Beep Test tick runs whatever screen is shown (`refbox/src/app/mod.rs:9799`). The rules that drive the
test itself (lap timing, the whistle and buzzer, the end of the schedule) belong to Part 2; this part
describes only what each screen shows and does.

"The test has run" below means START has been pressed since the app started, since the last RESET, or
since the schedule last finished (`refbox/src/app/mod.rs:8774`, cleared at
`refbox/src/app/mod.rs:2332`).

### Beep Test screen

How you reach it: the screen the app opens on in Beep Test mode (`refbox/src/app/mod.rs:4806`); also
BACK, CANCEL or DONE on the Beep Test settings page (SCR-BEEPSETTINGS-07, -08). Built by
`refbox/src/app/view_builders/beep_test.rs:45`; called from `refbox/src/app/mod.rs:9614`. It has no
title. Layout: three readout tiles across the top, the levels table below them, and three buttons
along the bottom.

- **SCR-BEEPTEST-01** · First tile: "START IN" `beep-test-top-start-in-label` or "TIME"
  `beep-test-top-time-label`, with a time as m:ss · Shows the time left in the current lap, counting
  down. Before START it shows the length of the count-in before the first lap (10 seconds unless the
  settings file says otherwise); during the count-in it counts that down. Not pressable · Always.
  Reads START IN before START and during the count-in (level 0), TIME from the first lap on · — ·
  `refbox/src/app/view_builders/beep_test.rs:78`, `beep_test.rs:84`, count-in length
  `refbox/src/beep_test/snapshot.rs:55`, idle clock `refbox/src/beep_test/cadence.rs:203`
- **SCR-BEEPTEST-02** · Second tile: "LEVEL" `beep-test-top-level-label` with a number · Shows the
  level being run. 0 before START and during the count-in, then 1, 2 and so on. Not pressable · Always
  · — · `refbox/src/app/view_builders/beep_test.rs:69`, `beep_test.rs:85`
- **SCR-BEEPTEST-03** · Third tile: "LAP" `beep-test-top-lap-label` with a number · Shows the lap
  being run, counted across the whole test, not restarting at each level: 0 before START and during
  the count-in, 1 for the first lap of level 1, and so on. Not pressable · Always · — ·
  `refbox/src/app/view_builders/beep_test.rs:73`, `beep_test.rs:86`, count
  `refbox/src/beep_test/cadence.rs:314`
- **SCR-BEEPTEST-04** · Levels table (numbers only, no text): one column per level, up to 10, left to
  right. The column heading is the level number; under it one cell per lap in that level, each showing
  the lap time in seconds. Headings are green for a level still to come, yellow for the level being
  run, and grey for a finished level. Cells are grey for laps already run (all of a finished level's,
  and the earlier laps of the current level), blue for the lap being run (also while paused), and
  light grey otherwise · Shows the schedule and where the test is in it. Not pressable · Always. Before
  START and during the count-in every heading is green and no cell is marked · — ·
  `refbox/src/app/view_builders/beep_test.rs:210`, colours `beep_test.rs:347`, `beep_test.rs:381`,
  marking `beep_test.rs:257`, count-in `beep_test.rs:332`
- **SCR-BEEPTEST-05** · "RESET" `beep-test-reset` (red, or grey when not pressable) · Stops the test
  and puts the screen back to its starting state: START IN with the count-in time, LEVEL 0, LAP 0, no
  marking in the table, and START on the right-hand button. The same happens by itself when the last
  lap of the last level ends · Pressable only when the test has run and is paused; greyed before
  START and while the test is running · — · `refbox/src/app/view_builders/beep_test.rs:124`, handler
  `refbox/src/app/mod.rs:8796`, reset `refbox/src/app/mod.rs:2332`, at the end
  `refbox/src/app/mod.rs:8817`
- **SCR-BEEPTEST-06** · "SETTINGS" `settings` (light grey) · Opens the Beep Test settings · Always,
  also while the test is running (it keeps running) · Beep Test settings page (SCR-BEEPSETTINGS) ·
  `refbox/src/app/view_builders/beep_test.rs:132`, handler `refbox/src/app/mod.rs:8869`
- **SCR-BEEPTEST-07** · Start button, one of: "START" `beep-test-start` (green), "PAUSE"
  `beep-test-pause` (yellow), "RESUME" `beep-test-resume` (blue) · START begins the count-in and then
  the first lap. PAUSE stops the clock where it is. RESUME carries on from where it was paused, without
  starting the lap again · START when the test has not run; PAUSE while the test is running; RESUME
  while it is paused · — · `refbox/src/app/view_builders/beep_test.rs:108`, handlers
  `refbox/src/app/mod.rs:8765`, `refbox/src/app/mod.rs:8788`

### Beep Test settings page

How you reach it: SETTINGS on the Beep Test screen (SCR-BEEPTEST-06); also the way back from its own
sub-pages. Built by `refbox/src/app/view_builders/beep_test_settings.rs:46`; opened at
`refbox/src/app/mod.rs:8869`. It has no title. Opening it holds a working copy of the settings, as
the game settings do; only the APP MODE choice on this page is held (the other settings it reaches
are held and saved by their own pages). Nothing in group (b) other than what this page reaches is
available in Beep Test mode; in particular there is no Updates page, MANAGE REMOTES, ALARM BUTTON or
player display brightness here.

- **SCR-BEEPSETTINGS-01** · "APP MODE" `app-mode` with "HOCKEY6V6" `hockey6v6`, "HOCKEY3V3"
  `hockey3v3`, "RUGBY" `rugby` or "BEEP TEST" `beep-test` · Chooses the mode to change to; each tap
  moves to the next in that order, wrapping round. It opens on BEEP TEST. The choice is only held: it
  takes effect through RESTART TO APPLY (SCR-BEEPSETTINGS-08). Note: opening SOUND SETTINGS, EDIT
  LEVELS or LANGUAGE replaces the working copy with a fresh one, so a mode chosen here and not yet
  applied is lost on the way back (it reads BEEP TEST again and RESTART TO APPLY is gone) · Pressable
  only when the test has not run; greyed (still showing the held mode) otherwise · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:65`, handler `refbox/src/app/mod.rs:7513`, order
  `refbox/src/app/view_builders/configuration.rs:254`, names `refbox/src/config.rs:735`, fresh copies `refbox/src/app/mod.rs:8923`, `refbox/src/app/mod.rs:9015`,
  `refbox/src/app/mod.rs:9116`
- **SCR-BEEPSETTINGS-02** · "EDIT LEVELS" `beep-test-edit-levels` · Opens the schedule editor ·
  Pressable only when the test has not run; greyed otherwise · Edit Levels page (SCR-BEEPLEVELS) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:57`, handler `refbox/src/app/mod.rs:9116`
- **SCR-BEEPSETTINGS-03** · "SOUND SETTINGS" `sound-settings` · Opens the sound settings · Always, also
  while the test is running · Beep Test sound page (SCR-BEEPSOUND) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:53`, handler `refbox/src/app/mod.rs:9015`
- **SCR-BEEPSETTINGS-04** · "DISPLAY LAYOUT" `front-display-layout` with "DEFAULT" `layout-default`,
  "CLASSIC" `layout-classic`, "BIG TIME" `layout-big-time`, "CORNERS" `layout-corners` or "SCORES ONLY"
  `layout-scores-only` · Chooses the layout of the player display windows; each tap moves to the next
  in that order and changes the display windows at once. It is not saved: the app starts on DEFAULT
  every time · Pressable only when no LED panel is connected and the test has not run. With an LED
  panel it reads DEFAULT and is greyed `[hardware]`; after the test has run it is greyed but still
  shows the layout chosen · — · `refbox/src/app/view_builders/beep_test_settings.rs:94`, panel rule
  `refbox/src/sim_frame.rs:56`, handler `refbox/src/app/mod.rs:8855`, start value
  `refbox/src/app/mod.rs:4870`
- **SCR-BEEPSETTINGS-05** · "LANGUAGE" `language` · Opens the language picker · Pressable only when the
  test has not run; greyed otherwise · Beep Test language page (SCR-BEEPLANG) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:76`, handler `refbox/src/app/mod.rs:8923`
- **SCR-BEEPSETTINGS-06** · Layout preview (a picture, no text) · Shows how the player display looks
  in the layout DISPLAY LAYOUT shows · Always · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:106`, pictures `beep_test_settings.rs:982`
- **SCR-BEEPSETTINGS-07** · "BACK" `back` or "CANCEL" `cancel` (red) · Leaves settings and drops a held
  APP MODE choice · Always pressable. Reads CANCEL while the mode held on APP MODE differs from the mode
  in use and the test has not run, BACK otherwise · Beep Test screen (SCR-BEEPTEST) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:140`, handler `refbox/src/app/mod.rs:9282`
- **SCR-BEEPSETTINGS-08** · "DONE" `done` (green) or "RESTART TO APPLY" `restart-to-apply` (blue), bottom
  right · DONE only closes the page, as BACK does. RESTART TO APPLY saves the new
  mode and restarts the app in it, at once, with no confirmation page. It also unlinks the linked
  event, and when the game source is the Portal it discards any game results still waiting to be sent.
  Normally there are none: switching into Beep Test on the Portal goes through the confirmation page
  (SCR-CONFIRM-08), whose restart already empties that list · Always pressable. Reads RESTART TO APPLY while the mode held on APP MODE differs from the mode in use and the test has not run,
  DONE otherwise · Beep Test screen (SCR-BEEPTEST), or — (the app restarts) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:146`, handler `refbox/src/app/mod.rs:9667`,
  discard `refbox/src/app/mod.rs:9693`, earlier
  emptying `refbox/src/app/mod.rs:3573`, `refbox/src/app/mod.rs:4245`

### Beep Test sound page

How you reach it: SOUND SETTINGS on the Beep Test settings page (SCR-BEEPSETTINGS-03); also on return
from the Beep Test buzzer page. Built by `refbox/src/app/view_builders/beep_test_settings.rs:196`;
opened at `refbox/src/app/mod.rs:9015`. It is a smaller Sound Options page (SCR-SOUNDOPTS): six of its
settings, in two rows of three, with the same meaning and the same saved values. "Sound on" below
means SOUND ENABLED is YES on the page. Not on this page: MANAGE REMOTES, ALARM BUTTON, AUTO SOUND
START PLAY, AUTO SOUND STOP PLAY and REFRESH OUTPUT. Note: the buzzer at the end of each lap sounds
only when AUTO SOUND START PLAY is on (`refbox/src/app/mod.rs:2310`), and that setting cannot be seen
or changed in Beep Test mode.

- **SCR-BEEPSOUND-01** · "SOUND ENABLED:" `sound-enabled` with YES / NO · As SCR-SOUNDOPTS-01 · Always ·
  — · `refbox/src/app/view_builders/beep_test_settings.rs:205`
- **SCR-BEEPSOUND-02** · "ABOVE WATER VOLUME:" `above-water-volume` with OFF / LOW / MEDIUM / HIGH /
  MAX · As SCR-SOUNDOPTS-05 · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:215`
- **SCR-BEEPSOUND-03** · "WHISTLE ENABLED:" `whistle-enabled` with YES / NO · Whether the whistle plays
  (SCR-SOUNDOPTS-04); in Beep Test it is the whistle before the end of each lap · Greyed unless sound
  is on · — · `refbox/src/app/view_builders/beep_test_settings.rs:227`, when
  `refbox/src/app/mod.rs:2314`
- **SCR-BEEPSOUND-04** · "BUZZER SOUND:" `buzzer-sound` with the sound's name in capitals (as
  SCR-SOUNDOPTS-02) · Opens the buzzer picker · Greyed unless sound is on · Beep Test buzzer page
  (SCR-BEEPBUZZER) · `refbox/src/app/view_builders/beep_test_settings.rs:241`, handler
  `refbox/src/app/mod.rs:9078`
- **SCR-BEEPSOUND-05** · "UNDERWATER VOLUME:" `underwater-volume` with OFF / LOW / MEDIUM / HIGH / MAX ·
  As SCR-SOUNDOPTS-08 · Greyed unless sound is on · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:255`
- **SCR-BEEPSOUND-06** · "WHISTLE VOLUME:" `whistle-volume` with OFF / LOW / MEDIUM / HIGH / MAX · As
  SCR-SOUNDOPTS-07 · Greyed unless sound is on and WHISTLE ENABLED is YES · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:267`
- **SCR-BEEPSOUND-07** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away the page's held changes,
  a buzzer chosen on the buzzer page included · Always pressable. Reads CANCEL once any sound setting
  on the page differs from the saved settings · Beep Test settings page (SCR-BEEPSETTINGS) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:1014`, handler `refbox/src/app/mod.rs:9073`
- **SCR-BEEPSOUND-08** · "APPLY" `apply` (green) · Saves all the sound settings on the page, the
  buzzer sound included, and puts them into use · Greyed until something differs from the saved
  settings · Beep Test settings page (SCR-BEEPSETTINGS) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:1019`, handler `refbox/src/app/mod.rs:9062`

### Beep Test buzzer page

How you reach it: BUZZER SOUND on the Beep Test sound page (SCR-BEEPSOUND-04), when sound is on. Built
by `refbox/src/app/view_builders/beep_test_settings.rs:844`. It looks like the Buzzer Sound page
(SCR-BUZZER) but its APPLY does not save.

- **SCR-BEEPBUZZER-01** · Twelve sound buttons in three rows of four, named as in SCR-SOUNDOPTS-02
  (fixed names) · Tap to choose a sound; the chosen one is blue · Always · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:854`, grid
  `refbox/src/app/view_builders/shared_elements.rs:1608`, handler `refbox/src/app/mod.rs:9086`
- **SCR-BEEPBUZZER-02** · "BACK" `back` or "CANCEL" `cancel` (red) · Returns and sets the held buzzer
  back to the saved one. Note: this also drops a buzzer chosen on an earlier visit to this page and not
  yet saved on the sound page · Always pressable. Reads CANCEL once the choice differs from the saved
  buzzer sound, BACK otherwise · Beep Test sound page (SCR-BEEPSOUND) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:870`, handler `refbox/src/app/mod.rs:9474`
- **SCR-BEEPBUZZER-03** · "TEST" `test` (blue) · Plays the chosen sound, as SCR-BUZZER-03 · Always · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:871`, handler `refbox/src/app/mod.rs:9093`
- **SCR-BEEPBUZZER-04** · "DONE" `done` or "APPLY" `apply` (green) · APPLY returns to the sound page with
  the chosen sound held there; it is saved only by that page's APPLY (SCR-BEEPSOUND-08), unlike
  SCR-BUZZER-04. DONE only closes the page, as BACK does · Always pressable. Reads APPLY once the choice
  differs from the saved buzzer sound, DONE otherwise · Beep Test sound page (SCR-BEEPSOUND) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:884`, handler `refbox/src/app/mod.rs:9467`

### Edit Levels page

How you reach it: EDIT LEVELS on the Beep Test settings page (SCR-BEEPSETTINGS-02), only before the
test has run. Built by `refbox/src/app/view_builders/beep_test_settings.rs:399`; opened at
`refbox/src/app/mod.rs:9116`. It opens with the saved schedule and level 1 chosen. Every change on
the page is held until APPLY. Left: the levels table with LEVEL, TIME and COUNT rows under it. Right:
the court-length presets. The schedule as delivered is REF 25M (`refbox/src/config.rs:348`).

- **SCR-BEEPLEVELS-01** · Levels table, as SCR-BEEPTEST-04 but pressable: one column per level (up to
  10), heading = level number, one cell per lap showing the lap time in seconds. Headings are green,
  the chosen level's yellow; cells are light grey, the chosen level's blue. Room is kept for five laps
  per level; a level given more laps in the settings file shows only five · Tap any heading or cell to
  choose that level for the rows below · Always · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:574`, colours `beep_test_settings.rs:649`,
  `beep_test_settings.rs:678`, handler `refbox/src/app/mod.rs:9163`
- **SCR-BEEPLEVELS-02** · "LEVEL" `beep-test-top-level-label` with the chosen level's number, then "-"
  and "+" (blue, or grey when not pressable; fixed symbols) · "-" deletes the chosen level; the level
  before it is then chosen (or, when the first level was deleted, the new first level). "+" copies
  the chosen level, puts the copy right after it and chooses the copy, so LEVEL then shows the copy's
  number, one higher than before · "-" greyed when only one level is left; "+" greyed at 10
  levels · — · `refbox/src/app/view_builders/beep_test_settings.rs:798`, handlers
  `refbox/src/app/mod.rs:9244`, `refbox/src/app/mod.rs:9225`
- **SCR-BEEPLEVELS-03** · "TIME" `beep-test-edit-time` with the chosen level's lap time in seconds,
  then "-" and "+" · Each tap takes one second off or adds one, for every lap in that level · "-" greyed
  at 1 second; "+" always pressable · — · `refbox/src/app/view_builders/beep_test_settings.rs:804`,
  handlers `refbox/src/app/mod.rs:9199`, `refbox/src/app/mod.rs:9212`
- **SCR-BEEPLEVELS-04** · "COUNT" `beep-test-edit-count` with the chosen level's number of laps, then
  "-" and "+" · Each tap removes or adds one lap · "-" greyed at 1 lap; "+" greyed at 5 laps · — ·
  `refbox/src/app/view_builders/beep_test_settings.rs:814`, handlers `refbox/src/app/mod.rs:9173`,
  `refbox/src/app/mod.rs:9186`
- **SCR-BEEPLEVELS-05** · "PRESET" `beep-test-preset-heading` (heading, not pressable) over ten buttons
  in five rows, longest pool first: "REF 25M" and "25M", "REF 23M" and "23M", "REF 25YD" and "25YD",
  "REF 22M" and "22M", "REF 21M" and "21M" ("REF" is `beep-test-preset-ref`; the pool lengths are
  fixed text) · Replaces the whole held schedule with the standard one for that pool length and
  chooses level 1. The REF buttons give the shorter 26-lap referee schedule, the others the full
  37-lap schedule. The button whose schedule matches the held schedule is blue; when the held schedule
  matches no preset, none is · Always · — · `refbox/src/app/view_builders/beep_test_settings.rs:494`, order
  `beep_test_settings.rs:472`, handler `refbox/src/app/mod.rs:9256`, schedules
  `refbox/src/config.rs:322`
- **SCR-BEEPLEVELS-06** · "BACK" `back` or "CANCEL" `cancel` (red) · Throws away the held changes ·
  Always pressable. Reads CANCEL once the held schedule differs from the saved one · Beep Test
  settings page (SCR-BEEPSETTINGS) · `refbox/src/app/view_builders/beep_test_settings.rs:1014`,
  handler `refbox/src/app/mod.rs:9295`
- **SCR-BEEPLEVELS-07** · "APPLY" `apply` (green) · Saves the schedule and gives it to the Beep Test,
  which goes back to its starting state · Greyed until the held schedule differs from the saved one ·
  Beep Test settings page (SCR-BEEPSETTINGS) · `refbox/src/app/view_builders/beep_test_settings.rs:1019`,
  handler `refbox/src/app/mod.rs:9272`

### Beep Test language page

How you reach it: LANGUAGE on the Beep Test settings page (SCR-BEEPSETTINGS-05), only before the test
has run. Built by `refbox/src/app/view_builders/beep_test_settings.rs:904`; opened at
`refbox/src/app/mod.rs:8923`. It opens with the language in use chosen. It works as the Language page
(SCR-LANGUAGE), with a different way back.

- **SCR-BEEPLANG-01** · The fifteen language buttons, as SCR-LANGUAGE-01 · Tap to choose; the chosen
  one is blue · Always · — · `refbox/src/app/view_builders/beep_test_settings.rs:961`, grid
  `refbox/src/app/view_builders/shared_elements.rs:1468`
- **SCR-BEEPLANG-02** · Left footer button (red): "BACK" or "CANCEL" written in the chosen language, as
  SCR-LANGUAGE-02 · Returns without changing the language · Always pressable. Reads CANCEL once the
  choice differs from the language in use · Beep Test settings page (SCR-BEEPSETTINGS) ·
  `refbox/src/app/view_builders/beep_test_settings.rs:930`, handler `refbox/src/app/mod.rs:8969`
- **SCR-BEEPLANG-03** · Right footer button, written in the chosen language: "APPLY" (green) or
  "RESTART TO APPLY" (blue), chosen as in SCR-LANGUAGE-03 · APPLY saves the language and switches the
  screen to it at once. RESTART TO APPLY saves it and restarts the app, which opens on the Beep Test
  screen again · Greyed until the choice differs from the language in use · Beep Test settings page,
  or the app restarts · `refbox/src/app/view_builders/beep_test_settings.rs:942`, handler
  `refbox/src/app/mod.rs:8974`, restart `refbox/src/app/mod.rs:8994`

## Not for operators

Command-line options and developer settings. These stay out of the manual.

- **SCR-DEV-01** · `--force-power-controls` (hidden command-line option, no on-screen label) · Shows the
  power button and the Power page on a machine that is not a Raspberry Pi, for testing. SHUT DOWN and
  RESTART PI then only write a log line · Only when the app is started with this option · Power page ·
  `refbox/src/main.rs:191`, `refbox/src/app/mod.rs:4601`

- **SCR-DEV-02** · `--serial-port` (command-line option, no on-screen label) · Starts the app with an
  LED panel connected on that serial port. It decides "an LED panel is connected" on the Display
  Options page: DISPLAY LAYOUT and OPEN NEW DISPLAY are greyed, PLAYER DISPLAY BRIGHTNESS can be
  pressed. This holds whenever the option is given, even if the port then fails to open (BEH-PANEL-03)
  · Only when the app is started with this option · — · `refbox/src/main.rs:146`,
  `refbox/src/app/mod.rs:4713`

## Keys not shown as labels

Translation keys used in the code that never appear on screen as written, with the reason.

- `num-tos-per-half`, `num-tos-per-game`: the title-row labels for the Team Timeouts page
  (`refbox/src/app/message.rs:1366`), but that page is drawn without the keypad panel
  (`refbox/src/app/view_builders/keypad_pages/mod.rs:68`), so neither is ever shown.

---

# Part 2: Behaviours

**How to read a Part 2 entry.** Each behaviour is one bullet with five parts, separated by ` · `:

1. **ID**: `BEH-<AREA>-NN`.
2. **Rule**: what the app does, in plain English, with every time stated with its unit. Where a time
   is a setting, the entry names it by its on-screen label and key (as in Part 1) and gives its
   default, from `uwh-common/src/config.rs`.
3. **Modes**: the app modes the rule applies to: 6v6, 3v3, Rugby, Beep Test, or "all". "Modes" means
   the APP MODE setting (Hockey 6v6, Hockey 3v3, Rugby, Beep Test), not the game source.
4. **Screens**: the related Part 1 items (`SCR-` IDs), or — when no screen element is involved.
5. **Source**: `path:line` at commit `7ecf3fad`, or `UNCONFIRMED: <what could not be checked>`.

The same conventions as Part 1 apply: "fouls tracked", "keypad forced" and "remote source" mean what
"About this inventory" says, and the `[hardware]` and `UNCONFIRMED` legend is the same. A "Note:" in a
rule records something odd the code does; it describes the behaviour, it does not change it.

Two terms used throughout:
- **Playing period**: the first half, second half, overtime first half, overtime second half or
  sudden death. **Break**: between games, half time, the pre-overtime break, overtime half time or
  the pre-sudden-death break.
- **Score-confirmation window**: a short wait the app opens when a game could end, during which the
  final score can be confirmed or corrected (Score Confirmation, SCR-SCORECONFIRM). Its length is in
  SCR-SCORECONFIRM-05.

## GAME-FLOW

Scope: the order of periods in a game, the breaks within and between games, what starts and stops
the game clock, and how the next game is chosen and timed. Beep Test has its own screen and clock and
is covered under BEEP (`refbox/src/app/mod.rs:4637`, `refbox/src/app/mod.rs:4806`).

- **BEH-GAME-FLOW-01** · A game is played in this order: first half, half time, second half. Only
  when the score is level and the game allows it (see OVERTIME) does it go on to the pre-overtime
  break, overtime first half, overtime half time, overtime second half, the pre-sudden-death break and
  sudden death. Outside a game the period is "between games". When the game is set to one period (1
  PERIOD `one-period`), the game is the first half alone: there is no half time and no second half ·
  6v6 / 3v3 / Rugby · SCR-BANNER-01, SCR-LENGTHEDIT-01 · `uwh-common/src/game_snapshot.rs:181`,
  `refbox/src/tournament_manager/mod.rs:2742`

- **BEH-GAME-FLOW-02** · Regulation lengths. Each period's clock counts down from its length: a half
  (or the one period) is HALF LENGTH `half-length-full` (GAME LENGTH `game-length` for one period),
  default 15:00 (900 s); half time is HALF TIME LENGTH `half-time-length`, default 3:00 (180 s). The
  default game is two halves. Overtime and sudden-death lengths are under OVERTIME · 6v6 / 3v3 / Rugby
  · SCR-GAMEOPTS-04, SCR-GAMEOPTS-07, SCR-LENGTHEDIT-01 · defaults `uwh-common/src/config.rs:56`,
  period lengths `uwh-common/src/game_snapshot.rs:221`

- **BEH-GAME-FLOW-03** · The timing in use can only be replaced between games. During a game the
  engine refuses new game settings, and APPLY on Game Options with a changed game setting raises the
  confirmation SCR-CONFIRM-01 instead · 6v6 / 3v3 / Rugby · SCR-GAMEOPTS-20, SCR-CONFIRM-01 ·
  `refbox/src/tournament_manager/mod.rs:502`

- **BEH-GAME-FLOW-04** · Where a game's timing comes from. MANUAL: the Game Options settings. Remote
  source: the timing rule the schedule gives that game, taken on when the game is applied between
  games or when it starts; a game with no timing rule keeps the timing already in use. A timing rule
  supplies the team timeout count, per half or per game and length, overtime and sudden death on or
  off, one period or two, all period and break lengths, the minimum break, the Game Block and the
  sudden-death maximum. When it has no Game Block, the Game Block is the playing time (two halves plus
  half time, or the one period) plus its minimum break. Three times are never in a timing rule and use
  the built-in defaults, whatever the settings file says: penalty shot 45 s, nominal break 15:00 (900
  s), post-game display 2:00 (120 s). The rule's "stop clock in the last 2 minutes" value is shown on
  the game information table only (not in Rugby, SCR-GITABLE-08) and does not change the clock · 6v6 /
  3v3 / Rugby · SCR-GITABLE-08,
  SCR-GAMEOPTS-20 · conversion `uwh-common/src/uwhportal/schedule.rs:304`, defaults
  `uwh-common/src/uwhportal/schedule.rs:341`, Game Block `uwh-common/src/uwhportal/schedule.rs:364`,
  taken on `refbox/src/tournament_manager/mod.rs:1898`, `refbox/src/tournament_manager/mod.rs:2364`,
  not in Rugby `refbox/src/app/view_builders/game_info_table.rs:211`

- **BEH-GAME-FLOW-05** · At launch the app is between games and the break clock counts down the nominal
  break toward the first game. The nominal break is 15:00 (900 s) by default and has no on-screen
  setting (settings file only). When the game source is remote and no next game is named yet, the
  clock is instead parked at 0:00 and nothing starts on its own (see BEH-GAME-FLOW-14) · 6v6 / 3v3 /
  Rugby · SCR-BANNER-01, SCR-BANNER-03 · `refbox/src/app/mod.rs:4993`,
  `refbox/src/tournament_manager/mod.rs:276`, default `uwh-common/src/config.rs:66`

- **BEH-GAME-FLOW-06** · When the between-games break reaches 0:00, the next game starts by itself,
  with no button press: the first half begins with its full length, both teams' used team timeouts go
  back to 0, and the previous game's score, penalties, warnings and fouls are cleared if they were
  still showing. Exception: when no next game can be named (BEH-GAME-FLOW-14) the clock holds at 0:00
  and no game starts · 6v6 / 3v3 / Rugby · SCR-BANNER-01 · `refbox/src/tournament_manager/mod.rs:2499`,
  `refbox/src/tournament_manager/mod.rs:2339`

- **BEH-GAME-FLOW-07** · START NOW `start-now` during any break ends the break and starts the following
  playing period at once with its full length: between games the next game's first half, half time
  the second half, the pre-overtime break the overtime first half, overtime half time the overtime
  second half, the pre-sudden-death break sudden death. Starting the second half this way also resets
  per-half team timeouts (BEH-TIMEOUT-01). It is refused, and nothing happens (no buzzer), while any
  timeout is running, during a playing period, or between games when no next game can be named ·
  6v6 / 3v3 / Rugby · SCR-MAIN-01 · `refbox/src/tournament_manager/mod.rs:3214`,
  `refbox/src/app/mod.rs:5305`

- **BEH-GAME-FLOW-08** · The first half's clock reaching 0:00 starts half time, and half time reaching
  0:00 starts the second half, each by itself with the new period's full length. (A Rugby penalty shot
  can hold a half at 0:00: BEH-TIMEOUT-12.) · 6v6 / 3v3 / Rugby · SCR-BANNER-01 ·
  `refbox/src/tournament_manager/mod.rs:2532`, `refbox/src/tournament_manager/mod.rs:2542`,
  `refbox/src/tournament_manager/mod.rs:2764`

- **BEH-GAME-FLOW-09** · End of the second half. When its clock reaches 0:00 the score-confirmation
  window always opens first, whatever the score, including a level score that will go to overtime.
  With CONFIRM SCORE AT GAME END `confirm-score-at-game-end` on (default on) the Score Confirmation
  screen shows; with it off the window closes at once. When the window closes: scores unequal, the
  game ends; level with overtime allowed, the pre-overtime break starts; level with overtime off and
  sudden death allowed, the pre-sudden-death break starts; level with neither, the game ends as a
  draw. The break that follows is shortened by the time the window was open · 6v6 / 3v3 / Rugby ·
  SCR-SCORECONFIRM-02, SCR-SCORECONFIRM-05, SCR-APPOPTS-02 · window opened
  `refbox/src/tournament_manager/mod.rs:2706`, `refbox/src/tournament_manager/mod.rs:2441`, outcome
  `refbox/src/tournament_manager/mod.rs:3493`, shortening `refbox/src/tournament_manager/mod.rs:3547`,
  app `refbox/src/app/mod.rs:7826`, default `refbox/src/config.rs:423`

- **BEH-GAME-FLOW-10** · End of a one-period game. When the one period's clock reaches 0:00 the
  score-confirmation window opens, whatever the score, exactly as at the end of a second half
  (BEH-GAME-FLOW-09), and the same outcomes follow when it closes: scores unequal, the game ends; level
  with overtime allowed, the pre-overtime break starts; level with overtime off and sudden death
  allowed, the pre-sudden-death break starts; level with neither, the game ends as a draw. With CONFIRM
  SCORE AT GAME END `confirm-score-at-game-end` off the window closes at once. Note: the open page is
  then left as it is, where the end of a second half goes to the Main screen (BEH-SCORE-08) · 6v6 / 3v3
  / Rugby · SCR-LENGTHEDIT-01, SCR-SCORECONFIRM-02, SCR-APPOPTS-02 · window periods
  `refbox/src/tournament_manager/mod.rs:3519`, opened `refbox/src/tournament_manager/mod.rs:2894`,
  outcome `refbox/src/tournament_manager/mod.rs:3551`, app `refbox/src/app/mod.rs:8669`, page left open
  `refbox/src/app/mod.rs:1909`

- **BEH-GAME-FLOW-11** · What ending a game does. The game's result is recorded (score, penalties,
  and fouls naming both a team and a player; sending it is under PORTAL), the period becomes between
  games, and the between-games break starts counting down from the moment play ended (the 0:00 of the
  last period, or the opening of the score-confirmation window). Only the routes in BEH-GAME-FLOW-09,
  -10 and OVERTIME end a game; RESTART and END CURRENT GAME abandon it and record nothing
  (BEH-GAME-FLOW-21, -22) · 6v6 / 3v3 / Rugby · — · `refbox/src/tournament_manager/mod.rs:2234`, from
  the window `refbox/src/tournament_manager/mod.rs:3566`

- **BEH-GAME-FLOW-12** · Length of the break between games. The break counts down to the next game's
  scheduled start, but is never shorter than MINIMUM BRK BTWN GAMES `minimum-brk-btwn-games` (default
  4:00, 240 s), so a game that ran long gets a shorter break and one that ran short a longer one. The
  scheduled start is: with a remote source and a known next game, that game's start time on the
  schedule; otherwise (MANUAL, or the next game not yet known) one GAME BLOCK `game-block-full`
  (default 48:00, 2880 s) after the scheduled start of the game just played, where the first game of a
  session counts from when it actually started. With neither, it is the nominal break (15:00) from
  now. The minimum is counted from when play ended (BEH-GAME-FLOW-11), so after a score-confirmation
  window the break clock can show less than the minimum: the time the window was open is taken off
  (BEH-GAME-FLOW-09) · 6v6 / 3v3 / Rugby · SCR-GAMEOPTS-09, SCR-GAMEOPTS-12 ·
  `refbox/src/tournament_manager/mod.rs:1794`, after the window
  `refbox/src/tournament_manager/mod.rs:3547`, slot `refbox/src/tournament_manager/mod.rs:2351`,
  `refbox/src/tournament_manager/mod.rs:2383`, defaults `uwh-common/src/config.rs:67`

- **BEH-GAME-FLOW-13** · The finished game's score, penalties, warnings and fouls stay on screen for
  the first 2:00 (120 s, the post-game time: no on-screen setting, settings file only) of the
  between-games break, then clear while the break carries on. When the break is shorter than that,
  they stay until the next game starts; starting a game always clears them. They clear only while the
  break counts down, so on a finished court (BEH-GAME-FLOW-14) the final score stays · 6v6 / 3v3 /
  Rugby · SCR-MAIN-10 · `refbox/src/tournament_manager/mod.rs:1842`,
  `refbox/src/tournament_manager/mod.rs:2467`, `refbox/src/tournament_manager/mod.rs:2340`, default
  `uwh-common/src/config.rs:65`

- **BEH-GAME-FLOW-14** · Finished court. With a remote source, when the schedule has no further game on
  the selected court after the one in play, that game is still played out in full. When it ends the
  clock stops at 0:00 instead of starting a break: the banner reads END and "--:--", START NOW is
  greyed, and no game starts on its own. Picking a game in Settings or a REFRESH that names one brings
  the court back to a counting break · 6v6 / 3v3 / Rugby · SCR-BANNER-01, SCR-BANNER-03, SCR-MAIN-01,
  SCR-GAMEINFO-04 · lookup `refbox/src/app/mod.rs:3316`, `refbox/src/tournament_manager/mod.rs:862`,
  `refbox/src/tournament_manager/mod.rs:2292`, `refbox/src/tournament_manager/mod.rs:2500`, revive
  `refbox/src/tournament_manager/mod.rs:825`

- **BEH-GAME-FLOW-15** · Which game is next. Remote source: at kickoff the app looks up the earliest
  game on the selected court that starts after the game just started, and takes its number, timing
  rule and start time; a game picked in Settings replaces it. MANUAL: the game number plus the court
  count chosen on the Game Number page (1 to 4 courts), so a court that runs games 1, 3, 5 uses 2
  courts; the first game of a session is game 1, and a number that is not a whole number (for example
  "G27") is followed by game 1. A number typed on the Game Number page is used exactly · 6v6 / 3v3 /
  Rugby · SCR-GAMENUMBER-01, SCR-GAMEOPTS-19, SCR-GITABLE-11 · `refbox/src/app/mod.rs:3300`,
  `uwh-common/src/uwhportal/schedule.rs:593`, `refbox/src/tournament_manager/mod.rs:616`,
  `refbox/src/tournament_manager/mod.rs:676`

- **BEH-GAME-FLOW-16** · Hockey has no start or stop button. The game clock runs by itself and stops
  only while TIME EDIT is open (BEH-GAME-FLOW-18), under a team timeout, referee timeout or penalty
  shot (TIMEOUT), while the score-confirmation window is open, or when parked at 0:00 on a finished
  court · 6v6 / 3v3 · SCR-BANNER-07 · only start/stop control
  `refbox/src/app/view_builders/shared_elements.rs:987`, `refbox/src/tournament_manager/mod.rs:1163`,
  `refbox/src/tournament_manager/mod.rs:3471`

- **BEH-GAME-FLOW-17** · In Rugby the play/pause button on the banner starts and stops the game clock
  in any period, breaks included (it does not respond on the locked screens). While a team timeout,
  referee timeout or penalty shot is running it
  starts and stops that timeout's clock instead; for a Rugby penalty shot it starts and stops the shot
  clock and the game clock together · Rugby · SCR-BANNER-09 ·
  `refbox/src/app/view_builders/shared_elements.rs:987`, `refbox/src/app/mod.rs:8586`,
  `refbox/src/tournament_manager/mod.rs:3023`, `refbox/src/tournament_manager/mod.rs:3075`

- **BEH-GAME-FLOW-18** · TIME EDIT. Opening it stops whatever clock is running. APPLY sets the game
  clock, and the timeout clock when a timeout is running, to the edited times; a timeout ended from the
  ribbon while the page is open takes its edited time with it (SCR-TIMEEDIT-02). APPLY and CANCEL
  restart the clock if it was running when the page opened; leaving the page any other way does the
  same, except while a score-confirmation window is pending. Between games, a break time set this way
  stands until the next game's start actually moves (BEH-GAME-FLOW-19) · 6v6 / 3v3 / Rugby ·
  SCR-BANNER-07, SCR-TIMEEDIT-01, SCR-TIMEEDIT-02, SCR-TIMEEDIT-05 · `refbox/src/app/mod.rs:5197`,
  `refbox/src/app/mod.rs:5252`, other routes `refbox/src/app/mod.rs:5081`,
  `refbox/src/app/mod.rs:1240`, `refbox/src/tournament_manager/mod.rs:3289`, timeout ended
  `refbox/src/app/mod.rs:8016`

- **BEH-GAME-FLOW-19** · A changed start time between games. When the schedule is fetched again (at
  the end of each game, or by REFRESH) and the next game's start has moved while the break counts
  down, the break is re-timed to the new start, never shorter than the minimum break. An unchanged
  start leaves the clock alone, including a TIME EDIT. When the move arrives with the break clock
  stopped or a timeout running, it is remembered and applied at the first fetch after the clock runs
  again · 6v6 / 3v3 / Rugby · SCR-GAMEINFO-04 · `refbox/src/tournament_manager/mod.rs:747`

- **BEH-GAME-FLOW-20** · A game applied while a timeout is running between games (a Settings pick, a
  REFRESH that revives a finished court, or the link restored at launch) shows as the next game at
  once and takes on its timing, but its break does not start until the timeout ends; it then counts
  down to the game's start, never shorter than the minimum break · 6v6 / 3v3 / Rugby · SCR-RIBBON-07,
  SCR-GAMEINFO-04 · `refbox/src/tournament_manager/mod.rs:1885`,
  `refbox/src/tournament_manager/mod.rs:1902`, `refbox/src/tournament_manager/mod.rs:1360`

- **BEH-GAME-FLOW-21** · RESTART `restart` (Game Information, remote source only) abandons the game in
  play: its score, penalties, fouls and warnings are cleared and a running timeout is ended (used team
  timeout counts go back to 0 at the next kickoff), no result is recorded or sent, and the app goes
  back to the break before the same game, counting down to its scheduled start (never shorter than the
  minimum break). It does nothing when the game has already ended or the source is no longer remote ·
  6v6 / 3v3 / Rugby · SCR-GAMEINFO-06, SCR-CONFIRM-13 · `refbox/src/app/mod.rs:2116`,
  `refbox/src/tournament_manager/mod.rs:963`

- **BEH-GAME-FLOW-22** · END CURRENT GAME AND APPLY CHANGES (or CHANGE) abandons the game in play: the
  score, penalties, warnings and fouls are cleared, a running timeout is ended (used team timeout
  counts go back to 0 at the next kickoff), no result is recorded, and the app goes back to between
  games with the new settings. The break that follows: MANUAL, the minimum break (counting down if the
  clock was running, otherwise held); remote source, a countdown to the chosen game's start, never
  shorter than the minimum break; on a switch to MANUAL (SCR-CONFIRM-07), the nominal break (15:00)
  counting down; the next game is the number typed on the Game Options page, or game 1 when none was
  typed · 6v6 / 3v3 / Rugby ·
  SCR-CONFIRM-01, SCR-CONFIRM-02, SCR-CONFIRM-07 · `refbox/src/app/mod.rs:4522`,
  `refbox/src/app/mod.rs:4818`, `refbox/src/tournament_manager/mod.rs:894`,
  `refbox/src/tournament_manager/mod.rs:540`

- **BEH-GAME-FLOW-23** · KEEP CURRENT GAME AND APPLY CHANGE on a switch to MANUAL (SCR-CONFIRM-07)
  lets the game in play carry on. A game number typed on the Game Options page renames the game in play
  (if that game ended while the question was up, it becomes the next game's number); with none typed the
  game keeps its number. The schedule's next game is forgotten, so when this game ends the
  break is the nominal break (15:00), never shorter than the minimum break; the next game number
  follows BEH-GAME-FLOW-15's manual rule, so after a game such as "G27" the next game is game 1 · 6v6 /
  3v3 / Rugby · SCR-CONFIRM-07 · `refbox/src/app/mod.rs:4857`,
  `refbox/src/tournament_manager/mod.rs:522`, `refbox/src/tournament_manager/mod.rs:654`

- **BEH-GAME-FLOW-24** · How DELAY is worked out. During a game: the projected start of the next game
  (now, plus the play still to come, plus the minimum break) less its scheduled start
  (BEH-GAME-FLOW-12). Between games, including before the first game and after a restart: the end of
  the break clock less the scheduled start, for the whole break. Overtime is counted only once the
  pre-overtime break has begun, and sudden death adds nothing. With no next start known (the last game
  on a court, or next-game information cleared) there is no figure and the banner is blank. It is
  never negative: 0 when on time or ahead. Whole seconds. The banner shows it from 1:00; once shown it
  stays until the figure drops below 0:30, and any blank (no figure, setting off) resets that ·
  6v6 / 3v3 / Rugby · SCR-BANNER-05 ·
  `refbox/src/tournament_manager/mod.rs:3809`, play to come `refbox/src/tournament_manager/mod.rs:3757`,
  never negative `refbox/src/tournament_manager/mod.rs:3831`, show/hide
  `refbox/src/app/view_builders/main_view.rs:35`

- **BEH-GAME-FLOW-25** · Catching up after a sleep. When the computer loses more than 5 minutes (300 s)
  of clock time (it slept, or its clock was corrected) while the game clock is running, with no timeout
  and no score-confirmation window open, the app moves to where the schedule says it should be now:
  into the break before the right game, into the right game's regulation period with the time left, or
  to a parked court when past the last game. Games passed over are not played and record no result. It
  does nothing during overtime, sudden death or their breaks, or while the clock is held. When no court
  schedule is loaded (MANUAL, or a remote source whose schedule has not arrived) the lost time is taken
  off the running clock instead; any clock that would run out (a half, half time or the between-games
  break) is stopped at 0:00 rather than running on into the next period or game · 6v6 / 3v3 / Rugby · —
  · `refbox/src/tournament_manager/mod.rs:2048`, threshold
  `refbox/src/tournament_manager/time_jump.rs:20`, periods
  `refbox/src/tournament_manager/placement.rs:69`, no schedule
  `refbox/src/tournament_manager/mod.rs:2098`, `refbox/src/tournament_manager/mod.rs:2188`, called each
  tick `refbox/src/app/mod.rs:12273`

- **BEH-GAME-FLOW-26** · A tap that outlives its screen. Every tap on the screen carries the kind of
  screen it was drawn on: the screen itself (which keypad, which settings page, which confirmation),
  not the values on it. A tap that arrives after the app has moved to a different kind of screen (a
  half ended, the score-confirmation window opened or closed by itself, or an earlier tap already
  changed the screen) is ignored, with a log line only: nothing changes, and the operator taps again
  if it is still wanted. A tap that arrives on the same kind of screen is acted on even if what that
  screen holds changed in the meantime, so fast typing keeps working. Never ignored: letting go of
  ALARM, or of a team's timeout button held to give a timeout back (BEH-TIMEOUT-08), and everything
  that does not come from the screen (clock ticks, Portal replies, timers, the wireless remotes and the
  spacebar) · all · — · tagged `refbox/src/app/mod.rs:9771`, check `refbox/src/app/mod.rs:5071`,
  rule `refbox/src/app/mod.rs:11642`, kinds `refbox/src/app/mod.rs:497`, never ignored
  `refbox/src/app/message.rs:419`

## TIMEOUT

Scope: team timeouts, referee timeouts and penalty shots: when each can be called, how long it lasts,
how it ends, and switching one into another. The sounds they make are under SOUND.

- **BEH-TIMEOUT-01** · Team timeout allowance. Each team may take TEAM TIMEOUTS `team-timeouts-label`
  team timeouts (default 1) per half or per game (TIMEOUTS COUNTED PER `timeouts-counted-per`, default
  per half). On screen the count can only be set to 0 or 1; a schedule's timing rule can give more.
  Used counts go back to 0 at every kickoff, and also when the second half starts if they are counted
  per half (by the clock or by START NOW). In a one-period game there is no second half, so the
  allowance is for the game · 6v6 / 3v3 / Rugby · SCR-TEAMTIMEOUTS-01, SCR-TEAMTIMEOUTS-02,
  SCR-GAMEOPTS-10, SCR-GITABLE-04 · defaults `uwh-common/src/config.rs:52`,
  `refbox/src/tournament_manager/mod.rs:2376`, `refbox/src/tournament_manager/mod.rs:2545`,
  `refbox/src/tournament_manager/mod.rs:3242`

- **BEH-TIMEOUT-02** · A team timeout can be called only in the first or second half (never in
  overtime, sudden death or a break), only while that team has timeouts left, and only when no
  timeout is running (during the other team's timeout see BEH-TIMEOUT-07) · 6v6 / 3v3 / Rugby ·
  SCR-RIBBON-01 · `refbox/src/tournament_manager/mod.rs:1005`,
  `refbox/src/app/view_builders/shared_elements.rs:250`

- **BEH-TIMEOUT-03** · Calling a team timeout stops the game clock and starts the timeout clock counting
  down from TEAM TIMEOUT LENGTH `timeout-length` (default 1:00, 60 s; on screen 0:30, 1:00 or 1:30).
  The team's used count goes up by one at once. When the game clock was already stopped (TIME EDIT
  open, or Rugby paused), the timeout waits at its full length, still counted, and starts when the
  clock is next started · 6v6 / 3v3 / Rugby · SCR-RIBBON-01, SCR-TEAMTIMEOUTS-03, SCR-BANNER-04 ·
  `refbox/src/tournament_manager/mod.rs:1160`, `refbox/src/tournament_manager/mod.rs:3034`, default
  `uwh-common/src/config.rs:59`

- **BEH-TIMEOUT-04** · When a team timeout's clock reaches 0:00 it ends by itself and the game clock
  carries on from where it stopped; no operator action is needed · 6v6 / 3v3 / Rugby · SCR-BANNER-04 ·
  `refbox/src/tournament_manager/mod.rs:2633`

- **BEH-TIMEOUT-05** · END TIMEOUT ends a team timeout early, from 15 seconds after it started: the game
  clock carries on and the timeout stays used. When the timeout's clock has been stopped after its
  first 15 seconds (TIME EDIT open, or Rugby paused), END TIMEOUT removes it, it stays used, and the
  game clock stays stopped · 6v6 / 3v3 / Rugby · SCR-RIBBON-04, SCR-MAIN-04
  · `refbox/src/tournament_manager/mod.rs:1381`, `refbox/src/app/mod.rs:7967`

- **BEH-TIMEOUT-06** · CANCEL TIMEOUT, offered for the first 15 seconds of a team timeout, undoes it:
  the game clock carries on and the team gets the timeout back. The 15 seconds are counted from the
  timeout's full length, so the button follows the timeout clock as shown. A timeout still waiting to
  start (BEH-TIMEOUT-03) shows its full length, so it offers CANCEL TIMEOUT; cancelling it removes it
  and gives it back, and the game clock stays stopped. A tap that arrives after the timeout has gone
  does nothing · 6v6 / 3v3 / Rugby · SCR-RIBBON-03, SCR-MAIN-04 ·
  `refbox/src/tournament_manager/mod.rs:1458`, waiting `refbox/src/tournament_manager/mod.rs:1467`,
  `refbox/src/app/mod.rs:8022`, window `refbox/src/app/view_builders/shared_elements.rs:185`

- **BEH-TIMEOUT-07** · During the first 15 seconds of a team timeout, the other team's button reads
  SWITCH TO and moves the timeout to that team: the other team is charged one timeout and the first
  team gets its one back; the timeout clock carries on. Offered only when the other team has timeouts
  left; after the 15 seconds the other team's button is greyed · 6v6 / 3v3 / Rugby · SCR-RIBBON-05 ·
  `refbox/src/tournament_manager/mod.rs:1091`, `refbox/src/tournament_manager/mod.rs:1229`

- **BEH-TIMEOUT-08** · Giving a used team timeout back: holding a team's greyed timeout button for 3
  seconds lowers its used count by one, so it can call a timeout again. Offered only in the first or
  second half, with no timeout running, when the team has used all its allowed timeouts (at least
  one). It changes nothing else; if the game has moved on during the hold, nothing is given back ·
  6v6 / 3v3 / Rugby · SCR-RIBBON-02 · `refbox/src/tournament_manager/mod.rs:1247`, hold
  `refbox/src/app/mod.rs:95`, `refbox/src/app/mod.rs:8724`

- **BEH-TIMEOUT-09** · Referee timeout. It can be started whenever no timeout is running, in any period
  including every break and between games, but not during a team timeout. It stops the running clock
  (during a break, the break clock, so the next period does not start) and counts up from 0:00 with no
  limit: it ends only when the operator ends it (CANCEL REF TIMEOUT), and the stopped clock then
  carries on. Started with the clock already stopped, it waits at 0:00 and starts counting when the
  clock is started · 6v6 / 3v3 / Rugby · SCR-RIBBON-06, SCR-RIBBON-07 ·
  `refbox/src/tournament_manager/mod.rs:1032`, `refbox/src/tournament_manager/mod.rs:1179`,
  `refbox/src/tournament_manager/mod.rs:1397`

- **BEH-TIMEOUT-10** · Hockey penalty shot. It can be started in a playing period only (first or second
  half, an overtime half, sudden death), when no timeout is running. It works like a referee timeout:
  the game clock stops and the penalty-shot clock counts up from 0:00 with no limit until the operator
  ends it (CANCEL PEN SHOT), and the game clock then carries on · 6v6 / 3v3 · SCR-RIBBON-09,
  SCR-RIBBON-10 · `refbox/src/tournament_manager/mod.rs:1043`,
  `refbox/src/tournament_manager/mod.rs:1196`, `refbox/src/app/mod.rs:7957`

- **BEH-TIMEOUT-11** · Rugby penalty shot. Same periods as BEH-TIMEOUT-10, but the game clock keeps
  running and the shot clock counts down from the penalty-shot length, 45 s by default (no on-screen
  setting; settings file only, and always 45 s for a schedule's game, BEH-GAME-FLOW-04). The shot ends
  by itself at 0:00, or earlier with CANCEL PEN SHOT. Started while the game clock is stopped, it
  waits at its full length and starts with the game clock · Rugby · SCR-RIBBON-09, SCR-RIBBON-10,
  SCR-BANNER-09 · `refbox/src/tournament_manager/mod.rs:1213`, `refbox/src/app/mod.rs:7955`, expiry
  `refbox/src/tournament_manager/mod.rs:2655`, default `uwh-common/src/config.rs:60`

- **BEH-TIMEOUT-12** · A Rugby penalty shot over the end of a period. When the game clock reaches 0:00
  while a shot is running, the period is held at 0:00 until the shot ends, and then ends as usual, timed
  from the shot's end. At the end of the last scheduled period (the second half, the overtime second
  half, or the one period) and of a sudden death with a maximum time, the score-confirmation window
  opens whatever the score, both when the shot runs out by itself and when the operator ends it early
  (as in BEH-GAME-FLOW-09). With CONFIRM SCORE AT GAME END off, a shot that runs out by itself closes
  the window at once; for one ended early see BEH-TIMEOUT-17 · Rugby · SCR-RIBBON-10,
  SCR-SCORECONFIRM-02 · held `refbox/src/tournament_manager/mod.rs:2723`,
  `refbox/src/tournament_manager/mod.rs:2742`, natural end `refbox/src/tournament_manager/mod.rs:2588`,
  `refbox/src/tournament_manager/mod.rs:3621`, early end `refbox/src/tournament_manager/mod.rs:1438`,
  `refbox/src/tournament_manager/mod.rs:1564`

- **BEH-TIMEOUT-13** · Switching a referee timeout to a penalty shot (SWITCH TO PEN SHOT), offered only
  in a playing period: the timeout becomes a penalty shot that keeps the referee timeout's running
  count, and the game clock stays stopped · 6v6 / 3v3 · SCR-RIBBON-11 ·
  `refbox/src/tournament_manager/mod.rs:1119`, `refbox/src/tournament_manager/mod.rs:1287`

- **BEH-TIMEOUT-14** · Rugby: switching a referee timeout to a penalty shot (SWITCH TO PEN SHOT),
  offered only in a playing period, starts a shot clock counting down from the full penalty-shot length
  (45 s) and restarts the game clock from where the referee timeout stopped it, as a shot started
  directly runs with it (BEH-TIMEOUT-11). Seconds the referee timeout ran are not given back. When the
  referee timeout was itself waiting (clock stopped), the shot waits at 45 s too and starts with the
  game clock. When a shot is holding a finished period at 0:00, the game clock stays held at 0:00. A
  shot that ends never resets a game clock stopped part-way through a period · Rugby · SCR-RIBBON-11 ·
  `refbox/src/tournament_manager/mod.rs:1140`, `refbox/src/tournament_manager/mod.rs:1305`, waiting
  `refbox/src/tournament_manager/mod.rs:1310`, 0:00 hold `refbox/src/tournament_manager/mod.rs:1319`, no reset
  `refbox/src/tournament_manager/mod.rs:2934`

- **BEH-TIMEOUT-15** · Switching a penalty shot to a referee timeout (SWITCH TO REF): the shot becomes a
  referee timeout that keeps the shot's running count, and the game clock stays stopped · 6v6 / 3v3 ·
  SCR-RIBBON-08 · `refbox/src/tournament_manager/mod.rs:1108`,
  `refbox/src/tournament_manager/mod.rs:1273`

- **BEH-TIMEOUT-16** · Rugby: switching a penalty shot to a referee timeout (SWITCH TO REF) stops the
  game clock, as a referee timeout started directly does (BEH-TIMEOUT-09). When the shot was running,
  the referee timeout counts up from 0:00 at once and the game clock restarts when it is ended; when
  the shot was paused, the referee timeout waits at 0:00, as one started with the clock stopped does.
  When a shot is holding a finished period at 0:00, the game clock stays held at 0:00 and the referee
  timeout counts up; ending the referee timeout restarts the game clock at 0:00, so the period ends
  at once, through the ordinary end of a period, as it would have had the referee timeout been
  started instead of the shot · Rugby · SCR-RIBBON-08, SCR-RIBBON-07 ·
  `refbox/src/tournament_manager/mod.rs:1273`, `refbox/src/tournament_manager/mod.rs:1278`, ending
  `refbox/src/tournament_manager/mod.rs:1433`

- **BEH-TIMEOUT-17** · Ending a timeout that was holding the game's last period open. Ending any timeout
  first checks whether doing so leads to the score-confirmation window; if it does, the window opens and
  the Score Confirmation screen shows. The case found: a Rugby penalty shot holding the last scheduled
  period or a timed sudden death at 0:00 (BEH-TIMEOUT-12). With CONFIRM SCORE AT GAME END on, the screen
  shows whatever the score. With it off, it shows only when the game is over: a second half or overtime
  second half with the scores unequal or nothing left to play, or a timed sudden death; a level score
  with extra time to come goes straight to its break, and a one-period game ends or goes on with no
  screen. The countdown runs on a screen opened this way, whatever the setting. A team timeout, referee
  timeout or Hockey penalty shot stops the game clock, so ending it cannot end the game directly; the
  one exception is a Rugby referee timeout switched from a shot that was holding a period at 0:00, whose
  ending lets that period end at once through the ordinary end of a period (BEH-TIMEOUT-16) · 6v6 / 3v3
  / Rugby · SCR-RIBBON-04, SCR-RIBBON-07, SCR-RIBBON-10, SCR-SCORECONFIRM-02 · rule
  `refbox/src/app/mod.rs:1916`, `refbox/src/tournament_manager/mod.rs:1438`, setting off
  `refbox/src/tournament_manager/mod.rs:1406`, window and countdown
  `refbox/src/tournament_manager/mod.rs:3350`, app `refbox/src/app/mod.rs:8835`

## PENALTY

Scope: penalties (timed and total dismissal): starting, running, serving and editing them across
periods.

- **BEH-PENALTY-01** · Penalty lengths by mode. Hockey 6v6 offers 1m, 2m and 5m; Hockey 3v3 30s, 1m
  and 3m; Rugby 2m, 4m and 5m; every mode also offers TD (total dismissal), which has no length and
  never runs out. The lengths are 30 s, 60 s, 120 s, 180 s, 240 s and 300 s. A new penalty starts on 1m in
  Hockey 6v6, 30s in Hockey 3v3 and 2m in Rugby. Beep Test has no penalties · 6v6 / 3v3 / Rugby ·
  SCR-PENALTYEDIT-03, SCR-PENALTIES-02, SCR-PENALTIES-05 · lengths
  `refbox/src/tournament_manager/penalty.rs:24`, buttons
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:27`, default
  `refbox/src/app/view_builders/penalties.rs:24`

- **BEH-PENALTY-02** · Giving a penalty. Penalties are added on the Penalties screen and take effect
  only on its APPLY; until then a new one reads "Pending". Each needs a player number from 1 to 99;
  nothing else is required. When fouls are tracked an infraction can be chosen; otherwise the
  penalty is saved with none. On APPLY each new penalty is stamped with the period and the game
  clock reading at that moment, which is where its time starts counting from · 6v6 / 3v3 / Rugby ·
  SCR-PENALTIES-06, SCR-PENALTYEDIT-02, SCR-PENALTYEDIT-06 · `refbox/src/penalty_editor.rs:331`,
  `refbox/src/tournament_manager/mod.rs:1484`, number rule
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:185`, infraction picker
  `penalty_edit.rs:136`

- **BEH-PENALTY-03** · When a penalty's time runs. A penalty's time is worked out from the game clock,
  so it runs only while the game clock runs in a playing period, and is held whenever the game clock
  is: during every break (half time, the pre-overtime break, overtime half time, the pre-sudden-death
  break, between games), under a team timeout, referee timeout or Hockey penalty shot, while TIME EDIT
  is open, while Rugby play is paused, and while the score-confirmation window is open. It keeps
  running when the game clock does under a Rugby penalty shot (BEH-TIMEOUT-11). A penalty given
  while the clock is held, or during a
  break, shows its full length and starts when play next runs. Time left over at the end of a period
  carries into the next playing period of the same game, overtime and sudden death included; for
  example a 2m penalty with 0:40 left when the second half ends serves its last 0:40 in the overtime
  first half (or in sudden death when there is no overtime). For a one-period game see
  BEH-PENALTY-13 · 6v6 / 3v3 / Rugby · SCR-MAIN-12, SCR-PENALTIES-01 ·
  `refbox/src/tournament_manager/penalty.rs:58`, periods that count
  `uwh-common/src/game_snapshot.rs:197`

- **BEH-PENALTY-04** · Served. A timed penalty is served when its time left reaches 0:00; it then reads
  "Served" and stays in the list (see BEH-PENALTY-05). The app makes no sound when a penalty ends
  (nothing under `refbox/src/sound_controller/` reads penalties). A total dismissal is never served
  during the game and reads "TD" on the Main screen and "Dismissed" on the Penalties screen · 6v6 /
  3v3 / Rugby · SCR-MAIN-12, SCR-PENALTIES-01 · `refbox/src/tournament_manager/penalty.rs:137`,
  `refbox/src/tournament_manager/mod.rs:3630`, Main screen text
  `refbox/src/app/view_builders/shared_elements.rs:1108`

- **BEH-PENALTY-05** · When served penalties leave the list. Served penalties are removed when the
  second half, the overtime first half, the overtime second half or sudden death begins, whether it
  begins by the clock or by START NOW, so a penalty served during a half stays on show, marked
  Served, through the break after it. They are also removed after a sleep catch-up that lands in the
  same game (BEH-GAME-FLOW-25), and on an APPLY that would leave a team with more than 8
  (BEH-PENALTY-06). Total dismissals stay all game. A removed penalty stays in the game's record
  (BEH-PENALTY-10) · 6v6 / 3v3 / Rugby · SCR-MAIN-12 · `refbox/src/tournament_manager/mod.rs:1581`,
  by the clock `refbox/src/tournament_manager/mod.rs:2615`, START NOW
  `refbox/src/tournament_manager/mod.rs:3273`, sleep `refbox/src/tournament_manager/mod.rs:2027`

- **BEH-PENALTY-06** · More than 8 penalties for one team. On APPLY, while a team's list holds more than
  8, its served penalties are removed, first in the list first (the order they were given in, except that
  a penalty moved from the other team sits at the end). If more than 8 remain (running penalties and
  total dismissals), all of them are kept and in force, and the Main screen opens as after any other
  APPLY, with no message · 6v6 / 3v3 / Rugby · SCR-PENALTIES-06 · limit
  `refbox/src/penalty_editor.rs:425`, `refbox/src/tournament_manager/mod.rs:1556`

- **BEH-PENALTY-07** · Editing and deleting. An existing penalty can be changed to another player,
  length, infraction or team, or marked for deletion; nothing changes until APPLY, and BACK or CANCEL
  on the Penalties screen throws every change away. An edit keeps the penalty's original start, so
  lengthening a served penalty makes it run again for the difference, and shortening a running one
  below the time already served makes it served at once. Moving it to the other team puts it at the
  end of that team's list. A deleted penalty is removed with no record · 6v6 / 3v3 / Rugby ·
  SCR-PENALTIES-01, SCR-PENALTIES-04, SCR-PENALTYEDIT-05 · `refbox/src/tournament_manager/mod.rs:1527`,
  delete `refbox/src/tournament_manager/mod.rs:1512`, `refbox/src/penalty_editor.rs:275`

- **BEH-PENALTY-08** · Changes are matched to penalties by their place in the list when the Penalties
  screen opened. Note: if the list changes underneath while the screen is open (served penalties
  removed because the second half or another playing period began, or the finished game's penalties
  cleared during the between-games break, BEH-GAME-FLOW-13), APPLY edits or deletes whichever penalty
  is now in that place, or fails part-way and opens the Confirmation page error variant. When the
  score-confirmation window opens while the screen is open, the app leaves it and the unsaved changes
  are lost, and an APPLY or other tap still on its way from that screen is ignored (BEH-GAME-FLOW-26);
  with CONFIRM SCORE AT GAME END off, the end of a one-period game leaves it open (BEH-SCORE-08) ·
  6v6 / 3v3 / Rugby ·
  SCR-PENALTIES-06, SCR-CONFIRM-03 · session copy `refbox/src/penalty_editor.rs:188`, applied
  by place `refbox/src/penalty_editor.rs:363`, `refbox/src/tournament_manager/mod.rs:1512`,
  `refbox/src/tournament_manager/mod.rs:1527`

- **BEH-PENALTY-09** · TIME EDIT and penalties. Because penalty time follows the game clock in a
  playing period, setting less time left on the game clock serves that much more of every running
  penalty, and setting more time left gives that much back to every penalty still in the list. A
  penalty that would then have more than its full length left (the clock set back to before it was
  given) is restarted at the new clock reading with its full length. Setting the clock during a break
  changes no penalty, since penalty time does not run in breaks · 6v6 / 3v3 / Rugby · SCR-BANNER-07,
  SCR-TIMEEDIT-01 · `refbox/src/tournament_manager/mod.rs:3289`, called from
  `refbox/src/app/mod.rs:5267`, breaks `uwh-common/src/game_snapshot.rs:197`

- **BEH-PENALTY-10** · What is recorded. Each penalty goes into the game's result with its team,
  player, length (or total dismissal), the period and game clock reading when it was given, and the
  time of day. The infraction is not part of the record. A penalty is recorded when it leaves the
  list as served (BEH-PENALTY-05, -06), and every penalty still in the list is recorded when the game
  ends (BEH-GAME-FLOW-11). Sending the result is under PORTAL · 6v6 / 3v3 / Rugby · — ·
  `refbox/src/tournament_manager/game_stats.rs:173`, at removal
  `refbox/src/tournament_manager/mod.rs:1599`, at game end `refbox/src/tournament_manager/mod.rs:2249`

- **BEH-PENALTY-11** · Penalties do not carry over to the next game. Once the game has ended, every
  penalty counts as served: the Main screen shows each one, total dismissals included, as "Served".
  Note: the Penalties screen shows a total dismissal from the finished game as "#7 - 0:00 (TD)". The
  list clears with the rest of the finished game (BEH-GAME-FLOW-13) · 6v6 / 3v3 / Rugby ·
  SCR-MAIN-12, SCR-PENALTIES-01 · `refbox/src/tournament_manager/penalty.rs:109`, Main screen
  `refbox/src/tournament_manager/penalty.rs:155`, Penalties screen
  `refbox/src/tournament_manager/mod.rs:3630`

- **BEH-PENALTY-12** · A penalty given between games. Given while the finished game is still on show
  (its first 2:00, BEH-GAME-FLOW-13), it is cleared with that game. Given after that, it belongs to
  the next game: it shows its full length during the break and starts running with the first half ·
  6v6 / 3v3 / Rugby · SCR-PENALTIES-02 · clear `refbox/src/tournament_manager/mod.rs:2467`,
  `refbox/src/tournament_manager/mod.rs:993`, kept at kickoff
  `refbox/src/tournament_manager/mod.rs:2340`, `refbox/src/tournament_manager/penalty.rs:89`

- **BEH-PENALTY-13** · A one-period game that goes to overtime or sudden death. Note: the penalty
  timing counts a second half even in a one-period game, where none is played. A timed penalty still
  running when the one period ends is therefore counted as having run one more full GAME LENGTH, so
  unless its length is longer than that it shows as served from the pre-overtime (or
  pre-sudden-death) break and is not served in overtime or sudden death · 6v6 / 3v3 / Rugby ·
  SCR-LENGTHEDIT-01 · `refbox/src/tournament_manager/penalty.rs:73`,
  `uwh-common/src/game_snapshot.rs:197`, `uwh-common/src/game_snapshot.rs:221`

## OVERTIME

Scope: overtime and sudden death: when each is entered, their lengths, how sudden death ends, and the
Sudden Death page.

- **BEH-OVERTIME-01** · Settings and defaults: OVERTIME ALLOWED `overtime-allowed` (default YES);
  SUDDEN DEATH ALLOWED `sudden-death-allowed` (default YES, with no maximum time); PRE OT BREAK LENGTH
  `pre-ot-break-length` 3:00 (180 s); OT HALF LENGTH `ot-half-length` 5:00 (300 s); OT HALF TIME
  LENGTH `ot-half-time-length` 3:00 (180 s); PRE SD BREAK LENGTH `pre-sd-break-length` 1:00 (60 s).
  With a remote source they come from the game's timing rule (BEH-GAME-FLOW-04) · 6v6 / 3v3 / Rugby ·
  SCR-GAMEOPTS-02, SCR-GAMEOPTS-03, SCR-GAMEOPTS-05, SCR-GAMEOPTS-06, SCR-GAMEOPTS-08,
  SCR-GAMEOPTS-11, SCR-GITABLE-05 · `uwh-common/src/config.rs:54`, `uwh-common/src/config.rs:61`,
  lengths `uwh-common/src/game_snapshot.rs:221`

- **BEH-OVERTIME-02** · Overtime is played only when the score is level at the end of regulation (the
  second half or the one period, after the score-confirmation window) and overtime is allowed. It
  runs: pre-overtime break, overtime first half, overtime half time, overtime second half, each period
  following the last by itself at 0:00, and each break cut short by START NOW. The overtime first half
  always goes on to overtime half time, whatever the score · 6v6 / 3v3 / Rugby · SCR-BANNER-01,
  SCR-MAIN-01 · `refbox/src/tournament_manager/mod.rs:3496`, `refbox/src/tournament_manager/mod.rs:2748`,
  `refbox/src/tournament_manager/mod.rs:2561`, `refbox/src/tournament_manager/mod.rs:2791`,
  `refbox/src/tournament_manager/mod.rs:3248`

- **BEH-OVERTIME-03** · End of the overtime second half. When its clock reaches 0:00 the
  score-confirmation window opens whatever the score (as in BEH-GAME-FLOW-09). When it closes: scores
  unequal, the game ends; level with sudden death allowed, the pre-sudden-death break starts (shortened
  by the time the window was open); level without it, the game ends as a draw · 6v6 / 3v3 / Rugby ·
  SCR-SCORECONFIRM-02, SCR-SCORECONFIRM-05 · `refbox/src/tournament_manager/mod.rs:2443`,
  `refbox/src/tournament_manager/mod.rs:3504`

- **BEH-OVERTIME-04** · Sudden death is played when the score is level at the end of regulation with
  overtime off and sudden death allowed, or level at the end of overtime with sudden death allowed. The
  pre-sudden-death break comes first; it ends by itself at 0:00 or with START NOW ·
  6v6 / 3v3 / Rugby · SCR-BANNER-01, SCR-MAIN-01 · `refbox/src/tournament_manager/mod.rs:3498`,
  `refbox/src/tournament_manager/mod.rs:3507`, `refbox/src/tournament_manager/mod.rs:2761`,
  `refbox/src/tournament_manager/mod.rs:2591`

- **BEH-OVERTIME-05** · The sudden-death clock. With no MAXIMUM TIME `maximum-time` it counts up from
  0:00 and never runs out. With a maximum it counts down from it. A stored maximum of 0:00 (possible
  from a schedule; the Sudden Death page refuses it) is played as no maximum · 6v6 / 3v3 / Rugby ·
  SCR-SUDDENDEATH-02, SCR-SUDDENDEATH-03, SCR-BANNER-03 · `uwh-common/src/game_snapshot.rs:213`,
  `uwh-common/src/config.rs:228`, `refbox/src/tournament_manager/mod.rs:2960`

- **BEH-OVERTIME-06** · A goal ends sudden death. The first goal recorded (SCORE BLACK or SCORE WHITE,
  or the scorer page when TRACK CAP NUMBER is on) opens the score-confirmation window and the Score
  Confirmation screen at once, whatever CONFIRM SCORE AT GAME END is set to, even with the clock
  stopped; a referee timeout or penalty shot that is running ends. A repeat goal tap while the window
  is open is ignored (BEH-SCORE-01, BEH-GAME-FLOW-26) · 6v6 / 3v3 / Rugby · SCR-MAIN-11,
  SCR-ADDSCORE-04, SCR-SCORECONFIRM-02 ·
  `refbox/src/tournament_manager/mod.rs:393`, `refbox/src/tournament_manager/mod.rs:3428`,
  `refbox/src/app/mod.rs:5362`, `refbox/src/app/mod.rs:5974`

- **BEH-OVERTIME-07** · A score edit in sudden death. APPLY on Score Edit that leaves the scores unequal
  ends sudden death the same way as a goal (BEH-OVERTIME-06). An edit that leaves them level is saved
  and play goes on · 6v6 / 3v3 / Rugby · SCR-SCOREEDIT-05 · `refbox/src/tournament_manager/mod.rs:430`,
  `refbox/src/app/mod.rs:5422`

- **BEH-OVERTIME-08** · Closing the sudden-death window. It closes with the green button, or by itself
  after half the MINIMUM BRK BTWN GAMES (default 2:00, 120 s); when the clock had been stopped by hand
  before the deciding goal or score edit it does not close by itself, and the screen shows no countdown.
  Scores unequal: the game ends. Scores put back level (the goal disallowed with "-", then CONFIRM TIE
  or the countdown): the sudden-death clock restarts at once from the time it showed when the goal was
  scored, and the disallowed scorer is cleared from the displays; except that a sudden death whose
  maximum had already run out ends level. The disallowed goal stays in the list of goals (BEH-SCORE-02)
  · 6v6 / 3v3 / Rugby · SCR-SCORECONFIRM-02, SCR-SCORECONFIRM-03, SCR-SCORECONFIRM-05,
  SCR-SCORECONFIRM-07 · `refbox/src/tournament_manager/mod.rs:3705`,
  `refbox/src/tournament_manager/mod.rs:66`, length `refbox/src/tournament_manager/mod.rs:3577`, no
  countdown `refbox/src/tournament_manager/mod.rs:3998`

- **BEH-OVERTIME-09** · A sudden death with a maximum time that reaches 0:00 with no goal opens the
  score-confirmation window (the Score Confirmation screen shows when CONFIRM SCORE AT GAME END is on).
  When it closes with the score still level the game ends as a draw; if the score is corrected to
  unequal, the game ends with that result · 6v6 / 3v3 / Rugby · SCR-SCORECONFIRM-02 ·
  `refbox/src/tournament_manager/mod.rs:2444`, `refbox/src/tournament_manager/mod.rs:3448`, backstop
  `refbox/src/tournament_manager/mod.rs:2603`

- **BEH-OVERTIME-10** · The sudden-death clock while the window is open: with a maximum, it keeps
  showing the time that was left; without one, it shows 0:00 until play resumes or the game ends ·
  6v6 / 3v3 / Rugby · SCR-BANNER-03 · `refbox/src/tournament_manager/mod.rs:3462`

- **BEH-OVERTIME-11** · The Sudden Death page's choices are written to Game Options and saved by its
  APPLY, so they take effect between games only (BEH-GAME-FLOW-03). MAXIMUM TIME SET with 0:00 is
  refused while sudden death is YES; the time editor opens at 5:00 when no maximum is stored · 6v6 /
  3v3 / Rugby · SCR-SUDDENDEATH-01, SCR-SUDDENDEATH-03, SCR-SUDDENDEATH-05 ·
  `refbox/src/app/view_builders/sudden_death_edit.rs:19`,
  `refbox/src/app/view_builders/sudden_death_edit.rs:56`,
  `refbox/src/app/view_builders/sudden_death_edit.rs:71`

- **BEH-OVERTIME-12** · Overtime and sudden death are left out of the Game Block check: GAME BLOCK is
  red only when it is shorter than the regulation playing time plus the minimum break, and yellow when
  the spare time is no more than the team-timeout time both teams could take. Overtime, sudden death
  and their breaks are not counted · 6v6 / 3v3 / Rugby · SCR-GAMEOPTS-12, SCR-LENGTHEDIT-04 ·
  rule `refbox/src/app/view_builders/configuration.rs:681`, `uwh-common/src/config.rs:201`,
  `uwh-common/src/config.rs:210`, `uwh-common/src/config.rs:215`

## SCORE

Scope: recording goals and scorers, editing the score, and the score-confirmation window.

- **BEH-SCORE-01** · Recording a goal. SCORE BLACK or SCORE WHITE adds one goal to that team. It can be
  pressed in every period except between games, breaks and running timeouts included. With TRACK CAP
  NUMBER `track-cap-number` on (default YES) the scorer page opens first and the goal is added only on
  its APPLY, which needs a player number from 1 to 99 or TEAM SCORE; CANCEL adds nothing. With it off
  the goal is added at once with no scorer, and a double tap counts once: a tap for a team less than 1
  second after that team's previous tap is ignored, with a log line only; a tap 1 second or more after
  it counts as far as this 1-second window goes (`GOAL_REPEAT_WINDOW`, `refbox/src/app/mod.rs:11699`);
  a tap for the other team is never ignored by the window. The window is not the only filter: the
  app also drops a message identical to the one before it, and a new goal is on that list
  (`refbox/src/app/mod.rs:5179`, `refbox/src/app/message.rs:603`). In sudden death the goal ends the game (BEH-OVERTIME-06); in the
  pre-sudden-death break it does not (BEH-SCORE-09) · 6v6 / 3v3 / Rugby · SCR-MAIN-11,
  SCR-ADDSCORE-02, SCR-ADDSCORE-04, SCR-APPOPTS-03, SCR-KEYPAD-03 · `refbox/src/app/mod.rs:5339`,
  `refbox/src/app/mod.rs:5958`, rule `refbox/src/app/view_builders/keypad_pages/score_add.rs:71`, 1 to
  99 `refbox/src/app/message.rs:1347`, repeat `refbox/src/app/mod.rs:5354`, window
  `refbox/src/app/mod.rs:11699`, default `refbox/src/config.rs:407`

- **BEH-SCORE-02** · What is recorded for each goal: the team, the scorer's cap number (0 for a TEAM
  SCORE goal or when TRACK CAP NUMBER is off), the period, the game clock reading at the goal (time
  left; in a sudden death with no maximum, time played), and the time of day. A goal scored during a
  break is recorded against that break and its clock. A goal added from Score Confirmation is recorded
  with its scorer against the period that just ended, with 0:01 left; in sudden death it takes the time
  the clock stopped at, or 0:01 when a maximum had run out. Score Edit, and "-" and "+" on Score
  Confirmation, record no goal and remove none: lowering a score there leaves the goals already recorded
  as they are, so the list of goals can disagree with the final score. Sending the result is under
  PORTAL · 6v6 / 3v3 / Rugby · SCR-SCORECONFIRM-07, SCR-SCORECONFIRM-08 ·
  `refbox/src/tournament_manager/game_stats.rs:44`, `refbox/src/tournament_manager/mod.rs:353`, from
  Score Confirmation `refbox/src/tournament_manager/mod.rs:440`, edits
  `refbox/src/tournament_manager/mod.rs:527`, `refbox/src/tournament_manager/mod.rs:461`

- **BEH-SCORE-03** · The latest goal is marked as the recent goal, with its team and scorer, until the
  game clock has run 15 seconds past it or the period changes; while the clock is stopped it stays
  marked, and in a sudden death with no maximum (a clock counting up) only a period change unmarks
  it. A disallowed sudden-death goal is unmarked when the level score is confirmed (BEH-OVERTIME-08).
  What the displays do with it is under PANEL · 6v6 / 3v3 / Rugby · — ·
  `refbox/src/tournament_manager/mod.rs:47`,
  `refbox/src/tournament_manager/mod.rs:53`, `refbox/src/tournament_manager/mod.rs:356`

- **BEH-SCORE-04** · Score Edit. Tapping a team's score opens it in every period except between games;
  "+" and "-" change a score by one, each score staying between 0 and 255. APPLY sets both scores to
  what is shown and does nothing else, except in sudden death (BEH-OVERTIME-07) and in the breaks
  before and within overtime (BEH-SCORE-09); BACK or CANCEL changes nothing. Because it is greyed
  between games, a finished game's score cannot be changed from the Main screen once the
  score-confirmation window has closed · 6v6 / 3v3 / Rugby · SCR-MAIN-10, SCR-SCOREEDIT-01,
  SCR-SCOREEDIT-04, SCR-SCOREEDIT-05 · `refbox/src/app/mod.rs:5330`, `refbox/src/app/mod.rs:5381`,
  `refbox/src/app/mod.rs:5394`

- **BEH-SCORE-05** · The score-confirmation window opens at the end of the last scheduled period (the
  second half, the overtime second half, or the one period of a one-period game) whatever the score,
  when a sudden death with a maximum runs out, on a sudden-death goal or score edit, and when ending a
  Rugby penalty shot that held one of these at 0:00 (BEH-GAME-FLOW-09, -10, BEH-OVERTIME-03, -06, -07,
  -09, BEH-TIMEOUT-17). Its length is set out in SCR-SCORECONFIRM-05; with the default settings it is,
  after the second half or the one period, 2:25 (145 s) on a tie (all but 35 seconds of the 3:00
  pre-overtime break) and 1:30 (90 s) otherwise; after the overtime second half, 0:25 (25 s) either way
  (all but 35 seconds of the 1:00 pre-sudden-death break); and in sudden death 2:00 (120 s, half of the
  4:00 minimum break). The 35 seconds let the 30-second whistle (BEH-SOUND-06) sound before extra time ·
  6v6 / 3v3 / Rugby · SCR-SCORECONFIRM-02, SCR-SCORECONFIRM-05 · periods
  `refbox/src/tournament_manager/mod.rs:3519`, length `refbox/src/tournament_manager/mod.rs:3577`,
  defaults `uwh-common/src/config.rs:63`, `uwh-common/src/config.rs:64`, `uwh-common/src/config.rs:67`

- **BEH-SCORE-06** · Correcting and confirming on Score Confirmation. "-", "+" and ADD NEW GOAL change
  the game's score at once, so the screen, the displays and the live updates always agree; the countdown
  keeps running. CONFIRM or CONFIRM TIE closes the window with the score as shown, and the outcome
  follows from that score: unequal, the game ends; level after the last scheduled period, the game goes
  on to overtime or sudden death when allowed, or ends as a draw; level in sudden death, sudden death
  carries on, unless its maximum had run out, when it ends as a draw (BEH-GAME-FLOW-09, -10,
  BEH-OVERTIME-03, -08, -09). So a correction can turn a finished game into one that goes to overtime,
  and the reverse; the button and its note change with the score to say which. Until the score is
  confirmed no timeout can be started, the time cannot be edited and, in Rugby, play cannot be started,
  on any screen · 6v6 / 3v3 / Rugby · SCR-SCORECONFIRM-03, SCR-SCORECONFIRM-07, SCR-SCORECONFIRM-08,
  SCR-SCORECONFIRM-09 · change `refbox/src/app/mod.rs:6008`, add `refbox/src/app/mod.rs:6584`, confirm
  `refbox/src/app/mod.rs:8724`, outcome `refbox/src/tournament_manager/mod.rs:3551`,
  `refbox/src/tournament_manager/mod.rs:3705`, controls locked
  `refbox/src/app/view_builders/shared_elements.rs:229`

- **BEH-SCORE-07** · When the countdown runs out, the window closes with the score on the screen, as if
  the green button had been pressed: changes already made with "-", "+" or ADD NEW GOAL count, and a
  goal still being entered on the Add Score page is not added. A tap that arrives after that changes
  nothing. The outcome is the same as in BEH-SCORE-06, so a level score still goes on to overtime or
  sudden death when allowed. With CONFIRM SCORE AT GAME END `confirm-score-at-game-end` off, the window
  at the end of the last scheduled period or of a timed sudden death closes at once with no screen; a
  sudden-death goal or score edit, and ending a Rugby penalty shot that ends the game, still show the
  Score Confirmation screen (BEH-OVERTIME-06, BEH-TIMEOUT-17) · 6v6 / 3v3 / Rugby · SCR-SCORECONFIRM-05,
  SCR-APPOPTS-02 · expiry `refbox/src/tournament_manager/mod.rs:2897`, app `refbox/src/app/mod.rs:8761`,
  late change `refbox/src/tournament_manager/mod.rs:461`, `refbox/src/tournament_manager/mod.rs:440`,
  setting off `refbox/src/app/mod.rs:8708`

- **BEH-SCORE-08** · Whatever page is open when the window opens at the end of a period is closed
  without saving: the app goes to Score Confirmation (or, with CONFIRM SCORE AT GAME END off, to the
  Main screen). A score being edited, a goal being entered on the scorer page, and unsaved penalty,
  warning or foul changes are lost. Note: with CONFIRM SCORE AT GAME END off, the end of a one-period
  game's only period leaves whatever page is open. When that period ended the game, a goal, score edit,
  penalty, warning or foul saved from that page afterwards is applied between games: the score shown for
  the finished game changes, but not the result already recorded when it ended (BEH-GAME-FLOW-11);
  penalties, warnings and fouls are stamped "between games" and cleared with the finished game. Saved
  after the finished game has cleared (BEH-GAME-FLOW-13), it lands on the next game instead · 6v6 / 3v3
  / Rugby · SCR-SCORECONFIRM-02, SCR-SCOREEDIT-05, SCR-ADDSCORE-04, SCR-APPOPTS-02 ·
  `refbox/src/app/mod.rs:8692`, setting off `refbox/src/app/mod.rs:8717`, page left open
  `refbox/src/app/mod.rs:1909`, saves `refbox/src/app/mod.rs:6584`, `refbox/src/app/mod.rs:6027`, result
  kept `refbox/src/tournament_manager/mod.rs:2459`

- **BEH-SCORE-09** · A score change during the pre-overtime break, overtime half time or the
  pre-sudden-death break. Whether overtime or sudden death is played was decided when the
  score-confirmation window closed, and a goal or Score Edit in one of these breaks does not undo it:
  the next period still starts by the clock or START NOW.
  With the scores now unequal, overtime is still played in full, and the game ends when the window at
  the end of the overtime second half closes (BEH-OVERTIME-03); a sudden death with no maximum opens
  the window as soon as it starts, so the game ends when it closes; a sudden death with a maximum is
  played until a goal, a score edit or its maximum opens the window (BEH-OVERTIME-06, -07, -09) · 6v6 /
  3v3 / Rugby · SCR-MAIN-10, SCR-MAIN-11 · decided `refbox/src/tournament_manager/mod.rs:3705`,
  breaks end by the clock
  `refbox/src/tournament_manager/mod.rs:2561`, `refbox/src/tournament_manager/mod.rs:2576`,
  `refbox/src/tournament_manager/mod.rs:2591`, START NOW `refbox/src/tournament_manager/mod.rs:3248`,
  no maximum `refbox/src/tournament_manager/mod.rs:2404`, with a maximum
  `refbox/src/tournament_manager/mod.rs:2441`

## WARN-FOUL

Scope: warnings and fouls: recording, editing and when they are tracked.

- **BEH-WARN-FOUL-01** · When they are tracked. Warnings and fouls can be recorded only when fouls are
  tracked: TRACK FOULS AND WARNINGS `track-fouls-and-warnings` (default NO) is on, whatever TRACK CAP
  NUMBER says. Otherwise ADD WARNING, ADD FOUL and the FOULS AND WARNINGS
  panel are not drawn, so none of their screens can be reached, and the penalty page has no infraction
  picker. Turning tracking off hides the controls only: warnings and fouls already recorded stay in the
  game, and its fouls are still recorded when it ends (BEH-WARN-FOUL-05) · 6v6 / 3v3 / Rugby ·
  SCR-APPOPTS-07, SCR-MAIN-02, SCR-MAIN-03, SCR-MAIN-09, SCR-PENALTYEDIT-02 ·
  `refbox/src/config.rs:509`, defaults `refbox/src/config.rs:407`, `refbox/src/config.rs:412`, controls
  `refbox/src/app/view_builders/main_view.rs:71`, `main_view.rs:84`, `main_view.rs:238`, no check at
  game end `refbox/src/tournament_manager/mod.rs:2259`

- **BEH-WARN-FOUL-02** · Kinds. A warning always belongs to Black or White, and is either for a player
  (a number from 1 to 99) or a team warning with no player. A foul is against Black or White, and then
  may name a player (1 to 99; the number is optional, and greyed when TRACK CAP NUMBER is NO), or it is
  an equal foul, with no team and no player. Every warning
  and foul needs an infraction other than "?" · 6v6 / 3v3 / Rugby · SCR-ADDWARNING-02,
  SCR-ADDWARNING-06, SCR-ADDFOUL-01, SCR-ADDFOUL-05 · warning rule
  `refbox/src/app/view_builders/keypad_pages/warning_add.rs:98`, foul rule
  `refbox/src/app/view_builders/keypad_pages/foul_add.rs:93`

- **BEH-WARN-FOUL-03** · Recording. Each warning or foul is stamped with the period, the game clock
  reading and the time of day: from the Main screen when the entry page's APPLY is pressed, from the
  Warnings or Fouls screen when that screen's APPLY is pressed (the screens' rules are under Part 1, group (c)). Neither has any
  effect on the clocks, the score or the timeouts · 6v6 / 3v3 / Rugby · SCR-ADDWARNING-06,
  SCR-ADDFOUL-05, SCR-WARNINGS-06, SCR-FOULS-06 · `refbox/src/tournament_manager/mod.rs:1612`,
  `refbox/src/tournament_manager/mod.rs:1640`, `refbox/src/app/mod.rs:5707`,
  `refbox/src/app/mod.rs:5761`

- **BEH-WARN-FOUL-04** · Editing and deleting. An edit can change the team (for a foul, to or from
  equal), the player and the infraction; it keeps the original stamp. Moving an entry to another team
  or column puts it at the end of that list, so it shows as the newest there; the Warnings and fouls
  summary (SCR-WFSUMMARY) goes by the stamp, so there it keeps its place. A deleted entry is gone
  with no record. There is no limit on how many warnings or fouls a list holds · 6v6 / 3v3 / Rugby ·
  SCR-WARNINGS-01, SCR-WARNINGS-06, SCR-FOULS-01, SCR-FOULS-06, SCR-ADDWARNING-05, SCR-ADDFOUL-04 ·
  `refbox/src/tournament_manager/mod.rs:1677`, `refbox/src/tournament_manager/mod.rs:1709`, delete
  `refbox/src/tournament_manager/mod.rs:1743`, `refbox/src/tournament_manager/mod.rs:1758`, no limit
  `refbox/src/penalty_editor.rs:559`

- **BEH-WARN-FOUL-05** · What is recorded. When the game ends, every Black or White foul goes into the
  game's result with its team, player, infraction, period, game clock reading and time of day. Equal
  fouls and warnings are not part of the result. Sending the result is under PORTAL · 6v6 / 3v3 /
  Rugby · — · `refbox/src/tournament_manager/mod.rs:2259`,
  `refbox/src/tournament_manager/game_stats.rs:93`

- **BEH-WARN-FOUL-06** · Warnings, fouls and penalties are separate records. A warning or foul never
  gives a penalty, a penalty never adds a warning or foul, and no number of warnings or fouls
  triggers anything; the only effect of a count is on the Main screen layout (4 or more warnings,
  SCR-MAIN-08). A penalty's own infraction (SCR-PENALTYEDIT-02) is kept with the penalty only · 6v6 /
  3v3 / Rugby · SCR-MAIN-08 · warnings and fouls are added only at `refbox/src/app/mod.rs:5707`,
  `refbox/src/app/mod.rs:5761`, `refbox/src/penalty_editor.rs:625`, `refbox/src/penalty_editor.rs:720`

- **BEH-WARN-FOUL-07** · Warnings and fouls belong to one game. They are cleared with the finished game
  during the between-games break or at kickoff (BEH-GAME-FLOW-13), and by RESTART. One recorded
  between games while the finished game is still on show is cleared with it; one recorded after that
  belongs to the next game, stamped "between games" · 6v6 / 3v3 / Rugby · SCR-WFSUMMARY-01,
  SCR-WFSUMMARY-02 · `refbox/src/tournament_manager/mod.rs:993`,
  `refbox/src/tournament_manager/mod.rs:2340`, `refbox/src/tournament_manager/mod.rs:2467`

- **BEH-WARN-FOUL-08** · An entry left open. When the score-confirmation window opens while a warning
  or foul is being typed, or while the Warnings or Fouls screen holds unsaved changes, the app leaves
  the screen and nothing is saved, and a DONE or other tap still on its way from that screen is ignored
  (BEH-GAME-FLOW-26; with CONFIRM SCORE AT GAME END off, the end of a one-period game leaves it open:
  BEH-SCORE-08); the
  next EDIT WARNINGS or EDIT FOULS starts afresh and discards the changes left open (Part 1, group
  (c), and BEH-SCORE-08). Note: as with penalties (BEH-PENALTY-08), changes on those
  screens are matched by place in the list when the screen opened. If the finished game's warnings and
  fouls are cleared while the screen is open between games, an APPLY that includes an edit or a
  deletion fails, saves nothing and opens the Confirmation page error variant; one with only new
  entries adds them to the next game · 6v6 / 3v3 / Rugby · SCR-WARNINGS-06, SCR-FOULS-06,
  SCR-CONFIRM-03 · `refbox/src/app/mod.rs:7832`, discard `refbox/src/app/mod.rs:5458`,
  `refbox/src/app/mod.rs:5468`, by place `refbox/src/penalty_editor.rs:363`

## PORTAL

Scope: linking to the Portal or a custom site, fetching events, schedules and rosters, and sending
results.

Part 1 group (d) describes the Portal pages and SCR-GAMEOPTS-13 to -20, SCR-SITEURL and the
confirmation pages SCR-CONFIRM-04 to -12 describe the controls; the items below give the rules behind
them. "The site" means the Portal or the custom site the refbox is talking to. In Beep Test no game
is played, so nothing new is queued or sent live, but a saved custom site still comes back at launch
(its event, teams and schedule are fetched and its key is checked), and results already waiting keep
being retried and expired; items that also run in Beep Test say so in their mode list.

- **BEH-PORTAL-01** · Where games come from. There are three game sources: MANUAL (nothing is fetched
  from or sent to any site), the Portal, and a custom (third-party) site. The Portal is the UWH Portal
  (`https://api.uwhportal.com`) in Hockey 6v6 and 3v3 and the UWR Portal (`https://api.uwrportal.com`)
  in Rugby. A custom site is the address typed on the Site URL page; the event is named inside that
  address, so a custom site has no event list. Beep Test is given the UWH Portal's address. Its
  settings have no source controls, so in Beep Test the source is MANUAL or, when one was saved, the
  custom site, which is adopted at launch as in any mode (BEH-PORTAL-06) · 6v6 / 3v3 / Rugby / Beep
  Test (as stated) · SCR-GAMEOPTS-13, SCR-GAMEOPTS-15, SCR-SITEURL-05, SCR-BANNER-08 · sources
  `refbox/src/app/mod.rs:945`, addresses `refbox/src/app/mod.rs:1350`, custom event
  `refbox/src/app/mod.rs:2940`, launch `refbox/src/app/mod.rs:4647`, `refbox/src/app/mod.rs:5021`,
  Beep Test settings `refbox/src/app/view_builders/beep_test_settings.rs:46`

- **BEH-PORTAL-02** · Which server, and https. A developer can point the app at another Portal (for
  example a test Portal) by setting the environment variable `UWH_PORTAL_URL_OVERRIDE` (Hockey and
  Beep Test) or `UWR_PORTAL_URL_OVERRIDE` (Rugby) before launch; the address used is logged. It never
  changes a custom site's address. The Portal must be an https address unless the app was launched with
  `--allow-http`; a plain-http Portal address without it is logged each time a connection to it is
  made (at launch, on each event-list or schedule fetch, key check, login and site switch), and every
  Portal request is refused before it leaves the computer and the tile turns red with no "Access token
  expired" row (BEH-PORTAL-04). A custom site uses http or https as typed, with no launch flag needed.
  Note: the saved link (BEH-PORTAL-17) does not record which Portal server it was made against, so a
  link made against a test Portal is restored against the real one on a launch without the variable ·
  6v6 / 3v3 / Rugby · SCR-BANNER-08 · override `refbox/src/app/mod.rs:1359`, https check
  `refbox/src/app/mod.rs:1397`, logged per connection `refbox/src/app/mod.rs:1426`, flag
  `refbox/src/main.rs:155`, custom `refbox/src/app/mod.rs:962`,
  never sent `refbox/src/portal_manager/health.rs:297`, link gap
  `refbox/src/portal_manager/link_session.rs:43`

- **BEH-PORTAL-03** · Access keys. Linking sends the site this refbox's Refbox ID and the code typed on
  the login page, for one event; the site answers with an access key (SCR-PORTALLOGIN-07 lists the
  answers). The login request gives up after 10 seconds. A key is filed against the site's address and
  the event it was issued for (not the event selected when the answer arrives) and saved to the
  settings file at once, so it survives a restart. Keys for other events and other sites are kept
  alongside it, one per site and event; a new login for the same site and event replaces that one.
  Every request about an event that needs a key carries that event's own key: the schedule fetch, the
  key check, result uploads and live updates. When no key is held for the event, none of these is sent
  at all. Note: the event list is fetched with no key; the team list and rosters go through the
  refbox's shared connection, which carries whichever key the background sender last attached (none
  before its first call) · 6v6 / 3v3 / Rugby · SCR-PORTALLOGIN-05, SCR-PORTALLOGIN-07,
  SCR-GAMEOPTS-16 · request `uwh-common/src/uwhportal/mod.rs:221`, timeout `refbox/src/app/mod.rs:92`,
  filed `refbox/src/app/mod.rs:8492`, `refbox/src/config.rs:690`, saved `refbox/src/app/mod.rs:8515`,
  per event `refbox/src/app/mod.rs:882`, `refbox/src/portal_manager/mod.rs:194`, shared connection
  `refbox/src/app/mod.rs:2432`, `refbox/src/app/mod.rs:2462`

- **BEH-PORTAL-04** · The background key check. While an event is linked, a background check asks the
  site whether the linked event's key is still good: the first about 2 seconds after launch, then 5
  minutes (300 s) after the last successful exchange with the site (a result accepted also counts),
  and every 15 seconds after a check that failed, until one passes. It wakes every 2 seconds to decide.
  With no event linked it asks nothing and counts as passed, so after an event is first linked the
  next background check can be up to 5 minutes away. Outcomes: accepted, which clears both
  problems below; refused, any other error answer from the site (a server error included) or no key
  held for the linked event: the "Access token expired" row, a red tile, and REFRESH and RESTART
  greyed; the site not reached, or the request refused before leaving the computer: a red tile only,
  with REFRESH still usable, cleared by the next check that reaches the site. Nothing else is shown.
  The key is also checked, separately, when Settings is opened, an event is picked and the site
  changes, after a login that brings no key, when CANCEL brings back another event, and 15 seconds
  after each failed check while Game Options shows "No Connection" (SCR-GAMEOPTS-16) · 6v6 / 3v3 / Rugby / Beep Test (custom site) · SCR-BANNER-08,
  SCR-PORTALDETAIL-04,
  SCR-GAMEOPTS-16, SCR-GAMEINFO-04, SCR-GAMEINFO-06 · timing
  `refbox/src/portal_manager/health.rs:20`, `refbox/src/portal_manager/health.rs:24`,
  `refbox/src/portal_manager/health.rs:262`, outcomes `refbox/src/portal_manager/health.rs:272`, no
  event `refbox/src/portal_manager/mod.rs:311`, flags `refbox/src/portal_manager/mod.rs:1177`,
  `refbox/src/portal_manager/mod.rs:1192`, greyed `refbox/src/app/view_builders/game_info.rs:66`

- **BEH-PORTAL-05** · The Portal event list. It is fetched at launch whatever the source (in Beep Test
  too), and on every switch into the Portal: a source-button tap, or turning MANUAL GAMES off when it
  returns to the Portal. While the source is the Portal, in use or held in Settings (Beep Test excepted),
  a failed fetch is repeated 15 seconds after it ended, until the list has loaded. A loaded list is
  fetched again in the same way after a key check, a schedule or a team list could not reach the Portal,
  and it then keeps the linked and held events even if the Portal no longer lists them. As soon as the
  list or a schedule arrives, or a key check is answered, the rest of what is missing is asked for at
  once. It asks for at most 100 events whose schedule
  is published and which are in progress or upcoming; launched with `--all-events` it asks the Portal
  for its "Past" events instead (UNCONFIRMED: whether the Portal then returns past events only or
  every event). A failed fetch is logged, and EVENT reads "No Connection" when the Portal could not be
  reached (SCR-GAMEOPTS-14) and "Loading..." when it answered with an error. Note: until the
  list has arrived a Portal schedule that does arrive (for example from REFRESH) is thrown away with a
  log line; when the list arrives the linked event's schedule and teams are fetched (BEH-PORTAL-06) ·
  6v6 / 3v3 / Rugby (fetched in Beep Test, never used) · SCR-GAMEOPTS-14, SCR-PICKLIST-02 ·
  `refbox/src/app/mod.rs:2366`, request `uwh-common/src/uwhportal/mod.rs:682`, launch
  `refbox/src/app/mod.rs:5017`, switch `refbox/src/app/mod.rs:3134`, MANUAL GAMES
  `refbox/src/app/mod.rs:7442`, flag `refbox/src/main.rs:159`, schedule thrown away
  `refbox/src/app/mod.rs:8409`, repeat rule `event_list_retry_due` in
  `refbox/src/app/offline_recovery.rs`

- **BEH-PORTAL-06** · Teams and schedule. Picking a Portal event fetches its team list and its schedule
  (the schedule only when a key is held for it). A custom site's are fetched when it is adopted: on a
  switch to the custom site, on the Site URL page's APPLY and at launch when it is the saved source.
  The schedule is fetched again: at the end of every game with a remote source and a linked event,
  when its result is recorded; by
  REFRESH, which also fetches the team list; after a successful login; after RESTART; when an APPLY
  moves the refbox onto the Portal with an event already staged; and at launch for a restored Portal
  link, once the event list has arrived
  and only if the event is in it. When the site could not be reached and the schedule or the team list
  is still missing, the missing one is asked for again 15 seconds after the last attempt ended, until
  it loads. This holds for the Portal and custom sites, and only for the event linked or picked in
  Settings. A site that
  answers, even with an error, is not asked again. A schedule or team list already loaded is never
  fetched on a timer. Each schedule fetch also asks the site
  for referee names; if that fails the schedule still loads and referees show "-". A failed schedule
  fetch changes nothing and shows nothing (REFRESH stops spinning). A failed team list keeps the names
  already held, and REFRESH spins until the schedule arrives or fails. A schedule that arrives while
  TIME EDIT is open is held and applied when the page closes. One that arrives while Settings is open is
  stored, and the next game is left alone until Settings closes, by BACK or the status tile; then it
  is acted on as if it had just arrived. CANCEL does not take it away. What a new schedule does to the next game and
  the break clock is under GAME-FLOW (BEH-GAME-FLOW-14, -15, -19, -20) · 6v6 / 3v3 / Rugby ·
  SCR-PICKLIST-02, SCR-GAMEINFO-04, SCR-GAMEINFO-05 · pick `refbox/src/app/mod.rs:7222`, custom
  `refbox/src/app/mod.rs:3010`, `refbox/src/app/mod.rs:5021`, game end `refbox/src/app/mod.rs:3388` (not
  `refbox/src/app/mod.rs:3404`, `refbox/src/app/mod.rs:3411`),
  REFRESH `refbox/src/app/mod.rs:6234`, login `refbox/src/app/mod.rs:8547`, RESTART
  `refbox/src/app/mod.rs:2201`, APPLY `refbox/src/app/mod.rs:6494`, restore
  `refbox/src/app/mod.rs:8063`, referee names `refbox/src/app/mod.rs:2509`, held
  `refbox/src/app/mod.rs:8150`, repeat rule `still_wanted` in `refbox/src/app/offline_recovery.rs`,
  Settings closing `schedule_waits_on_settings` in `refbox/src/app/mod.rs`

- **BEH-PORTAL-07** · Rosters (cap numbers for the player grid). When a schedule arrives, the roster of
  every team named in it that the refbox does not already hold is fetched. When the schedule is the
  linked event's, the two teams of the next game are fetched again whether held or not, so at the end
  of every game and on REFRESH (BEH-PORTAL-06); a slot with no team yet is skipped. At each kickoff
  with a remote source, the two teams of the next game on the court are fetched again too. A failed
  fetch keeps what was held. A roster that arrives empty is held as empty and gives the number pad.
  Between games the grid shows the newest numbers held for the next game. The grid a game uses is fixed
  at its kickoff and does not change during the game. All rosters are dropped on a switch of source
  · 6v6 / 3v3 / Rugby · SCR-KEYPAD-03 · schedule `rosters_to_fetch` in `refbox/src/app/mod.rs`, kickoff
  `refbox/src/app/mod.rs:3324`, `refbox/src/app/mod.rs:3339`, failure `refbox/src/app/mod.rs:2475`,
  fixed `refbox/src/app/mod.rs:3268`, dropped `refbox/src/app/mod.rs:3076`

- **BEH-PORTAL-08** · What is sent when a game ends. When a game passes to between games by one of the
  normal endings (BEH-GAME-FLOW-09, -10 and OVERTIME) with a remote source and a linked event, one
  result is queued and its first try is at the background sender's next wake, within 2 seconds
  (BEH-PORTAL-11). The result holds the
  event, the game number, both scores and the game's stats (each goal with team, cap number, period
  and clock reading; each penalty; each foul naming a team and a player, BEH-WARN-FOUL-05). Nothing
  is queued, with only a log line: with MANUAL as the source at that moment (including a game kept
  running through a switch to MANUAL, BEH-GAME-FLOW-23), with no linked event, or with a blank game
  number. RESTART and END CURRENT GAME record nothing (BEH-GAME-FLOW-21, -22), and a game passed over after a sleep sends nothing (BEH-GAME-FLOW-25). The
  schedule is fetched again at the same moment (BEH-PORTAL-06). A game played again (the same event
  and game number) queues its result again; once the site accepts it, it leaves the waiting list like
  any other (SCR-PORTALDETAIL-08) · 6v6 / 3v3 / Rugby · SCR-BANNER-08, SCR-PORTALDETAIL-06,
  SCR-PORTALDETAIL-08 · `refbox/src/app/mod.rs:2304`, first try
  `refbox/src/portal_manager/health.rs:234`, `refbox/src/app/mod.rs:3355`, queued
  `refbox/src/app/mod.rs:3391`, not queued `refbox/src/app/mod.rs:3389`, `refbox/src/app/mod.rs:3401`,
  `refbox/src/app/mod.rs:3404`, stats `refbox/src/tournament_manager/game_stats.rs:105`,
  `refbox/src/tournament_manager/mod.rs:2255`, sent again `refbox/src/portal_manager/mod.rs:1305`

- **BEH-PORTAL-09** · A waiting result belongs to its event and site. It is sent to the site it was
  queued on, with its own event's key, whatever event is linked later, and it keeps being sent when the
  source is MANUAL (the connection stays on the last site and the tile stays shown while results
  wait). Changing the source or the site while results wait raises SCR-CONFIRM-10, and SWITCH ANYWAY
  discards every waiting result (one log line each, nothing kept). From that moment no result already
  handed to the background sender can be sent either. This discard on a switch is known; a warning in
  place of a block is a parked follow-up · 6v6 / 3v3 / Rugby · SCR-CONFIRM-10, SCR-BANNER-08 · own key
  `refbox/src/portal_manager/mod.rs:329`, MANUAL keeps the site `refbox/src/app/mod.rs:952`, warning
  `refbox/src/app/mod.rs:1047`, `refbox/src/app/mod.rs:1275`, discard
  `refbox/src/portal_manager/mod.rs:637`, `refbox/src/app/mod.rs:2763`

- **BEH-PORTAL-10** · Where waiting results are kept. They are saved in `portal_queue.json` in the
  settings folder (in the computer's temporary folder when the settings folder cannot be read), and
  the file is rewritten on every change, so a restart, a crash or a power cut keeps them and sending
  resumes on the next launch. A file that cannot be understood is renamed
  `portal_queue.corrupt.<date and time>.json` and an empty list is started (log line only). When
  neither folder can be read, the Portal part does not start (BEH-PORTAL-16) and results recorded in
  that session are held in memory only, lost when the app closes. The list of recent successes (the
  last 5, one per game, SCR-PORTALDETAIL-08) is held in memory only · 6v6 / 3v3 / Rugby / Beep Test ·
  SCR-PORTALDETAIL-02, SCR-PORTALDETAIL-08 · file
  `refbox/src/portal_manager/queue.rs:79`, corrupt `refbox/src/portal_manager/queue.rs:93`, folders
  `refbox/src/app/mod.rs:4779`, memory only `refbox/src/portal_manager/mod.rs:894`, recent
  `refbox/src/portal_manager/mod.rs:21`

- **BEH-PORTAL-11** · Automatic retries. The background sender wakes every 2 seconds. A result whose
  score the site has not accepted is tried (the score, then the stats) when it has not been tried yet
  or its last try was 15 seconds or more ago, so about every 15 seconds; each try adds one to its
  "(attempt N)" count. Tapping its yellow row skips the wait, so it is tried at the next wake. A
  successful login resets every count and tries again at once every result that is not yet stuck;
  stuck (red) rows still wait for Retry or RETRY ALL (BEH-PORTAL-12). After a restart each result is
  tried at once, or within 15 seconds when it was last tried just before the queue was last saved; its
  count goes on from the last saved value, which can be lower than the count last shown. Every failure
  is a log line only · 6v6 / 3v3 / Rugby / Beep Test · SCR-PORTALDETAIL-06 · wake
  `refbox/src/portal_manager/health.rs:24`, interval `refbox/src/portal_manager/health.rs:29`,
  `refbox/src/portal_manager/health.rs:234`, tap `refbox/src/portal_manager/mod.rs:1126`, login
  `refbox/src/portal_manager/mod.rs:1201`, stuck not eligible `refbox/src/portal_manager/health.rs:32`,
  count not saved `refbox/src/portal_manager/mod.rs:1265`, last try saved
  `refbox/src/portal_manager/queue.rs:53`

- **BEH-PORTAL-12** · Stuck results. A result whose score has not been accepted 30 minutes after it was
  queued (or after the last Retry or RETRY ALL) turns into a red "Score send error" row and is no
  longer tried automatically: it waits for the operator's Retry (which marks it to overwrite what the
  site holds), RETRY ALL or Discard. The 30 minutes count from the time of day the result was queued,
  carried across restarts. The red row and red tile appear within a second · 6v6 / 3v3 / Rugby / Beep
  Test ·
  SCR-PORTALDETAIL-05, SCR-PORTALDETAIL-11, SCR-PORTALATTN-06, SCR-PORTALATTN-07, SCR-BANNER-08 ·
  `refbox/src/portal_manager/mod.rs:513`, not retried `refbox/src/portal_manager/health.rs:32`, ticked
  every second `refbox/src/app/mod.rs:9792`

- **BEH-PORTAL-13** · Score accepted, stats not. When the site accepts the score but the stats fail
  (refused, or no answer), the result becomes a yellow "Stats not sent" row. It is never tried again on
  its own, never turns red and does not count toward the tile's colour; Retry or RETRY ALL each make one
  more stats-only try. Two of the Portal's answers end it as done rather than failed: the event keeps no
  stats ("This event does not require unique cap numbers."), and, only when an earlier stats send for
  that result got no answer, the "duplicate" answer (it was saved after all). Any other answer leaves
  the row · 6v6 / 3v3 / Rugby / Beep Test · SCR-PORTALDETAIL-07, SCR-PORTALATTN-02, SCR-PORTALATTN-07 ·
  `refbox/src/portal_manager/health.rs:442`, retry `refbox/src/portal_manager/health.rs:339`, answers
  `refbox/src/portal_manager/health.rs:155`, `refbox/src/portal_manager/health.rs:171`, row
  `refbox/src/portal_manager/mod.rs:1219`

- **BEH-PORTAL-14** · Expiry. Any waiting result, stats-only ones included, is removed from the list 120
  hours (5 days) after the time it was queued, or after the last Retry or RETRY ALL (both restart this
  count, as they do the 30 minutes of BEH-PORTAL-12; RETRY ALL restarts it for stats-only rows too),
  and copied first into `portal_queue.expired.json` in the
  same folder, which the app never shows. This is checked at launch and every second, but never while
  the Portal part has failed to start (BEH-PORTAL-16). Nothing is shown but a log line · 6v6 / 3v3 /
  Rugby / Beep Test · SCR-PORTALDETAIL-02, SCR-PORTALDETAIL-11, SCR-PORTALATTN-07 ·
  `refbox/src/portal_manager/mod.rs:526`, restarted `refbox/src/portal_manager/mod.rs:1048`,
  `refbox/src/portal_manager/mod.rs:1102`, sweep
  `refbox/src/portal_manager/mod.rs:711`, `refbox/src/portal_manager/mod.rs:741`, archive
  `refbox/src/portal_manager/queue.rs:169`

- **BEH-PORTAL-15** · The tile's colour. Red when any of these holds: the last key check was refused or
  failed (BEH-PORTAL-04), a result is stuck (BEH-PORTAL-12), the last key check could not reach the
  site, or the Portal part failed to start. Otherwise yellow while any result's score is still waiting.
  Otherwise green, including while only "Stats not sent" rows wait. It is worked out again every second
  and whenever the background sender reports · 6v6 / 3v3 / Rugby · SCR-BANNER-08 ·
  `refbox/src/portal_manager/mod.rs:785`, every second `refbox/src/app/mod.rs:6133`

- **BEH-PORTAL-16** · When the Portal part cannot start. If the connection to the site cannot be
  created at launch, or neither the settings folder nor the temporary folder can be read for the
  waiting results, the app runs its games as normal but sends nothing for the rest of the session: no
  background sender, no key check, no live updates. The tile is red with the "Connection unavailable"
  row; rows cannot be tapped, RETRY ALL does nothing and REFRESH logs a line and does nothing. Results
  of the session are still queued (kept on disk only when the folder could be read). Only a restart
  can clear it · 6v6 / 3v3 / Rugby · SCR-PORTALDETAIL-03, SCR-PORTALDETAIL-11, SCR-BANNER-08 · start
  `refbox/src/app/mod.rs:4753`, `refbox/src/portal_manager/mod.rs:894`, taps
  `refbox/src/app/mod.rs:6141`, RETRY ALL `refbox/src/portal_manager/mod.rs:1085`, REFRESH
  `refbox/src/app/mod.rs:6259`, live `refbox/src/app/mod.rs:753`

- **BEH-PORTAL-17** · Coming back after a restart. While the source is remote and an event is linked,
  the app keeps a saved link (`portal_link.json` in the settings folder): event, court, the game being
  played or next, the last game played and its scheduled start, the app mode, the site and the time.
  It is rewritten on APPLY and source switches, at the end of every game, and each time the background
  sender reports (at least every 5 minutes or so while all is well); it is deleted when an APPLY or
  switch leaves no event linked or the source MANUAL. At launch it is restored only when it was written
  against the same site (the Portal, or exactly the same custom address), the same Portal (UWH or UWR;
  Beep Test counts as neither) and within the last 120 hours (5 days), or when the computer's clock
  reads earlier than the time it was saved (a Raspberry Pi starting before its clock is set). Restored:
  the source, event, court and remembered game, which shows as next with no timing until a schedule
  confirms it; the key check and schedule fetch follow (BEH-PORTAL-04, -06). Otherwise the app starts
  unlinked and the file is kept. Note: the Portal choice itself is not brought back any other way, so a
  refbox on the Portal with no restorable link starts on MANUAL; a saved custom site always comes back.
  What the clock does at launch is BEH-GAME-FLOW-05 · 6v6 / 3v3 / Rugby / Beep Test (custom site,
  file rewritten) · SCR-GAMEOPTS-13,
  SCR-GAMEOPTS-14, SCR-BANNER-08 · `refbox/src/portal_manager/link_session.rs:26`, written
  `refbox/src/app/mod.rs:3498`, heartbeat `refbox/src/app/mod.rs:6128`, game end
  `refbox/src/app/mod.rs:3425`, restore rule `refbox/src/app/mod.rs:10372`, restore
  `refbox/src/app/mod.rs:4913`, launch source `refbox/src/app/mod.rs:4647`

- **BEH-PORTAL-18** · Switching source or site. A switch is refused while a game is in progress and
  warned about while results wait (BEH-PORTAL-09); Part 1 gives the order of the checks
  (SCR-GAMEOPTS-13, SCR-GAMEOPTS-20, SCR-SITEURL-05). A switch made moves the connection to the new
  site at once and clears the event, court, schedule and rosters; the between-games clock and the next
  game number are reset. Any answer still arriving from the site left behind (teams, roster, schedule,
  a login answer or a key check) is thrown away with a log line only, so a login sent before the switch
  has to be done again · 6v6 / 3v3 / Rugby · SCR-GAMEOPTS-13, SCR-CONFIRM-09, SCR-CONFIRM-10,
  SCR-CONFIRM-12, SCR-SITEURL-05 · `refbox/src/app/mod.rs:3033`, connection
  `refbox/src/app/mod.rs:2830`, answers dropped `refbox/src/app/mod.rs:1179`,
  `refbox/src/app/mod.rs:8423`

- **BEH-PORTAL-19** · Changing APP MODE between Portals. A change between Hockey and Rugby, or to or
  from Beep Test, restarts the app and unlinks the event. SCR-CONFIRM-08 asks first, except when leaving
  Beep Test from its own settings page, which restarts at once (BEH-MODE-04). With the Portal as source,
  every waiting result is discarded during that restart. Between Hockey and Rugby the operator is first
  warned by SCR-CONFIRM-10, because the Portal address changes; from Hockey to Beep Test there is no such
  warning, because Beep Test uses the UWH address, so waiting results are discarded silently (log line
  only). Leaving Beep Test never discards: there the source cannot be the Portal (BEH-PORTAL-01). With
  a custom site the waiting results are kept and sent after the restart. With MANUAL as the source and
  Portal results still waiting (for example after a restart that came back on MANUAL, BEH-PORTAL-17),
  a change between Hockey and Rugby neither warns nor discards; after the restart those results are
  sent to the other Portal, which holds no key for their event, so each try fails and they turn red
  after 30 minutes (BEH-PORTAL-12) · all · SCR-CONFIRM-08, SCR-CONFIRM-10, SCR-APPOPTS-11 ·
  `refbox/src/app/mod.rs:3573`, discarded `refbox/src/app/mod.rs:4245`, Beep Test settings route
  `refbox/src/app/mod.rs:9326`, no warning `refbox/src/app/mod.rs:2700`, MANUAL
  `refbox/src/app/mod.rs:952`, `refbox/src/app/mod.rs:4244`, key per site
  `refbox/src/portal_manager/mod.rs:104`

- **BEH-PORTAL-20** · Live updates: game state. With LIVE UPDATES on, the Portal as source, Hockey 6v6
  or 3v3, an event linked and a key held for it, the refbox sends the Portal the state of play: period,
  game clock reading and whether it is running, the timeout (with a team timeout's own clock), both
  scores, the recent goal (BEH-SCORE-03) and the penalties still running (served ones left out).
  During a game it is about the game in play; between games, about the next game, with no scores; on a
  finished court, one last between-games message about the game just played, not repeated. A change of
  game, period, score, clock running or stopped, clock edited while stopped, penalty added, edited or
  removed, or timeout is sent at once; otherwise the message is sent again every 5 seconds. Each send
  may take 3 seconds, one at a time, the newest state replacing any not yet sent. A failed send is not
  retried or saved: the next change or the next 5-second send replaces it, and the log names each kind
  of failure once, then stays quiet about it for 10 minutes. Nothing is shown on screen and the tile is
  not affected. Not sent with a custom site or MANUAL, in Rugby or Beep Test, or with LIVE UPDATES off
  (the stored choice is kept); nor when the game it would be about has a blank game number or "0"
  (during a game, the game in play; between games, the next game, or else the one just played) · 6v6 /
  3v3 · SCR-APPOPTS-08 · conditions `refbox/src/config.rs:519`, game number
  `refbox/src/live_updates/mod.rs:158`,
  frame `refbox/src/live_updates/mod.rs:168`, at once `refbox/src/live_updates/mod.rs:279`, timing
  `refbox/src/live_updates/sender.rs:25`, sender `refbox/src/live_updates/sender.rs:40`, quiet
  `refbox/src/live_updates/sender.rs:258`, app `refbox/src/app/mod.rs:5143`

- **BEH-PORTAL-21** · Live updates: running stats. Under the same conditions, and only while a game is
  in play, the refbox also sends the list of goals and penalties so far (fouls are never in it; they go
  with the end-of-game result). It is sent when the list changes, not on a timer. A failed send is tried
  again every 15 seconds until the Portal accepts it, a newer list replaces it, or the game ends; each
  send may take 3 seconds. Nothing is saved to disk and nothing is shown on screen · 6v6 / 3v3 ·
  SCR-APPOPTS-08 · `refbox/src/live_updates/mod.rs:142`, `refbox/src/live_updates/stats_sender.rs:27`,
  `refbox/src/live_updates/stats_sender.rs:42`, list `refbox/src/tournament_manager/game_stats.rs:121`

## SOUND

Scope: automatic and manual buzzers, whistles and countdown beeps, and the sound settings.

The sound settings and their buttons are SCR-SOUNDOPTS-01 to -13, SCR-BUZZER-01 to -04 and, in Beep
Test, SCR-BEEPSOUND and SCR-BEEPBUZZER; the items below give the rules behind them. "Above-water
speaker" and "underwater speaker" are the left and right channels of the computer's one stereo sound
output (`refbox/src/sound_controller/mod.rs:718`). Every rule here was read from the code; none was
heard on a running app.

- **BEH-SOUND-01** · Sound settings and their defaults: SOUND ENABLED `sound-enabled` YES, WHISTLE
  ENABLED `whistle-enabled` YES, BUZZER SOUND `buzzer-sound` BUZZ, ABOVE WATER VOLUME
  `above-water-volume` MAX, UNDERWATER VOLUME `underwater-volume` MAX, WHISTLE VOLUME `whistle-volume`
  MEDIUM, AUTO SOUND START PLAY `auto-sound-start-play` YES, AUTO SOUND STOP PLAY
  `auto-sound-stop-play` YES, ALARM BUTTON `alarm-button` NO, no remotes; AUDIBLE COUNTDOWN
  `audible-countdown-for-last-10-seconds` (on the Countdown page) NO. LOW, MEDIUM and HIGH scale the
  sound to about 6 %, 16 % and 40 % of MAX (about 24, 16 and 8 dB below it; the code's own comments say
  12, 8 and 4 dB, which is the wrong formula for a gain); OFF is silent. Changes take effect on APPLY,
  for the next sound that starts · all · SCR-SOUNDOPTS-01 to -13, SCR-COUNTDOWN-03, SCR-BEEPSOUND-01 to
  -08 · defaults `refbox/src/sound_controller/mod.rs:61`, `refbox/src/sound_controller/mod.rs:187`,
  `refbox/src/sound_controller/sounds.rs:81`, `refbox/src/config.rs:426`, steps
  `refbox/src/sound_controller/mod.rs:196`, apply `refbox/src/app/mod.rs:3686`

- **BEH-SOUND-02** · Which speaker plays what. The buzzer (automatic, ALARM, wired button, remote and
  TEST) and the countdown beep play on both speakers, at ABOVE WATER VOLUME and UNDERWATER VOLUME. The
  whistle plays on the above-water speaker only, at WHISTLE VOLUME, and only with WHISTLE ENABLED on.
  With SOUND ENABLED off every sound is silent on both speakers, but the app still runs each sound's
  timing and still flashes the displays (BEH-PANEL-07). With WHISTLE ENABLED off the whistle is not
  skipped: it plays silently for its length (about 1.1 s) and holds the single sound slot
  (BEH-SOUND-10) while it does · all · SCR-SOUNDOPTS-01, -04, -05, -07, -08 ·
  `refbox/src/sound_controller/mod.rs:718`, whistle `refbox/src/sound_controller/mod.rs:481`, clip
  length `refbox/resources/sounds/whistle.raw`

- **BEH-SOUND-03** · Length of a buzzer. An automatic buzzer and a TEST play the chosen sound's pattern
  a whole number of times, as close to 2.15 s as the pattern allows: 2.0 s for BUZZ, WHOOP, CRAZY and
  TRILL, 2.1 s for AIRHORN, KLAXON, PULSE, SIREN and PIP, 2.15 s for PIPES, 2.25 s for DE DE DU and 2.4
  s for TWO TONE; it fades in and out over 0.05 s. The ALARM, the wired button and a remote play the
  pattern over and over for as long as they are held. The whistle plays once (about 1.1 s) and the
  countdown beep once (0.25 s) · all · SCR-BUZZER-03 · target `refbox/src/sound_controller/mod.rs:45`,
  whole patterns `refbox/src/sound_controller/mod.rs:739`, `refbox/src/sound_controller/mod.rs:797`,
  held sounds `refbox/src/sound_controller/mod.rs:503`, clip lengths `refbox/resources/sounds/`

- **BEH-SOUND-04** · Automatic buzzer at the end of a period. When the clock shown changes to 0:00 the
  buzzer sounds: at the end of a break (between games, half time, the pre-overtime break, overtime half
  time, the pre-sudden-death break) only with AUTO SOUND START PLAY on; at the end of a half (first,
  second, overtime first, overtime second, or the one period) and of a sudden death that has a maximum
  time, only with AUTO SOUND STOP PLAY on. A sudden death with no maximum counts up and never buzzes;
  nor does a sudden death ended by a goal (BEH-OVERTIME-06). The last scheduled period (second half,
  overtime second half or the one period) buzzes once, when its clock reaches 0:00, before the
  score-confirmation window (BEH-GAME-FLOW-09, -10), and nothing sounds when
  the window closes. The trigger is the shown value changing, so it is not repeated while a clock stays
  at 0:00, and it also fires when TIME EDIT APPLY sets a clock to 0:00 (the lowest TIME EDIT allows is
  shown as 0:00): a stopped half set there buzzes before the half has ended (code reading only, not
  run). The same holds for the whistle, the countdown beeps and the team-timeout sounds (BEH-SOUND-06
  to -08): TIME EDIT setting a clock to their value sounds them. No buzzer between games on a finished
  court (BEH-GAME-FLOW-14) · 6v6 / 3v3 / Rugby · SCR-SOUNDOPTS-09, SCR-SOUNDOPTS-10, SCR-BANNER-01,
  SCR-TIMEEDIT-05 · `refbox/src/app/mod.rs:2210`, changed value `refbox/src/app/mod.rs:2235`, TIME EDIT
  `refbox/src/app/mod.rs:5285`, `refbox/src/app/mod.rs:5246`, periods `refbox/src/app/mod.rs:1585`,
  settings `refbox/src/app/mod.rs:2253`, finished court `refbox/src/app/mod.rs:2218`

- **BEH-SOUND-05** · START NOW buzzer. Ending a break with START NOW plays the start-of-play buzzer at
  once, with AUTO SOUND START PLAY on; it is the buzzer the break's 0:00 would have played. A START NOW
  that is refused (BEH-GAME-FLOW-07) makes no sound, and a tap that lands as the break reaches 0:00 by
  itself is not heard twice · 6v6 / 3v3 / Rugby · SCR-MAIN-01 · `refbox/src/app/mod.rs:5324`, rule
  `refbox/src/app/mod.rs:1604`, refused `refbox/src/app/mod.rs:5309`, no double
  `refbox/src/sound_controller/mod.rs:344`

- **BEH-SOUND-06** · 30-second whistle. In a break before play (between games, half time, the
  pre-overtime break, overtime half time, the pre-sudden-death break) the whistle sounds when the clock
  shown changes to 0:30 (or TIME EDIT sets it there, BEH-SOUND-04). It does not sound in a break
  shorter than 30 seconds, under a referee timeout, or between games on a finished court. Whether it is
  heard is BEH-SOUND-02 · 6v6 / 3v3 / Rugby · SCR-SOUNDOPTS-04 · `refbox/src/app/mod.rs:2237`,
  `refbox/src/app/mod.rs:2260`

- **BEH-SOUND-07** · Countdown beeps. With AUDIBLE COUNTDOWN on (default off), one short beep sounds as
  the clock shown changes to each of 0:10, 0:09 … 0:01 in a break before play (the same breaks as
  BEH-SOUND-06), on both speakers at the buzzer volumes; then the start-of-play buzzer follows at 0:00
  (BEH-SOUND-04). None while a timeout runs or on a finished court; TIME EDIT setting a break clock to
  one of these values beeps once (BEH-SOUND-04). VISUAL COUNTDOWN does not affect them. There are no
  countdown beeps in Beep Test · 6v6 / 3v3 / Rugby · SCR-COUNTDOWN-03 · `refbox/src/app/mod.rs:1612`,
  `refbox/src/app/mod.rs:2269`, volumes `refbox/src/sound_controller/mod.rs:492`, Beep Test
  `refbox/src/app/mod.rs:2297`

- **BEH-SOUND-08** · Team timeout sounds. During a team timeout the whistle sounds when its clock shown
  changes to 0:15, and the buzzer when it changes to 0:00, including when TIME EDIT sets it there
  (BEH-SOUND-04); the timeout buzzer is not switched by AUTO SOUND START PLAY or STOP PLAY. A timeout
  cancelled or ended early makes no sound. A referee timeout and a penalty shot (Hockey or Rugby) make
  no sound at all, at their start or end. Note: in Rugby, the game clock can run under a penalty shot
  (BEH-TIMEOUT-11); no automatic sound plays while it does,
  so a period that ends under it, or a half held at 0:00 by a shot (BEH-TIMEOUT-12), ends without its
  buzzer (code reading only, not run) · 6v6 / 3v3 / Rugby · SCR-SOUNDOPTS-04, SCR-RIBBON-01 ·
  `refbox/src/app/mod.rs:2220`, no sound `refbox/src/app/mod.rs:2231`, Rugby shot shown as a penalty
  shot `refbox/src/tournament_manager/mod.rs:4098`

- **BEH-SOUND-09** · Events that make no sound: a goal, a penalty given or ending (the app has no sound
  for penalties), a warning or foul, the score-confirmation window opening or closing, and anything to
  do with the Portal. Every automatic sound comes from the clocks (BEH-SOUND-04 to -08) · 6v6 / 3v3 /
  Rugby · — · only clock triggers `refbox/src/app/mod.rs:2210`, sound list
  `refbox/src/sound_controller/mod.rs:223`

- **BEH-SOUND-10** · One sound at a time. The app plays a single sound at once; others wait their turn
  in order, and a sound already waiting is not added again. The ALARM goes to the front: it cuts off a
  sound that is playing, and the sound it cut off then plays again from the start once the ALARM is
  released. Everything else waits: an automatic buzzer due while a remote or the wired button is held
  plays when it is let go, and a remote pressed while another sound plays is heard only if it is still
  held when that sound ends (code reading only, not run; how a held remote keeps signalling is
  BEH-REMOTE-03) · all · SCR-MAIN-05 · `refbox/src/sound_controller/mod.rs:344`, front
  `refbox/src/sound_controller/mod.rs:359`, order `refbox/src/sound_controller/mod.rs:565`

- **BEH-SOUND-11** · ALARM (manual alarm). With SOUND ENABLED and ALARM BUTTON both on, pressing the
  ALARM button or the spacebar sounds the main BUZZER SOUND for as long as either is held, after a hold
  of 150 ms in a playing period with no timeout running, or 1 second at any other time (the time is
  chosen when the press starts). Released sooner, nothing sounds. The spacebar works only on the Main
  screen. There is no ALARM in Beep Test (no button on its screen, and the spacebar is ignored there) ·
  6v6 / 3v3 / Rugby · SCR-MAIN-05, SCR-SOUNDOPTS-06 · `refbox/src/app/mod.rs:8608`, hold times
  `refbox/src/app/mod.rs:5036`, spacebar `refbox/src/app/mod.rs:8652`, `refbox/src/app/mod.rs:9810`,
  start `refbox/src/app/mod.rs:8685`

- **BEH-SOUND-12** · Wired buzzer button `[hardware]`. On a Raspberry Pi a buzzer button wired to the
  Pi (GPIO pin 12) sounds the main BUZZER SOUND for as long as it is held, in every mode and on every
  screen, whatever ALARM BUTTON says (UNCONFIRMED: how the button is wired. The code starts the sound
  when the pin goes high and stops it when it goes low, and sets the pin with the Pi's internal
  pull-up, so it rests high: an ordinary push-button to ground would stop the sound on press and start
  it on release, while a normally-closed button would work as "held". Only the hardware can say which
  is fitted). On any other computer there is no wired button · all · — ·
  `refbox/src/sound_controller/button_handler/mod.rs:99`, `refbox/src/sound_controller/mod.rs:403`,
  `refbox/src/sound_controller/mod.rs:518`

- **BEH-SOUND-13** · Beep Test sounds. In each lap the whistle sounds when the lap clock changes to
  0:05 and the buzzer when it changes to 0:00, the buzzer only with AUTO SOUND START PLAY on (it cannot
  be seen or changed in Beep Test mode; default on). There are no countdown beeps and no ALARM; the
  wired button and remotes work as in the other modes. The test itself is under BEEP · Beep Test ·
  SCR-BEEPSOUND-03, SCR-BEEPTEST-07 · `refbox/src/app/mod.rs:2297`, `refbox/src/app/mod.rs:2314`,
  `refbox/src/app/mod.rs:2315`

- **BEH-SOUND-14** · TEST and REFRESH OUTPUT. TEST on the buzzer page plays the sound chosen there for
  the length of an automatic buzzer (BEH-SOUND-03), with the saved volumes, without flashing the
  displays. REFRESH OUTPUT (Windows and macOS only) stops any sound that is playing and switches to the
  computer's current default sound output; the sound that was cut off, and any waiting, then play from
  the start on the new output; a buzzer restarted this way flashes the displays a second time
  (BEH-PANEL-07). The new output is opened the same way as at launch (BEH-SOUND-15); if that fails, the
  code stops the sound worker, every later sound is lost, and the app's next request for a sound (a
  clock sound, ALARM or TEST) stops the app (UNCONFIRMED: not run; whether opening can fail at that
  moment on Windows or macOS) · all · SCR-BUZZER-03, SCR-BEEPBUZZER-03, SCR-SOUNDOPTS-11 ·
  `refbox/src/app/mod.rs:7569`, `refbox/src/sound_controller/mod.rs:476`, refresh
  `refbox/src/sound_controller/mod.rs:377`, `refbox/src/sound_controller/mod.rs:390`, restart with
  flash `refbox/src/sound_controller/mod.rs:574`, requests `refbox/src/sound_controller/mod.rs:628`

- **BEH-SOUND-15** · No sound output. The app opens the computer's sound output once at launch, in
  every mode and whatever the sound settings say. When it cannot, the app can stop during launch before
  its window appears, leaving only an error in its log file; a display window opened at launch then
  closes by itself (BEH-PANEL-02). This has been seen only on a development machine (Windows Subsystem
  for Linux) and not every time (UNCONFIRMED: what happens on a Raspberry Pi, Windows or macOS computer
  with no sound device) · all · — · `refbox/src/app/mod.rs:4728`,
  `refbox/src/sound_controller/mod.rs:309`

## REMOTE

Scope: the wireless referee remotes: pairing them and what their buttons do. `[hardware]`

The Remotes page and its buttons are SCR-REMOTES-01 to -05; the items below give the rules behind them.
The remote's own firmware (`wireless-remote/`) was not read for this inventory, so what a remote sends,
and when, is taken from what the refbox accepts.

- **BEH-REMOTE-01** · What the refbox needs to hear remotes `[hardware]`. Only on a Raspberry Pi fitted
  with the refbox's radio board. At launch the app reads the board's rotary switch: position 0 is the
  United States band (914.9 MHz), 1 Europe (868.3 MHz), 2 Australia (918.0 MHz). Any other position, or
  a switch that has not settled within about 1 second, means the radio is not used for the whole
  session: no remote is heard, and the only sign is a line in the log. The switch is read only at
  launch, so a change needs a restart. On any computer that is not a Raspberry Pi there are no remotes,
  but MANAGE REMOTES is still offered. A Pi with no radio board reads every switch pin as open, which
  is position 0, so the app tries to start a radio that is not there. If the radio fails to start, the
  code stops only the radio listener: remotes are not heard for the session, the app carries on, and
  ADD then ends at once with nothing added; a radio that never answers would instead leave ADD at
  WAITING (UNCONFIRMED: not run; which of these a Pi with no board, or a faulty board, actually gives)
  · 6v6 / 3v3 / Rugby / Beep Test · SCR-SOUNDOPTS-03, SCR-REMOTES-03 ·
  `refbox/src/sound_controller/button_handler/mod.rs:94`, switch
  `refbox/src/sound_controller/button_handler/mod.rs:125`, bands `wireless-modes/src/lib.rs:34`,
  `wireless-modes/src/lib.rs:43`, pins `refbox/src/sound_controller/button_handler/mod.rs:113`, radio
  start `refbox/src/sound_controller/button_handler/mod.rs:169`,
  `refbox/src/sound_controller/button_handler/mod.rs:189`

- **BEH-REMOTE-02** · A remote's identity. Each signal carries the remote's ID and a check value; a
  signal that fails the check is ignored. The Remotes page shows the ID as a short code of letters and
  digits (the ID written in base 58), not as a plain number `[hardware]` · 6v6 / 3v3 / Rugby / Beep
  Test · SCR-REMOTES-01 · `refbox/src/sound_controller/button_handler/mod.rs:231`, shown as
  `refbox/src/sound_controller/button_handler/mod.rs:8`

- **BEH-REMOTE-03** · What a press does. A signal from a remote in the saved list sounds the buzzer:
  that remote's own SOUND, or with DEFAULT the saved BUZZER SOUND, on both speakers at the buzzer
  volumes. It keeps sounding while signals keep arriving and stops 0.6 seconds after the last one
  (UNCONFIRMED: how often a remote repeats its signal while its button is held, so whether the buzzer
  lasts exactly as long as the press). It works in every period and state, on every screen, in every
  mode including Beep Test, whatever ALARM BUTTON says; it never stops or starts a clock or changes the
  game. With SOUND ENABLED off it is silent but still flashes the displays (BEH-PANEL-07). Several
  remotes, or a remote during another sound, take turns (BEH-SOUND-10). A remote not in the saved list
  makes no sound `[hardware]` · 6v6 / 3v3 / Rugby / Beep Test · SCR-REMOTES-01 ·
  `refbox/src/sound_controller/mod.rs:415`, 0.6 seconds `refbox/src/sound_controller/mod.rs:48`, sound
  chosen `refbox/src/sound_controller/mod.rs:533`

- **BEH-REMOTE-04** · Adding a remote. ADD waits for the next signal from any remote, listed or not,
  and adds that remote as a new row with SOUND: DEFAULT. Nothing stops a remote already in the list
  from being added again as a second row; only the first row's SOUND is then used. A new remote is not
  heard until APPLY saves the list; until then its presses make no sound. When no radio is listening
  (BEH-REMOTE-01), the wait ends at once and nothing is added. Known crash: a wait left open when the
  page is left ends at the next press of any remote, and the app stops (SCR-REMOTES-03) `[hardware]` ·
  6v6 / 3v3 / Rugby · SCR-REMOTES-03, SCR-REMOTES-05 · `refbox/src/app/mod.rs:7575`,
  `refbox/src/app/mod.rs:7594`, no duplicate check `refbox/src/app/mod.rs:7603`, every signal ends the
  wait `refbox/src/sound_controller/button_handler/mod.rs:249`, saved `refbox/src/app/mod.rs:3694`

- **BEH-REMOTE-05** · Changing and removing remotes. SOUND on a row steps through DEFAULT and the
  twelve sounds; DELETE removes the row. Both are held until APPLY on the Remotes page, which saves the
  list at once and puts it into use; BACK or CANCEL drops them. The code sets no limit on the number of
  remotes; the page shows four rows, and scrolling to a fifth is the known crash in SCR-REMOTES-02 ·
  6v6 / 3v3 / Rugby · SCR-REMOTES-01, SCR-REMOTES-02, SCR-REMOTES-04, SCR-REMOTES-05 ·
  `refbox/src/app/mod.rs:7508`, `refbox/src/app/mod.rs:7611`, `refbox/src/app/mod.rs:3694`

- **BEH-REMOTE-06** · Remotes in Beep Test. The saved list and each remote's sound carry into Beep Test
  mode and work there (BEH-REMOTE-03), but the Remotes page cannot be reached from the Beep Test
  settings, so remotes can be added, changed or removed only in Hockey or Rugby mode `[hardware]` ·
  Beep Test · SCR-BEEPSOUND-01 · same sound controller in every mode `refbox/src/app/mod.rs:4728`, no
  route `refbox/src/app/view_builders/beep_test_settings.rs:196`

## PANEL

Scope: what the LED panel and the display outputs show. `[hardware]`

The Display Options page and its buttons are SCR-DISPLAYOPTS-01 to -07 and, in Beep Test,
SCR-BEEPSETTINGS-04 and -06; the items below give the rules behind them. "Display window" means a
player display window on the refbox computer (OPEN NEW DISPLAY); "the displays" means the LED panel and
the display windows together. The pictures described here are drawn by the display windows; what the
physical LED panel draws is its own hardware's work (BEH-PANEL-13).

- **BEH-PANEL-01** · The outputs. The refbox feeds the game to three kinds of consumer: an LED panel on
  a serial port, given with `--serial-port` at launch (`/dev/ttyUSB0` when no port is named; 115200
  baud by default, 8 data bits, even parity, 1 stop bit) `[hardware]`; display windows on the same
  computer, which connect to the refbox's binary network port (19541 by default); and a JSON feed on
  port 19540 for the stream overlay and the overlay bridge, which are separate apps not covered here.
  Without `--serial-port` there is no LED panel output at all · 6v6 / 3v3 / Rugby / Beep Test ·
  SCR-DEV-02 · `refbox/src/main.rs:138`, `refbox/src/main.rs:146`, serial settings
  `refbox/src/main.rs:533`, feeds `refbox/src/app/update_sender.rs:956`

- **BEH-PANEL-02** · Display windows. One opens by itself at launch unless the app is started with
  `--no-simulate`; this happens even when an LED panel is given. More can be opened with OPEN NEW
  DISPLAY, which is greyed (and refused) when an LED panel is given. A window is titled "Panel
  Simulator", opens near the top-left corner of the screen and can be resized; to show it to players it
  has to be moved to the screen they see. A new window shows the latest picture at once. A window that
  cannot reach the refbox tries again every 0.5 seconds and closes itself after 21 failed tries (about
  10 seconds); a window closes when the refbox closes the connection, for example when the app closes
  or restarts · 6v6 / 3v3 / Rugby / Beep Test · SCR-DISPLAYOPTS-03 · launch `refbox/src/main.rs:517`,
  window `refbox/src/main.rs:483`, `refbox/src/main.rs:491`, open `refbox/src/app/mod.rs:6047`, latest
  picture `refbox/src/app/update_sender.rs:604`, retries `refbox/src/sim_app/mod.rs:280`, closes
  `refbox/src/sim_app/mod.rs:308`

- **BEH-PANEL-03** · "An LED panel is connected" means the app was started with `--serial-port`, not
  that the port opened. A port that is busy is tried again for up to about 2 seconds; a port that is
  missing or still failing is not given up on: the app keeps trying the named port every 2 seconds in
  the background. The same happens when the port itself stops working during the session (for example
  the panel's USB cable pulled out of the refbox computer): the app notices and keeps trying the port
  every 2 seconds until it opens again. A break that leaves the port in place (further along the cable,
  or the panel losing power behind a separate adapter) is not noticed, because sending still succeeds. The log
  records the lost connection, the first failed retry and the reconnect, not every attempt; there is
  still no message on screen. The Display Options page still treats the panel as connected: DISPLAY
  LAYOUT reads DEFAULT and is greyed, OPEN NEW DISPLAY is greyed and PLAYER DISPLAY BRIGHTNESS can be
  pressed. UNCONFIRMED on hardware: whether a re-plugged cable comes back under the same port name
  `[hardware]` · 6v6 / 3v3 / Rugby / Beep Test · SCR-DISPLAYOPTS-02, SCR-DISPLAYOPTS-03,
  SCR-DISPLAYOPTS-04 · `refbox/src/app/mod.rs:4771`, startup retry `refbox/src/app/update_sender.rs:31`,
  `refbox/src/app/update_sender.rs:62`, kept for retry `refbox/src/app/update_sender.rs:85`, background
  retry `refbox/src/app/update_sender.rs:261`

- **BEH-PANEL-04** · When the displays change. A new picture is sent each time the app's view of the
  game changes: every whole-second step of a running clock, and every event (a goal, a timeout, a
  penalty, a period change, a time or score edit). While every clock is stopped and nothing happens,
  nothing new is sent. The LED panel is sent the latest picture again every 0.1 seconds, so it keeps
  showing the last state. A picture that cannot be delivered is dropped and the next one carries the
  fresh state. Settings: DISPLAY LAYOUT reaches the display windows as soon as APPLY is pressed;
  STARTING SIDES, PLAYER DISPLAY BRIGHTNESS and VISUAL COUNTDOWN `show-countdown-for-last-10-seconds`
  reach the displays with the next picture, which is within a second while a clock runs (code reading
  only, not run). In Beep Test a picture is sent every 0.1 seconds · 6v6 / 3v3 / Rugby / Beep Test ·
  SCR-DISPLAYOPTS-07, SCR-COUNTDOWN-02 · sent `refbox/src/app/mod.rs:2006`, panel repeat
  `refbox/src/app/update_sender.rs:91`, `refbox/src/app/update_sender.rs:264`, dropped
  `refbox/src/app/update_sender.rs:572`, layout `refbox/src/app/mod.rs:3683`, others
  `refbox/src/app/update_sender.rs:630`, Beep Test `refbox/src/app/mod.rs:9804`

- **BEH-PANEL-05** · What the displays are told. The period, the period clock (shown at most as 99:59),
  any timeout with its own clock, both scores, up to three penalties per team (the running ones with
  the least time left first, then total dismissals; a penalty that has run out is left off), the
  starting sides, the brightness, the flash and whether it is Beep Test; display windows are also told
  the layout. Nothing else: team names, game numbers, warnings, fouls and the recent goal
  (BEH-SCORE-03) are not sent, so no display shows them. Between games the displays show what the Main
  screen shows, so the finished game's score stays up as in BEH-GAME-FLOW-13. Note: a referee timeout
  or penalty shot whose count passes 99:59 (by running about 100 minutes, or set there in TIME EDIT)
  cannot be sent; when a display or panel is connected the code then stops sending to every display and
  the JSON feed for the rest of the session, the next buzzer, ALARM, wired-button or remote sound stops
  all sound, and the app's next request for a sound, or a Display Options APPLY, stops the app (code
  reading only, not run; game modes only, as Beep Test has no timeouts) · 6v6 / 3v3 / Rugby / Beep Test
  · — · `uwh-common/src/game_snapshot.rs:29`, penalties `uwh-common/src/game_snapshot.rs:88`, 99:59
  `uwh-common/src/game_snapshot.rs:108`, `matrix-drawing/src/transmitted_data.rs:56`, layout
  `refbox/src/sim_frame.rs:67`, limit `uwh-common/src/game_snapshot.rs:565`,
  `refbox/src/app/update_sender.rs:541`, sound `refbox/src/sound_controller/mod.rs:466`, app
  `refbox/src/sound_controller/mod.rs:628`, `refbox/src/app/mod.rs:3683`

- **BEH-PANEL-06** · The DEFAULT picture. In the middle, the clock in a colour that shows the state:
  green in a half, yellow in a break, red in sudden death. Above it the period, in fixed English text
  (not translated): "NEXT GAME IN", "1ST HALF", "HALF TIME", "2ND HALF", "PRE-OVERTIME", "O/T 1ST
  HALF", "O/T HALF TIME", "O/T 2ND HALF", "PRE-SUDDEN DEATH" or "SUDDEN DEATH". During a timeout the
  game clock is drawn smaller beside a two-line short period name, and above them: "WHITE TIMEOUT" or
  "BLACK TIMEOUT" with the seconds left as ":SS", in white or blue; "REF TIMEOUT" in yellow, with the
  clock yellow; or "PENALTY SHOT" in red, with the clock red. A referee timeout's or penalty shot's own
  count, including the Rugby shot's countdown, is not shown. Each side shows that team's score (Black
  in blue) and its penalties: "#" and the cap number in the team colour, with the time left below in
  red or "DSMS" for a total dismissal; three stacked, or two side by side when the score has two digits
  (then drawn smaller). Note: a team timeout of 100 seconds or more is shown as ":99" until it drops
  below 100 (as the physical panel does) instead of stopping the display window. It comes from a team
  timeout length of 1:40 or more (a schedule's timing rule; TEAM TIMEOUT LENGTH `timeout-length` stops
  at 1:30), as TIME EDIT cannot take a team timeout past its configured length; a team timeout that
  has just run out can also show ":99" for a moment, until the app ends it (code reading only).
  A score of 100 or more still cannot be drawn and stops the display window (code reading only, not
  run) · 6v6 / 3v3 / Rugby · SCR-DISPLAYOPTS-02, SCR-DISPLAYOPTS-05, SCR-TIMEEDIT-02 ·
  `matrix-drawing/src/drawing.rs:21`, colours `matrix-drawing/src/drawing.rs:60`, timeouts
  `matrix-drawing/src/drawing.rs:85`, scores `matrix-drawing/src/drawing.rs:239`, penalties
  `matrix-drawing/src/drawing.rs:306`, limits `matrix-drawing/src/drawing.rs:401`,
  `matrix-drawing/src/drawing.rs:241`, TIME EDIT limit `refbox/src/app/mod.rs:12128`,
  `refbox/src/tournament_manager/mod.rs:3862`

- **BEH-PANEL-07** · The flash. When an automatic buzzer, the ALARM, the wired button or a remote
  starts a sound while nothing else is sounding (or straight after the whistle), the displays flash.
  The LED panel is told to flash for 3 of its 0.1-second repeats (0.3 seconds). The DEFAULT picture in
  a display window turns one solid colour (cyan) and stays so until the first picture sent after those
  0.3 seconds, which is within about a second while a clock runs, but lasts until the next event while
  every clock is stopped (code reading only, not run). There is no flash for the whistle, a countdown
  beep or TEST, nor for a buzzer that follows or cuts off another buzzer. It happens even with SOUND
  ENABLED off. The full-screen layouts never flash · 6v6 / 3v3 / Rugby / Beep Test · SCR-MAIN-05 ·
  `refbox/src/sound_controller/mod.rs:465`, `refbox/src/sound_controller/mod.rs:574`,
  `refbox/src/sound_controller/mod.rs:585`, `refbox/src/app/update_sender.rs:93`,
  `refbox/src/app/update_sender.rs:271`, `refbox/src/app/update_sender.rs:636`,
  `matrix-drawing/src/drawing.rs:53`

- **BEH-PANEL-08** · The full-screen layouts, for display windows only (with an LED panel given, every
  window shows DEFAULT). CLASSIC: a score box at each side under "WHITE" and "BLACK", the state text
  and clock between them. CORNERS: smaller score boxes in the top corners, the state text and a large
  clock in the middle. BIG TIME: the state text and a very large clock, no scores. SCORES ONLY: two
  large score boxes and nothing else. The state text is the period name in capitals ("FIRST HALF",
  "BETWEEN GAMES" and so on) or, during a timeout, "WHITE T/O", "BLACK T/O", "REF T/O" or "PENALTY
  SHOT"; during any timeout the clock is the timeout's own clock, unlike DEFAULT. All text is fixed
  English. No penalties are shown. The layout chosen in game modes is saved and used again at the next
  launch · 6v6 / 3v3 / Rugby · SCR-DISPLAYOPTS-02, SCR-DISPLAYOPTS-05 ·
  `refbox/src/sim_app/scoreboard.rs:20`, `refbox/src/sim_app/scoreboard.rs:37`, layouts
  `refbox/src/sim_app/scoreboard.rs:161`, `refbox/src/sim_app/scoreboard.rs:267`,
  `refbox/src/sim_app/scoreboard.rs:292`, `refbox/src/sim_app/scoreboard.rs:390`, saved
  `refbox/src/config.rs:456`, at launch `refbox/src/app/mod.rs:4721`

- **BEH-PANEL-09** · Sides. STARTING SIDES decides which side of the displays shows White; by default
  White is on the left. The displays never swap sides by themselves, at half time or at any other
  point; only the setting moves them. Beep Test ignores the setting (BEH-PANEL-12) · 6v6 / 3v3 / Rugby
  · SCR-DISPLAYOPTS-01 · default `refbox/src/config.rs:28`, sent `refbox/src/app/mod.rs:2008`,
  `matrix-drawing/src/drawing.rs:223`

- **BEH-PANEL-10** · Brightness `[hardware]`. PLAYER DISPLAY BRIGHTNESS has four levels, LOW, MEDIUM,
  HIGH and OUTDOOR, default LOW, and is sent to the LED panel with every picture. Display windows
  ignore it. It can be changed only from Display Options in a game mode with an LED panel given; Beep
  Test uses the saved level (UNCONFIRMED: how bright each level is on the panel) · 6v6 / 3v3 / Rugby /
  Beep Test · SCR-DISPLAYOPTS-04 · `matrix-drawing/src/transmitted_data.rs:14`, default
  `refbox/src/config.rs:29`, ignored `refbox/src/sim_app/mod.rs:138`, Beep Test
  `refbox/src/app/mod.rs:8846`

- **BEH-PANEL-11** · VISUAL COUNTDOWN on the displays. With it off, the last part of a break before
  play shows the coming period's length instead of the countdown, as SCR-COUNTDOWN-02 says (from 0:09
  down, the clock values below 10 seconds). The JSON feed is not affected. Note: in Beep Test, with
  VISUAL COUNTDOWN off (it cannot be changed in that mode), every lap's last 10 values (0:09 to 0:00)
  show as 0:00 on the displays, because a lap has no "coming period" length (code reading only, not
  run) · 6v6 / 3v3 / Rugby / Beep Test · SCR-COUNTDOWN-02 · `refbox/src/app/update_sender.rs:504`, Beep
  Test `refbox/src/app/mod.rs:8833`

- **BEH-PANEL-12** · Beep Test on the displays. The period name is replaced by "BEEP TEST", the clock
  is the lap clock in yellow, and the only score is the lap count, always on the left: in white on
  DEFAULT, in a box labelled "LAPS" on CLASSIC and CORNERS, in a box with no label on SCORES ONLY, and
  not at all on BIG TIME. The layout is chosen on the Beep Test settings page, starts as DEFAULT at
  every launch and is not saved (SCR-BEEPSETTINGS-04) · Beep Test · SCR-BEEPSETTINGS-04,
  SCR-BEEPSETTINGS-06 · `refbox/src/app/mod.rs:8833`, `matrix-drawing/src/drawing.rs:95`,
  `matrix-drawing/src/drawing.rs:239`, `refbox/src/sim_app/scoreboard.rs:174`, start
  `refbox/src/app/mod.rs:4721`

- **BEH-PANEL-13** · What the physical LED panel shows `[hardware]`. UNCONFIRMED: the panel draws the
  picture itself from the data in BEH-PANEL-05, and its program is not part of the refbox. The
  repository holds two designs. The DEFAULT picture (BEH-PANEL-06) is described in the code as a copy
  of a 256 by 64 dot LED panel. A second, digit-style panel design ("sunlight display", `led-panel/`)
  is modelled in the code as: two digits per score, the clock as minutes and seconds, a team timeout as
  its seconds only (up to 99), lamps for each side's team timeout, for a referee timeout or penalty
  shot and for the period (1, 2, half time, overtime, sudden death), and every segment lit for a flash.
  A hidden launch option, `--simulate-sunlight-display`, makes the display windows draw this design
  instead; it is a developer aid, not for operators. Which panel a venue has, and how it really looks,
  was not checked · 6v6 / 3v3 / Rugby / Beep Test · — · `refbox/src/sim_frame.rs:5`,
  `led-panel-sim/src/lib.rs:262`, option `refbox/src/main.rs:186`, `refbox/src/sim_app/mod.rs:87`,
  `led-panel/README.md`

## UPDATE

Scope: checking for and installing app updates.

The Updates page and its buttons are SCR-UPDATES-01 to -08; the items below give the rules behind
them. There is no setting for updates and the app never checks or installs on its own.

- **BEH-UPDATE-01** · Which builds can update themselves. Only the 64-bit ARM Linux build (the one used
  on the Raspberry Pi) can; every other build shows the reduced Updates page, and a check or install
  asked of it any other way is refused with a log line. The only route to the Updates page is Check
  Version on App Options, which is greyed during a game; Beep Test's own settings have no route to it,
  so the app cannot be updated while in Beep Test mode `[hardware]` · 6v6 / 3v3 / Rugby ·
  SCR-APPOPTS-10, SCR-UPDATES-02 · `refbox/src/updater/release.rs:25`, refused
  `refbox/src/app/mod.rs:6535`, `refbox/src/app/mod.rs:6592`, page
  `refbox/src/app/view_builders/configuration.rs:2773`, only route
  `refbox/src/app/view_builders/configuration.rs:612`

- **BEH-UPDATE-02** · Checking. Check for Updates asks GitHub for the latest published release of the
  refbox (drafts and pre-releases are not offered), over https, giving up after 10 seconds. An update is
  offered only when that release's version number is higher than the running one (compared as major,
  minor and patch numbers). What the operator sees: no answer, an answer that is not the expected
  data (for example a hotel or venue Wi-Fi sign-in page) or any other error status: "Couldn’t reach the
  update server, please check your internet connection" `updates-error-no-internet`; refused with HTTP
  403 (GitHub's answer when it is limiting requests): "The update server is busy, please try again in a
  little while." `updates-error-rate-limited`; a release that lacks the Pi program or its checksum
  file, or has an unreadable version: "The downloaded update wasn’t valid and was not installed."
  `updates-error-bad-download`, although nothing was downloaded. A result that arrives after CANCEL,
  or after the page was
  left, is ignored `[hardware]` · 6v6 / 3v3 / Rugby · SCR-UPDATES-02, SCR-UPDATES-03, SCR-UPDATES-06 ·
  `refbox/src/updater/net.rs:7`, timeout `refbox/src/updater/net.rs:10`, busy
  `refbox/src/updater/net.rs:22`, newer `refbox/src/app/mod.rs:6566`, messages
  `refbox/src/app/mod.rs:131`, ignored `refbox/src/app/mod.rs:6551`

- **BEH-UPDATE-03** · Downloading and checking the download. Install is accepted only between games; a
  press during a game opens SCR-CONFIRM-14. The app first checks it can write in the
  folder the program is in, then downloads the new program there as `refbox.new` (up to 180 seconds),
  then its checksum file (up to 30 seconds), and compares the download's SHA-256 checksum with it. A
  failure stops there with the matching message (no space, no permission, no internet, not valid) and
  the running program is untouched. CANCEL while downloading or checking returns to "Update available"
  and the result, when it comes, is ignored. If a game has started by the time the download has been
  checked, the install is dropped before anything is swapped in and SCR-CONFIRM-14 shows. Note: a game
  that starts in the few seconds after that check, during the test start and swap, is still lost to
  the restart (code reading only, not run) `[hardware]` · 6v6 / 3v3 / Rugby · SCR-UPDATES-06,
  SCR-UPDATES-07 · game check `refbox/src/app/mod.rs:6661`, download `refbox/src/updater/net.rs:42`,
  checksum `refbox/src/updater/net.rs:89`, `refbox/src/updater/verify.rs:4`, game check after the
  download `refbox/src/app/mod.rs:6767`

- **BEH-UPDATE-04** · Installing. The downloaded program must first pass a test start: it is run on its
  own and must exit cleanly without opening a window; if it does not, nothing is changed and
  "The downloaded update wasn’t valid and was not installed." `updates-error-bad-download` shows.
  Then the running program is kept beside it as
  `refbox-v<old version>.bak` and the new one takes its place in a single step, so the program file is
  never missing. A trial note is saved (BEH-UPDATE-05) and the app closes and starts the new version
  with the same launch options. Waiting results, the saved link and the settings carry over through
  their files (BEH-PORTAL-10, -17); a game in progress is not (BEH-UPDATE-03) `[hardware]` · 6v6 / 3v3 /
  Rugby · SCR-UPDATES-03, SCR-UPDATES-07 · test start `refbox/src/app/mod.rs:6721`, swap
  `refbox/src/updater/swap.rs:38`, trial `refbox/src/app/mod.rs:6738`, restart
  `refbox/src/app/mod.rs:6784`, `refbox/src/main.rs:725`

- **BEH-UPDATE-05** · Automatic revert. A newly installed version is on trial until it has run for 20
  seconds. Its first start marks the trial as started; reaching 20 seconds clears it. If the app starts
  again while the trial is still marked (the new version crashed, the power was cut, or the app was
  restarted for any reason, its own language or mode restart included, within those 20 seconds), that
  start puts the previous version back, launches it, and the app opens on the Updates page with
  "Reverted to the previous version because the update didn’t start correctly, please try again."
  `updates-rolled-back`, shown once. If the
  previous version cannot be put back, the new version starts anyway (log line only) `[hardware]` · 6v6
  / 3v3 / Rugby / Beep Test · SCR-UPDATES-03, SCR-UPDATES-06 · 20 seconds
  `refbox/src/app/mod.rs:5027`, cleared
  `refbox/src/app/mod.rs:6879`, decision `refbox/src/updater/marker.rs:186`, revert
  `refbox/src/main.rs:621`

- **BEH-UPDATE-06** · Going back by hand. "Revert to Previous Version ({ version })" `updates-revert`
  is offered whenever a
  `refbox-v<version>.bak` file for a version older than the running one is in the program's folder.
  When there are several, the newest of them by version number is the one offered and used; a file
  whose name is not exactly `refbox-v<version>.bak` is ignored. Confirming it puts that file back in place
  of the running program and restarts the app, after which that copy is gone. If the file has gone by
  the time Revert is pressed, "The downloaded update wasn’t valid and was not installed."
  `updates-error-bad-download` shows. During a game, confirming Revert opens SCR-CONFIRM-14 instead
  and nothing changes `[hardware]` · 6v6 /
  3v3 / Rugby · SCR-UPDATES-05, SCR-UPDATES-08 · offered `refbox/src/app/mod.rs:2415`, newest older
  backup `refbox/src/updater/swap.rs:127`, exact name `refbox/src/updater/swap.rs:87`, game check
  `refbox/src/app/mod.rs:6877`, error `refbox/src/app/mod.rs:6885`,
  `refbox/src/updater/swap.rs:76`

- **BEH-UPDATE-07** · Clearing out old versions. On each normal start (a start that performs an
  automatic revert, BEH-UPDATE-05, relaunches first and the relaunched copy does it; it is skipped if
  the program cannot find its own file), it keeps the two newest
  backups of versions older than the running one and deletes any older backups, so the Pi's storage
  does not fill up after many updates. The backup that an update still on trial would go back to
  (BEH-UPDATE-05) is always kept, even when it is not one of those two. Backups of the running version
  or a newer one are left alone, as is any file whose name is not exactly `refbox-v<version>.bak`. A
  leftover download (`refbox.new`) from an update that did not finish installing is deleted too. Each deletion is
  written to the log; a file that cannot be deleted is logged and skipped, and the app starts normally.
  Only builds that can update themselves (BEH-UPDATE-01) do this; on other builds nothing in the
  folder is touched `[hardware]` · 6v6 / 3v3 / Rugby / Beep Test · — · two kept
  `refbox/src/updater/swap.rs:81`, at startup `refbox/src/main.rs:662`, pruning
  `refbox/src/updater/swap.rs:138`, leftover download `refbox/src/updater/swap.rs:165`

## MODE

Scope: the APP MODE setting (Hockey 6v6, Hockey 3v3, Rugby, Beep Test) and what changing it does.

The APP MODE buttons are SCR-APPOPTS-01 and SCR-BEEPSETTINGS-01, and the confirmation is
SCR-CONFIRM-08; the items below give the rules behind them. Every rule here was read from the code;
none was run.

- **BEH-MODE-01** · The app modes. APP MODE has four values, in this order, shown on screen as
  "HOCKEY6V6" `hockey6v6`, "HOCKEY3V3" `hockey3v3`, "RUGBY" `rugby` and "BEEP TEST" `beep-test` (below:
  Hockey 6v6, Hockey 3v3, Rugby and Beep Test). The default is Hockey 6v6. The mode is kept in the
  settings file and the app starts in the saved mode. In Hockey and Rugby it is changed on App Options
  (SCR-APPOPTS-01), in Beep Test on the Beep Test settings page (SCR-BEEPSETTINGS-01); nothing else on
  screen changes it. The app opens on the Main screen in Hockey and Rugby and on the Beep Test screen
  in Beep Test, except after an automatic revert (BEH-UPDATE-05), when it opens on the Updates page in
  every mode. The window title is fixed English text that follows the mode: "UWH Ref Box" in Hockey 6v6
  and 3v3, "UWR Ref Box" in Rugby, "Beep Test" in Beep Test · all · SCR-APPOPTS-01,
  SCR-BEEPSETTINGS-01, SCR-UPDATES-06 · values and default `refbox/src/config.rs:726`, names
  `refbox/src/config.rs:735`, saved mode read `refbox/src/config.rs:581`, first screen
  `refbox/src/app/mod.rs:4806`, revert `refbox/src/app/mod.rs:4816`, title `refbox/src/main.rs:708`

- **BEH-MODE-02** · Changing between Hockey 6v6 and Hockey 3v3. APPLY on App Options saves the change
  at once, with no confirmation and no restart, during a game too. From then on the penalty buttons
  and the length a new penalty starts on (BEH-PENALTY-01) follow the new mode; the player grid
  (SCR-KEYPAD-03) is 12 cells in both. Penalties already given keep their length. The game and its
  clock, the event link and live updates (BEH-PORTAL-20) carry on unchanged, as both modes use the
  UWH Portal · 6v6 / 3v3 · SCR-APPOPTS-01, SCR-APPOPTS-11, SCR-KEYPAD-03 · same Portal
  `refbox/src/app/view_builders/shared_elements.rs:459`, saved `refbox/src/app/mod.rs:3652`, penalty
  buttons `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:27`, new penalty
  `refbox/src/app/view_builders/penalties.rs:24`, kept length
  `refbox/src/tournament_manager/penalty.rs:49`, grid
  `refbox/src/app/view_builders/keypad_pages/player_grid.rs:73`

- **BEH-MODE-03** · Changing to or from Rugby, or to Beep Test, on App Options. APPLY first makes the
  site checks of SCR-APPOPTS-11: with the Portal as source, a change to or from Rugby moves the refbox
  to the other Portal's address (Beep Test uses the UWH Portal's), so it is refused during a game
  (SCR-CONFIRM-09) and warned about when results are waiting (SCR-CONFIRM-10). Then SCR-CONFIRM-08
  opens and nothing is saved yet. Its message is the custom-site one only when the source is a custom
  site; with MANUAL it still speaks of losing the link to a Portal although nothing is linked. CANCEL
  returns to App Options with every held change on the page, the mode included, put back as it was when the page was opened. RESTART TO APPLY
  saves the page's other settings together with the new mode, unlinks the event, discards the waiting
  results when the source is the Portal (BEH-PORTAL-19) and restarts the app at once (BEH-MODE-05).
  Note: the Portal check above is the only game check. With MANUAL or a custom site as source, or with
  the Portal from Hockey to Beep Test, RESTART TO APPLY during a game restarts the app and the game in
  progress is lost (code reading only, not run) · 6v6 / 3v3 / Rugby · SCR-APPOPTS-11, SCR-CONFIRM-08,
  SCR-CONFIRM-09, SCR-CONFIRM-10 · checks `refbox/src/app/mod.rs:6344`, `refbox/src/app/mod.rs:1047`,
  confirmation `refbox/src/app/mod.rs:3573`, message `refbox/src/app/view_builders/confirmation.rs:46`,
  CANCEL `refbox/src/app/mod.rs:4014`, `refbox/src/app/mod.rs:1520`, RESTART TO APPLY
  `refbox/src/app/mod.rs:4198`, unlink `refbox/src/app/mod.rs:4232`, discard
  `refbox/src/app/mod.rs:4245`, restart `refbox/src/app/mod.rs:4269`

- **BEH-MODE-04** · Leaving Beep Test. On the Beep Test settings page APP MODE can be changed only
  while the test has not run (SCR-BEEPSETTINGS-01). The choice is only held: BACK drops it, and so does
  opening SOUND SETTINGS, EDIT LEVELS or LANGUAGE. RESTART TO APPLY, shown only when the held mode
  differs from the mode in use, saves the new mode, unlinks the event, discards the waiting results
  when the source is the Portal (BEH-PORTAL-19). In Beep Test the source is never the Portal at launch,
  only MANUAL or a saved custom site, and nothing in this mode can make it the Portal, so this discard
  does not happen in practice. The app then restarts at once, with no confirmation page (BEH-MODE-05). No other setting is changed by it · Beep Test ·
  SCR-BEEPSETTINGS-01, SCR-BEEPSETTINGS-07, SCR-BEEPSETTINGS-08 · shown
  `refbox/src/app/view_builders/beep_test_settings.rs:144`, handler `refbox/src/app/mod.rs:9300`,
  launch source `refbox/src/app/mod.rs:4647`, held choice dropped `refbox/src/app/mod.rs:8915`,
  `refbox/src/app/mod.rs:8923`, `refbox/src/app/mod.rs:9015`, `refbox/src/app/mod.rs:9116`

- **BEH-MODE-05** · What a restart for a mode change keeps. The app closes with its display windows and
  starts again in the new mode, with the same launch options (except `--language`, BEH-LANGUAGE-02);
  the display windows open again as at any launch. Kept, because they are in files: every saved setting
  (sound, remotes, language, display settings, the Beep Test schedule, a custom site and its keys) and
  the waiting results not discarded under BEH-PORTAL-19. Lost, because they are held only in memory: a
  game in progress with its score, penalties, warnings and fouls; the Beep Test's progress; the Beep
  Test display layout (SCR-BEEPSETTINGS-04). The event link is not brought back, as a saved link
  (BEH-PORTAL-17) is never restored across a change between Portals or into or out of Beep Test; a
  saved custom site comes back by itself, with the event named in its address (BEH-PORTAL-01). A
  restart within 20 seconds of an update being installed counts against that update (BEH-UPDATE-05) ·
  all · SCR-CONFIRM-08, SCR-BEEPSETTINGS-08 · restart `refbox/src/main.rs:725`, launch options
  `refbox/src/main.rs:252`, display windows `refbox/src/app/mod.rs:4261`, `refbox/src/main.rs:517`,
  link not restored `refbox/src/app/mod.rs:10389`, custom site `refbox/src/app/mod.rs:4647`

- **BEH-MODE-06** · What each mode changes, at a glance. Hockey 6v6 and Hockey 3v3 differ only in
  penalty lengths (BEH-PENALTY-01); both show a 12-cell player grid (SCR-KEYPAD-03). Rugby, compared
  with Hockey: the UWR Portal instead of the UWH Portal (BEH-PORTAL-01), with "UWR" in the Portal
  labels and the UWR logo on the status tile (SCR-BANNER-08); a play/pause button on the banner
  (BEH-GAME-FLOW-17); its own penalty shot (BEH-TIMEOUT-11, -12, -14, -16); penalties of 2m, 4m and 5m;
  a 15-cell player grid that fills the panel's height; no "Stop Clock in Last 2 Min" value on the game
  information table (SCR-GITABLE-08); no live updates (BEH-PORTAL-20); "UWR Ref Box" as the window
  title. Beep Test: its own screens (Part 1 group (e)) and rules (BEEP) in place of every game screen
  and game setting; no game clock running in the background; its sounds (BEH-SOUND-13) and display
  picture (BEH-PANEL-12); the source is MANUAL or a saved custom site (BEH-PORTAL-01), and the Portal
  name in messages is blank. The game settings (period lengths, timeouts, overtime and so on) and their
  defaults are the same in Hockey and Rugby · all · SCR-KEYPAD-03, SCR-BANNER-08, SCR-BANNER-09,
  SCR-GITABLE-08, SCR-APPOPTS-08 · penalties
  `refbox/src/app/view_builders/keypad_pages/penalty_edit.rs:27`, grid
  `refbox/src/app/view_builders/keypad_pages/player_grid.rs:56`, `player_grid.rs:73`, Portal name
  `refbox/src/app/view_builders/shared_elements.rs:452`, logo `shared_elements.rs:526`, play/pause
  `shared_elements.rs:987`, Stop Clock `refbox/src/app/view_builders/game_info_table.rs:211`, live
  updates `refbox/src/config.rs:519`, Beep Test clock `refbox/src/app/mod.rs:9799`, game settings with
  no mode `uwh-common/src/config.rs:56`

- **BEH-MODE-07** · Game screens in Beep Test. The Beep Test screens never lead to a game screen. The
  one game settings page this mode can show is the Updates page, when an automatic revert
  (BEH-UPDATE-05) starts the app there (SCR-UPDATES-06). Its time banner opens Time Edit, which returns
  to it, and BACK goes to the Beep Test screen, also after a check for updates made there. The Portal
  status tile is never drawn in this mode, so the page leads nowhere else · Beep Test ·
  SCR-UPDATES-06, SCR-BANNER-08 · BACK `refbox/src/app/mod.rs:6853`, where it lands
  `settings_page_or_home`, tile rule `refbox/src/app/mod.rs:1295`

## BEEP

Scope: the Beep Test: its levels, timing and sounds.

Part 1 group (e) describes the Beep Test screens (SCR-BEEPTEST, SCR-BEEPSETTINGS, SCR-BEEPSOUND,
SCR-BEEPBUZZER, SCR-BEEPLEVELS, SCR-BEEPLANG); the items below give the rules behind them. Every rule
here was read from the code; none was run.

- **BEH-BEEP-01** · The schedule. A Beep Test is a count-in followed by up to 10 levels. Each level is
  a number of laps, all of one lap time in whole seconds. The count-in is 10 seconds; it is set only in
  the settings file. The schedule as delivered is REF 25M. The full schedules have 3, 3, 3, 4, 4, 4, 4,
  4, 4 and 4 laps in levels 1 to 10 (37 laps), with these lap times in seconds, level 1 first: 25M 36,
  34, 32, 30, 28, 26, 24, 22, 20, 18; 23M 34, 32, 30, 28, 26, 24, 23, 21, 19, 17; 25YD 33, 32, 30, 28,
  26, 24, 22, 21, 19, 17; 22M 32, 30, 29, 27, 25, 23, 22, 20, 18, 16; 21M 31, 29, 27, 26, 24, 22, 21,
  19, 17, 16. A REF schedule is the full one cut at 26 laps: levels 1 to 7 whole and one lap of level
  8. REF 25M runs 12:40 (760 s) and 25M 16:18 (978 s), each after the count-in. On Edit Levels a level
  can have 1 to 5 laps and a lap time of 1 second or more, with 1 to 10 levels. The schedule is saved
  by APPLY on Edit Levels, which also puts the test back to its starting state; Edit Levels cannot be
  opened once the test has run · Beep Test · SCR-BEEPLEVELS-01 to -07, SCR-BEEPTEST-04 · count-in
  `refbox/src/config.rs:330`, delivered `refbox/src/config.rs:350`, laps `refbox/src/config.rs:246`, 26
  laps `refbox/src/config.rs:250`, times `refbox/src/config.rs:298`, limits
  `refbox/src/app/view_builders/beep_test_settings.rs:310`, `beep_test_settings.rs:323`,
  `refbox/src/app/mod.rs:9212`, saved `refbox/src/app/mod.rs:9272`

- **BEH-BEEP-02** · Running the test. START begins the count-in: "START IN" counts down from 0:10 at
  LEVEL 0 and LAP 0. When it ends, lap 1 of level 1 begins at once, and each lap begins the moment the
  one before ends, with no gap. LAP is the lap being run, counted across the whole test (1 to 26 in a
  REF schedule); LEVEL is the level it belongs to. The clock shown is the time left in the lap rounded
  to the nearest second, so a lap shows its full length for about its first half-second and 0:00 for
  about its last. Each lap's end is timed from the end of the one before, so the laps do not drift; the
  screen, the sounds and the displays are updated every 0.1 seconds and can be up to that much late
  (code reading only, not run) · Beep Test · SCR-BEEPTEST-01, SCR-BEEPTEST-02, SCR-BEEPTEST-03,
  SCR-BEEPTEST-07 · start `refbox/src/app/mod.rs:8765`, `refbox/src/beep_test/cadence.rs:155`, next lap
  `refbox/src/beep_test/cadence.rs:307`, rounding `refbox/src/beep_test/cadence.rs:253`, no drift
  `refbox/src/beep_test/cadence.rs:373`, 0.1 seconds `refbox/src/app/mod.rs:9805`

- **BEH-BEEP-03** · Sounds. The whistle sounds when the shown clock changes to 0:05 and the buzzer when
  it changes to 0:00, in the count-in and in every lap long enough to show those values, so a buzzer
  marks the start of lap 1 and the end of every lap, the last one included. The buzzer needs AUTO SOUND
  START PLAY on, which cannot be seen or changed in Beep Test (BEH-SOUND-13). Because the clock is
  rounded (BEH-BEEP-02), the buzzer comes about half a second before the lap actually ends. A paused
  clock makes no sound, and START, RESUME and RESET make none of their own. A lap must be longer than 5
  seconds for its whistle to come at 0:05: a lap of exactly 5 seconds shows 0:05 from its start, so its
  whistle is asked for just after the buzzer and waits for it to end (BEH-SOUND-10); a lap of 4 seconds
  or less never shows 0:05 and has no whistle. Edit Levels allows laps down to 1 second (BEH-BEEP-01).
  Each buzzer flashes the displays (BEH-PANEL-07) · Beep Test · SCR-BEEPSOUND-01 to -08,
  SCR-BEEPTEST-07 · `refbox/src/app/mod.rs:2297`, count-in included `refbox/src/app/mod.rs:2306`,
  whistle and buzzer `refbox/src/app/mod.rs:2315`, rounding `refbox/src/beep_test/cadence.rs:253`, last
  lap `refbox/src/app/mod.rs:8817`

- **BEH-BEEP-04** · Pause, resume and reset. PAUSE stops the clock where it is; RESUME carries on with
  the same lap from the time left. A pause has no time limit. RESET is offered only while paused: it
  stops the test and puts it back to its starting state at once, with no confirmation, and nothing
  about the run is kept. There is no control to go back a lap, skip one or stop the test any other way
  · Beep Test · SCR-BEEPTEST-05, SCR-BEEPTEST-07 · pause `refbox/src/app/mod.rs:8788`,
  `refbox/src/beep_test/cadence.rs:99`, resume `refbox/src/beep_test/cadence.rs:91`, reset
  `refbox/src/app/mod.rs:8796`, `refbox/src/app/mod.rs:2332`

- **BEH-BEEP-05** · The end of the test. When the last lap of the last level ends (after its buzzer),
  the test stops and the screen goes back by itself to its starting state: START IN 0:10, LEVEL 0, LAP
  0 and START. Nothing shows that the test finished, and the last lap reached is not kept. The app has
  no list of runners and keeps no record of a run: nothing is saved and nothing is sent to any site ·
  Beep Test · SCR-BEEPTEST-05, SCR-BEEPTEST-07 · `refbox/src/beep_test/cadence.rs:329`,
  `refbox/src/app/mod.rs:8817`

- **BEH-BEEP-06** · The displays during the test. The display windows and the LED panel show "BEEP
  TEST", the lap clock and the lap number (BEH-PANEL-12), sent every 0.1 seconds (BEH-PANEL-04); before
  START, 0:10 and lap 0. The JSON feed gets the same values as a between-games picture with the lap
  number as White's score. VISUAL COUNTDOWN `show-countdown-for-last-10-seconds` (default YES) cannot
  be changed in Beep Test, but its saved value is used: when it was set to NO in a game mode, the
  display windows and the LED panel show 0:00 whenever the time shown is under 0:10, that is for the
  last 10 values (0:09 to 0:00) of every lap and for almost all of the count-in, while the refbox
  screen and the JSON feed count down as normal (BEH-PANEL-11) · Beep Test · SCR-BEEPSETTINGS-04,
  SCR-BEEPSETTINGS-06, SCR-COUNTDOWN-02 · picture `refbox/src/app/mod.rs:8833`, default
  `refbox/src/config.rs:406`, 0:00 `refbox/src/app/update_sender.rs:504`

- **BEH-BEEP-07** · Settings in Beep Test. Once the test has run (until RESET or the end), APP MODE,
  EDIT LEVELS, LANGUAGE and DISPLAY LAYOUT are greyed. SOUND SETTINGS stays open, and its APPLY is used
  from the next sound, during the test too. The test keeps running while any settings page is open.
  Saved between launches: the schedule, the sound settings, the language and the mode. Not saved: the
  display layout (DEFAULT at every launch) and the test's progress, so the app always opens on an idle
  test. Not available in Beep Test: the Updates page (except after an automatic revert, BEH-MODE-07),
  the Remotes page (remotes still work, BEH-REMOTE-06), the countdown settings, ALARM BUTTON, AUTO
  SOUND START PLAY, AUTO SOUND STOP PLAY, STARTING SIDES (ignored, BEH-PANEL-09) and PLAYER DISPLAY
  BRIGHTNESS (the saved level is used, BEH-PANEL-10) · Beep Test · SCR-BEEPSETTINGS-01 to -08,
  SCR-BEEPSOUND-08 · greyed `refbox/src/app/view_builders/beep_test_settings.rs:57`, sound
  `refbox/src/app/mod.rs:9062`, keeps running `refbox/src/app/mod.rs:9799`, layout
  `refbox/src/app/mod.rs:4870`, idle at launch `refbox/src/beep_test/cadence.rs:55`

## LANGUAGE

Scope: choosing the app's language and how translated text is shown.

The language buttons are SCR-LANGUAGE-01 to -03 and, in Beep Test, SCR-BEEPLANG-01 to -03; the items
below give the rules behind them. Every rule here was read from the code; none was run.

- **BEH-LANGUAGE-01** · The languages. There are fifteen: English, French, Spanish, Chinese
  (Simplified, "中文"), Korean, Italian, German, Filipino, Indonesian, Dutch, Japanese, Malay,
  Portuguese, Thai and Turkish. On the picker every language but English, Spanish and French carries a
  small note meaning "unverified", written in that language and fixed in the code rather than taken
  from the translation files, for example "(NICHT VERIFIZIERT)" on DEUTSCH and "(未検証)" on 日本語. One
  setting serves every mode: it is chosen on the Language page in Hockey and Rugby and on the Beep Test
  language page in Beep Test, which works the same way and saves to the same place, so a language
  chosen in one mode is used in the others. It changes the refbox's own screens only (BEH-LANGUAGE-05)
  · all · SCR-SETTINGS-04, SCR-LANGUAGE-01, SCR-BEEPSETTINGS-05, SCR-BEEPLANG-01 · list
  `refbox/src/app/languages.rs:5`, notes `refbox/src/app/view_builders/shared_elements.rs:1506`,
  setting `refbox/src/config.rs:452`, saved `refbox/src/app/mod.rs:7529`, `refbox/src/app/mod.rs:8990`

- **BEH-LANGUAGE-02** · The language at launch. The app starts in the language given by the
  `--language` launch option, when there is one (a command-line option, not for operators); otherwise
  in the language last chosen in the app; otherwise, until one has been chosen, in the computer's own
  language when the app has it, and in English (US) when it does not. A regional variant is matched to
  the app's version of that language (for example Portuguese (Brazil) to Portuguese); this matching is
  done by the translation library. Nothing is saved until a language is chosen in the app. An in-app
  restart does not repeat a `--language` option, so after a language or mode restart the saved choice
  is used · all · SCR-LANGUAGE-01 · order `refbox/src/main.rs:65`, `refbox/src/main.rs:369`,
  `refbox/src/main.rs:583`, matching `refbox/src/main.rs:81`, English (US) `refbox/i18n.toml:1`, not
  repeated `refbox/src/main.rs:252`

- **BEH-LANGUAGE-03** · When a change takes effect. APPLY, or RESTART TO APPLY, saves the language to
  the settings file at once. The app draws text in one of three typefaces: one for the Latin-alphabet
  languages, one shared by Korean, Japanese and Chinese, and one for Thai. Between two languages in the
  same typeface the screens change straight away, with no restart. Between typefaces the button reads
  RESTART TO APPLY and the app restarts at once, with no confirmation page, because the typeface is
  fixed when the app starts. It opens again on its usual first screen (the Main screen, or the Beep
  Test screen), and what the restart keeps and loses is as in BEH-MODE-05. Note: this restart has no
  game check; in Hockey or Rugby a change of typeface during a game restarts the app and the game in
  progress is lost (code reading only, not run). In Beep Test the language can only be changed before
  the test has run · all · SCR-LANGUAGE-03, SCR-BEEPLANG-03, SCR-BEEPSETTINGS-05 · page
  `refbox/src/app/mod.rs:7523`, Beep Test `refbox/src/app/mod.rs:8974`, typefaces
  `refbox/src/app/languages.rs:49`, fixed at launch `refbox/src/main.rs:600`

- **BEH-LANGUAGE-04** · Text with no translation. A message missing from the chosen language is shown
  in English (US), the fallback language. A released app is not expected to show this: a release build
  refuses to build when one language's file lacks a message that another has, and the project's tests
  check every language against English. A character that the typeface in use does not have is drawn
  blank: the app draws all its text in one named typeface and no other font is tried. It is drawn blank
  on the Raspberry Pi and on a Linux desktop, even one with other fonts installed (seen on a Linux
  desktop by the product owner, 2026-08-29) (UNCONFIRMED: Windows and macOS). The build checks the
  translation files against the bundled typefaces, so the app's own translated text is covered; text
  that comes from elsewhere, such as team names from a site, is not checked and can show blank
  characters (code reading only, not run) · all · — · fallback `refbox/i18n.toml:1`, release check
  `refbox/build.rs:68`, tests `refbox/src/translation_consistency.rs:1`, one typeface
  `refbox/src/main.rs:91`, typeface check `refbox/build.rs:91`

- **BEH-LANGUAGE-05** · What is never translated. Fixed English whatever the language: everything on
  the display windows and the LED panel (period names, "BEEP TEST" and the words of the layouts,
  BEH-PANEL-06, -08, -12); the window title (BEH-MODE-01); the buzzer sound names; the pool lengths on
  the presets ("25M", "25YD"); the game rows in the game picker and their "Unknown"; "ID:" on the
  Remotes page; the error messages of SCR-CONFIRM-03; the log. The Portal names "UWH" and "UWR" are the
  same in every language. On the language pages each language's name is written in that language, and
  BACK, CANCEL, APPLY and RESTART TO APPLY are written in the language being chosen, from the app's own
  list rather than the translation files · all · SCR-SOUNDOPTS-02, SCR-BEEPLEVELS-05, SCR-PICKLIST-02,
  SCR-REMOTES-01, SCR-CONFIRM-03, SCR-LANGUAGE-01, SCR-LANGUAGE-02, SCR-LANGUAGE-03 · displays
  `matrix-drawing/src/drawing.rs:95`, `refbox/src/sim_app/scoreboard.rs:20`, title
  `refbox/src/main.rs:708`, Portal names `refbox/src/app/view_builders/shared_elements.rs:452`, footer
  words `refbox/src/app/languages.rs:126`
