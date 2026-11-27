use crate::config::Game as GameConfig;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, time::Duration};
use time::{
    OffsetDateTime,
    format_description::well_known::{
        Iso8601,
        iso8601::{self, EncodedConfig, TimePrecision},
    },
};

const CONFIG: EncodedConfig = iso8601::Config::DEFAULT
    .set_year_is_six_digits(false)
    .set_time_precision(TimePrecision::Second {
        decimal_digits: None,
    })
    .encode();
pub const FORMAT: Iso8601<CONFIG> = Iso8601::<CONFIG>;
time::serde::format_description!(iso8601_4dig_year_no_subsecs, OffsetDateTime, FORMAT);

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NonGameEntry {
    #[serde(with = "iso8601_4dig_year_no_subsecs", rename = "startsOn")]
    pub start_time: OffsetDateTime,
    #[serde(with = "iso8601_4dig_year_no_subsecs::option", rename = "endsOn")]
    pub end_time: Option<OffsetDateTime>,
    pub court: Option<String>,
    pub title: String,
    pub description: Option<String>,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord, Hash)]
pub struct ScheduledTeam {
    #[serde(rename = "teamId")]
    team_id: Option<TeamId>,
    #[serde(rename = "pendingAssignmentName")]
    pending_assignment_name: Option<String>,
    #[serde(rename = "resultOf")]
    result_of: Option<ResultOf>,
    #[serde(rename = "seededBy")]
    seeded_by: Option<SeededBy>,
}

impl fmt::Display for ScheduledTeam {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(id) = &self.team_id {
            write!(f, "Team with ID {}", id.full())
        } else if let Some(name) = &self.pending_assignment_name {
            write!(f, "Pending Assignment {}", name)
        } else if let Some(result_of) = &self.result_of {
            match result_of {
                ResultOf::Winner { game_number } => write!(f, "Winner of game {}", game_number),
                ResultOf::Loser { game_number } => write!(f, "Loser of game {}", game_number),
            }
        } else if let Some(seeded_by) = &self.seeded_by {
            let group_name = seeded_by.group.as_deref().unwrap_or("Unknown");
            write!(f, "Group {} Seed {}", group_name, seeded_by.number)
        } else {
            write!(f, "Unknown team")
        }
    }
}

impl ScheduledTeam {
    pub fn new_team_id(id: TeamId) -> Self {
        Self {
            team_id: Some(id),
            pending_assignment_name: None,
            result_of: None,
            seeded_by: None,
        }
    }

    pub fn new_pending_assignment_name<S: ToString>(name: S) -> Self {
        Self {
            team_id: None,
            pending_assignment_name: Some(name.to_string()),
            result_of: None,
            seeded_by: None,
        }
    }

    pub fn new_winner_of<S: ToString>(game_number: S) -> Self {
        Self {
            team_id: None,
            pending_assignment_name: None,
            result_of: Some(ResultOf::Winner {
                game_number: game_number.to_string(),
            }),
            seeded_by: None,
        }
    }

    pub fn new_loser_of<S: ToString>(game_number: S) -> Self {
        Self {
            team_id: None,
            pending_assignment_name: None,
            result_of: Some(ResultOf::Loser {
                game_number: game_number.to_string(),
            }),
            seeded_by: None,
        }
    }

    pub fn new_seeded_by<S: ToString>(seed: u32, group: S) -> Self {
        Self {
            team_id: None,
            pending_assignment_name: None,
            result_of: None,
            seeded_by: Some(SeededBy {
                number: seed,
                group: Some(group.to_string()),
            }),
        }
    }

    pub fn assigned(&self) -> Option<&TeamId> {
        self.team_id.as_ref()
    }

    pub fn pending(&self) -> Option<&str> {
        if self.team_id.is_none() {
            self.pending_assignment_name.as_deref()
        } else {
            None
        }
    }

    pub fn result_of(&self) -> Option<&ResultOf> {
        if self.team_id.is_none() {
            self.result_of.as_ref()
        } else {
            None
        }
    }

    pub fn seeded_by(&self) -> Option<&SeededBy> {
        if self.team_id.is_none() {
            self.seeded_by.as_ref()
        } else {
            None
        }
    }

    pub fn seeded_by_mut(&mut self) -> Option<&mut SeededBy> {
        if self.team_id.is_none() {
            self.seeded_by.as_mut()
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord, Hash)]
#[serde(tag = "type")]
pub enum ResultOf {
    Winner {
        #[serde(rename = "gameNumber")]
        game_number: GameNumber,
    },
    Loser {
        #[serde(rename = "gameNumber")]
        game_number: GameNumber,
    },
}

impl ResultOf {
    pub fn game_number(&self) -> &GameNumber {
        match self {
            ResultOf::Winner { game_number } => game_number,
            ResultOf::Loser { game_number } => game_number,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord, Hash)]
pub struct SeededBy {
    pub number: u32,
    #[serde(
        with = "option_item_name",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub group: Option<String>,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalPlacingSource {
    #[serde(rename = "resultOf")]
    pub result_of: Option<ResultOf>,
    #[serde(rename = "seededBy")]
    pub seeded_by: Option<SeededBy>,
}

pub type GameNumber = String;

/// Reference to a group by name. The portal resolves the server-side identifier
/// from `name` server-side (`IReferenceWithNameAsPrimaryKey.TryFillIdentifier`),
/// so clients only need to provide the group's name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReference {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefereeAssignment {
    pub role: String,
    #[serde(rename = "userId")]
    pub user_id: Option<String>,
    /// Team id when the official is assigned by team (then `user_id` is `None`).
    /// Full RavenDB id form, e.g. `"teams/10753-A"`. Omitted from output when `None`.
    #[serde(rename = "teamId", skip_serializing_if = "Option::is_none")]
    pub team_id: Option<TeamId>,
    /// Human-readable display name, resolved from the portal after fetching.
    /// Not present in the portal JSON; populated locally via name-map lookup.
    #[serde(skip)]
    pub display_name: Option<String>,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub number: GameNumber,
    pub dark: ScheduledTeam,
    pub light: ScheduledTeam,
    /// The second team on the dark side of a pod game. `None` on non-pod games
    /// and from a Portal that predates this field.
    #[serde(default, rename = "darkPartner")]
    pub dark_partner: Option<ScheduledTeam>,
    /// The second team on the light side of a pod game. `None` on non-pod games
    /// and from a Portal that predates this field.
    #[serde(default, rename = "lightPartner")]
    pub light_partner: Option<ScheduledTeam>,
    #[serde(with = "iso8601_4dig_year_no_subsecs", rename = "startsOn")]
    pub start_time: OffsetDateTime,
    pub court: String,
    #[serde(with = "item_name", rename = "timingRule")]
    pub timing_rule: String,
    #[serde(rename = "refereeAssignments")]
    pub referee_assignments: Option<Vec<RefereeAssignment>>,
    pub description: Option<String>,
    /// The game's result as the portal records it. `None` from a portal that
    /// predates the field, or for a game with nothing recorded yet. Only the
    /// `forfeit` marks are read by the refbox (see [`Game::skip_reason`]).
    #[serde(default)]
    pub score: Option<GameScore>,
    /// Set by the portal when the game will not be played (for example both
    /// teams withdrew). Any value, including one this build does not know,
    /// means the game is skipped; `None` means it is to be played.
    #[serde(default, rename = "notPlayed")]
    pub not_played: Option<String>,
}

/// A game's recorded result. Either side may be absent or `null`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameScore {
    #[serde(default)]
    pub dark: Option<GameScoreSide>,
    #[serde(default)]
    pub light: Option<GameScoreSide>,
}

/// One side of a recorded result: its goal count, if any, and whether that
/// team forfeited the game.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameScoreSide {
    #[serde(default)]
    pub value: Option<i32>,
    #[serde(default)]
    pub forfeit: bool,
}

/// Why the refbox passes over a scheduled game instead of running it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// One side (or both) forfeited.
    Forfeited,
    /// The portal marked the game as not played.
    NotPlayed,
}

impl Game {
    /// Whether the refbox should skip this game, and why. A not-played mark
    /// wins over a forfeit; a game with neither is played (`None`).
    pub fn skip_reason(&self) -> Option<SkipReason> {
        if self.not_played.is_some() {
            return Some(SkipReason::NotPlayed);
        }
        let forfeited = self.score.as_ref().is_some_and(|score| {
            [&score.dark, &score.light]
                .into_iter()
                .flatten()
                .any(|side| side.forfeit)
        });
        if forfeited {
            Some(SkipReason::Forfeited)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingRule {
    pub name: String,
    #[serde(rename = "teamTimeoutCount")]
    pub team_timeout_count: u16,
    #[serde(rename = "teamTimeoutsCountedPerHalf")]
    pub team_timeouts_counted_per_half: bool,
    #[serde(rename = "overtimeAllowed")]
    pub overtime_allowed: bool,
    #[serde(rename = "suddenDeathAllowed")]
    pub sudden_death_allowed: bool,
    /// One playing period and no half-time break. Replaces the former
    /// convention where a zero `halfTimeDuration` carried this meaning: a mode
    /// belongs in a flag, not in a magic value. `half_time_duration` still
    /// carries a real, unused number when this is set — exactly as
    /// `ot_half_play_duration` does when `overtime_allowed` is false.
    ///
    /// `default` so a rule from a Portal predating the field reads as two
    /// halves, which is correct: no current event is a single-period game.
    #[serde(default, rename = "singlePeriod")]
    pub single_period: bool,
    #[serde(default, rename = "last2minStopTime")]
    pub last_2_min_stop_time: bool,
    #[serde(with = "secs_only_duration", rename = "halfPlayDuration")]
    pub half_play_duration: Duration,
    #[serde(with = "secs_only_duration", rename = "halfTimeDuration")]
    pub half_time_duration: Duration,
    #[serde(with = "secs_only_duration", rename = "teamTimeoutDuration")]
    pub team_timeout_duration: Duration,
    #[serde(with = "secs_only_duration", rename = "overtimeHalfPlayDuration")]
    pub ot_half_play_duration: Duration,
    #[serde(with = "secs_only_duration", rename = "overtimeHalfTimeDuration")]
    pub ot_half_time_duration: Duration,
    #[serde(with = "secs_only_duration", rename = "preOvertimeBreak")]
    pub pre_overtime_break: Duration,
    #[serde(with = "secs_only_duration", rename = "preSuddenDeathDuration")]
    pub pre_sudden_death_duration: Duration,
    #[serde(with = "secs_only_duration", rename = "minimumBreak")]
    pub minimum_break: Duration,
    #[serde(
        default,
        rename = "gameBlock",
        skip_serializing_if = "Option::is_none",
        with = "secs_only_duration::option"
    )]
    pub game_block: Option<Duration>,
    #[serde(
        default,
        rename = "suddenDeathMaxDuration",
        skip_serializing_if = "Option::is_none",
        with = "secs_only_duration::option"
    )]
    pub sudden_death_max_duration: Option<Duration>,
}

#[allow(clippy::from_over_into)]
impl Into<GameConfig> for TimingRule {
    fn into(self) -> GameConfig {
        let TimingRule {
            name: _,
            team_timeout_count,
            team_timeouts_counted_per_half,
            overtime_allowed,
            sudden_death_allowed,
            single_period,
            // Discarded on purpose, and this is NOT a bug to fix by wiring it
            // to the clock. The setting is carried for DISPLAY only: the
            // game-info screen shows it so the operator can see the rule
            // before a game, while the clock's actual stop-time behaviour
            // lives in the tournament manager and is deliberately not coupled
            // to this field. Weighed and accepted in
            // `docs/decisions/022-referee-names-display.md`, because the
            // operator confirmed the value is always Yes/No in practice and
            // the display is useful for game preparation.
            //
            // Connecting it here would silently change stop-clock timing at a
            // tournament and overturn that decision.
            last_2_min_stop_time: _,
            half_play_duration,
            half_time_duration,
            team_timeout_duration,
            ot_half_play_duration,
            ot_half_time_duration,
            pre_overtime_break,
            pre_sudden_death_duration,
            minimum_break,
            game_block,
            sudden_death_max_duration,
        } = self;

        let GameConfig {
            penalty_shot_duration,
            nominal_break,
            post_game_duration,
            ..
        } = Default::default();

        GameConfig {
            num_team_timeouts_allowed: team_timeout_count,
            timeouts_counted_per_half: team_timeouts_counted_per_half,
            overtime_allowed,
            sudden_death_allowed,
            single_half: single_period,
            half_play_duration,
            half_time_duration,
            team_timeout_duration,
            penalty_shot_duration,
            ot_half_play_duration,
            ot_half_time_duration,
            pre_overtime_break,
            pre_sudden_death_duration,
            post_game_duration,
            nominal_break,
            minimum_break,
            game_block: game_block.unwrap_or_else(|| {
                // No portal-sent Game Block: derive from this rule's play durations
                // plus the schedule's own minimum break (the gap the portal packs
                // games at). This matches schedule-processor's slot math. Using the
                // refbox default nominal_break here was the bug: the portal never
                // sends nominal_break, so it injected a 15-min default gap.
                let regulation = if single_period {
                    half_play_duration
                } else {
                    2 * half_play_duration + half_time_duration
                };
                regulation + minimum_break
            }),
            sudden_death_max: sudden_death_max_duration,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupType {
    Division,
    Pod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlideDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum StandingsCalculation {
    Standard,
    SwapIfUpset {
        #[serde(rename = "startingRanks")]
        starting_ranks: Vec<ScheduledTeam>,
    },
    SlideIfUpset {
        #[serde(rename = "startingRanks")]
        starting_ranks: Vec<ScheduledTeam>,
        #[serde(rename = "slideDirection")]
        slide_direction: SlideDirection,
    },
    Exclusion {
        #[serde(rename = "startingRanks")]
        starting_ranks: Vec<ScheduledTeam>,
        #[serde(rename = "excludedTeams")]
        excluded_teams: Vec<ScheduledTeam>,
    },
}

mod option_standings_calculation {
    use super::{ScheduledTeam, SlideDirection, StandingsCalculation};
    use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeStruct};

    pub fn serialize<S>(
        value: &Option<StandingsCalculation>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(standings_calculation) => standings_calculation.serialize(serializer),
            None => {
                let mut state = serializer.serialize_struct("StandingsCalculation", 1)?;
                state.serialize_field("type", "None")?;
                state.end()
            }
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<StandingsCalculation>, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "type")]
        enum StandingsCalculationHelper {
            Standard,
            SwapIfUpset {
                #[serde(rename = "startingRanks")]
                starting_ranks: Vec<ScheduledTeam>,
            },
            SlideIfUpset {
                #[serde(rename = "startingRanks")]
                starting_ranks: Vec<ScheduledTeam>,
                #[serde(rename = "slideDirection")]
                slide_direction: SlideDirection,
            },
            Exclusion {
                #[serde(rename = "startingRanks")]
                starting_ranks: Vec<ScheduledTeam>,
                #[serde(rename = "excludedTeams")]
                excluded_teams: Vec<ScheduledTeam>,
            },
            #[serde(rename = "None")]
            None,
        }

        let helper = StandingsCalculationHelper::deserialize(deserializer)?;
        Ok(match helper {
            StandingsCalculationHelper::Standard => Some(StandingsCalculation::Standard),
            StandingsCalculationHelper::SwapIfUpset { starting_ranks } => {
                Some(StandingsCalculation::SwapIfUpset { starting_ranks })
            }
            StandingsCalculationHelper::SlideIfUpset {
                starting_ranks,
                slide_direction,
            } => Some(StandingsCalculation::SlideIfUpset {
                starting_ranks,
                slide_direction,
            }),
            StandingsCalculationHelper::Exclusion {
                starting_ranks,
                excluded_teams,
            } => Some(StandingsCalculation::Exclusion {
                starting_ranks,
                excluded_teams,
            }),
            StandingsCalculationHelper::None => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum FinalResults {
    Standings,
    ListOfGames {
        #[serde(rename = "listOfGames")]
        list_of_games: Vec<ResultOf>,
    },
    ListOfPlacements {
        #[serde(rename = "listOfPlacements")]
        list_of_placements: Vec<FinalPlacingSource>,
    },
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(rename = "shortName")]
    pub short_name: String,
    #[serde(rename = "type")]
    pub group_type: Option<GroupType>,
    #[serde(rename = "gameNumbers")]
    pub game_numbers: Vec<GameNumber>,
    #[serde(rename = "standingsCalculation", with = "option_standings_calculation")]
    pub standings_calculation: Option<StandingsCalculation>,
    #[serde(rename = "finalResultsCalculation")]
    pub final_results: Option<FinalResults>,
}

pub type GameList = IndexMap<GameNumber, Game>;

/// Basic team info for team referee assignments
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRefInfo {
    #[serde(default)]
    pub id: Option<TeamId>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Team referee assignment — which team provides referees for a role
#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRefAssignment {
    #[serde(default)]
    pub team: Option<TeamRefInfo>,
}

/// Per-game team referee assignments (used when teams fill referee roles)
#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameReferees {
    #[serde(default, rename = "timeOrScoreKeeper")]
    pub time_or_score_keeper: Option<TeamRefAssignment>,
    #[serde(default, rename = "timeOrScoreHelper")]
    pub time_or_score_helper: Option<TeamRefAssignment>,
    #[serde(default)]
    pub referees: Option<TeamRefAssignment>,
}

pub type RefereesByGameNumber = IndexMap<GameNumber, GameReferees>;

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(rename = "eventId")]
    pub event_id: EventId,
    pub games: GameList,
    #[serde(rename = "nonGameEntries")]
    pub non_game_entries: Vec<NonGameEntry>,
    pub groups: Vec<Group>,
    #[serde(rename = "timingRules")]
    pub timing_rules: Vec<TimingRule>,
    #[serde(rename = "standingsOrder")]
    pub standings_order: Option<Vec<GroupReference>>,
    #[serde(rename = "finalResultsOrder")]
    pub final_results_order: Option<Vec<GroupReference>>,
    #[serde(default, rename = "refereesByGameNumber")]
    pub referees_by_game_number: Option<RefereesByGameNumber>,
}

impl Schedule {
    pub fn get_game_and_timing(
        &self,
        game_number: &GameNumber,
    ) -> (Option<&Game>, Option<&TimingRule>) {
        let game = self.games.get(game_number);
        let timing_rule =
            game.and_then(|g| self.timing_rules.iter().find(|tr| tr.name == g.timing_rule));
        (game, timing_rule)
    }

    pub fn get_game_timing(&self, game_number: &GameNumber) -> Option<&TimingRule> {
        self.games
            .get(game_number)
            .and_then(|g| self.timing_rules.iter().find(|tr| tr.name == g.timing_rule))
    }

    /// The next playable game on `court` after `after`, by scheduled start time.
    /// Games on other courts are ignored, as are games starting at or before
    /// `after` and games the portal marked as skipped (see [`Game::skip_reason`]).
    ///
    /// `None` means this court has no further playable games. Callers must treat
    /// that as "this court's schedule is finished" and never fall back to guessing
    /// a game number — on a multi-court event the next number belongs to another
    /// court.
    pub fn next_playable_game_on_court(&self, court: &str, after: OffsetDateTime) -> Option<&Game> {
        self.games
            .values()
            .filter(|game| game.court == court)
            .filter(|game| game.start_time > after)
            .filter(|game| game.skip_reason().is_none())
            .min_by_key(|game| game.start_time)
    }

    /// The skipped games on `court` starting strictly between `after` and
    /// `before`, in start-time order.
    pub fn skipped_games_on_court_between(
        &self,
        court: &str,
        after: OffsetDateTime,
        before: OffsetDateTime,
    ) -> Vec<&Game> {
        let mut skipped: Vec<&Game> = self
            .games
            .values()
            .filter(|game| game.court == court)
            .filter(|game| game.start_time > after && game.start_time < before)
            .filter(|game| game.skip_reason().is_some())
            .collect();
        skipped.sort_by_key(|game| game.start_time);
        skipped
    }
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendableSchedule {
    games: Vec<Game>,
    #[serde(rename = "nonGameEntries")]
    pub non_game_entries: Vec<NonGameEntry>,
    pub groups: Vec<Group>,
    #[serde(rename = "timingRules")]
    pub timing_rules: Vec<TimingRule>,
    #[serde(rename = "standingsOrder")]
    pub standings_order: Option<Vec<GroupReference>>,
    #[serde(rename = "finalResultsOrder")]
    pub final_results_order: Option<Vec<GroupReference>>,
}

impl From<Schedule> for SendableSchedule {
    fn from(schedule: Schedule) -> Self {
        SendableSchedule {
            games: schedule.games.into_values().collect(),
            non_game_entries: schedule.non_game_entries,
            groups: schedule.groups,
            timing_rules: schedule.timing_rules,
            standings_order: schedule.standings_order,
            final_results_order: schedule.final_results_order,
        }
    }
}

impl From<(SendableSchedule, EventId)> for Schedule {
    fn from((sendable, event_id): (SendableSchedule, EventId)) -> Self {
        let games = sendable
            .games
            .into_iter()
            // g.number is the map key; clone before g moves into the value position
            .map(|g| (g.number.clone(), g))
            .collect();
        Schedule {
            event_id,
            games,
            non_game_entries: sendable.non_game_entries,
            groups: sendable.groups,
            timing_rules: sendable.timing_rules,
            standings_order: sendable.standings_order,
            final_results_order: sendable.final_results_order,
            // SendableSchedule carries no referee data — see
            // roundtrip_drops_referee_assignments_by_design.
            referees_by_game_number: None,
        }
    }
}

/// Also used by `crate::config` for its optional durations, so the two cannot drift.
pub(crate) mod secs_only_duration {
    use serde::{self, Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub fn serialize<S>(dur: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(dur.as_secs())
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Duration::from_secs(u64::deserialize(deserializer)?))
    }

    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};
        use std::time::Duration;

        pub fn serialize<S>(dur: &Option<Duration>, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match dur {
                Some(d) => serializer.serialize_u64(d.as_secs()),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Duration>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(Option::<u64>::deserialize(deserializer)?.map(Duration::from_secs))
        }
    }
}

mod item_name {
    use serde::{self, Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(name: &str, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::Serialize;
        #[derive(Serialize)]
        struct ItemName<'a> {
            name: &'a str,
        }

        ItemName { name }.serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<String, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        struct ItemName {
            name: String,
        }

        let item_name = ItemName::deserialize(deserializer)?;
        Ok(item_name.name)
    }
}

mod option_item_name {
    use serde::{self, Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(name: &Option<String>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::Serialize;
        match name {
            Some(n) => {
                #[derive(Serialize)]
                struct ItemName<'a> {
                    name: &'a str,
                }
                ItemName { name: n }.serialize(serializer)
            }
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        struct ItemName {
            name: String,
        }

        let item_name = Option::<ItemName>::deserialize(deserializer)?;
        Ok(item_name.map(|i| i.name))
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, PartialOrd, Ord)]
pub struct EventId(String);

impl core::fmt::Debug for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        <String as core::fmt::Debug>::fmt(&self.0, f)
    }
}

impl<'de> Deserialize<'de> for EventId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        EventId::from_full(s).map_err(serde::de::Error::custom)
    }
}

impl EventId {
    pub fn from_full<S: ToString>(full_id: S) -> Result<Self, &'static str> {
        let full_id = full_id.to_string();
        if full_id.starts_with("events/") && full_id.len() >= "events/".len() + 3 {
            Ok(Self(full_id))
        } else {
            Err("Invalid format for full_id. It should start with 'events/'")
        }
    }

    pub fn from_partial<S: ToString>(id: S) -> Self {
        Self(format!("events/{}", id.to_string()))
    }

    pub fn partial(&self) -> &str {
        self.0.strip_prefix("events/").unwrap_or(&self.0)
    }

    pub fn full(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Event ID {}", self.0)
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, PartialOrd, Ord, Hash)]
pub struct TeamId(String);

impl core::fmt::Debug for TeamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        <String as core::fmt::Debug>::fmt(&self.0, f)
    }
}

impl<'de> Deserialize<'de> for TeamId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        TeamId::from_full(s).map_err(serde::de::Error::custom)
    }
}

impl TeamId {
    pub fn from_full<S: ToString>(full_id: S) -> Result<Self, &'static str> {
        let full_id = full_id.to_string();
        if full_id.starts_with("teams/") && full_id.len() >= "teams/".len() + 3 {
            Ok(Self(full_id))
        } else {
            Err("Invalid format for full_id. It should start with 'teams/'")
        }
    }

    pub fn from_partial<S: ToString>(id: S) -> Self {
        Self(format!("teams/{}", id.to_string()))
    }

    pub fn partial(&self) -> &str {
        self.0.strip_prefix("teams/").unwrap_or(&self.0)
    }

    pub fn full(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TeamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Team ID {}", self.0)
    }
}

pub type TeamList = BTreeMap<TeamId, String>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DateRange {
    #[serde(with = "iso8601_4dig_year_no_subsecs", rename = "startsOn")]
    pub start: OffsetDateTime,
    #[serde(with = "iso8601_4dig_year_no_subsecs", rename = "endsOn")]
    pub end: OffsetDateTime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub name: String,
    pub slug: String,
    #[serde(rename = "dateRange")]
    pub date_range: DateRange,
    pub teams: Option<TeamList>,
    pub schedule: Option<Schedule>,
    pub courts: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::{Cred, Error, FetchOptions, RemoteCallbacks, Repository};
    use std::{env, fs::File, io::BufReader, path::Path};
    use time::macros::datetime;

    const SCHEDULE_JSON_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/resources/uwhportal_postman_schedule_example.json"
    );

    #[test]
    fn referees_by_game_number_deserializes() {
        // `id` left null so the test is independent of TeamId's "teams/…" full-id
        // format (that format is exercised by TeamId's own tests and verified live).
        let json = r#"{
            "1": {
                "timeOrScoreKeeper": {"team": {"id": null, "name": "Team Alpha"}},
                "referees": {"team": {"id": null, "name": "Team Bravo"}}
            }
        }"#;
        let map: RefereesByGameNumber = serde_json::from_str(json).unwrap();
        let g1 = map.get("1").expect("game 1 present");
        assert_eq!(
            g1.time_or_score_keeper
                .as_ref()
                .and_then(|a| a.team.as_ref())
                .and_then(|t| t.name.as_deref()),
            Some("Team Alpha")
        );
        assert!(g1.time_or_score_helper.is_none());
    }

    #[test]
    fn test_serialize_winner() {
        let winner = ScheduledTeam::new_winner_of("2");
        let serialized = serde_json::to_string(&winner).unwrap();
        assert_eq!(
            serialized,
            r#"{"resultOf":{"type":"Winner","gameNumber":"2"}}"#
        );
    }

    #[test]
    fn test_serialize_loser() {
        let loser = ScheduledTeam::new_loser_of("2");
        let serialized = serde_json::to_string(&loser).unwrap();
        assert_eq!(
            serialized,
            r#"{"resultOf":{"type":"Loser","gameNumber":"2"}}"#
        );
    }

    #[test]
    fn test_serialize_team_id() {
        let team_id = ScheduledTeam::new_team_id(TeamId::from_partial("1-A"));
        let serialized = serde_json::to_string(&team_id).unwrap();
        assert_eq!(serialized, r#"{"teamId":"teams/1-A"}"#);
    }

    #[test]
    fn test_serialize_pending_assignment() {
        let pending_assignment = ScheduledTeam::new_pending_assignment_name("Team B");
        let serialized = serde_json::to_string(&pending_assignment).unwrap();
        assert_eq!(serialized, r#"{"pendingAssignmentName":"Team B"}"#);
    }

    #[test]
    fn test_serialize_seeded_by() {
        let seeded_by = ScheduledTeam::new_seeded_by(1, "A Group");
        let serialized = serde_json::to_string(&seeded_by).unwrap();
        assert_eq!(
            serialized,
            r#"{"seededBy":{"number":1,"group":{"name":"A Group"}}}"#
        );
    }

    #[test]
    fn test_deserialize_winner() {
        let winner_json = r#"{"resultOf":{"type":"Winner","gameNumber":"2"}}"#;
        let deserialized: ScheduledTeam = serde_json::from_str(winner_json).unwrap();
        assert_eq!(deserialized, ScheduledTeam::new_winner_of("2"));
    }

    #[test]
    fn test_deserialize_loser() {
        let loser_json = r#"{"resultOf":{"type":"Loser","gameNumber":"2"}}"#;
        let deserialized: ScheduledTeam = serde_json::from_str(loser_json).unwrap();
        assert_eq!(deserialized, ScheduledTeam::new_loser_of("2"));
    }

    #[test]
    fn test_deserialize_team_id() {
        let team_id_json = r#"{"teamId":"teams/1-A"}"#;
        let deserialized: ScheduledTeam = serde_json::from_str(team_id_json).unwrap();
        assert_eq!(
            deserialized,
            ScheduledTeam::new_team_id(TeamId::from_partial("1-A"))
        );
    }

    #[test]
    fn test_deserialize_pending_assignment() {
        let pending_assignment_json = r#"{"pendingAssignmentName":"Team B"}"#;
        let deserialized: ScheduledTeam = serde_json::from_str(pending_assignment_json).unwrap();
        assert_eq!(
            deserialized,
            ScheduledTeam::new_pending_assignment_name("Team B")
        );
    }

    #[test]
    fn test_deserialize_seeded_by() {
        let seeded_by_json = r#"{"seededBy":{"number":1,"group":{"name":"A Group"}}}"#;
        let deserialized: ScheduledTeam = serde_json::from_str(seeded_by_json).unwrap();
        assert_eq!(deserialized, ScheduledTeam::new_seeded_by(1, "A Group"));
    }

    #[test]
    fn test_serialize_game() {
        let game = Game {
            number: "1".to_string(),
            light: ScheduledTeam::new_team_id(TeamId::from_partial("1-A")),
            dark: ScheduledTeam::new_team_id(TeamId::from_partial("2-A")),
            start_time: datetime!(2023-08-07 0:00 UTC),
            court: "A".to_string(),
            description: None,
            timing_rule: "RR".to_string(),
            dark_partner: None,
            light_partner: None,
            referee_assignments: None,
            score: None,
            not_played: None,
        };
        let serialized = serde_json::to_string(&game).unwrap();
        assert_eq!(
            serialized,
            r#"{"number":"1","dark":{"teamId":"teams/2-A"},"light":{"teamId":"teams/1-A"},"startsOn":"2023-08-07T00:00:00Z","court":"A","timingRule":{"name":"RR"}}"#
        );
    }

    #[test]
    fn test_deserialize_game() {
        let game_json = r#"{"number":"1","dark":{"teamId":"teams/2-A"},"light":{"teamId":"teams/1-A"},"startsOn":"2023-08-07T00:00:00Z","court":"A","timingRule":{"name":"RR"}}"#;
        let deserialized: Game = serde_json::from_str(game_json).unwrap();
        assert_eq!(
            deserialized,
            Game {
                number: "1".to_string(),
                light: ScheduledTeam::new_team_id(TeamId::from_partial("1-A")),
                dark: ScheduledTeam::new_team_id(TeamId::from_partial("2-A")),
                start_time: datetime!(2023-08-07 0:00 UTC),
                court: "A".to_string(),
                description: None,
                timing_rule: "RR".to_string(),
                dark_partner: None,
                light_partner: None,
                referee_assignments: None,
                score: None,
                not_played: None,
            }
        );
    }

    fn pod_game_json(partners: &str, is_pod_format: bool) -> String {
        format!(
            r#"{{"identifier":"3f2b","number":"12","startsOn":"2026-11-28T09:30:00+11:00",
 "dark":{{"teamId":"teams/123-A","resultOf":null,"seededBy":null,"pendingAssignmentName":null}},
 "light":{{"teamId":"teams/456-A","resultOf":null,"seededBy":null,"pendingAssignmentName":null}},
 {partners}
 "score":null,"timingRule":{{"identifier":null,"name":"Pool"}},"description":null,"court":"Court 1",
 "watchUrl":null,"refereeAssignments":null,"hasScore":false,"isPodFormat":{is_pod_format}}}"#
        )
    }

    const BOTH_PARTNERS: &str = r#""darkPartner":{"teamId":"teams/789-A","resultOf":null,"seededBy":null,"pendingAssignmentName":null},"lightPartner":{"teamId":"teams/321-A","resultOf":null,"seededBy":null,"pendingAssignmentName":null},"#;

    #[test]
    fn game_with_pod_partners_reads_both_partners() {
        let game: Game = serde_json::from_str(&pod_game_json(BOTH_PARTNERS, true)).unwrap();
        assert_eq!(
            game.dark_partner,
            Some(ScheduledTeam::new_team_id(TeamId::from_partial("789-A")))
        );
        assert_eq!(
            game.light_partner,
            Some(ScheduledTeam::new_team_id(TeamId::from_partial("321-A")))
        );
    }

    #[test]
    fn game_with_null_partners_reads_as_no_partner() {
        let game: Game = serde_json::from_str(&pod_game_json(
            r#""darkPartner":null,"lightPartner":null,"#,
            false,
        ))
        .unwrap();
        assert_eq!(game.dark_partner, None);
        assert_eq!(game.light_partner, None);
    }

    #[test]
    fn game_without_partner_fields_reads_as_no_partner() {
        let game: Game = serde_json::from_str(&pod_game_json("", false)).unwrap();
        assert_eq!(game.dark_partner, None);
        assert_eq!(game.light_partner, None);
    }

    #[test]
    fn game_without_partners_writes_no_partner_keys() {
        let game: Game = serde_json::from_str(&pod_game_json("", false)).unwrap();
        assert_eq!(game.dark_partner, None);
        let serialized = serde_json::to_string(&game).unwrap();
        assert!(!serialized.contains("darkPartner"), "{serialized}");
        assert!(!serialized.contains("lightPartner"), "{serialized}");
    }

    #[test]
    fn game_with_partners_round_trips() {
        let game: Game = serde_json::from_str(&pod_game_json(BOTH_PARTNERS, true)).unwrap();
        let serialized = serde_json::to_string(&game).unwrap();
        let reread: Game = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reread, game);
    }

    #[test]
    fn test_serialize_timing_rule() {
        let timing_rule = TimingRule {
            name: "RR".to_string(),
            team_timeout_count: 1,
            team_timeouts_counted_per_half: true,
            overtime_allowed: true,
            sudden_death_allowed: true,
            single_period: false,
            last_2_min_stop_time: false,
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(180),
            team_timeout_duration: Duration::from_secs(60),
            ot_half_play_duration: Duration::from_secs(300),
            ot_half_time_duration: Duration::from_secs(180),
            pre_overtime_break: Duration::from_secs(180),
            pre_sudden_death_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(240),
            game_block: None,
            sudden_death_max_duration: None,
        };
        let serialized = serde_json::to_string(&timing_rule).unwrap();
        assert_eq!(
            serialized,
            r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":true,"overtimeAllowed":true,"suddenDeathAllowed":true,"singlePeriod":false,"last2minStopTime":false,"halfPlayDuration":900,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":180,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#
        );
    }

    #[test]
    fn test_deserialize_timing_rule() {
        let timing_rule_json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":true,"overtimeAllowed":true,"suddenDeathAllowed":true,"halfPlayDuration":900,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":180,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let deserialized: TimingRule = serde_json::from_str(timing_rule_json).unwrap();
        assert_eq!(
            deserialized,
            TimingRule {
                name: "RR".to_string(),
                team_timeout_count: 1,
                team_timeouts_counted_per_half: true,
                overtime_allowed: true,
                sudden_death_allowed: true,
                single_period: false,
                last_2_min_stop_time: false,
                half_play_duration: Duration::from_secs(900),
                half_time_duration: Duration::from_secs(180),
                team_timeout_duration: Duration::from_secs(60),
                ot_half_play_duration: Duration::from_secs(300),
                ot_half_time_duration: Duration::from_secs(180),
                pre_overtime_break: Duration::from_secs(180),
                pre_sudden_death_duration: Duration::from_secs(60),
                minimum_break: Duration::from_secs(240),
                game_block: None,
                sudden_death_max_duration: None,
            }
        );
    }

    #[test]
    fn test_timing_rule_game_block_absent_is_derived() {
        // Portal payload WITHOUT gameBlock (today's case): derive game_block = regulation + minimum_break.
        let json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":true,"overtimeAllowed":true,"suddenDeathAllowed":true,"halfPlayDuration":900,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":180,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        assert_eq!(rule.game_block, None);
        let config: GameConfig = rule.into();
        // regulation = 2*900 + 180 = 1980; minimum_break = 240 -> 2220
        assert_eq!(config.game_block, Duration::from_secs(2220));
    }

    #[test]
    fn test_timing_rule_game_block_present_is_authoritative() {
        let json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":true,"overtimeAllowed":true,"suddenDeathAllowed":true,"halfPlayDuration":900,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":180,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240,"gameBlock":1500}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        assert_eq!(rule.game_block, Some(Duration::from_secs(1500)));
        let config: GameConfig = rule.into();
        assert_eq!(config.game_block, Duration::from_secs(1500));
    }

    #[test]
    fn single_period_flag_drives_single_half_not_the_zero() {
        // The flag is what decides, and a real positive half-time is simply unused.
        let json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":false,"overtimeAllowed":false,"suddenDeathAllowed":false,"singlePeriod":true,"halfPlayDuration":600,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":60,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        assert!(rule.single_period);
        let config: GameConfig = rule.into();
        assert!(
            config.single_half,
            "the flag must decide, not the half-time value"
        );
    }

    #[test]
    fn a_missing_single_period_field_means_two_halves() {
        let json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":false,"overtimeAllowed":false,"suddenDeathAllowed":false,"halfPlayDuration":600,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":60,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        assert!(!rule.single_period);
        let config: GameConfig = rule.into();
        assert!(!config.single_half);
    }

    #[test]
    fn game_block_regulation_follows_the_flag_not_the_zero() {
        // The second magic-zero read. A single-period rule whose half-time now
        // carries a real unused number must still derive one half of play, not
        // two halves plus the break.
        let json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":false,"overtimeAllowed":false,"suddenDeathAllowed":false,"singlePeriod":true,"halfPlayDuration":600,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":60,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        let config: GameConfig = rule.into();
        // regulation = half_play (600) + minimum_break (240) = 840.
        // NOT 600 * 2 + 180 + 240 = 1620.
        assert_eq!(config.game_block, Duration::from_secs(840));
    }

    #[test]
    fn test_timing_rule_game_block_single_half_derived() {
        // `singlePeriod` signals one period; regulation = half_play only. The
        // half-time now carries a real, unused number and the expected block is
        // unchanged at 720 — which is the point: the flag decides, not the value.
        let json = r#"{"name":"RR","teamTimeoutCount":0,"teamTimeoutsCountedPerHalf":false,"overtimeAllowed":false,"suddenDeathAllowed":false,"singlePeriod":true,"halfPlayDuration":600,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":60,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":120}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        let config: GameConfig = rule.into();
        // single half: regulation = 600; minimum_break = 120 -> 720
        assert_eq!(config.game_block, Duration::from_secs(720));
    }

    #[test]
    fn test_timing_rule_game_block_uses_schedule_minimum_break() {
        // Reported bug: 10-min halves + 2-min half-time + 4-min gap must derive a
        // 26:00 Game Block (regulation 1320 + minimum_break 240 = 1560), NOT 37:00
        // (which is regulation + the 15-min default nominal_break).
        let json = r#"{"name":"RR","teamTimeoutCount":0,"teamTimeoutsCountedPerHalf":false,"overtimeAllowed":false,"suddenDeathAllowed":false,"halfPlayDuration":600,"halfTimeDuration":120,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":60,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        assert_eq!(rule.game_block, None);
        let config: GameConfig = rule.into();
        assert_eq!(config.game_block, Duration::from_secs(1560)); // 26:00
    }

    #[test]
    fn test_timing_rule_game_block_round_trip_none_omitted() {
        // A TimingRule with game_block None must serialize WITHOUT a gameBlock key, and round-trip.
        let json = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":true,"overtimeAllowed":true,"suddenDeathAllowed":true,"halfPlayDuration":900,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":180,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240}"#;
        let rule: TimingRule = serde_json::from_str(json).unwrap();
        let serialized = serde_json::to_string(&rule).unwrap();
        assert!(
            !serialized.contains("gameBlock"),
            "None game_block must be omitted, got: {serialized}"
        );
        let reparsed: TimingRule = serde_json::from_str(&serialized).unwrap();
        assert_eq!(rule, reparsed);
    }

    #[test]
    fn test_serialize_standard_standings() {
        let standings = StandingsCalculation::Standard;
        let serialized = serde_json::to_string(&standings).unwrap();
        assert_eq!(serialized, r#"{"type":"Standard"}"#);
    }

    #[test]
    fn test_deserialize_standard_standings() {
        let standings_json = r#"{"type":"Standard"}"#;
        let deserialized: StandingsCalculation = serde_json::from_str(standings_json).unwrap();
        assert_eq!(deserialized, StandingsCalculation::Standard);
    }

    #[test]
    fn test_serialize_sawp_if_upset_standings() {
        let standings = StandingsCalculation::SwapIfUpset {
            starting_ranks: vec![
                ScheduledTeam::new_seeded_by(1, "A Group"),
                ScheduledTeam::new_seeded_by(2, "A Group"),
            ],
        };
        let serialized = serde_json::to_string(&standings).unwrap();
        assert_eq!(
            serialized,
            r#"{"type":"SwapIfUpset","startingRanks":[{"seededBy":{"number":1,"group":{"name":"A Group"}}},{"seededBy":{"number":2,"group":{"name":"A Group"}}}]}"#
        );
    }

    #[test]
    fn test_deserialize_sawp_if_upset_standings() {
        let standings_json = r#"{"type":"SwapIfUpset","startingRanks":[{"seededBy":{"number":1,"group":{"name":"A Group"}}},{"seededBy":{"number":2,"group":{"name":"A Group"}}}]}"#;
        let deserialized: StandingsCalculation = serde_json::from_str(standings_json).unwrap();
        assert_eq!(
            deserialized,
            StandingsCalculation::SwapIfUpset {
                starting_ranks: vec![
                    ScheduledTeam::new_seeded_by(1, "A Group"),
                    ScheduledTeam::new_seeded_by(2, "A Group"),
                ],
            }
        );
    }

    #[test]
    fn test_serialize_slide_if_upset_standings() {
        let standings = StandingsCalculation::SlideIfUpset {
            slide_direction: SlideDirection::Down,
            starting_ranks: vec![
                ScheduledTeam::new_winner_of("2"),
                ScheduledTeam::new_loser_of("2"),
            ],
        };
        let serialized = serde_json::to_string(&standings).unwrap();
        assert_eq!(
            serialized,
            r#"{"type":"SlideIfUpset","startingRanks":[{"resultOf":{"type":"Winner","gameNumber":"2"}},{"resultOf":{"type":"Loser","gameNumber":"2"}}],"slideDirection":"Down"}"#
        );
    }

    #[test]
    fn test_deserialize_slide_if_upset_standings() {
        let standings_json = r#"{"type":"SlideIfUpset","startingRanks":[{"resultOf":{"type":"Winner","gameNumber":"2"}},{"resultOf":{"type":"Loser","gameNumber":"2"}}],"slideDirection":"Down"}"#;
        let deserialized: StandingsCalculation = serde_json::from_str(standings_json).unwrap();
        assert_eq!(
            deserialized,
            StandingsCalculation::SlideIfUpset {
                slide_direction: SlideDirection::Down,
                starting_ranks: vec![
                    ScheduledTeam::new_winner_of("2"),
                    ScheduledTeam::new_loser_of("2")
                ],
            }
        );
    }

    #[test]
    fn test_serialize_standings_final_results() {
        let final_results = FinalResults::Standings;
        let serialized = serde_json::to_string(&final_results).unwrap();
        assert_eq!(serialized, r#"{"type":"Standings"}"#);
    }

    #[test]
    fn test_deserialize_standings_final_results() {
        let final_results_json = r#"{"type":"Standings"}"#;
        let deserialized: FinalResults = serde_json::from_str(final_results_json).unwrap();
        assert_eq!(deserialized, FinalResults::Standings);
    }

    #[test]
    fn test_serialize_list_of_games_final_results() {
        let final_results = FinalResults::ListOfGames {
            list_of_games: vec![
                ResultOf::Winner {
                    game_number: "4".to_string(),
                },
                ResultOf::Loser {
                    game_number: "4".to_string(),
                },
            ],
        };
        let serialized = serde_json::to_string(&final_results).unwrap();
        assert_eq!(
            serialized,
            r#"{"type":"ListOfGames","listOfGames":[{"type":"Winner","gameNumber":"4"},{"type":"Loser","gameNumber":"4"}]}"#
        );
    }

    #[test]
    fn test_deserialize_list_of_games_final_results() {
        let final_results_json = r#"{"type":"ListOfGames","listOfGames":[{"type":"Winner","gameNumber":"4"},{"type":"Loser","gameNumber":"4"}]}"#;
        let deserialized: FinalResults = serde_json::from_str(final_results_json).unwrap();
        assert_eq!(
            deserialized,
            FinalResults::ListOfGames {
                list_of_games: vec![
                    ResultOf::Winner {
                        game_number: "4".to_string()
                    },
                    ResultOf::Loser {
                        game_number: "4".to_string()
                    },
                ],
            }
        );
    }

    #[test]
    fn test_serialize_list_of_placements_final_results() {
        let final_results = FinalResults::ListOfPlacements {
            list_of_placements: vec![
                FinalPlacingSource {
                    result_of: Some(ResultOf::Winner {
                        game_number: "5".to_string(),
                    }),
                    seeded_by: None,
                },
                FinalPlacingSource {
                    result_of: None,
                    seeded_by: Some(SeededBy {
                        number: 1,
                        group: Some("A Group".to_string()),
                    }),
                },
                FinalPlacingSource {
                    result_of: None,
                    seeded_by: Some(SeededBy {
                        number: 2,
                        group: None,
                    }),
                },
            ],
        };
        let serialized = serde_json::to_string(&final_results).unwrap();
        assert_eq!(
            serialized,
            r#"{"type":"ListOfPlacements","listOfPlacements":[{"resultOf":{"type":"Winner","gameNumber":"5"}},{"seededBy":{"number":1,"group":{"name":"A Group"}}},{"seededBy":{"number":2}}]}"#
        );
    }

    #[test]
    fn test_deserialize_list_of_placements_final_results() {
        let json = r#"{"type":"ListOfPlacements","listOfPlacements":[{"resultOf":{"type":"Winner","gameNumber":"5"}},{"seededBy":{"number":1,"group":{"name":"A Group"}}},{"seededBy":{"number":2}}]}"#;
        let deserialized: FinalResults = serde_json::from_str(json).unwrap();
        assert_eq!(
            deserialized,
            FinalResults::ListOfPlacements {
                list_of_placements: vec![
                    FinalPlacingSource {
                        result_of: Some(ResultOf::Winner {
                            game_number: "5".to_string(),
                        }),
                        seeded_by: None,
                    },
                    FinalPlacingSource {
                        result_of: None,
                        seeded_by: Some(SeededBy {
                            number: 1,
                            group: Some("A Group".to_string()),
                        }),
                    },
                    FinalPlacingSource {
                        result_of: None,
                        seeded_by: Some(SeededBy {
                            number: 2,
                            group: None,
                        }),
                    },
                ],
            }
        );
    }

    #[test]
    fn test_zero_halftime_alone_no_longer_signals_single_half() {
        // Was `test_timing_rule_single_half_when_no_halftime_break`, which asserted
        // the opposite: that a zero halfTimeDuration signalled a single-half game
        // (the convention introduced in commit 6907ef8). That convention is gone —
        // `singlePeriod` now carries the meaning — so this guards its removal. A
        // zero half-time is itself refused at authoring time; if one somehow
        // arrives, it is a zero-length break and NOT a mode switch.
        let rule = TimingRule {
            name: "Test".to_string(),
            team_timeout_count: 0,
            team_timeouts_counted_per_half: false,
            overtime_allowed: false,
            sudden_death_allowed: false,
            single_period: false,
            last_2_min_stop_time: false,
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::ZERO,
            team_timeout_duration: Duration::ZERO,
            ot_half_play_duration: Duration::ZERO,
            ot_half_time_duration: Duration::ZERO,
            pre_overtime_break: Duration::ZERO,
            pre_sudden_death_duration: Duration::ZERO,
            minimum_break: Duration::ZERO,
            game_block: None,
            sudden_death_max_duration: None,
        };
        let config: GameConfig = rule.into();
        assert!(
            !config.single_half,
            "a zero half-time must no longer be read as a single-period game"
        );
    }

    #[test]
    fn test_timing_rule_two_halves_when_halftime_break_present() {
        let rule = TimingRule {
            name: "Test".to_string(),
            team_timeout_count: 0,
            team_timeouts_counted_per_half: false,
            overtime_allowed: false,
            sudden_death_allowed: false,
            single_period: false,
            last_2_min_stop_time: false,
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(120),
            team_timeout_duration: Duration::ZERO,
            ot_half_play_duration: Duration::ZERO,
            ot_half_time_duration: Duration::ZERO,
            pre_overtime_break: Duration::ZERO,
            pre_sudden_death_duration: Duration::ZERO,
            minimum_break: Duration::ZERO,
            game_block: None,
            sudden_death_max_duration: None,
        };
        let config: GameConfig = rule.into();
        assert!(
            !config.single_half,
            "TimingRule with halftime_duration > ZERO should produce single_half == false"
        );
    }

    #[test]
    fn test_serialize_group() {
        let group = Group {
            name: "A Group".to_string(),
            short_name: "A".to_string(),
            group_type: Some(GroupType::Pod),
            game_numbers: vec!["1".to_string()],
            standings_calculation: Some(StandingsCalculation::Standard),
            final_results: Some(FinalResults::Standings),
        };
        let serialized = serde_json::to_string(&group).unwrap();
        assert_eq!(
            serialized,
            r#"{"name":"A Group","shortName":"A","type":"Pod","gameNumbers":["1"],"standingsCalculation":{"type":"Standard"},"finalResultsCalculation":{"type":"Standings"}}"#
        );
    }

    #[test]
    fn test_deserialize_group() {
        let group_json = r#"{"name":"A Group","shortName":"A","type":"Pod","gameNumbers":["1"],"standingsCalculation":{"type":"Standard"},"finalResultsCalculation":{"type":"Standings"}}"#;
        let deserialized: Group = serde_json::from_str(group_json).unwrap();
        assert_eq!(
            deserialized,
            Group {
                name: "A Group".to_string(),
                short_name: "A".to_string(),
                group_type: Some(GroupType::Pod),
                game_numbers: vec!["1".to_string()],
                standings_calculation: Some(StandingsCalculation::Standard),
                final_results: Some(FinalResults::Standings),
            }
        );
    }

    #[test]
    #[ignore]
    fn test_serialize_and_deserialize_postman_schedule() {
        let schedule = Schedule {
            event_id: EventId::from_partial("1-A"),
            games: vec![
                Game {
                    number: "1".to_string(),
                    light: ScheduledTeam::new_team_id(TeamId::from_partial("1-A")),
                    dark: ScheduledTeam::new_team_id(TeamId::from_partial("2-A")),
                    start_time: datetime!(2023-08-07 0:00 UTC),
                    court: "A".to_string(),
                    description: None,
                    timing_rule: "RR".to_string(),
                    dark_partner: None,
                    light_partner: None,
                    referee_assignments: None,
                    score: None,
                    not_played: None,
                },
                Game {
                    number: "2".to_string(),
                    light: ScheduledTeam::new_pending_assignment_name("Team A"),
                    dark: ScheduledTeam::new_pending_assignment_name("Team B"),
                    start_time: datetime!(2023-08-07 1:00 UTC),
                    court: "A".to_string(),
                    description: None,
                    timing_rule: "RR".to_string(),
                    dark_partner: None,
                    light_partner: None,
                    referee_assignments: None,
                    score: None,
                    not_played: None,
                },
                Game {
                    number: "3".to_string(),
                    light: ScheduledTeam::new_seeded_by(1, "A Group"),
                    dark: ScheduledTeam::new_seeded_by(2, "A Group"),
                    start_time: datetime!(2023-08-07 2:00 UTC),
                    court: "A".to_string(),
                    description: None,
                    timing_rule: "RR".to_string(),
                    dark_partner: None,
                    light_partner: None,
                    referee_assignments: None,
                    score: None,
                    not_played: None,
                },
                Game {
                    number: "4".to_string(),
                    light: ScheduledTeam::new_winner_of("2"),
                    dark: ScheduledTeam::new_loser_of("2"),
                    start_time: datetime!(2023-08-07 3:00 UTC),
                    court: "A".to_string(),
                    description: None,
                    timing_rule: "RR".to_string(),
                    dark_partner: None,
                    light_partner: None,
                    referee_assignments: None,
                    score: None,
                    not_played: None,
                },
            ]
            .into_iter()
            .map(|game| (game.number.clone(), game))
            .collect(),
            non_game_entries: vec![],
            groups: vec![
                Group {
                    name: "A Group".to_string(),
                    short_name: "A".to_string(),
                    group_type: Some(GroupType::Pod),
                    game_numbers: vec!["1".to_string()],
                    standings_calculation: Some(StandingsCalculation::Standard),
                    final_results: Some(FinalResults::Standings),
                },
                Group {
                    name: "B Group - No calculations".to_string(),
                    short_name: "B".to_string(),
                    group_type: Some(GroupType::Pod),
                    game_numbers: vec!["2".to_string()],
                    standings_calculation: None,
                    final_results: None,
                },
                Group {
                    name: "C Group - Swap if Upset".to_string(),
                    short_name: "C".to_string(),
                    group_type: Some(GroupType::Pod),
                    game_numbers: vec!["3".to_string()],
                    standings_calculation: Some(StandingsCalculation::SwapIfUpset {
                        starting_ranks: vec![
                            ScheduledTeam::new_seeded_by(1, "A Group"),
                            ScheduledTeam::new_seeded_by(2, "A Group"),
                        ],
                    }),
                    final_results: None,
                },
                Group {
                    name: "d Group - Slide if Upset".to_string(),
                    short_name: "D".to_string(),
                    group_type: Some(GroupType::Pod),
                    game_numbers: vec!["4".to_string()],
                    standings_calculation: Some(StandingsCalculation::SlideIfUpset {
                        slide_direction: SlideDirection::Down,
                        starting_ranks: vec![
                            ScheduledTeam::new_winner_of("2"),
                            ScheduledTeam::new_loser_of("2"),
                        ],
                    }),
                    final_results: Some(FinalResults::ListOfGames {
                        list_of_games: vec![
                            ResultOf::Winner {
                                game_number: "4".to_string(),
                            },
                            ResultOf::Loser {
                                game_number: "4".to_string(),
                            },
                        ],
                    }),
                },
            ],
            timing_rules: vec![TimingRule {
                name: "RR".to_string(),
                team_timeout_count: 1,
                team_timeouts_counted_per_half: true,
                overtime_allowed: true,
                sudden_death_allowed: true,
                single_period: false,
                last_2_min_stop_time: false,
                half_play_duration: Duration::from_secs(900),
                half_time_duration: Duration::from_secs(180),
                team_timeout_duration: Duration::from_secs(60),
                ot_half_play_duration: Duration::from_secs(300),
                ot_half_time_duration: Duration::from_secs(180),
                pre_overtime_break: Duration::from_secs(180),
                pre_sudden_death_duration: Duration::from_secs(60),
                minimum_break: Duration::from_secs(240),
                game_block: None,
                sudden_death_max_duration: None,
            }],
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        };
        let serialized = serde_json::to_string(&schedule).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();

        let file = File::open(SCHEDULE_JSON_PATH).unwrap();
        let reader = BufReader::new(file);
        let expected: serde_json::Value = serde_json::from_reader(reader).unwrap();

        assert_eq!(deserialized, expected);
    }

    #[test]
    fn test_serialize_referee_assignment_skips_display_name() {
        use serde_json::json;
        let ra = RefereeAssignment {
            role: "Chief".to_string(),
            user_id: Some("u123".to_string()),
            team_id: None,
            display_name: Some("Alice".to_string()),
        };
        let serialized = serde_json::to_value(&ra).unwrap();
        // display_name has #[serde(skip)] — must NOT appear in JSON;
        // team_id is None and skip_serializing_if-omitted, so it must NOT appear either.
        assert_eq!(serialized, json!({"role": "Chief", "userId": "u123"}));
    }

    #[test]
    fn test_deserialize_referee_assignment_ignores_unknown_fields() {
        use serde_json::json;
        // Portal may still send extra fields like `identifier`, `comments`
        // (or a hypothetical future `displayName`). Serde must accept them silently.
        // (`teamId` is now a real field — covered by the parse test below.)
        let input = json!({
            "role": "Water1",
            "userId": "u456",
            "identifier": "ABC123",
            "comments": "captain",
            "displayName": "will-be-ignored"
        });
        let ra: RefereeAssignment = serde_json::from_value(input).unwrap();
        assert_eq!(ra.role, "Water1");
        assert_eq!(ra.user_id, Some("u456".to_string()));
        assert_eq!(ra.team_id, None);
        // display_name not deserialized from JSON despite "displayName" key in input
        assert_eq!(ra.display_name, None);
    }

    #[test]
    fn test_deserialize_referee_assignment_parses_team_id() {
        use serde_json::json;
        // Team assignment: userId null, teamId set (full RavenDB id form).
        let input = json!({
            "role": "Referees",
            "userId": null,
            "teamId": "teams/10753-A",
            "isTeamRefereeAssignment": true
        });
        let ra: RefereeAssignment = serde_json::from_value(input).unwrap();
        assert_eq!(ra.role, "Referees");
        assert_eq!(ra.user_id, None);
        assert_eq!(
            ra.team_id,
            Some(TeamId::from_full("teams/10753-A").unwrap())
        );
        assert_eq!(ra.display_name, None);

        // Absent teamId → None.
        let input2 = json!({ "role": "Chief", "userId": "u1" });
        let ra2: RefereeAssignment = serde_json::from_value(input2).unwrap();
        assert_eq!(ra2.team_id, None);
    }

    #[test]
    fn test_timing_rule_last_2_min_stop_time_default_false() {
        // Portal may omit last2minStopTime in older exports; serde default must be false.
        let json_without_field = r#"{
            "name": "Test",
            "teamTimeoutCount": 1,
            "teamTimeoutsCountedPerHalf": true,
            "overtimeAllowed": false,
            "suddenDeathAllowed": false,
            "halfPlayDuration": 600,
            "halfTimeDuration": 300,
            "teamTimeoutDuration": 60,
            "overtimeHalfPlayDuration": 300,
            "overtimeHalfTimeDuration": 180,
            "preOvertimeBreak": 180,
            "preSuddenDeathDuration": 60,
            "minimumBreak": 60
        }"#;
        let rule: TimingRule = serde_json::from_str(json_without_field).unwrap();
        assert!(!rule.last_2_min_stop_time);
    }

    #[test]
    fn test_timing_rule_last_2_min_stop_time_explicit_true() {
        let json_with_field = r#"{
            "name": "Test",
            "teamTimeoutCount": 1,
            "teamTimeoutsCountedPerHalf": true,
            "overtimeAllowed": false,
            "suddenDeathAllowed": false,
            "last2minStopTime": true,
            "halfPlayDuration": 600,
            "halfTimeDuration": 300,
            "teamTimeoutDuration": 60,
            "overtimeHalfPlayDuration": 300,
            "overtimeHalfTimeDuration": 180,
            "preOvertimeBreak": 180,
            "preSuddenDeathDuration": 60,
            "minimumBreak": 60
        }"#;
        let rule: TimingRule = serde_json::from_str(json_with_field).unwrap();
        assert!(rule.last_2_min_stop_time);
    }

    fn game_at(number: &str, court: &str, start: OffsetDateTime) -> Game {
        Game {
            number: number.to_string(),
            dark: ScheduledTeam::new_pending_assignment_name("Dark"),
            light: ScheduledTeam::new_pending_assignment_name("Light"),
            start_time: start,
            court: court.to_string(),
            timing_rule: "Standard".to_string(),
            dark_partner: None,
            light_partner: None,
            referee_assignments: None,
            description: None,
            score: None,
            not_played: None,
        }
    }

    // Two courts, alternating: court 1 holds games 1 and 3, court 2 holds 2 and 4.
    fn two_court_schedule() -> Schedule {
        let mut games = GameList::new();
        for (number, court, start) in [
            ("1", "Court 1", datetime!(2026-08-05 09:00 UTC)),
            ("2", "Court 2", datetime!(2026-08-05 09:00 UTC)),
            ("3", "Court 1", datetime!(2026-08-05 10:00 UTC)),
            ("4", "Court 2", datetime!(2026-08-05 10:00 UTC)),
        ] {
            games.insert(number.to_string(), game_at(number, court, start));
        }
        Schedule {
            event_id: EventId::from_partial("1-A"),
            games,
            non_game_entries: vec![],
            groups: vec![],
            timing_rules: vec![],
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    #[test]
    fn next_playable_skips_other_courts() {
        let schedule = two_court_schedule();
        let next = schedule
            .next_playable_game_on_court("Court 1", datetime!(2026-08-05 09:00 UTC))
            .expect("court 1 has a later game");
        // Game 2 starts at the same moment on the other court and must be ignored.
        assert_eq!(next.number, "3");
    }

    #[test]
    fn next_playable_is_none_after_the_last_game() {
        let schedule = two_court_schedule();
        assert!(
            schedule
                .next_playable_game_on_court("Court 1", datetime!(2026-08-05 10:00 UTC))
                .is_none()
        );
    }

    #[test]
    fn next_playable_ignores_games_at_or_before_the_anchor() {
        let schedule = two_court_schedule();
        // A game starting at exactly the anchor time is not "next".
        let next = schedule
            .next_playable_game_on_court("Court 2", datetime!(2026-08-05 09:00 UTC))
            .expect("court 2 has a later game");
        assert_eq!(next.number, "4");
    }

    #[test]
    fn next_playable_from_the_epoch_finds_the_earliest_game() {
        // A fresh launch has no anchor game, so it searches from the beginning of time to
        // offer the first game on the selected court.
        let schedule = two_court_schedule();
        let first = schedule
            .next_playable_game_on_court("Court 2", OffsetDateTime::UNIX_EPOCH)
            .expect("court 2 has games");
        assert_eq!(first.number, "2");
    }

    #[test]
    fn next_playable_unknown_court_has_nothing() {
        let schedule = two_court_schedule();
        assert!(
            schedule
                .next_playable_game_on_court("Court 9", datetime!(2026-08-05 08:00 UTC))
                .is_none()
        );
    }

    /// A game read from portal JSON with `extra` merged into the game object,
    /// so each test states only the fields it is about.
    fn game_from_json_with(extra: serde_json::Value) -> Game {
        let mut value =
            serde_json::to_value(game_at("1", "Court 1", datetime!(2026-08-05 09:00 UTC))).unwrap();
        let object = value.as_object_mut().unwrap();
        for (key, field) in extra.as_object().unwrap() {
            object.insert(key.clone(), field.clone());
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn score_forfeit_true_on_either_side_is_forfeited() {
        let light_forfeits = game_from_json_with(serde_json::json!({
            "score": {
                "dark": {"value": null, "forfeit": false},
                "light": {"value": null, "forfeit": true}
            }
        }));
        assert_eq!(light_forfeits.skip_reason(), Some(SkipReason::Forfeited));

        let dark_forfeits = game_from_json_with(serde_json::json!({
            "score": {
                "dark": {"value": null, "forfeit": true},
                "light": {"value": null, "forfeit": false}
            }
        }));
        assert_eq!(dark_forfeits.skip_reason(), Some(SkipReason::Forfeited));
    }

    #[test]
    fn played_score_is_not_skipped() {
        let game = game_from_json_with(serde_json::json!({
            "score": {
                "dark": {"value": 3, "forfeit": false},
                "light": {"value": 1, "forfeit": false}
            }
        }));
        assert_eq!(game.skip_reason(), None);
    }

    #[test]
    fn null_or_absent_score_is_not_skipped() {
        let null_score = game_from_json_with(serde_json::json!({"score": null}));
        assert_eq!(null_score.skip_reason(), None);

        let null_sides =
            game_from_json_with(serde_json::json!({"score": {"dark": null, "light": null}}));
        assert_eq!(null_sides.skip_reason(), None);

        let no_key = game_from_json_with(serde_json::json!({}));
        assert_eq!(no_key.skip_reason(), None);
    }

    #[test]
    fn any_not_played_reason_skips() {
        let withdrew = game_from_json_with(serde_json::json!({"notPlayed": "BothTeamsWithdrew"}));
        assert_eq!(withdrew.skip_reason(), Some(SkipReason::NotPlayed));

        let unknown = game_from_json_with(serde_json::json!({"notPlayed": "SomethingNew"}));
        assert_eq!(unknown.skip_reason(), Some(SkipReason::NotPlayed));

        let null_reason = game_from_json_with(serde_json::json!({"notPlayed": null}));
        assert_eq!(null_reason.skip_reason(), None);
    }

    fn forfeited_game_at(number: &str, court: &str, start: OffsetDateTime) -> Game {
        Game {
            score: Some(GameScore {
                dark: Some(GameScoreSide {
                    value: None,
                    forfeit: true,
                }),
                light: None,
            }),
            ..game_at(number, court, start)
        }
    }

    fn not_played_game_at(number: &str, court: &str, start: OffsetDateTime) -> Game {
        Game {
            not_played: Some("BothTeamsWithdrew".to_string()),
            ..game_at(number, court, start)
        }
    }

    fn schedule_of(games: Vec<Game>) -> Schedule {
        let mut schedule = two_court_schedule();
        schedule.games = games
            .into_iter()
            .map(|game| (game.number.clone(), game))
            .collect();
        schedule
    }

    #[test]
    fn next_playable_passes_over_consecutive_skipped_games() {
        let schedule = schedule_of(vec![
            forfeited_game_at("1", "Court 1", datetime!(2026-08-05 09:00 UTC)),
            not_played_game_at("2", "Court 1", datetime!(2026-08-05 11:00 UTC)),
            game_at("3", "Court 1", datetime!(2026-08-05 13:00 UTC)),
        ]);
        let next = schedule
            .next_playable_game_on_court("Court 1", datetime!(2026-08-05 08:00 UTC))
            .expect("court 1 has a playable game at 13:00");
        assert_eq!(next.number, "3");
    }

    #[test]
    fn next_playable_none_when_rest_skipped() {
        let schedule = schedule_of(vec![
            game_at("1", "Court 1", datetime!(2026-08-05 09:00 UTC)),
            forfeited_game_at("2", "Court 1", datetime!(2026-08-05 11:00 UTC)),
            not_played_game_at("3", "Court 1", datetime!(2026-08-05 13:00 UTC)),
            // A playable game on another court must not be offered.
            game_at("4", "Court 2", datetime!(2026-08-05 12:00 UTC)),
        ]);
        assert!(
            schedule
                .next_playable_game_on_court("Court 1", datetime!(2026-08-05 09:00 UTC))
                .is_none()
        );
    }

    #[test]
    fn skipped_between_lists_only_this_courts_skipped_games_in_order() {
        let schedule = schedule_of(vec![
            // Before the window.
            forfeited_game_at("1", "Court 1", datetime!(2026-08-05 08:00 UTC)),
            // The anchor game itself: at `after`, so outside the window.
            game_at("2", "Court 1", datetime!(2026-08-05 09:00 UTC)),
            // In the window, inserted later-start first so only a sort by start time
            // can put "5" ahead of "3".
            forfeited_game_at("3", "Court 1", datetime!(2026-08-05 11:00 UTC)),
            not_played_game_at("5", "Court 1", datetime!(2026-08-05 10:00 UTC)),
            // In the window but playable.
            game_at("4", "Court 1", datetime!(2026-08-05 11:30 UTC)),
            // In the window but on another court.
            forfeited_game_at("6", "Court 2", datetime!(2026-08-05 10:30 UTC)),
            // At `before`, so outside the window.
            forfeited_game_at("7", "Court 1", datetime!(2026-08-05 12:00 UTC)),
            // After the window.
            not_played_game_at("8", "Court 1", datetime!(2026-08-05 13:00 UTC)),
        ]);
        let skipped: Vec<&str> = schedule
            .skipped_games_on_court_between(
                "Court 1",
                datetime!(2026-08-05 09:00 UTC),
                datetime!(2026-08-05 12:00 UTC),
            )
            .into_iter()
            .map(|game| game.number.as_str())
            .collect();
        assert_eq!(skipped, vec!["5", "3"]);
    }

    #[test]
    #[ignore]
    fn check_postman_example_is_updated() {
        const UWHPORTAL_REPO_PATH: &str = "../../uwhscores";
        const POSTMAN_JSON_PATH: &str = "assets/Underwater.postman_collection.json";

        // Open the Git repository
        let repo = Repository::open(UWHPORTAL_REPO_PATH).unwrap();

        // Get the HEAD reference (usually "refs/heads/master" or similar)
        let head_ref = repo.head().unwrap();

        // Extract the branch name from the HEAD reference
        let branch_name = head_ref
            .shorthand()
            .ok_or(Error::from_str("HEAD is not pointing to a valid branch"))
            .unwrap();

        // Iterate through remotes and find the one that matches the branch name
        let mut default_remote_name: Option<String> = None;
        for remote in repo.remotes().unwrap().iter() {
            let remote_name = remote.unwrap();
            let remote_ref = format!("refs/remotes/{}/{}", remote_name, branch_name);

            // Check if the remote_ref exists
            if repo.revparse_single(&remote_ref).is_ok() {
                default_remote_name = Some(remote_name.to_string());
                break;
            }
        }

        // Find the default remote by checking the remote's HEAD reference
        let default_remote_name = default_remote_name.expect("Couldn't find default remote");

        // Set up the credentials callback. This will be called when the Git library needs to authenticate with the remote.
        let mut callbacks = RemoteCallbacks::new();
        callbacks.credentials(|_url, username_from_url, _allowed_types| {
            Cred::ssh_key(
                username_from_url.unwrap(),
                None,
                std::path::Path::new(&format!("{}/.ssh/id_ed25519", env::var("HOME").unwrap())),
                None,
            )
        });
        let mut fetch_options = FetchOptions::new();
        fetch_options.remote_callbacks(callbacks);

        // Fetch updates from the default remote
        let mut default_remote = repo.find_remote(&default_remote_name).unwrap();
        default_remote
            .fetch::<&str>(&[], Some(&mut fetch_options), None)
            .unwrap();

        // Get the HEAD commit of the default remote
        let default_remote_head_ref = repo
            .revparse_single(&format!("{default_remote_name}/{branch_name}"))
            .unwrap();
        let default_remote_head_commit = default_remote_head_ref.peel_to_commit().unwrap();

        // Get the OID (object ID) of the HEAD commit for the file in the local repository
        let file_oid = repo
            .revparse_single(&format!("HEAD:{}", POSTMAN_JSON_PATH))
            .unwrap()
            .id();

        // Get the OID (object ID) of the HEAD commit for the file in the default remote
        let default_remote_file_oid = default_remote_head_commit
            .tree()
            .unwrap()
            .get_path(Path::new(POSTMAN_JSON_PATH))
            .unwrap()
            .id();

        // Compare the OIDs to check if the file is up to date
        assert_eq!(file_oid, default_remote_file_oid);

        let file = File::open(format!("{UWHPORTAL_REPO_PATH}/{POSTMAN_JSON_PATH}")).unwrap();
        let reader = BufReader::new(file);
        let postman: serde_json::Value = serde_json::from_reader(reader).unwrap();

        let updated = if let serde_json::Value::Array(ref list) = postman["item"] {
            let schedule: Vec<_> = list
                .iter()
                .filter(|val| val["name"] == "Schedule")
                .take(1)
                .collect();
            assert_eq!(schedule.len(), 1);
            let details: Vec<_> =
                if let serde_json::Value::Array(ref schedule) = schedule[0]["item"] {
                    schedule
                        .iter()
                        .filter(|val| val["name"] == "Create event schedule")
                        .take(1)
                        .collect()
                } else {
                    panic!("Schedule[\"item\"] is not an array");
                };
            assert_eq!(details.len(), 1);
            &details[0]["request"]["body"]["raw"]
        } else {
            panic!("postman[\"item\"] is not an array");
        };

        let updated = updated
            .as_str()
            .unwrap()
            .to_string()
            .replace("\\n", "\n")
            .replace("\\r", "\r");
        let updated: serde_json::Value = serde_json::from_str(&updated).unwrap();

        let file = File::open(SCHEDULE_JSON_PATH).unwrap();
        let reader = BufReader::new(file);
        let current: serde_json::Value = serde_json::from_reader(reader).unwrap();

        assert_eq!(updated, current);
    }

    fn sample_schedule(event_id: EventId) -> Schedule {
        use std::time::Duration;
        let game = |number: &str, hour: u64| Game {
            number: number.to_string(),
            light: ScheduledTeam::new_team_id(TeamId::from_partial("1-A")),
            dark: ScheduledTeam::new_team_id(TeamId::from_partial("2-A")),
            start_time: datetime!(2023-08-07 0:00 UTC) + Duration::from_secs(3600 * hour),
            court: "A".to_string(),
            description: None,
            timing_rule: "RR".to_string(),
            dark_partner: None,
            light_partner: None,
            referee_assignments: None,
            score: None,
            not_played: None,
        };
        Schedule {
            event_id,
            games: [game("1", 0), game("2", 1)]
                .into_iter()
                .map(|g| (g.number.clone(), g))
                .collect(),
            non_game_entries: vec![],
            groups: vec![],
            timing_rules: vec![TimingRule {
                name: "RR".to_string(),
                team_timeout_count: 1,
                team_timeouts_counted_per_half: true,
                overtime_allowed: false,
                sudden_death_allowed: false,
                single_period: false,
                last_2_min_stop_time: false,
                half_play_duration: Duration::from_secs(600),
                half_time_duration: Duration::from_secs(120),
                team_timeout_duration: Duration::from_secs(60),
                ot_half_play_duration: Duration::from_secs(0),
                ot_half_time_duration: Duration::from_secs(0),
                pre_overtime_break: Duration::from_secs(0),
                pre_sudden_death_duration: Duration::from_secs(0),
                minimum_break: Duration::from_secs(180),
                game_block: None,
                sudden_death_max_duration: None,
            }],
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    #[test]
    fn schedule_roundtrips_through_sendable_via_from_tuple() {
        let event_id = EventId::from_partial("test-event");
        let original = sample_schedule(event_id.clone());
        let sendable: SendableSchedule = original.clone().into();
        let round_tripped: Schedule = (sendable, event_id).into();
        assert_eq!(original, round_tripped);
        // Games must be keyed by Game.number, not by insertion order or any other field.
        assert_eq!(round_tripped.games.len(), 2);
        assert!(round_tripped.games.contains_key("1"));
        assert!(round_tripped.games.contains_key("2"));
    }

    #[test]
    fn roundtrip_drops_referee_assignments_by_design() {
        // SendableSchedule has no referees_by_game_number field, so this data cannot survive
        // the trip. Asserted explicitly so the loss is a documented decision, not a surprise.
        let event_id = EventId::from_partial("test-event");
        let mut original = sample_schedule(event_id.clone());
        original.referees_by_game_number = Some(RefereesByGameNumber::new());
        let sendable: SendableSchedule = original.clone().into();
        let round_tripped: Schedule = (sendable, event_id).into();
        assert_eq!(round_tripped.referees_by_game_number, None);
    }

    const SD_MAX_RULE_PREFIX: &str = r#"{"name":"RR","teamTimeoutCount":1,"teamTimeoutsCountedPerHalf":true,"overtimeAllowed":true,"suddenDeathAllowed":true,"halfPlayDuration":900,"halfTimeDuration":180,"teamTimeoutDuration":60,"overtimeHalfPlayDuration":300,"overtimeHalfTimeDuration":180,"preOvertimeBreak":180,"preSuddenDeathDuration":60,"minimumBreak":240"#;

    #[test]
    fn timing_rule_sd_max_absent_is_none() {
        let absent = format!("{SD_MAX_RULE_PREFIX}}}");
        let rule: TimingRule = serde_json::from_str(&absent).unwrap();
        assert_eq!(rule.sudden_death_max_duration, None);

        let null = format!(r#"{SD_MAX_RULE_PREFIX},"suddenDeathMaxDuration":null}}"#);
        let rule: TimingRule = serde_json::from_str(&null).unwrap();
        assert_eq!(rule.sudden_death_max_duration, None);

        let present = format!(r#"{SD_MAX_RULE_PREFIX},"suddenDeathMaxDuration":300}}"#);
        let rule: TimingRule = serde_json::from_str(&present).unwrap();
        assert_eq!(
            rule.sudden_death_max_duration,
            Some(Duration::from_secs(300))
        );
        let config: GameConfig = rule.into();
        assert_eq!(config.sudden_death_max, Some(Duration::from_secs(300)));
    }

    #[test]
    fn timing_rule_sd_max_zero_converts_raw() {
        // The conversion stays raw; `sudden_death_limit` applies the zero rule.
        let zero = format!(r#"{SD_MAX_RULE_PREFIX},"suddenDeathMaxDuration":0}}"#);
        let rule: TimingRule = serde_json::from_str(&zero).unwrap();
        let config: GameConfig = rule.into();
        assert_eq!(config.sudden_death_max, Some(Duration::ZERO));
        assert_eq!(config.sudden_death_limit(), None);
    }
}
