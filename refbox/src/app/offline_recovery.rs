//! When to ask again for site data that could not be fetched.
//!
//! Pure by design, like `event_store`: no app state and no I/O, so the rules are
//! unit-testable while the `update()` loop that uses them is not.

use super::event_store::EventStore;
use crate::{
    config::GameSource,
    portal_manager::{
        classify_error,
        health::{DEGRADED_CADENCE, PortalCallError},
    },
};
use std::collections::BTreeMap;
use tokio::time::Instant;
use uwh_common::uwhportal::schedule::EventId;

fn waited_long_enough(failed_at: Instant, now: Instant) -> bool {
    now.duration_since(failed_at) >= DEGRADED_CADENCE
}

/// A failure time that makes the attempt after it due at `now`. Keeps `failed_at` if the
/// machine's clock cannot go back that far.
fn long_enough_ago(failed_at: Instant, now: Instant) -> Instant {
    now.checked_sub(DEGRADED_CADENCE).unwrap_or(failed_at)
}

/// When the last attempt failed. `None` = nothing to repeat: none has failed, one is in
/// flight, or the last one succeeded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetryClock(Option<Instant>);

impl RetryClock {
    pub(crate) fn failed(&mut self, now: Instant) {
        self.0 = Some(now);
    }

    /// An attempt was sent, or one has succeeded.
    pub(crate) fn issued(&mut self) {
        self.0 = None;
    }

    /// The site has answered something else: a waiting attempt is due at once.
    pub(crate) fn hurry(&mut self, now: Instant) {
        if let Some(failed_at) = self.0.as_mut() {
            *failed_at = long_enough_ago(*failed_at, now);
        }
    }

    /// Whether the last attempt failed and none has been sent since.
    fn waiting(&self) -> bool {
        self.0.is_some()
    }

    /// Whether the last attempt failed at least `DEGRADED_CADENCE` ago.
    pub(crate) fn due(&self, now: Instant) -> bool {
        self.0
            .is_some_and(|failed_at| waited_long_enough(failed_at, now))
    }
}

/// Whether to ask for the portal's event list again. Only while the portal is the
/// source, in use or staged in Settings, and only while its answer is awaited.
pub(crate) fn event_list_retry_due(
    clock: RetryClock,
    committed: GameSource,
    staged: Option<GameSource>,
    awaiting_list: bool,
    now: Instant,
) -> bool {
    let on_portal = committed == GameSource::Portal || staged == Some(GameSource::Portal);
    on_portal && awaiting_list && clock.due(now)
}

/// Whether to ask for the portal's event list now, without the wait, because the operator
/// opened Game Options or tapped EVENT. `awaiting_list` is for the source that page shows.
pub(crate) fn event_list_look_due(clock: RetryClock, awaiting_list: bool) -> bool {
    awaiting_list && clock.waiting()
}

/// One of the two pieces fetched for a single event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventFetch {
    Schedule,
    Teams,
}

/// Fetches that could not reach the site, keyed by event so one event never replaces another.
#[derive(Debug, Default)]
pub(crate) struct EventFetchRetries(BTreeMap<(EventId, EventFetch), Instant>);

impl EventFetchRetries {
    pub(crate) fn unreachable(&mut self, event: EventId, fetch: EventFetch, now: Instant) {
        self.0.insert((event, fetch), now);
    }

    pub(crate) fn issued(&mut self, event: &EventId, fetch: EventFetch) {
        self.0.remove(&(event.clone(), fetch));
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// As [`RetryClock::hurry`], for every entry.
    pub(crate) fn hurry(&mut self, now: Instant) {
        for failed_at in self.0.values_mut() {
            *failed_at = long_enough_ago(*failed_at, now);
        }
    }

    /// Forgets entries `wanted` rejects, then removes and returns the ones that are due.
    pub(crate) fn take_due(
        &mut self,
        now: Instant,
        wanted: impl Fn(&EventId, EventFetch) -> bool,
    ) -> Vec<(EventId, EventFetch)> {
        self.0.retain(|(event, fetch), _| wanted(event, *fetch));
        let due: Vec<_> = self
            .0
            .iter()
            .filter(|(_, failed_at)| waited_long_enough(**failed_at, now))
            .map(|(key, _)| key.clone())
            .collect();
        for key in &due {
            self.0.remove(key);
        }
        due
    }
}

/// An event in use, linked or staged, and whether that selection has its schedule.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InUse<'a> {
    pub(crate) event: &'a EventId,
    pub(crate) has_schedule: bool,
}

/// In use, held by `source`, and that piece still missing. The schedule is asked of the
/// selection, not of the store: picking an event again starts it without one, while the
/// store still holds the copy from the first time.
pub(crate) fn still_wanted(
    events: &EventStore,
    source: GameSource,
    in_use: &[Option<InUse>],
    event: &EventId,
    fetch: EventFetch,
) -> bool {
    let mut selections = in_use.iter().flatten().filter(|used| used.event == event);
    match fetch {
        EventFetch::Schedule => {
            events.owns(source, Some(event)) && selections.any(|used| !used.has_schedule)
        }
        EventFetch::Teams => {
            selections.next().is_some()
                && events
                    .get(source, event)
                    .is_some_and(|held| held.teams.is_none())
        }
    }
}

/// What the ACCESS TOKEN row knows about the key for the event shown.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TokenStatus {
    /// A check is on its way.
    #[default]
    Checking,
    /// The site accepted the key.
    Connected,
    /// The site answered with anything else, or no key is held.
    Rejected,
    /// The site could not be asked, so nothing is known about the key.
    NoConnection,
}

impl TokenStatus {
    /// Whether COURT and GAME are greyed out.
    pub(crate) fn locks_pickers(self) -> bool {
        self == Self::Rejected
    }
}

/// What the ACCESS TOKEN row says while the event list is awaited, or `None` once it is not.
/// The key is checked only after the list has arrived, so until then the row follows the
/// list, and it cannot be tapped.
pub(crate) fn token_row_before_the_list(
    events: &EventStore,
    source: GameSource,
) -> Option<TokenStatus> {
    events
        .awaiting_list(source)
        .then(|| match events.no_connection() {
            true => TokenStatus::NoConnection,
            false => TokenStatus::Checking,
        })
}

/// What a failed check of a held key says about that key.
pub(crate) fn token_status_after_error(e: Box<dyn std::error::Error>) -> TokenStatus {
    // A site that only redirects has answered, and not with a yes.
    if e.downcast_ref::<reqwest::Error>()
        .is_some_and(reqwest::Error::is_redirect)
    {
        return TokenStatus::Rejected;
    }
    match classify_error(e) {
        PortalCallError::Unreachable(_) | PortalCallError::NotSent(_) => TokenStatus::NoConnection,
        PortalCallError::Failed(_) => TokenStatus::Rejected,
    }
}

/// Whether to check the key again. Only while the operator is looking at "No Connection".
pub(crate) fn token_recheck_due(
    clock: RetryClock,
    status: TokenStatus,
    game_page_open: bool,
    now: Instant,
) -> bool {
    game_page_open && status == TokenStatus::NoConnection && clock.due(now)
}

#[cfg(test)]
mod test {
    use super::{
        EventFetch::{Schedule, Teams},
        GameSource::{Custom, Manual, Portal},
        TokenStatus::{Checking, Connected, NoConnection, Rejected},
        *,
    };
    use tokio::time::Duration;
    use uwh_common::uwhportal::schedule::{self, DateRange, Event};

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn event(partial: &str) -> Event {
        Event {
            id: EventId::from_partial(partial),
            name: format!("Event {partial}"),
            slug: String::new(),
            date_range: DateRange {
                start: time::OffsetDateTime::UNIX_EPOCH,
                end: time::OffsetDateTime::UNIX_EPOCH,
            },
            teams: None,
            schedule: None,
            courts: None,
        }
    }

    fn portal_store(partials: &[&str]) -> EventStore {
        let mut store = EventStore::default();
        store.set_portal_list(
            partials
                .iter()
                .map(|p| (EventId::from_partial(p), event(p)))
                .collect(),
            &[],
        );
        store
    }

    #[test]
    fn the_list_is_asked_for_again_fifteen_seconds_after_a_failure() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!event_list_retry_due(c, Portal, None, true, t + secs(14)));
        assert!(event_list_retry_due(c, Portal, None, true, t + secs(15)));
    }

    #[test]
    fn nothing_is_asked_while_a_request_is_in_flight() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        assert!(!event_list_retry_due(c, Portal, None, true, t + secs(60)));
        c.failed(t);
        c.issued();
        assert!(!event_list_retry_due(c, Portal, None, true, t + secs(60)));
    }

    #[test]
    fn looking_at_the_event_asks_at_once_unless_an_attempt_is_in_flight() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        assert!(!event_list_look_due(c, true)); // the launch attempt is in flight
        c.failed(t);
        assert!(event_list_look_due(c, true));
        assert!(!event_list_look_due(c, false));
        c.issued();
        assert!(!event_list_look_due(c, true));
    }

    #[test]
    fn a_site_that_answers_is_asked_at_once_for_what_is_missing() {
        // Starts well after `t` so that 15 seconds earlier is still a valid time.
        let t = Instant::now() + secs(60);
        let mut c = RetryClock::default();
        c.hurry(t);
        assert!(!c.due(t), "nothing was waiting");
        c.failed(t);
        assert!(!c.due(t + secs(1)));
        c.hurry(t + secs(1));
        assert!(c.due(t + secs(1)));

        let mut r = EventFetchRetries::default();
        let a = EventId::from_partial("evt-A");
        r.unreachable(a.clone(), Schedule, t);
        r.hurry(t + secs(1));
        assert_eq!(r.take_due(t + secs(1), |_, _| true), vec![(a, Schedule)]);
    }

    #[test]
    fn a_loaded_list_is_never_asked_for_again() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!event_list_retry_due(c, Portal, None, false, t + secs(60)));
    }

    #[test]
    fn only_the_portal_source_repeats() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!event_list_retry_due(c, Manual, None, true, t + secs(60)));
        assert!(!event_list_retry_due(c, Custom, None, true, t + secs(60)));
    }

    #[test]
    fn a_staged_portal_source_repeats() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(event_list_retry_due(
            c,
            Manual,
            Some(Portal),
            true,
            t + secs(60)
        ));
    }

    #[test]
    fn a_missing_schedule_is_asked_for_again_once() {
        let t = Instant::now();
        let a = EventId::from_partial("evt-A");
        let mut r = EventFetchRetries::default();
        r.unreachable(a.clone(), Schedule, t);
        assert!(r.take_due(t + secs(14), |_, _| true).is_empty());
        assert_eq!(
            r.take_due(t + secs(15), |_, _| true),
            vec![(a.clone(), Schedule)]
        );
        // In flight now.
        assert!(r.take_due(t + secs(60), |_, _| true).is_empty());
    }

    #[test]
    fn an_unwanted_fetch_is_forgotten() {
        let t = Instant::now();
        let mut r = EventFetchRetries::default();
        r.unreachable(EventId::from_partial("evt-A"), Schedule, t);
        assert!(r.take_due(t + secs(1), |_, _| false).is_empty());
        assert!(r.take_due(t + secs(60), |_, _| true).is_empty());
    }

    #[test]
    fn a_new_request_replaces_the_wait() {
        let t = Instant::now();
        let a = EventId::from_partial("evt-A");
        let mut r = EventFetchRetries::default();
        r.unreachable(a.clone(), Schedule, t);
        r.unreachable(a.clone(), Teams, t);
        r.issued(&a, Schedule);
        // Only the piece that was asked for; the other still waits.
        assert_eq!(r.take_due(t + secs(60), |_, _| true), vec![(a, Teams)]);
    }

    #[test]
    fn a_site_change_forgets_every_wait() {
        let t = Instant::now();
        let mut r = EventFetchRetries::default();
        r.unreachable(EventId::from_partial("evt-A"), Schedule, t);
        r.clear();
        assert!(r.take_due(t + secs(60), |_, _| true).is_empty());
    }

    /// An event in use whose selection has no schedule yet.
    fn bare(event: &EventId) -> Option<InUse<'_>> {
        Some(InUse {
            event,
            has_schedule: false,
        })
    }

    #[test]
    fn looking_at_another_event_keeps_the_linked_one_waiting() {
        let t = Instant::now();
        let store = portal_store(&["linked", "other"]);
        let linked = EventId::from_partial("linked");
        let other = EventId::from_partial("other");
        let mut r = EventFetchRetries::default();
        r.unreachable(linked.clone(), Teams, t);
        r.unreachable(other, Schedule, t);
        let due = r.take_due(t + secs(15), |event, fetch| {
            still_wanted(&store, Portal, &[bare(&linked), None], event, fetch)
        });
        assert_eq!(due, vec![(linked, Teams)]);
    }

    #[test]
    fn a_piece_is_wanted_until_it_has_loaded() {
        let mut store = portal_store(&["evt-A"]);
        let a = EventId::from_partial("evt-A");
        let used = |has_schedule| {
            [Some(InUse {
                event: &a,
                has_schedule,
            })]
        };
        assert!(still_wanted(&store, Portal, &used(false), &a, Schedule));
        assert!(!still_wanted(&store, Portal, &used(true), &a, Schedule));
        assert!(still_wanted(&store, Portal, &used(true), &a, Teams));
        store.get_mut(Portal, &a).unwrap().teams = Some(BTreeMap::new());
        assert!(!still_wanted(&store, Portal, &used(true), &a, Teams));
    }

    /// Picking an event again starts the selection without a schedule, while the store still
    /// holds the one from the first time.
    #[test]
    fn an_event_picked_again_still_wants_its_schedule() {
        let mut store = portal_store(&["evt-A"]);
        let a = EventId::from_partial("evt-A");
        store.get_mut(Portal, &a).unwrap().schedule = Some(schedule::Schedule {
            event_id: a.clone(),
            games: Default::default(),
            non_game_entries: vec![],
            groups: vec![],
            timing_rules: vec![],
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        });
        let linked = Some(InUse {
            event: &a,
            has_schedule: true,
        });
        assert!(still_wanted(
            &store,
            Portal,
            &[linked, bare(&a)],
            &a,
            Schedule
        ));
        assert!(!still_wanted(&store, Portal, &[linked, None], &a, Schedule));
    }

    #[test]
    fn only_a_linked_or_staged_event_is_wanted() {
        let store = portal_store(&["evt-A", "evt-B"]);
        let a = EventId::from_partial("evt-A");
        let b = EventId::from_partial("evt-B");
        assert!(still_wanted(
            &store,
            Portal,
            &[bare(&b), bare(&a)],
            &a,
            Teams
        ));
        assert!(!still_wanted(&store, Portal, &[bare(&b), None], &a, Teams));
        assert!(!still_wanted(&store, Portal, &[None, None], &a, Teams));
    }

    #[test]
    fn an_event_is_wanted_only_under_the_source_that_holds_it() {
        let mut store = portal_store(&["evt-A"]);
        store.adopt_custom(event("mine-1"));
        let a = EventId::from_partial("evt-A");
        let mine = EventId::from_partial("mine-1");
        assert!(!still_wanted(
            &store,
            Manual,
            &[bare(&a), None],
            &a,
            Schedule
        ));
        assert!(still_wanted(
            &store,
            Custom,
            &[bare(&mine), None],
            &mine,
            Schedule
        ));
        assert!(!still_wanted(
            &store,
            Portal,
            &[bare(&mine), None],
            &mine,
            Schedule
        ));
    }

    /// The error from asking for `url`. The timeout is for hosts that drop a connection to
    /// a closed port instead of refusing it. It is long so that a slow machine cannot run
    /// out of time on a site that does answer.
    async fn asking_fails(url: &str) -> Box<dyn std::error::Error> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        Box::new(client.get(url).send().await.unwrap_err())
    }

    /// Port 1 is never bound, so this fails without leaving the machine.
    const UNREACHABLE: &str = "http://127.0.0.1:1/";

    #[test]
    fn the_token_row_follows_a_missing_event_list() {
        let mut events = EventStore::default();
        assert_eq!(token_row_before_the_list(&events, Portal), Some(Checking));
        events.portal_unreachable();
        assert_eq!(
            token_row_before_the_list(&events, Portal),
            Some(NoConnection)
        );
        // A custom site has no list to wait for.
        assert_eq!(token_row_before_the_list(&events, Custom), None);
        events.set_portal_list(BTreeMap::new(), &[]);
        assert_eq!(token_row_before_the_list(&events, Portal), None);
    }

    #[test]
    fn only_a_rejection_locks_court_and_game() {
        assert!(Rejected.locks_pickers());
        for status in [Checking, Connected, NoConnection] {
            assert!(!status.locks_pickers(), "{status:?}");
        }
    }

    #[tokio::test]
    async fn a_site_that_could_not_be_reached_is_no_connection() {
        let e = asking_fails(UNREACHABLE).await;
        assert_eq!(token_status_after_error(e), NoConnection);
    }

    #[tokio::test]
    async fn a_request_that_was_never_sent_is_no_connection() {
        let e = asking_fails("localhost:9099").await;
        assert_eq!(token_status_after_error(e), NoConnection);
    }

    #[test]
    fn an_error_answer_is_a_rejection() {
        assert_eq!(token_status_after_error("401".into()), Rejected);
    }

    #[tokio::test]
    async fn a_site_that_only_redirects_is_a_rejection() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let site = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                let _ = socket.read(&mut request).await.unwrap();
                let reply = "HTTP/1.1 302 Found\r\nLocation: /\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let e = asking_fails(&url).await;
        site.abort();
        assert_eq!(token_status_after_error(e), Rejected);
    }

    #[test]
    fn the_row_is_rechecked_only_while_it_is_showing_no_connection() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!token_recheck_due(c, NoConnection, true, t + secs(14)));
        assert!(token_recheck_due(c, NoConnection, true, t + secs(15)));
        assert!(!token_recheck_due(c, NoConnection, false, t + secs(15)));
        for status in [Checking, Connected, Rejected] {
            assert!(!token_recheck_due(c, status, true, t + secs(15)));
        }
        c.issued();
        assert!(!token_recheck_due(c, NoConnection, true, t + secs(60)));
    }
}
