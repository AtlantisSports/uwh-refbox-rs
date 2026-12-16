# 017 — Portal Data Lifecycle (Lazy Fetch and Refresh)

**Date:** 2026-05-12 (proposed); accepted 2026-05-16
**Status:** accepted (verified by `feat/refbox/portal-subsystem-dormancy` 2026-05-16)

## Context

The refbox currently fetches the portal event list eagerly at app startup,
regardless of whether the operator intends to use the portal at all:

- [`refbox/src/app/mod.rs:927`](../../refbox/src/app/mod.rs) — `new()` returns
  `Task::batch([..., new.request_event_list(), ...])` unconditionally.
- [`refbox/src/app/mod.rs:267-285`](../../refbox/src/app/mod.rs) — `request_event_list`
  fires the HTTP request via the `UwhPortalClient` if one is constructed.
- When the event list arrives, [`Message::RecvEventList`](../../refbox/src/app/mod.rs)
  (around line 2447) iterates every event and fires a second wave of
  `request_teams_list(event_id)` HTTP requests, one per event.

For an operator running an offline tournament with `using_uwhportal=false`,
this means:

- An HTTP request goes out for the event list at every refbox launch.
- A burst of teams-list requests follows, one per event in the portal —
  potentially dozens of unused requests.
- If the portal URL is misconfigured (e.g. the production URL is left in the
  config but the operator is on a dev token), every launch leaks an authenticated
  request to the wrong tenant.
- The work is wasted because nothing in the UI surfaces this data until the
  operator sets `using_uwhportal=true`.

Additionally, the current lifecycle has secondary gaps that became visible
during ADR 009 Task 8 smoke testing:

- **Loading-state UI.** While teams data is in flight, the game picker renders
  rows as `"1 - Unknown vs Unknown"` instead of a deliberate
  "loading" affordance — the placeholder looks like real data and is misleading.
- **New-event-mid-session.** If a portal-side event is created after the initial
  `RecvEventList`, the refbox never re-fetches the event list. Its teams
  request is consequently never sent. The operator has no path to discover the
  new event without restarting refbox.
- **Refresh semantics.** `Message::RequestPortalRefresh` exists but refreshes
  only the *schedule* for the currently linked event. There is no operator-facing
  control for refreshing the event list, teams list, or token state.

This ADR exists because Task 8's manual smoke test surfaced both the wasted-
startup-fetch concern and the misleading-loading-state symptom, and because the
broader portal-lifecycle question is not addressable as a Task 8 deviation —
it crosses architectural boundaries and ADR-011 territory.

## Open design questions — to be answered before planning

1. **When should event-list fetch fire?**
   - At startup unconditionally (today)
   - At startup only when `config.using_uwhportal=true` (lazy from persisted
     config)
   - Only when the operator toggles `using_uwhportal` ON in settings (lazy from
     user action)
   - Some combination (e.g., fetch on toggle AND on every settings entry while
     toggle is on)
2. **When should teams-list fetch fire for each event?**
   - For all events when event list arrives (today)
   - Only for events the operator selects (saves N-1 unused fetches)
   - Some prefetch heuristic (e.g., events in next 30 days)
3. **How should mid-session changes on the portal be handled?**
   - Manual refresh button only
   - Periodic auto-refresh (interval? what triggers it?)
   - Push from portal (server-sent events / polling) — out of scope or future ADR?
4. **What does the operator see while data is loading?**
   - The current "1 - Unknown vs Unknown" placeholder (broken)
   - A "loading…" row in the picker
   - A spinner / disabled state on the entry button
   - Some combination
5. **How does this interact with ADR 011** (portal health indicator)?
   - Should lazy-fetch failures surface in the health tile?
   - Should the health tile drive refresh requests on click?
6. **What is the credential / privacy story for unauthenticated requests?**
   - If `using_uwhportal=false`, should we even construct `UwhPortalClient`?
   - Are there leak / fingerprint concerns from the eager teams-list burst?

## Decision

The portal subsystem is **dormant** whenever `self.using_uwhportal == false`.
Dormant means no new fetches are dispatched, the health indicator is hidden,
and no portal-side activity is observable to the operator. The toggle is the
single authoritative gate.

### Answers to the six open questions

1. **When should event-list fetch fire?**
   - **At startup,** only if the runtime `self.using_uwhportal` is true at the
     moment `RefBoxApp::new()` returns. The unconditional fetch in
     `RefBoxApp::new()` is replaced with a conditional push to the startup-task
     batch.
   - **On toggle ON,** the moment the operator taps the Using-UWH-Portal toggle
     button (handled in `BoolGameParameter::UsingUwhPortal` arm of
     `Message::ToggleBoolParameter`). The fetch fires immediately — operators
     do not wait for Apply to commit the toggle before seeing the picker populate.
   - **Never** while `using_uwhportal == false`. There is no other entry point
     for the event-list fetch.

2. **When should teams-list fetch fire for each event?**
   - **No structural change.** Teams-list fetches continue to fire in batch
     from the `RecvEventList` handler. Because the event-list fetch is now
     gated upstream by the dormancy contract, the teams-list burst only happens
     when the operator has opted in.
   - The "loading…" affordance for the picker, and the "fetch only for events
     the operator selects" optimisation, are out of scope for this ADR. They
     can land as follow-up branches if operator review surfaces a concrete need.

3. **How should mid-session changes on the portal be handled?**
   - **Manual refresh via `Message::RequestPortalRefresh` only.** No periodic
     auto-refresh, no server-sent events. The operator-facing refresh path
     is unchanged from today.
   - If the operator turns the toggle OFF and back ON in one session, the
     toggle-on path re-fires the event-list fetch (fresh data on each
     re-engagement). This is an intentional consequence of question 1's
     toggle-time fetch.

4. **What does the operator see while data is loading?**
   - **No change in this ADR.** The "1 - Unknown vs Unknown" placeholder
     issue is real but separable from the dormancy contract. Recommended
     follow-up branch:
     `feat/refbox/portal-loading-affordance` — replaces the placeholder
     with an explicit "loading…" row in the picker and disables Apply
     until teams data lands. Out of scope here.

5. **How does this interact with ADR 011 (portal health indicator)?**
   - **ADR 011 is amended.** A 2026-05-16 amendment to ADR 011 ties the
     indicator's visibility to `self.using_uwhportal && self.current_event_id.is_some()`,
     so the indicator is hidden whenever the subsystem is dormant. The
     previous 2026-04-23 amendment's "dormant until event linked" rule
     remains in force — both gates must pass for the tile to render.
   - Lazy-fetch failures continue to surface in the health tile the same
     way they do today (Yellow during retry, Red after escalation). No
     new failure surface is introduced.

6. **What is the credential / privacy story for unauthenticated requests?**
   - **`UwhPortalClient` is still constructed at startup** regardless of the
     toggle, because the client itself is cheap (no network I/O at
     construction time) and is referenced by other code paths (token
     verification, manual refresh). The dormancy contract gates *what
     requests fire*, not *whether the client exists*.
   - With this ADR's contract enforced, an operator running offline with
     `using_uwhportal == false` makes **no portal HTTP requests at any point
     in the session**, eliminating the leak/fingerprint concern raised in the
     original Context.

### Cached data on toggle transitions

- **OFF → ON:** fetch immediately (per Q1).
- **ON → OFF:** cached `self.events` / `self.schedule` / `current_event_id`
  are preserved in memory. The indicator hides immediately on the next
  snapshot. Toggling back to ON re-runs the event-list fetch (fresh data).
  No proactive clearing — keeps the toggle as a UI-level switch rather than
  a destructive state purge.
  **(SUPERSEDED 2026-06-23 — see the amendment below.)**

### Amendment 2026-06-23 — ON → OFF is now a clean wipe

The original ON → OFF decision ("no proactive clearing") is reversed. Switching the
portal off now returns the refbox to a fresh-manual-launch state: the loaded event,
court, game, and schedule are cleared, and the before-game clock is reset to the
nominal break (`TournamentManager::reset_to_manual_break`, which also resets the
game number to the fresh-launch default). A game number typed before APPLY is used
instead of that default. The saved portal token is kept (this is not a logout).
Mid-game, the switch is gated by the `SwitchToManualFromApply`
confirmation (End game & apply / Keep game & apply), matching other mid-game
parameter changes. Rationale: a leftover portal-scheduled start time silently
driving the manual countdown is confusing; "switch to manual = clean slate" is more
predictable for the operator. The original network-cost rationale is unaffected — no
fetches fire while the portal is off. See
`docs/superpowers/specs/2026-06-22-portal-off-manual-reset-design.md`.

### Amendment 2026-08-27 — the event list is no longer gated by the source

Q1's answer ("never while the portal is off") and Q2's ("teams-list fetches
continue to fire in batch from `RecvEventList`") are both revised.

**The event list is fetched whatever the source, including manual games.** It is
fetched through a client built for the portal rather than the live one, which
follows the committed source and on a custom site points at the operator's own
server. Reason: the portal's event picker read the same map that holds the entry
refbox manufactures for a custom site, so switching from a custom site to the
portal offered that entry as though the portal had served it. Separating the two
stores fixes the leak; fetching the list unconditionally is what puts the real
list there in its place, at the moment the operator switches.

The dormancy contract's *cost* claim is narrowed accordingly: an operator on
manual games or a custom site now makes **one** portal request per launch, which
fails and is logged when there is no route to the portal. The privacy concern
from the original Context is unchanged in kind but no longer zero — this is a
deliberate trade the human accepted on 2026-08-27, in exchange for the portal's
picker never showing another site's event.

**Teams are fetched for the chosen event, not for every event.** The burst in
`RecvEventList` is removed and `request_teams_list` moves to
`ParameterSelected::Event` (and to the startup restore path, which used to be
served by the burst). This is the deferral Q2 parked as future work, and it is
now required rather than optional: with the list loading unconditionally, the
burst would mean dozens of requests for events nobody opens.

Because switching source deliberately leaves the staged `current_event_id` /
`current_court` / `schedule` fields uncleared, both settings-commit paths that
write them — `ConfigPage::Game`'s `apply_game_options` and `ConfigPage::App`'s
`apply_app_options` — must independently apply the ownership guard above.

See `docs/superpowers/plans/2026-08-27-portal-event-list-source-separation.md`.

### Amendment 2026-08-28 — the clean wipe applies to remote → remote too

The 2026-06-23 amendment made switching the portal **off** a clean wipe. The same
rule now applies to a switch between the two remote sources, for the same
reason: a leftover start time from the site the refbox has just left, silently
driving the countdown, is confusing, and "switch source = clean slate" is more
predictable for the operator.

**The source buttons are now the commit point for the source change.** Tapping
the source the refbox is not currently on performs the move rather than staging
it: the source is committed, the live client is repointed when the new source has
a usable address, the event, court, game and schedule are cleared on both the committed and the staged side, the
before-game clock is reset to the nominal break and the game number to the
fresh-launch default, the access token is re-checked against the new site, and
the saved link note is rewritten for the newly adopted event, or deleted when
the switch leaves no event linked. The manual game configuration is **not**
installed — only the clock-and-game-number half of `reset_to_manual_break`
applies, because the refbox is staying on a remote source.

**A confirmation appears only when there is something to lose** — a game that is
fully linked (event *and* court *and* game all set, judged on what the editor is
displaying). Anything less is discarded without a prompt. The two existing
refusals (a game in progress, results queued and unsent) outrank the
confirmation and are unchanged.

The corollary reverses part of the 2026-08-27 amendment: switching source no
longer leaves the staged `current_event_id` / `current_court` / `schedule`
uncleared, so Custom → Portal → Custom is no longer lossless. The ownership
guard on both settings-commit paths is **kept** anyway, as a second line of
defence, along with the `site_serves` fetch guard — both are what would stop a
future change from quietly reintroducing a request to the wrong site.

Because the switch is committed at the tap, Game Options' APPLY no longer
repoints the client and is greyed until event, court and game are all set.

See `docs/superpowers/specs/2026-08-28-source-switch-confirmation-design.md` and
`docs/superpowers/plans/2026-08-28-source-switch-confirmation.md`.

### Amendment 2026-11-06 — results waiting is a warning, not a refusal

The 2026-08-28 amendment above says the refusal for "results queued and unsent"
is unchanged. That is no longer true. The refusal could leave a refbox stuck: an
operator on MANUAL with results waiting had no way to reach them, and no way to
switch source either.

**A source or site switch while results are waiting now shows a warning**
instead of refusing. This covers the source buttons on Game Options, the Settings
APPLY (including the CUSTOM site page), and, newly, MANUAL GAMES + APPLY, which
used to slip past the check. The Hockey <-> Rugby mode change is not a source or
site switch for this purpose: on a Portal or custom source the warning shows
first, as for any switch away from it; on MANUAL there is no warning, and the
mode change does not discard the waiting results (unchanged, and deliberately out
of scope). The warning reads *"Game results are still waiting
to be sent. If you switch now, they will be discarded and lost."* and offers
three choices:

- **GO BACK** returns to the Settings page, with every staged edit intact.
- **SEE QUEUED RESULTS** opens the waiting-results page; closing it returns to
  that same Settings page.
- **SWITCH ANYWAY** discards every waiting result, then makes the switch. The
  "Switching to X will clear the event, court and game" confirmation is not shown
  after it. If the switch then needs a further confirmation of its own (the
  mode-change restart screen, the mid-game MANUAL GAMES screen, or the
  game-settings-changed screen) and the operator cancels it, the results stay
  discarded and the switch is not made. The PO accepted this on 2026-11-06 as
  unlikely in practice.

A discarded result can never be sent afterwards, not even one the background
task had already picked up. Every move of the refbox to another site also stops
any result the background task picked up for the old site from being sent to the
new one. The game-in-progress refusal still comes first and is unchanged.

PO rulings of 2026-11-06. Built on `fix/refbox/manual-dead-end-results-waiting`.

### Amendment 2026-12-16 — data that could not be fetched is asked for again

A refbox started without internet asked for the event list once and never again,
so REFRESH did nothing until a restart. Three rules now apply.

- **The event list** is asked for again 15 seconds after the last attempt ended,
  while the source is the Portal (in use, or staged in Settings), until it has
  loaded. The 2026-08-27 request at launch, whatever the source, is unchanged.
- **The schedule and team list of the event in use**, on the Portal or a custom
  site, are asked for again on the same wait when the site could not be reached
  and that piece is still missing. A site that answers with an error is not asked
  again, so a custom site that serves no team list is not asked for ever.
- **A schedule that arrives while Settings is open** is acted on when Settings
  closes, so the next game gets its start time and timing.

The EVENT row reads "No Connection" while the list is missing because the Portal
could not be reached. Opening Game Options or tapping that row asks again at once.
The access token is checked only after the list has arrived, so the token row never
speaks for an event the operator cannot see. A token check that cannot reach the Portal
puts a loaded list on hold in the same way until it loads again. COURT and GAME read
"No Connection" only where they have nothing to show. Once the site answers one request,
everything still missing is asked for at once. The reload keeps the
teams, schedule and courts held for an event that is still listed.

The ACCESS TOKEN row gains a fourth state, grey "No Connection", for a site that
could not be reached. It leaves COURT and GAME usable; only a rejected or missing
token locks them.

PO rulings of 2026-12-16. See
`docs/superpowers/specs/2026-12-16-offline-recovery-design.md`.

### What is not in scope for this ADR

- Persisting `using_uwhportal` across sessions in `config.toml` (currently
  hardcoded to `false` at startup in `RefBoxApp::new()`). If operator review
  later prefers session-persisted toggle state, that is a follow-up.
- Loading affordance for the picker (deferred per Q4).
- Per-event teams-list fetching (deferred per Q2).
- Push notifications / server-sent events (rejected as out-of-scope future work).

## Sequencing

This ADR is a follow-up to ADR-009 Task 8, where the wasted-startup-fetch issue
was first surfaced. It also intersects with:

- ADR 011 — portal health indicator (status visibility for portal lifecycle).
- ADR 016 — UWR mode portal routing (URL selection lives in the same construction
  path as the lifecycle question).
- New event-picker UX ADR (currently proposed as 018) — the loading-state
  question overlaps with picker rendering.

Recommended ordering once behaviour is defined:

1. Resolve the open questions above (operator input required).
2. Write the implementation plan as a separate document.
3. Land on a new branch — likely `feat/refbox/portal-data-lifecycle` or
   `refactor/refbox/portal-data-lifecycle` depending on scope.

## References

- [`refbox/src/app/mod.rs`](../../refbox/src/app/mod.rs) — `request_event_list`,
  `request_teams_list`, `RecvEventList`, `RequestPortalRefresh`.
- ADR 009 Task 8 — surfaced the issue during smoke testing of the Game Options
  Cancel/Apply chrome.
- ADR 011 — portal health indicator; related portal lifecycle work.
- ADR 016 — UWR mode portal routing; another portal-construction-site concern.
