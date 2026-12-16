//! When to ask again for site data that could not be fetched.
//!
//! Pure by design, like `event_store`: no app state and no I/O, so the rules are
//! unit-testable while the `update()` loop that uses them is not.

use super::event_store::EventStore;
use crate::{config::GameSource, portal_manager::health::DEGRADED_CADENCE};
use std::collections::BTreeMap;
use tokio::time::Instant;
use uwh_common::uwhportal::schedule::EventId;

fn waited_long_enough(failed_at: Instant, now: Instant) -> bool {
    now.duration_since(failed_at) >= DEGRADED_CADENCE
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

    /// Whether the last attempt failed at least `DEGRADED_CADENCE` ago.
    pub(crate) fn due(&self, now: Instant) -> bool {
        self.0
            .is_some_and(|failed_at| waited_long_enough(failed_at, now))
    }
}

/// Whether to ask for the portal's event list again. Only while the portal is the
/// source, in use or staged in Settings, and only until a list has loaded.
pub(crate) fn event_list_retry_due(
    clock: RetryClock,
    committed: GameSource,
    staged: Option<GameSource>,
    list_loaded: bool,
    now: Instant,
) -> bool {
    let on_portal = committed == GameSource::Portal || staged == Some(GameSource::Portal);
    on_portal && !list_loaded && clock.due(now)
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

/// In use (linked or staged), held by `source`, and that piece still missing.
pub(crate) fn still_wanted(
    events: &EventStore,
    source: GameSource,
    linked: Option<&EventId>,
    staged: Option<&EventId>,
    event: &EventId,
    fetch: EventFetch,
) -> bool {
    let in_use = linked == Some(event) || staged == Some(event);
    in_use
        && events.get(source, event).is_some_and(|held| match fetch {
            EventFetch::Schedule => held.schedule.is_none(),
            EventFetch::Teams => held.teams.is_none(),
        })
}

#[cfg(test)]
mod test {
    use super::{
        EventFetch::{Schedule, Teams},
        GameSource::{Custom, Manual, Portal},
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
        );
        store
    }

    #[test]
    fn the_list_is_asked_for_again_fifteen_seconds_after_a_failure() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!event_list_retry_due(c, Portal, None, false, t + secs(14)));
        assert!(event_list_retry_due(c, Portal, None, false, t + secs(15)));
    }

    #[test]
    fn nothing_is_asked_while_a_request_is_in_flight() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        assert!(!event_list_retry_due(c, Portal, None, false, t + secs(60)));
        c.failed(t);
        c.issued();
        assert!(!event_list_retry_due(c, Portal, None, false, t + secs(60)));
    }

    #[test]
    fn a_loaded_list_is_never_asked_for_again() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!event_list_retry_due(c, Portal, None, true, t + secs(60)));
    }

    #[test]
    fn only_the_portal_source_repeats() {
        let t = Instant::now();
        let mut c = RetryClock::default();
        c.failed(t);
        assert!(!event_list_retry_due(c, Manual, None, false, t + secs(60)));
        assert!(!event_list_retry_due(c, Custom, None, false, t + secs(60)));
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
            false,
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
            still_wanted(&store, Portal, Some(&linked), None, event, fetch)
        });
        assert_eq!(due, vec![(linked, Teams)]);
    }

    #[test]
    fn a_piece_is_wanted_until_it_has_loaded() {
        let mut store = portal_store(&["evt-A"]);
        let a = EventId::from_partial("evt-A");
        let wanted =
            |store: &EventStore, fetch| still_wanted(store, Portal, Some(&a), None, &a, fetch);
        assert!(wanted(&store, Schedule));
        assert!(wanted(&store, Teams));

        store.get_mut(Portal, &a).unwrap().teams = Some(BTreeMap::new());
        assert!(wanted(&store, Schedule));
        assert!(!wanted(&store, Teams));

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
        assert!(!wanted(&store, Schedule));
    }

    #[test]
    fn only_a_linked_or_staged_event_is_wanted() {
        let store = portal_store(&["evt-A", "evt-B"]);
        let a = EventId::from_partial("evt-A");
        let b = EventId::from_partial("evt-B");
        assert!(still_wanted(&store, Portal, Some(&b), Some(&a), &a, Teams));
        assert!(!still_wanted(&store, Portal, Some(&b), None, &a, Teams));
        assert!(!still_wanted(&store, Portal, None, None, &a, Teams));
    }

    #[test]
    fn an_event_is_wanted_only_under_the_source_that_holds_it() {
        let mut store = portal_store(&["evt-A"]);
        store.adopt_custom(event("mine-1"));
        let a = EventId::from_partial("evt-A");
        let mine = EventId::from_partial("mine-1");
        assert!(!still_wanted(&store, Manual, Some(&a), None, &a, Schedule));
        assert!(still_wanted(
            &store,
            Custom,
            Some(&mine),
            None,
            &mine,
            Schedule
        ));
        assert!(!still_wanted(
            &store,
            Portal,
            Some(&mine),
            None,
            &mine,
            Schedule
        ));
    }
}
