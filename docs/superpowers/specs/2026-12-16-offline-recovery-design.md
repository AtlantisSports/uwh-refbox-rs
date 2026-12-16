# Offline recovery: event list retry and the "No Connection" token state

Status: APPROVED by the PO 2026-12-16 (option 1), with the PO's addition that a custom site recovers too.
Scope: `refbox` only. First recorded in `docs/backlog/event-list-never-refetched-after-offline-start/NOTE.md`
(2026-09-04), removed by this branch.

## Why
A refbox started without internet never loads the Portal's event list, so REFRESH does nothing until a restart.
With no internet, Settings also reports a good access token as rejected and locks COURT and GAME.

## Goals
1. The event list loads by itself once the Portal can be reached. No restart, no tap.
2. A custom site that could not be reached at launch also loads by itself (PO addition).
3. "Could not reach the site" is never shown as "the site rejected the token".

## Not doing
Portal changes; queue, retry or expiry of results; `uwh-common`;
telling a server error apart from a rejection (it counts as a rejection, as in the background check).

## Behaviour
### Event list
- Ask again 15 s after the last attempt ended, one request at a time, until the list has loaded; then never again by this route.
- Only while the source is the Portal, committed or staged in Settings (MANUAL GAMES set to NO but not applied counts).
- Unchanged: the single request at launch whatever the source (ADR 017, 2026-08-27), and the one on switching to the Portal.
- When it arrives, the remembered event, court and game are restored as on a normal start. Mid-game, neither the game nor its
  clock changes. Between games with Settings closed, the break countdown moves to the remembered game's scheduled start.
- The EVENT row says "No Connection" once an attempt could not reach the Portal, and keeps saying it during automatic retries.
  Opening Game Options, or tapping EVENT while the list is missing, asks at once and shows "Loading..." until that attempt ends.
  EVENT cannot be tapped while it says "Loading...". (PO, 2026-12-16, during the walk; the first design left the row on "Loading...".)

### Schedule and team names of the linked event (custom site and Portal)
- A custom site has no event list: its event comes from its address, and `adopt_custom_event` asks for schedule and teams ONCE at launch.
  Offline, neither is asked for again. REFRESH fetches only the schedule, so the team list stays missing (from code, not run).
- If either could not be REACHED, ask again for the missing one 15 s after the last attempt ended, until it loads. Same rule on the Portal,
  for a fetch that fails just after its list loads.
- Only when unreachable. A site that ANSWERS with an error is not asked again, so a custom site that serves no team list is not asked for ever.
- Only for the event and source in use; stops on MANUAL GAMES and on a source or address change.

### ACCESS TOKEN row
| State | Row | COURT and GAME |
|---|---|---|
| Accepted | green "Connected" | usable |
| Rejected, or no token held | red "Tap to Connect" | locked |
| Being checked | grey "Checking..." | usable |
| NEW: site could not be reached | grey "No Connection" (PO 2026-12-16) | usable |
- While the page is open in the new state, recheck every 15 s; keep showing "No Connection" during a recheck.
- The row stays tappable, as today. Applies to the Portal and to custom sites.
- The event comes first (PO, 2026-12-16, during the walk). On the Portal, while the event list is missing, the token is not checked
  and the row cannot be tapped: it says "Checking...", or "No Connection" when EVENT does. The check starts when the list arrives.
- The same rule holds after the list has loaded (PO, 2026-12-16): when a token check cannot reach the Portal, EVENT says "No Connection"
  too, the list is asked for until it loads again, and then the token is checked. Event, court and game stay selected throughout.
- COURT and GAME say "No Connection" too, but only where they have nothing to show (PO, 2026-12-16). A court or game already chosen stays
  on screen and can be changed, because the refbox runs the next game from the schedule it holds.
- As soon as the site answers one request, whatever is still missing is asked for at once, so the rows recover together.
- Reloading the list keeps the court names, team names and schedule already held for an event that is still listed.

## Added at plan approval (PO, 2026-12-16)
- If the list or schedule arrives while Settings is open, the remembered game's start time and timing are set when Settings closes,
  by BACK or by the Portal tile.
- A login attempt that cannot reach the site ends on "No Connection", or on "Tap to Connect" if no token is held, never on "Checking...".


## Added from review
- A login turned down by the site, and CANCEL back to another event, also leave the row true: the key is checked afresh for the event shown.
- Any schedule for the linked event that arrives while Settings is open is acted on when Settings closes, not only for a remembered
  game. CANCEL does not take such a schedule away.
- Only the newest token check is believed, so a slow one cannot undo a login. A site that only redirects counts as a rejection.

## Approaches
1. **Chosen: the refbox's existing once-a-second tick**, with the "is a retry due?" rule in one small function that tests can call.
2. Retry when the background check turns green: no extra requests, but that check is about the linked event, so a refbox with no
   event linked would never retry.
3. Loop inside the request itself: keeps asking after the operator goes to MANUAL GAMES, which the PO ruled out.

## Tests
Retry rule: due / not due, stops once loaded, stops on MANUAL and CUSTOM, continues when staged, never two at once.
Schedule and teams: unreachable is retried, an answered error is not, a site change drops it.
Error sorting: unreachable and never-sent give the new state; rejected gives rejected; no token held stays rejected.
Page: COURT and GAME open in the new state, locked when rejected. A late list mid-game changes neither game nor clock, and does not
bring back a game already played.

## Docs owed on the branch
Feature inventory SCR-GAMEOPTS-16 and its ACCESS TOKEN notes; ADR 017 amendment; the new label in every language (translations unchecked).

## Walk (Portal off at launch, then on; repeat the first part with a custom site)
EVENT shows "Loading..." then fills without a tap; REFRESH works; Portal off again and Settings reopened shows grey "No Connection"
with COURT and GAME usable; Portal on again turns it green with the page left open.
