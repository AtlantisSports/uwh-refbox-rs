# Keep the next game's player numbers up to date: design

**Status:** APPROVED by the PO 2026-12-17. Built from `docs/superpowers/plans/2026-12-17-recheck-rosters.md`.
Code read (not run) at master `10d7c0ef`; premises re-checked at `7ab99de4` (after #6230): still true.

## Why
A penalty can be added before a game starts (PO, 2026-12-11), so between games the numbers on offer must match the Portal.
Today the next game's two lists are fetched once, at the kickoff of the game before, and locked at their own kickoff.

## What changes
1. **At game end.** When the fresh schedule arrives after a game, fetch the next game's two player lists again, even if already held.
   The fetch follows the schedule, so a "winner of game 12" slot that has just been filled gets the right team.
2. **REFRESH** (on screen between games only) also fetches the next game's two player lists and the team names.
   It already brings the schedule, game settings and referees.
3. One rule serves both: every schedule that arrives for the linked event re-reads the next game's two teams, plus any team not held yet (as today).
   So it also applies after a login, a game RESTART and a start-up.

## What stays
- The fetch at the previous kickoff, and the lock at kickoff: numbers never move during a game.
- A failed fetch keeps the list already held, and is logged. No new screen, button, message or translated word.
- An empty answer gives the number pad (today's behaviour): the pad takes any number, an outdated list might not.
- No next game (court finished), or a slot with no team yet: nothing extra is fetched.
- REFRESHING... ends when the schedule arrives, as today; the numbers follow a moment later.

## Not doing
No timed fetch during the break (PO: "this should only be done deliberately at this point"). No Portal change.
No change to the player grid or RESTART. No fetch when a game is picked by hand; REFRESH covers it.

## Approaches
- **REFRESH fetches the next game's two teams: PICKED (PO "1", 2026-12-16).** Two requests. Gap: REFRESH, then a hand pick of another game.
- REFRESH fetches every team: no gap, but ~40 requests at once, possibly while a result is still being sent.
- Timed fetch one minute before the start: REJECTED (PO "2", 2026-12-16).

## For the builder
- `refbox` only, plus `docs/refbox-feature-inventory.md`. Main seam: `Message::RecvSchedule`; names: `Message::RequestPortalRefresh` + `request_teams_list`.
- Read the next game AFTER `RecvSchedule` has settled it (several early returns there), and ask for each team once.
- Pin "which teams to fetch" in a pure function: a test cannot see an emitted Task.
- Build on top of PR #6230 (offline-recovery): it rewrites both request functions and the REFRESH failure path.
  A failed team-names fetch must not end REFRESHING... early.
- Correct the comments that say "a REFRESH mid-game": REFRESH is not offered mid-game.
- Walk: a linked event whose player list can be edited between two games.
