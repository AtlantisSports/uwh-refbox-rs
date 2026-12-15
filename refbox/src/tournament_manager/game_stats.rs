use super::{
    BlackWhiteBundle, Color, Duration, GamePeriod, Infraction, InfractionDetails, Instant,
    OffsetDateTime, Penalty, PenaltyKind,
};
use serde::Serialize;
use std::cmp::Ordering;
use time::format_description::well_known::{Iso8601, iso8601};
use uwh_common::uwhportal::schedule::GameNumber;

const CONFIG: iso8601::EncodedConfig = iso8601::Config::DEFAULT
    .set_year_is_six_digits(false)
    .encode();
const FORMAT: Iso8601<CONFIG> = Iso8601::<CONFIG>;
time::serde::format_description!(iso8601_short_year, OffsetDateTime, FORMAT);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GameStats {
    game_number: GameNumber,
    start_timestamp: Option<OffsetDateTime>,
    end_timestamp: Option<OffsetDateTime>,
    events: Vec<Event>,
}

impl GameStats {
    pub(crate) fn new<S: ToString>(game_number: S) -> Self {
        Self {
            game_number: game_number.to_string(),
            start_timestamp: None,
            end_timestamp: None,
            events: Vec::new(),
        }
    }

    pub(crate) fn add_start_time(&mut self, now: Instant) {
        let timestamp = calculate_timestamp(now);
        self.start_timestamp = Some(timestamp);
    }

    pub(crate) fn add_end_time(&mut self, now: Instant) {
        let timestamp = calculate_timestamp(now);
        self.end_timestamp = Some(timestamp);
    }

    pub(crate) fn add_goal(
        &mut self,
        period: GamePeriod,
        time_left_in_period: Option<Duration>,
        color: Color,
        player_num: u8,
        instant: Instant,
    ) {
        let event = Event::Goal {
            player_cap_number: player_num,
            side: match color {
                Color::Black => "dark".to_string(),
                Color::White => "light".to_string(),
            },
            game_period: period,
            period_time: time_left_in_period.unwrap_or(Duration::ZERO).as_secs_f32(),
            occurred_on: calculate_timestamp(instant),
        };
        self.events.push(event);
    }

    /// Test-only view of the recorded goals in order: (cap number, side, period, period time).
    /// Deliberately returns public types so `Event` need not become visible outside this module.
    ///
    /// Note on the period time: `add_goal`'s parameter is named `time_left_in_period`, but in
    /// a sudden death without a maximum the clock counts UP, so what is recorded there is
    /// seconds *elapsed*. With a maximum it counts down, so it is the time left, as in every
    /// other period.
    #[cfg(test)]
    pub(crate) fn goals(&self) -> Vec<(u8, String, GamePeriod, f32)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                Event::Goal {
                    player_cap_number,
                    side,
                    game_period,
                    period_time,
                    ..
                } => Some((*player_cap_number, side.clone(), *game_period, *period_time)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn add_penalty(&mut self, penalty: &Penalty, color: Color) {
        self.push_distinct(penalty_event(penalty, color));
    }

    pub(crate) fn add_foul(&mut self, details: &InfractionDetails, color: Option<Color>) {
        let event = Event::Foul {
            player_cap_number: details.player_number,
            side: color.map(side_str),
            game_period: details.start_period,
            period_time: details.start_time.as_secs_f32(),
            occurred_on: calculate_timestamp(details.start_instant),
            called: details.infraction,
        };
        self.push_distinct(event);
    }

    /// Records `event`, first moving its `occurredOn` later until no recorded event with the same
    /// portal key (type, cap number, side) lies within a millisecond of it.
    ///
    /// The portal refuses the whole upload when two events match on that key and `occurredOn`.
    /// Items added in one APPLY on an overview page share one instant, so two numberless fouls
    /// for a team, two equal fouls, or two penalties for one player would otherwise reach it
    /// nanoseconds apart and may collide. A millisecond is far below anything shown or meant.
    fn push_distinct(&mut self, mut event: Event) {
        let one_ms = time::Duration::milliseconds(1);
        while let Some(clash) = self
            .events
            .iter()
            .filter(|e| portal_key(e) == portal_key(&event))
            .map(occurred_on)
            .find(|t| (*t - occurred_on(&event)).abs() < one_ms)
        {
            set_occurred_on(&mut event, clash + one_ms);
        }
        self.events.push(event);
    }

    pub(crate) fn as_json(&self) -> String {
        let mut events = self.events.clone();
        events.sort_unstable_by_key(|event| match event {
            Event::Goal { occurred_on, .. } => *occurred_on,
            Event::Penalty { occurred_on, .. } => *occurred_on,
            Event::Foul { occurred_on, .. } => *occurred_on,
        });
        serde_json::to_string(&events).unwrap()
    }

    /// The in-play list: every goal and every served penalty already recorded, plus each
    /// penalty still `running`, ordered by `occurredOn` as `as_json` orders them. Fouls are
    /// left out: they are end-of-game only.
    ///
    /// Only meaningful while a game is in play. `end_game` copies the running penalties into
    /// the record without clearing them, so between games they would be listed twice.
    pub(crate) fn running_list(&self, running: &BlackWhiteBundle<Vec<Penalty>>) -> RunningStats {
        let mut events: Vec<Event> = self
            .events
            .iter()
            .filter(|event| !matches!(event, Event::Foul { .. }))
            .cloned()
            .collect();
        for color in [Color::Black, Color::White] {
            events.extend(running[color].iter().map(|pen| penalty_event(pen, color)));
        }
        events.sort_by_key(|event| match event {
            Event::Goal { occurred_on, .. } => *occurred_on,
            Event::Penalty { occurred_on, .. } => *occurred_on,
            Event::Foul { occurred_on, .. } => *occurred_on,
        });

        // As in `as_json`: these events hold only strings, numbers, booleans and
        // timestamps, which serde_json always serialises, so neither call can fail.
        let body = serde_json::to_string(&events).unwrap();
        // The key is sorted by content, not by time: events from one instant get `occurredOn`s
        // that jitter against each other on every build, so their order in the body can swap.
        let mut without_times: Vec<String> = events
            .iter()
            .map(|event| {
                let mut value = serde_json::to_value(event).unwrap();
                if let serde_json::Value::Object(fields) = &mut value {
                    fields.remove("occurredOn");
                }
                value.to_string()
            })
            .collect();
        without_times.sort_unstable();
        let key = format!("[{}]", without_times.join(","));
        RunningStats { body, key }
    }
}

/// The running list of goals and penalties sent during play, and its change key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningStats {
    /// The PUT body: JSON array, ordered by occurredOn.
    pub body: String,
    /// The same list with every `occurredOn` removed, serialised in content order: equal keys =
    /// same list.
    ///
    /// `occurredOn` is left out because it is recomputed from the wall clock on every call,
    /// so the same list gives a slightly different body each time.
    pub key: String,
}

/// The one way a penalty becomes an event, shared by the final upload (`add_penalty`) and the
/// in-play list (`running_list`) so the two can never describe a penalty differently.
fn penalty_event(penalty: &Penalty, color: Color) -> Event {
    Event::Penalty {
        player_cap_number: penalty.player_number,
        side: match color {
            Color::Black => "dark".to_string(),
            Color::White => "light".to_string(),
        },
        game_period: penalty.start_period,
        period_time: penalty.start_time.as_secs_f32(),
        occurred_on: calculate_timestamp(penalty.start_instant),
        duration: match penalty.kind {
            PenaltyKind::TotalDismissal => None,
            // Cannot panic: `as_duration` is `None` only for `TotalDismissal`, matched above.
            _ => Some(penalty.kind.as_duration().unwrap().as_secs()),
        },
        is_total_dismissal: penalty.kind == PenaltyKind::TotalDismissal,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "$type")]
enum Event {
    #[serde(rename = "goal")]
    Goal {
        #[serde(rename = "playerCapNumber")]
        player_cap_number: u8,
        side: String,
        #[serde(rename = "gamePeriod")]
        game_period: GamePeriod,
        #[serde(rename = "periodTime")]
        period_time: f32,
        #[serde(with = "iso8601_short_year")]
        #[serde(rename = "occurredOn")]
        occurred_on: OffsetDateTime,
    },
    #[serde(rename = "penalty")]
    Penalty {
        #[serde(rename = "playerCapNumber")]
        player_cap_number: u8,
        side: String,
        #[serde(rename = "gamePeriod")]
        game_period: GamePeriod,
        #[serde(rename = "periodTime")]
        period_time: f32,
        #[serde(with = "iso8601_short_year")]
        #[serde(rename = "occurredOn")]
        occurred_on: OffsetDateTime,
        duration: Option<u64>,
        #[serde(rename = "isTotalDismissal")]
        is_total_dismissal: bool,
    },
    #[serde(rename = "foul")]
    Foul {
        #[serde(rename = "playerCapNumber")]
        player_cap_number: Option<u8>,
        side: Option<String>,
        #[serde(rename = "gamePeriod")]
        game_period: GamePeriod,
        #[serde(rename = "periodTime")]
        period_time: f32,
        #[serde(with = "iso8601_short_year")]
        #[serde(rename = "occurredOn")]
        occurred_on: OffsetDateTime,
        called: Infraction,
    },
}

/// The fields besides `occurredOn` the portal compares to call an event a duplicate: its type,
/// cap number and side.
fn portal_key(event: &Event) -> (&'static str, Option<u8>, Option<&str>) {
    match event {
        Event::Goal {
            player_cap_number,
            side,
            ..
        } => ("goal", Some(*player_cap_number), Some(side.as_str())),
        Event::Penalty {
            player_cap_number,
            side,
            ..
        } => ("penalty", Some(*player_cap_number), Some(side.as_str())),
        Event::Foul {
            player_cap_number,
            side,
            ..
        } => ("foul", *player_cap_number, side.as_deref()),
    }
}

fn occurred_on(event: &Event) -> OffsetDateTime {
    match event {
        Event::Goal { occurred_on, .. }
        | Event::Penalty { occurred_on, .. }
        | Event::Foul { occurred_on, .. } => *occurred_on,
    }
}

fn set_occurred_on(event: &mut Event, time: OffsetDateTime) {
    match event {
        Event::Goal { occurred_on, .. }
        | Event::Penalty { occurred_on, .. }
        | Event::Foul { occurred_on, .. } => *occurred_on = time,
    }
}

fn calculate_timestamp(instant: Instant) -> OffsetDateTime {
    let now = Instant::now();
    let mut timestamp = OffsetDateTime::now_utc();

    match instant.cmp(&now) {
        Ordering::Equal => {}
        Ordering::Less => {
            let duration = now - instant;
            timestamp -= duration;
        }
        Ordering::Greater => {
            let duration = instant - now;
            timestamp += duration;
        }
    }
    timestamp
}

fn side_str(color: Color) -> String {
    match color {
        Color::Black => "dark".to_string(),
        Color::White => "light".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details(player: Option<u8>, infraction: Infraction) -> InfractionDetails {
        InfractionDetails {
            player_number: player,
            start_period: GamePeriod::FirstHalf,
            start_time: Duration::from_secs(880),
            start_instant: Instant::now(),
            infraction,
        }
    }

    fn events_of(stats: &GameStats) -> Vec<serde_json::Value> {
        serde_json::from_str(&stats.as_json()).unwrap()
    }

    #[test]
    fn foul_events_serialize_with_type_side_player_and_called() {
        let mut stats = GameStats::new("1");
        // Player foul against White.
        stats.add_foul(
            &details(Some(7), Infraction::Obstruction),
            Some(Color::White),
        );
        // Team-level, neither-side foul ("both at fault"), no player.
        stats.add_foul(&details(None, Infraction::DelayOfGame), None);

        let events = events_of(&stats);
        let fouls: Vec<&serde_json::Value> =
            events.iter().filter(|e| e["$type"] == "foul").collect();
        assert_eq!(fouls.len(), 2);

        let white = fouls.iter().find(|e| e["side"] == "light").unwrap();
        assert_eq!(white["playerCapNumber"], 7);
        assert_eq!(white["called"], "Obstruction");
        assert_eq!(white["gamePeriod"], "FirstHalf");

        let neither = fouls.iter().find(|e| e["side"].is_null()).unwrap();
        assert!(neither["playerCapNumber"].is_null());
        assert_eq!(neither["called"], "DelayOfGame");
    }

    /// The portal refuses a whole upload when two of its events share type, cap number, side and
    /// `occurredOn`. Fouls (and penalties) added in one APPLY on an overview page share one
    /// instant, so two numberless fouls for a team, two equal fouls, or two penalties for one
    /// player must still reach the end-of-game upload at least a millisecond apart.
    #[test]
    fn events_alike_from_one_instant_get_distinct_occurred_on() {
        let now = Instant::now();
        let foul = |player| InfractionDetails {
            player_number: player,
            start_period: GamePeriod::FirstHalf,
            start_time: Duration::from_secs(880),
            start_instant: now,
            infraction: Infraction::FreeArm,
        };
        let penalty = Penalty {
            kind: PenaltyKind::OneMinute,
            player_number: 4,
            start_period: GamePeriod::FirstHalf,
            start_time: Duration::from_secs(880),
            start_instant: now,
            infraction: Infraction::FreeArm,
        };

        let mut stats = GameStats::new("1");
        stats.add_foul(&foul(None), Some(Color::Black));
        stats.add_foul(&foul(None), Some(Color::Black));
        stats.add_foul(&foul(None), Some(Color::Black));
        stats.add_foul(&foul(None), None);
        stats.add_foul(&foul(None), None);
        stats.add_penalty(&penalty, Color::White);
        stats.add_penalty(&penalty, Color::White);

        let one_ms = time::Duration::milliseconds(1);
        for (i, a) in stats.events.iter().enumerate() {
            for b in &stats.events[i + 1..] {
                if portal_key(a) == portal_key(b) {
                    let gap = (occurred_on(a) - occurred_on(b)).abs();
                    assert!(gap >= one_ms, "{a:?} and {b:?} are only {gap} apart");
                }
            }
        }
    }

    /// On fixed times, free of clock jitter: each further alike event moves 1 ms past the last,
    /// and an event that differs in any key field keeps its own time.
    #[test]
    fn push_distinct_steps_alike_events_one_ms_and_leaves_others() {
        let t = OffsetDateTime::UNIX_EPOCH;
        let one_ms = time::Duration::milliseconds(1);
        let foul = |side: Option<&str>| Event::Foul {
            player_cap_number: None,
            side: side.map(str::to_string),
            game_period: GamePeriod::FirstHalf,
            period_time: 880.0,
            occurred_on: t,
            called: Infraction::FreeArm,
        };

        let mut stats = GameStats::new("1");
        stats.push_distinct(foul(Some("dark")));
        stats.push_distinct(foul(Some("dark")));
        stats.push_distinct(foul(Some("dark")));
        stats.push_distinct(foul(Some("light")));
        stats.push_distinct(foul(None));

        let times: Vec<OffsetDateTime> = stats.events.iter().map(occurred_on).collect();
        assert_eq!(times, vec![t, t + one_ms, t + one_ms * 2, t, t]);
    }

    /// Two events from one instant get `occurredOn`s that jitter against each other from build
    /// to build, so their order in the body can swap. The key must not change when it does.
    #[test]
    fn running_list_key_ignores_event_order() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let goals = |white_at, black_at| {
            let mut stats = GameStats::new("1");
            stats.add_goal(GamePeriod::FirstHalf, None, Color::White, 3, white_at);
            stats.add_goal(GamePeriod::FirstHalf, None, Color::Black, 5, black_at);
            stats.running_list(&BlackWhiteBundle::default())
        };
        let white_first = goals(now, later);
        let black_first = goals(later, now);
        assert_ne!(white_first.body, black_first.body, "the bodies are ordered");
        assert_eq!(white_first.key, black_first.key);
    }

    #[test]
    fn a_three_minute_penalty_is_sent_as_180_seconds() {
        let penalty = Penalty {
            kind: PenaltyKind::ThreeMinute,
            player_number: 4,
            start_period: GamePeriod::FirstHalf,
            start_time: Duration::from_secs(300),
            start_instant: Instant::now(),
            infraction: Infraction::Unknown,
        };
        let event = serde_json::to_value(penalty_event(&penalty, Color::Black)).unwrap();
        assert_eq!(event["duration"], serde_json::json!(180));
        assert_eq!(event["isTotalDismissal"], serde_json::json!(false));
    }
}
