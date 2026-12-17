use log::*;
use std::{
    borrow::Cow,
    cmp::{max, min},
    convert::TryInto,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use thiserror::Error;
use time::OffsetDateTime;
use tokio::{
    sync::watch,
    time::{Duration, Instant},
};
use uwh_common::{
    bundles::{BlackWhiteBundle, OptColorBundle},
    color::Color,
    config::Game as GameConfig,
    drawing_support::*,
    game_snapshot::{GamePeriod, GameSnapshot, Infraction, InfractionSnapshot, TimeoutSnapshot},
    uwhportal::schedule::{GameNumber, TimingRule},
};

pub mod penalty;
use penalty::*;
use placement::{Placement, ScheduledGame, place};
use time_jump::JumpDetector;

pub mod infraction;
use infraction::*;

mod game_stats;
pub use game_stats::RunningStats;
use game_stats::*;

mod live_details;
pub use live_details::{EnginePenalty, LiveDetails, TeamTimeout};

pub(crate) mod placement;
mod time_jump;

use crate::penalty_editor::IterHelp;

const MAX_TIME_VAL: Duration = Duration::from_secs(MAX_LONG_STRINGABLE_SECS as u64);
const RECENT_GOAL_TIME: Duration = Duration::from_secs(15);

/// Whether a goal scored at `goal_time` in `goal_period` is still being shown as the recent goal.
/// The one rule for both `generate_snapshot`'s expiry and `live_details`, so they cannot disagree.
/// It assumes a clock counting down, so on sudden death's count-up clock only a period change
/// clears the goal (existing behaviour, see `end_confirm_pause`).
fn recent_goal_showing(
    goal_period: GamePeriod,
    goal_time: Duration,
    current_period: GamePeriod,
    cur_time: Duration,
) -> bool {
    goal_period == current_period && goal_time.saturating_sub(cur_time) <= RECENT_GOAL_TIME
}

/// Whether sudden death carries on once its score-confirmation window closes. It carries on
/// only when the score is level (the deciding goal was disallowed) and there is time left to
/// play: a sudden death with a maximum that paused at 0:00 has run out, so it ends level. A
/// pure function because the app's confirm handlers return `Task`s that tests cannot observe.
fn sudden_death_resumes_after_confirm(
    scores: BlackWhiteBundle<u8>,
    counts_down: bool,
    clock_at_pause: Duration,
) -> bool {
    let ran_out = counts_down && clock_at_pause.is_zero();
    !scores.are_not_equal() && !ran_out
}

/// How much of the coming break is left when the window that confirms a tie closes on its own:
/// enough for the 0:30 warning whistle to sound, with a few seconds of notice before it.
const BREAK_LEFT_AFTER_TIE: Duration = Duration::from_secs(35);

/// The shortest break that keeps `BREAK_LEFT_AFTER_TIE`. A shorter one is split in half.
const MIN_BREAK_TO_LEAVE_TIME: Duration = Duration::from_secs(60);

/// What confirming the score does, given the score as it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmOutcome {
    /// The score is not level, so the game is over.
    GameEnds,
    /// The score is level and no extra time is to come, so the game is over as a tie.
    EndsTied,
    /// The score is level and play goes on: in overtime, in sudden death, or in the sudden
    /// death already under way once its deciding goal is taken away.
    ExtraTime,
}

/// How many times the tick will try to build a snapshot before giving up.
///
/// The same five attempts the app's original loop made, but NOT byte-identical to it: the
/// old loop ran a fifth `update()` before panicking, this returns after the fourth. Since
/// `generate_snapshot` mutates the engine, that count is a real behavioural detail rather
/// than a cosmetic one — `golden/mod.rs` documents the same difference from its side.
const SNAPSHOT_ATTEMPTS: u32 = 5;

/// What one background clock tick did, so the caller can pick the matching app message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TickKind {
    /// The game reached its end and a score-confirmation pause was armed.
    ConfirmScores,
    /// A score-confirmation pause elapsed and was closed automatically.
    AutoConfirmScores,
    /// An ordinary clock advance.
    NewSnapshot,
}

/// What a sleep catch-up did, for the app that has to react to it.
///
/// The engine answers this rather than letting the app work it out by comparing the new
/// snapshot with its own previous one. Those two questions look the same and are not:
/// the app's previous snapshot can already have been advanced to the placed game by a
/// synchronous update landing between the catch-up tick and the delivery of its queued
/// message, and the comparison then reports "nothing changed" for a catch-up that moved
/// two games.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatchUp {
    /// The engine was re-placed within the game it was already in. Only the period and
    /// the clock moved, so nothing started and nothing ended.
    SameGame,
    /// The engine was re-placed onto a different game. It owes that game the same
    /// next-game and roster refresh an ordinary kickoff gets — but NOT a result for the
    /// game left behind, which nobody played.
    NewGame,
}

/// Reported once per run when a contaminated lock is first recovered.
static POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// The shared game state.
///
/// The only way in is [`SharedGame::lock`], which survives a lock left contaminated by
/// an earlier panic. `std::sync::Mutex` marks itself poisoned when a thread panics while
/// holding it, and every later `lock().unwrap()` then panics too — which is how one
/// recoverable fault in the background clock updater used to kill the whole application.
///
/// This is a newtype rather than a helper function on purpose. A helper still leaves
/// `self.tm.lock().unwrap()` available to anyone who does not know to avoid it, and a
/// first attempt at this fix did exactly that: it converted 39 call sites by text and
/// silently missed five more that spanned three lines, three of them on the redraw path
/// the crash actually travelled. Here the inner `Mutex` is unreachable and `lock`
/// returns the guard directly, so the dangerous form does not compile — the mistake is
/// unrepresentable rather than merely discouraged.
#[derive(Debug, Clone)]
pub struct SharedGame(Arc<Mutex<TournamentManager>>);

impl SharedGame {
    pub fn new(tm: TournamentManager) -> Self {
        Self(Arc::new(Mutex::new(tm)))
    }

    /// Borrow the game state, recovering a contaminated lock rather than panicking.
    ///
    /// This hides nothing: the panic that caused the contamination was already written
    /// to the log by `log_panics`, and the clock updater logs its own failures in full.
    /// Reporting once per run keeps a redraw loop from repeating the same line every
    /// frame.
    pub fn lock(&self) -> MutexGuard<'_, TournamentManager> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(contaminated) => {
                // Announced once per run, deliberately. An earlier version re-armed this
                // after each recovery so that a second, unrelated tear would also be
                // announced — but a repeatedly-panicking tick then wrote this line on
                // every retry, and because the log file rotates by size that flood pushes
                // out the very panic record the message tells the reader to find.
                //
                // Nothing is lost by announcing once: `log_panics` already records EVERY
                // panic, with its backtrace, individually. This line's only job is to say
                // that the app is running on recovered state at all.
                if !POISON_REPORTED.swap(true, Ordering::Relaxed) {
                    error!(
                        "Recovered a contaminated game-state lock: an operation panicked \
                         while holding it. Every such panic is recorded separately in this \
                         log. Continuing with the last known state."
                    );
                }
                // Leave the lock usable so a later tear is a fresh `Err` rather than a
                // permanent one; the announcement above is what is rate-limited, not the
                // recovery.
                self.0.clear_poison();
                contaminated.into_inner()
            }
        }
    }

    /// Whether the lock is currently contaminated. Test-only.
    #[cfg(test)]
    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }

    /// Take a raw handle for a thread that must contaminate the lock. Test-only.
    #[cfg(test)]
    pub fn raw_for_test(&self) -> Arc<Mutex<TournamentManager>> {
        Arc::clone(&self.0)
    }
}

#[derive(Debug)]
pub struct TournamentManager {
    config: GameConfig,
    game_number: GameNumber,
    game_start_time: Instant,
    current_period: GamePeriod,
    clock_state: ClockState,
    timeout_state: Option<TimeoutState>,
    timeouts_used: BlackWhiteBundle<u16>,
    scores: BlackWhiteBundle<u8>,
    penalties: BlackWhiteBundle<Vec<Penalty>>,
    warnings: BlackWhiteBundle<Vec<InfractionDetails>>,
    fouls: OptColorBundle<Vec<InfractionDetails>>,
    has_reset: bool,
    start_stop_tx: watch::Sender<bool>,
    start_stop_rx: watch::Receiver<bool>,
    next_game: Option<NextGameInfo>,
    /// Every game on the selected court, sorted by start time — what a catch-up
    /// after a sleep needs to find the true schedule position. Distinct from
    /// `next_game`, which is only ever one game ahead. Empty in manual mode, and
    /// empty of any game whose timing rule could not be resolved.
    court_schedule: Vec<ScheduledGame>,
    /// Previous tick's pair of clock readings, for spotting a sleep. See `time_jump`.
    jump_detector: JumpDetector,
    /// Set when a catch-up has just moved the engine, and says whether it changed game.
    /// The app reads and clears it so it can tell a catch-up apart from a game genuinely
    /// ending or starting — the period transition alone looks identical, and reading it
    /// as a game ending would submit a result for a game that was slept through.
    ///
    /// Whether the game changed is recorded HERE rather than left for the app to infer,
    /// because only the engine knows it for certain. See [`CatchUp`].
    catch_up_pending: Option<CatchUp>,
    /// Set when the app has established that the selected court has no game after the
    /// one in progress. Distinct from `next_game: None`, which only means "not known
    /// yet" — this one is a definite answer, and it stops the engine both from
    /// guessing a number and from starting a game it cannot identify.
    no_next_game: bool,
    /// True while the refbox is linked to a schedule source (portal or custom
    /// site). Sequential numbering is the specification in manual mode, where
    /// there is no schedule to contradict it; while linked, a number no schedule
    /// supplied is a guess, and a guessed number is another court's game.
    schedule_linked: bool,
    /// How far the automatic advance moves the game number on, in games: one
    /// per court in use. Only ever consulted on the manual path below, which
    /// is the only place a number is derived rather than supplied.
    game_number_step: u32,
    next_scheduled_start: Option<Instant>,
    /// Set when the next game's start moved between games while the break clock could
    /// not be re-timed — during a timeout, or with the clock stopped. The next refresh
    /// after the clock runs again pays it, even though that refresh carries the start
    /// already stored and so looks unchanged. Cleared wherever the break is set afresh,
    /// from the schedule or by the operator, since that break owes nothing.
    retime_owed: bool,
    /// Set when a game was applied while a timeout was on screen (a REFRESH revive, a
    /// Settings pick, or the restore after a relaunch), so its break countdown is held
    /// until that timeout ends (PO rulings 2026-11-02 and 2026-11-03). The game is recorded at once; only the countdown waits. `end_timeout`
    /// pays it by timing the break from the stored start, never shorter than the minimum
    /// break.
    ///
    /// Without it both proven orders kicked a game off wrongly. A: a timeout started on a
    /// running break, a refresh finished the court, a second refresh revived it — the
    /// timeout's running clock hid the parked game clock, so the revive only marked a
    /// re-time owed, and ending the timeout restarted the parked 0:00 clock: kickoff on
    /// the next tick. B: a timeout started on the parked court, then a refresh revived
    /// it — the break started under the timeout and the first half kicked off with REF
    /// TIMEOUT still on screen.
    ///
    /// Cleared wherever `retime_owed` is, and by `set_no_next_game`: a break the operator
    /// or the schedule has set afresh since owes nothing, and a later `end_timeout` must
    /// not override it.
    break_owed_after_timeout: bool,
    /// Scheduled start of the game currently in progress (portal printed time when
    /// present, else the Game Block grid slot). Set at `start_game`. `None` before
    /// the first game. Anchors RESTART's grid slot (`restart_game`); DELAY no longer
    /// reads it.
    current_scheduled_start: Option<Instant>,
    /// The value `next_scheduled_start` held at this game's kickoff: its Game Block
    /// grid slot, which can differ from its printed start. Kickoff moves the grid on
    /// to the following game, so a RESTART reads this to put the grid back exactly.
    /// Same lifecycle as `current_scheduled_start`. After a sleep catch-up places a
    /// game, this holds the slot of the game that was due before the sleep; catch-up
    /// only places games with printed starts, so the break is unaffected.
    current_grid_slot: Option<Instant>,
    reset_game_time: Duration,
    recent_goal: Option<(Color, u8, GamePeriod, Duration)>,
    current_game_stats: GameStats,
    last_game_info: Option<LastGameInfo>,
    time_pause_confirmation: Option<ConfirmPause>,
}

impl TournamentManager {
    pub fn new(config: GameConfig) -> Self {
        let (start_stop_tx, start_stop_rx) = watch::channel(false);
        Self {
            game_number: "0".to_string(),
            game_start_time: Instant::now(),
            current_period: GamePeriod::BetweenGames,
            clock_state: ClockState::Stopped {
                clock_time: config.nominal_break,
            },
            timeout_state: None,
            timeouts_used: Default::default(),
            scores: Default::default(),
            penalties: Default::default(),
            warnings: Default::default(),
            fouls: Default::default(),
            has_reset: true,
            start_stop_tx,
            start_stop_rx,
            next_game: None,
            court_schedule: Vec::new(),
            jump_detector: JumpDetector::default(),
            catch_up_pending: None,
            no_next_game: false,
            schedule_linked: false,
            game_number_step: 1,
            next_scheduled_start: None,
            retime_owed: false,
            break_owed_after_timeout: false,
            current_scheduled_start: None,
            current_grid_slot: None,
            reset_game_time: config.nominal_break,
            config,
            recent_goal: None,
            current_game_stats: GameStats::new("0"),
            last_game_info: None,
            time_pause_confirmation: None,
        }
    }

    pub fn clock_is_running(&self) -> bool {
        match &self.timeout_state {
            Some(TimeoutState::Team(_, cs))
            | Some(TimeoutState::Ref(cs))
            | Some(TimeoutState::PenaltyShot(cs))
            | Some(TimeoutState::RugbyPenaltyShot(cs)) => cs.is_running(),
            None => self.clock_state.is_running(),
        }
    }

    /// Whether the GAME clock is running -- unlike [`Self::clock_is_running`],
    /// which reports the timeout clock whenever a timeout exists. False while
    /// the score-confirmation pause is open, since that pause holds the game
    /// clock. Read-only.
    pub fn game_clock_running(&self) -> bool {
        self.clock_state.is_running() && self.time_pause_confirmation.is_none()
    }

    pub fn add_score(&mut self, color: Color, player_num: u8, now: Instant) {
        let clock_time = self.game_clock_time(now);
        self.add_score_at(color, player_num, clock_time, now);
    }

    /// Record a goal whose period-clock reading was captured earlier.
    ///
    /// `add_deciding_goal` must read the clock BEFORE it opens the score-confirmation window,
    /// because `pause_for_confirm` freezes `clock_state` at 10 ms; recording the goal afterwards
    /// would stamp it 0.01 s into sudden death instead of its real reading.
    fn add_score_at(
        &mut self,
        color: Color,
        player_num: u8,
        clock_time: Option<Duration>,
        now: Instant,
    ) {
        info!(
            "{} Score by {color} player #{player_num}",
            self.status_string(now)
        );
        self.current_game_stats
            .add_goal(self.current_period, clock_time, color, player_num, now);
        self.recent_goal = clock_time.map(|time| (color, player_num, self.current_period, time));
        let mut scores = self.scores;
        scores[color] += 1;
        self.set_scores(scores, now);
    }

    /// Record the goal that ends sudden death, behind the score-confirmation window.
    ///
    /// **The order of the two steps is load-bearing.** `set_scores` ends the game immediately for
    /// an untied sudden-death score unless a confirm pause is already armed, which moves the
    /// period to `BetweenGames`; `pause_for_confirm` would then reach its
    /// `GamePeriod::BetweenGames => unreachable!()` arm and panic while the game-state lock is
    /// held, taking the app down on the operator's next touch. Arming the window first makes the
    /// goal safe to record and leaves the window intact, so the game ends when the window
    /// resolves — whether the operator confirms it or it simply expires.
    ///
    /// `pause_for_confirm` does not change `current_period`, so the goal is still recorded
    /// against `SuddenDeath`.
    ///
    /// **A second call while the window is already open is ignored.** Sudden death ends on the
    /// first goal, so there is no such thing as a second deciding goal; a repeat call is a
    /// duplicate delivery of the first (a touchscreen bounce reaching
    /// `Message::AddNewScore` twice before the view rebuilds), not a new goal. Without this
    /// guard the repeat scored again AND re-armed the window, which recomputes `clock_at_pause`
    /// from the frozen 10 ms clock — so the game ended on an inflated score with a phantom goal
    /// stamped 0.01 s into sudden death. Holding the score where it is matches what the app did
    /// before the score was committed at scoring time.
    ///
    /// # Errors
    /// Only from `pause_for_confirm`, which cannot fail in sudden death: it accepts a stopped
    /// clock and clears any active timeout. The `?` is a backstop, not an expected path.
    ///
    /// # Panics
    /// Call this only in `SuddenDeath`. `pause_for_confirm`'s `clock_at_pause` match declares
    /// every period other than `SuddenDeath` and the last scheduled ones (see
    /// [`Self::in_last_scheduled_period`]) unreachable, so calling this in any of those panics.
    /// The `debug_assert` names the requirement; it does not make it safe.
    pub fn add_deciding_goal(&mut self, color: Color, player_num: u8, now: Instant) -> Result<()> {
        debug_assert_eq!(
            self.current_period,
            GamePeriod::SuddenDeath,
            "add_deciding_goal is only for the goal that ends sudden death"
        );
        if self.in_score_confirm_pause() {
            warn!(
                "{} Ignoring a repeat deciding goal for {color}: the score-confirmation window \
                 is already open, so sudden death has already been decided",
                self.status_string(now)
            );
            return Ok(());
        }
        let clock_time = self.game_clock_time(now);
        self.pause_for_confirm(now)?;
        self.add_score_at(color, player_num, clock_time, now);
        Ok(())
    }

    /// Record a goal the operator adds while the score-confirmation window is open. Returns
    /// `false`, changing nothing, when no window is open: it can close on its own just before
    /// the operator's tap arrives, and the goal would then land in the next game.
    ///
    /// The clock has run out, so it cannot say when the goal was scored: the goal is stamped with
    /// one second left in the period. In sudden death it takes the time the clock stopped at,
    /// unless that is 0:00 because a maximum ran out.
    pub fn add_goal_in_confirm(&mut self, color: Color, player_num: u8, now: Instant) -> bool {
        const BEFORE_THE_END: Duration = Duration::from_secs(1);

        let Some(pause) = &self.time_pause_confirmation else {
            return false;
        };
        let clock_time =
            if self.current_period == GamePeriod::SuddenDeath && !pause.clock_time.is_zero() {
                pause.clock_time
            } else {
                BEFORE_THE_END
            };
        self.add_score_at(color, player_num, Some(clock_time), now);
        true
    }

    /// Change one team's total by one while the score-confirmation window is open. Returns
    /// `false`, changing nothing, when no window is open: it can close on its own just before
    /// the operator's tap arrives, and the change would then land on a finished game.
    ///
    /// Only the total changes, as for any score edit: the goal list keeps every goal.
    pub fn change_score_in_confirm(&mut self, color: Color, increase: bool, now: Instant) -> bool {
        if !self.in_score_confirm_pause() {
            return false;
        }
        let mut scores = self.scores;
        scores[color] = if increase {
            scores[color].saturating_add(1)
        } else {
            scores[color].saturating_sub(1)
        };
        self.set_scores(scores, now);
        true
    }

    /// Apply an edited score that ends sudden death, behind the score-confirmation window.
    ///
    /// Same load-bearing order as [`Self::add_deciding_goal`], for the same reason. No goal is
    /// recorded: an edit is the operator stating a score, not scoring one.
    ///
    /// **The window is armed only when the score actually decides the game, and only when one is
    /// not already open.** A tie decides nothing, and arming a window for it would freeze the
    /// sudden-death clock (at 10 ms, without a maximum) behind a window whose expiry then changes nothing — the game
    /// would sit stopped with the clock wrong. The score is still applied in that case; refusing
    /// it would silently discard the operator's edit. The guard lives here rather than at the one
    /// call site that currently checks, so a future caller cannot reintroduce the trap.
    ///
    /// # Errors
    /// As [`Self::add_deciding_goal`].
    ///
    /// # Panics
    /// As [`Self::add_deciding_goal`]: sudden death only.
    pub fn set_deciding_scores(
        &mut self,
        scores: BlackWhiteBundle<u8>,
        now: Instant,
    ) -> Result<()> {
        debug_assert_eq!(
            self.current_period,
            GamePeriod::SuddenDeath,
            "set_deciding_scores is only for a score that ends sudden death"
        );
        if !scores.are_not_equal() {
            warn!(
                "{} Deciding score {scores} is tied, so it decides nothing: applying it without \
                 opening a score-confirmation window",
                self.status_string(now)
            );
            self.set_scores(scores, now);
            return Ok(());
        }
        if self.in_score_confirm_pause() {
            // The window is already open and already ends the game; re-arming it would reset its
            // countdown and recompute `clock_at_pause` from the frozen clock. Applying the score
            // is still right — this is the operator restating the final score.
            self.set_scores(scores, now);
            return Ok(());
        }
        self.pause_for_confirm(now)?;
        self.set_scores(scores, now);
        Ok(())
    }

    pub fn get_scores(&self) -> BlackWhiteBundle<u8> {
        self.scores
    }

    pub fn set_scores(&mut self, scores: BlackWhiteBundle<u8>, now: Instant) {
        self.scores = scores;
        info!("{} Scores set to {scores}", self.status_string(now));

        if self.current_period == GamePeriod::SuddenDeath
            && scores.black != scores.white
            && !self.in_score_confirm_pause()
        {
            self.end_game(now);
        }

        self.lengthen_confirm_pause();
    }

    pub fn current_period(&self) -> GamePeriod {
        self.current_period
    }

    pub fn config(&self) -> &GameConfig {
        &self.config
    }

    /// Whether a sudden death under the engine's live config counts down to a maximum. Read
    /// from the engine's config, never the app's settings copy, which lags a Portal game's
    /// timing until APPLY.
    pub fn sd_counts_down(&self) -> bool {
        !GamePeriod::SuddenDeath.counts_up(&self.config)
    }

    /// Whether the game is in a sudden death that counts down to a maximum.
    fn in_timed_sudden_death(&self) -> bool {
        self.current_period == GamePeriod::SuddenDeath && self.sd_counts_down()
    }

    pub fn next_game_info(&self) -> &Option<NextGameInfo> {
        &self.next_game
    }

    /// The config can only be modified between games
    pub fn set_config(&mut self, config: GameConfig) -> Result<()> {
        if self.current_period != GamePeriod::BetweenGames {
            return Err(TournamentManagerError::GameInProgress);
        }
        self.config = config;
        Ok(())
    }

    pub(crate) fn last_game_info(&self) -> Option<&LastGameInfo> {
        self.last_game_info.as_ref()
    }

    pub fn clear_scheduled_game_start(&mut self) {
        self.next_scheduled_start = None;
    }

    /// Drop any loaded next-game info and Game Block grid slot WITHOUT touching the
    /// running clock. Used on KeepGameAndApply when switching to manual mid-game: the
    /// in-progress game keeps running, and when it ends the between-games break falls
    /// back to the nominal break.
    pub fn clear_portal_next_game(&mut self) {
        self.next_game = None;
        self.next_scheduled_start = None;
        self.no_next_game = false;
        // No game, so no break is owed to one.
        self.break_owed_after_timeout = false;
    }

    /// Return to the fresh-manual-launch before-game state: forget any loaded next-game
    /// info and the Game Block grid slot, drop the schedule link, reset the game number,
    /// and start the break clock counting down from the nominal break. Mirrors the app's
    /// startup sequence (`TournamentManager::new` leaves the clock stopped, then
    /// `start_clock` runs), so the before-game time counts down like a fresh launch
    /// rather than sitting frozen.
    /// Precondition: called only in `BetweenGames`, and only where the app is committing
    /// to `GameSource::Manual` (the apply path and the EndGameAndApply confirmation
    /// guarantee both; each calls `commit_source(GameSource::Manual)` on the same Apply,
    /// so the app's view of linkage and the engine's agree either way).
    pub fn reset_to_manual_break(&mut self, now: Instant) {
        self.clear_portal_next_game();
        // A manual break is by definition not tied to anyone's schedule. Both halves of
        // `no_startable_next_game` have to go, not just one: `clear_portal_next_game`
        // above drops `no_next_game`, and leaving `schedule_linked` standing would make
        // the `start_clock` at the end of this very method refuse — the break would sit
        // frozen and the next game would go unnamed, which is the finished-court state
        // this reset exists to leave.
        self.set_schedule_linked(false);
        // Reset to the fresh-launch default so the game selection clears, matching TournamentManager::new.
        self.game_number = "0".to_string();
        self.start_nominal_break(now);
    }

    /// Reset the clock and game number for a move to a **different site**: forget
    /// the previous site's next-game info and number, put the schedule link in step
    /// with the app, and hold the clock until that site names a game.
    ///
    /// Deliberately not `reset_to_manual_break`. That method drops the schedule
    /// link so its own `start_clock` is not refused, which is right for the manual
    /// path it is named for and wrong for a site switch: the app is committing a
    /// *remote* source, and an engine left unlinked resumes arithmetic numbering.
    /// The nominal break it then starts expires unattended and auto-starts a
    /// phantom game on the site just switched to, posting a result against it —
    /// the invented game this whole area exists to prevent.
    pub fn reset_for_site_switch(&mut self, linked: bool, now: Instant) {
        self.clear_portal_next_game();
        // A move on the previous site's schedule means nothing on this one.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;
        self.set_schedule_linked(linked);
        // The previous site's number names nothing here; back to the fresh-launch
        // default so the game selection reads as empty.
        self.game_number = "0".to_string();
        if self.no_startable_next_game() {
            // Nothing to count down to until the operator picks. Same parked state
            // a court that played out its schedule is left in.
            self.clock_state = ClockState::Stopped {
                clock_time: Duration::ZERO,
            };
            // Or the updater keeps waking for a clock it believes is running. But not
            // while a ref timeout clock still counts up on screen: telling the updater
            // "stopped" froze it, as in `set_no_next_game`. `end_timeout` notifies
            // once that timeout ends with nothing left to restart.
            if !self.clock_is_running() {
                self.send_clock_running(false);
            }
            self.reset_game_time = Duration::ZERO;
        } else {
            self.start_nominal_break(now);
        }
    }

    pub fn game_number(&self) -> GameNumber {
        self.game_number.clone()
    }

    /// Replace the selected court's game list. Called by the app whenever the
    /// schedule or the selected court changes, including a change to manual mode,
    /// which clears it.
    ///
    /// Sorted here rather than trusting the caller: `placement::place` walks the
    /// slice in order and would misreport a break for an out-of-order list.
    pub fn set_court_schedule(&mut self, mut games: Vec<ScheduledGame>) {
        games.sort_by_key(|game| game.start_time);
        info!("Court schedule set: {} games", games.len());
        self.court_schedule = games;
    }

    /// Test-only: production code reads the field directly. Mirrors the existing
    /// `set_period_and_game_clock_time` convention rather than an `allow(dead_code)`.
    #[cfg(test)]
    pub(crate) fn court_schedule(&self) -> &[ScheduledGame] {
        &self.court_schedule
    }

    pub fn next_game_number(&self) -> GameNumber {
        if let Some(ref info) = self.next_game {
            return info.number.clone();
        }

        if self.no_next_game || self.schedule_linked {
            // Blank means "no next game on this court" — `GameSnapshot::next_game_number`
            // reports `None` for it. Guessing here would name another court's game.
            return GameNumber::new();
        }

        match self.game_number.parse::<u32>() {
            // No game has been played yet, so there is nothing to count on
            // from: the first game of a session is game 1 on every court.
            // Stepping here would open the day on the *last* court's number --
            // game 3 of 3 -- which is the collision the step exists to avoid.
            // The operator sets the other courts' starting numbers by hand.
            Ok(0) => "1".to_string(),
            Ok(num) => (num + self.game_number_step).to_string(),
            // Unlinked, so numbering simply resumes at 1 and the operator keeps running
            // games (Eric's ruling, 2026-09-05). There is no schedule to restart and no
            // portal game to post a result against, so nothing is at risk here.
            //
            // Reachable, contrary to the earlier comment here that called it a bug that
            // could not happen: switching to manual mid-game with KEEP GAME
            // (`ConfirmationOption::KeepGameAndApply`) drops the schedule link but
            // deliberately leaves the running game's portal number -- "G27" -- in place,
            // because that is still the name of the game on the clock. When it ends,
            // manual numbering has nothing to count on from.
            //
            // The dangerous guess is the linked one, and it is refused above with a
            // blank: there an invented number names a real game on another court.
            //
            // Deliberately silent: this is a getter, called from `generate_snapshot` on
            // every clock tick and from all four sites of `no_startable_next_game`.
            // Logging here floods the rolling log for as long as the state lasts and
            // rolls the surrounding diagnostics out of it. `set_game_number` reports it
            // once instead, where the value enters.
            Err(_) => "1".to_string(),
        }
    }

    pub fn set_schedule_linked(&mut self, linked: bool) {
        if self.schedule_linked != linked {
            info!("Schedule-linked set to {linked}");
        }
        self.schedule_linked = linked;
    }

    /// Sets how far the automatic advance moves the game number on: one step
    /// per court in use.
    ///
    /// On a two-court event each box runs every second game, so the court
    /// typed as 1 runs 1, 3, 5 while the court typed as 2 runs 2, 4, 6. Only
    /// the automatic advance is affected -- a number the operator types
    /// arrives through `set_next_game` and is honoured exactly.
    ///
    /// Clamped to at least one here rather than at the call sites: a step of
    /// zero would hand out the same game number forever, and the value comes
    /// from a config file that is editable by hand.
    pub fn set_game_number_step(&mut self, step: u32) {
        let step = step.max(1);
        if self.game_number_step != step {
            info!("Game number step set to {step}");
        }
        self.game_number_step = step;
    }

    /// No game can legitimately be started next — which is exactly the question
    /// `next_game_number` already answers with a blank.
    ///
    /// Asked rather than re-derived, because the blank has three causes and the
    /// re-derivation only covered two: the court is known to be finished, we are
    /// linked to a schedule that has not named a game, **or** the manual number
    /// will not parse so no arithmetic can name one. Testing the flags instead
    /// missed that third case, leaving the engine believing a game was startable
    /// while every surface that reads the number showed there was none.
    fn no_startable_next_game(&self) -> bool {
        self.next_game_number().is_empty()
    }

    pub fn set_game_number<S: ToString>(&mut self, number: S) {
        self.game_number = number.to_string();
        info!("Game Number set to {}", self.game_number);
        // Reported here, once, rather than from `next_game_number` — which is a
        // getter on the per-tick snapshot path. Only when unlinked: a schedule
        // legitimately supplies non-numeric numbers ("G27"), and while linked the
        // engine never names a next game by arithmetic anyway, so there is nothing
        // wrong to report. Unlinked, it means numbering cannot continue FROM this value,
        // so the next game will be 1 rather than this number plus one -- worth a line in
        // the log, but no longer an error now that the engine carries on.
        if !self.schedule_linked && self.game_number.parse::<u32>().is_err() {
            warn!(
                "Manual game number '{}' is not an integer; the next game will be numbered 1",
                self.game_number
            );
        }
    }

    pub fn set_next_game(&mut self, info: NextGameInfo) {
        info!("Next Game Info set to {info:?}");
        self.next_game = Some(info);
        self.no_next_game = false;
    }

    /// Store `info` exactly as `set_next_game` does, and if the next game's start has
    /// moved while a break is counting down toward it, re-time that break to the new
    /// start. Returns `true` only when it re-timed the break.
    ///
    /// **Only when the start changed.** The schedule is fetched again on every REFRESH
    /// and at the end of every game. An operator who corrected the break with TIME EDIT
    /// must keep that correction through a refresh that does not move the game (PO
    /// ruling 2026-10-31), so a start that is unchanged — the same instant, in whatever
    /// offset — leaves the clock alone.
    ///
    /// **A stopped clock is left stopped, and the re-time is owed.** A move that
    /// arrives during a timeout between games, or while the break clock is stopped,
    /// is stored but not applied (PO ruling 2026-10-31). Every later refresh would
    /// then see the stored start as unchanged and the move would never reach the
    /// clock, so `retime_owed` remembers it: the first refresh after the clock runs
    /// again re-times the break. A TIME EDIT or a freshly set break cancels it.
    ///
    /// **The reset point is shifted, not re-armed.** It belongs to the countdown being
    /// replaced, and re-arming it against a freshly floored break moves it — on a break
    /// shorter than `post_game_duration`, all the way to 0:00, holding the old score on
    /// screen until kickoff (see the comment in `apply_next_game_start`). Shifting it by
    /// the change keeps the score clearing at the same moment it was already due — as
    /// long as the new break still reaches that moment. When the new break is shorter
    /// than the time left before the clear, the shift saturates the reset point to 0:00
    /// and the old score stays on screen until kickoff, the same thing `end_game` does
    /// for any break shorter than `post_game_duration`.
    pub fn set_next_game_and_retime(&mut self, info: NextGameInfo, now: Instant) -> bool {
        let old_start = self.next_game.as_ref().and_then(|i| i.start_time);
        let new_start = info.start_time;
        let moved = new_start.is_some() && new_start != old_start;
        self.set_next_game(info);

        if self.current_period != GamePeriod::BetweenGames {
            return false;
        }
        if self.timeout_state.is_some()
            || !matches!(self.clock_state, ClockState::CountingDown { .. })
        {
            if moved {
                info!(
                    "{} Next game's start moved while the break clock is stopped; \
                     re-timing once it runs again",
                    self.status_string(now),
                );
                self.retime_owed = true;
            }
            return false;
        }
        if new_start.is_none() || !(moved || self.retime_owed) {
            return false;
        }

        let Some(remaining_now) = self.game_clock_time(now) else {
            return false;
        };
        let until_clear = remaining_now.saturating_sub(self.reset_game_time);

        let new_remaining = self.calc_time_to_next_game(now, now);
        self.clock_state = ClockState::CountingDown {
            start_time: now,
            time_remaining_at_start: new_remaining,
        };
        if !self.has_reset {
            self.reset_game_time = new_remaining.saturating_sub(until_clear);
        }
        let why = if moved {
            "Next game's start moved"
        } else {
            "Applying a start move that arrived while the break clock was stopped"
        };
        self.retime_owed = false;
        self.break_owed_after_timeout = false;
        // The clock was already running, but the updater sleeps until the next whole
        // second of the countdown it last saw. This makes it work out its wake again
        // from the new one.
        self.send_clock_running(true);

        info!(
            "{} {why}; re-timed the break from {remaining_now:?} to {new_remaining:?}",
            self.status_string(now),
        );
        true
    }

    /// Whether this court is finished: between games, with no game it can start next, and
    /// the break clock parked rather than counting down.
    ///
    /// Reads the GAME clock, never `clock_is_running`, which reports the timeout clock
    /// whenever a timeout exists. That was proven order A of the 2026-11-02 probe: a REF
    /// TIMEOUT counting up on a parked court made it look running, so the app treated a
    /// revive as a re-time of a live break and the game kicked off at 0:00.
    pub fn court_is_parked(&self) -> bool {
        self.current_period == GamePeriod::BetweenGames
            && self.no_startable_next_game()
            && !self.clock_state.is_running()
    }

    /// Bring a parked court back to life with the game a schedule just named for it.
    /// Returns `Ok(true)` when the break is counting down now, and `Ok(false)` when the
    /// countdown is held until a timeout on screen ends.
    ///
    /// The game is recorded at once; under a timeout the countdown waits for the
    /// timeout's end — the rule every break countdown follows, set out in
    /// `apply_next_game_start`.
    pub fn revive_court(&mut self, info: NextGameInfo, now: Instant) -> Result<bool> {
        if self.current_period != GamePeriod::BetweenGames {
            return Err(TournamentManagerError::GameInProgress);
        }
        self.set_next_game(info);
        self.apply_next_game_start(now)?;
        Ok(self.timeout_state.is_none())
    }

    /// The operator's Settings pick of the next game, on a schedule-linked court.
    ///
    /// The game is recorded at once and the break counts down to it; under a timeout the
    /// countdown waits for the timeout's end, the same rule as a reviving REFRESH (PO
    /// rulings 2026-11-02 and 2026-11-03; see `apply_next_game_start`). Not routed
    /// through `revive_court`, which stays the parked-court REFRESH path.
    pub fn apply_picked_game(&mut self, info: NextGameInfo, now: Instant) -> Result<()> {
        self.set_next_game(info);
        self.apply_next_game_start(now)
    }

    /// Record that the selected court has no game after the one in progress. Reported
    /// as a blank next-game number, and honoured by the between-games countdown and by
    /// `start_play_now`, neither of which will start a game in this state.
    ///
    /// A break already counting down is parked at 0:00 here, so that the clock agrees
    /// with the banner the blank number produces (Eric's ruling, 2026-09-04). Without
    /// it a refresh that moved the upcoming game off this court left the countdown
    /// running for its remaining minutes under an `END --:--` banner, with the break
    /// sounds suppressed and the mid-break reset still due — which wiped the finished
    /// game's score off the screen part-way through. Parking also leaves exactly the
    /// state a court that played to the end of its own schedule is left in, rather
    /// than a second, subtly different one.
    ///
    /// **Only between games.** This is called at kickoff too — a court is known to be
    /// finished from the moment its last game starts — and stopping the clock there
    /// would freeze the game itself. The period test is what keeps criterion 8 (the
    /// last game still gets its half-time whistle and second half) working.
    pub fn set_no_next_game(&mut self) {
        info!("No further games scheduled on this court");
        self.next_game = None;
        self.no_next_game = true;
        // No game to re-time the break toward.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;
        // A game that is never coming has no scheduled start. Left set, the Game Block
        // grid slot it would have used still projects a start time, and DELAY reads the
        // gap to it — a figure that grows for as long as the refbox stays open.
        self.next_scheduled_start = None;

        if self.current_period == GamePeriod::BetweenGames && self.clock_is_running() {
            info!("No game to count down to; parking the break clock at 0:00");
            self.clock_state = ClockState::Stopped {
                clock_time: Duration::ZERO,
            };
            // Or the updater goes on waking for a clock it believes is running, whose
            // next-update instant is now — a hot loop. Same reason `end_game` notifies
            // on this path. But only when nothing on screen still runs: under a REF
            // TIMEOUT counting up, `clock_is_running` is the timeout clock, and telling
            // the updater "stopped" froze that clock on screen. `end_timeout` notifies
            // instead, once the timeout ends with nothing left to restart.
            if !self.clock_is_running() {
                self.send_clock_running(false);
            }
            // The mid-break reset only runs inside a `CountingDown` arm, so a stopped
            // clock never reaches it and the final score stays on screen.
            self.reset_game_time = Duration::ZERO;
        }
    }

    pub fn reset_game(&mut self, now: Instant) {
        info!("{} Resetting Game", self.status_string(now));
        let was_running = self.clock_is_running();

        self.current_period = GamePeriod::BetweenGames;
        self.clock_state = ClockState::Stopped {
            clock_time: self.config.minimum_break,
        };
        // Resetting the game sets the break afresh, so nothing is owed to it.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;
        self.timeout_state = None;
        self.reset();

        if was_running && !self.start_game_clock(now) {
            // The restart was refused: a court with no startable next game has nothing to
            // count down to. The clock is parked, but the updater still has it cached as
            // running, and a stopped clock it believes is running yields a next-wake
            // instant of `now` — a hot loop. The other park sites in this file
            // (`end_game`, `set_no_next_game`, `reset_for_site_switch`, and `update()`'s
            // between-games expiry) notify for the same reason, though `set_no_next_game`,
            // `reset_for_site_switch` and `update()`'s expiry only when nothing on screen
            // still runs. Unconditional is right here: the timeout was cleared above, so no
            // timeout clock is left running.
            self.send_clock_running(false);
        }
    }

    /// Throw away the game in play and go back to the break before it, counting down to
    /// the same game again: the mid-game RESTART button.
    ///
    /// `info` is the game being restarted — its own number, timing rule and start —
    /// looked up afresh by the app, since the engine dropped its copy at kickoff.
    ///
    /// **Nothing is recorded.** This never calls `end_game`, which is what writes
    /// `last_game_info` and so what files a result. A restarted game was not played,
    /// and the result on record stays the previous game's.
    ///
    /// **Only during a game.** Between games there is nothing to restart, and the
    /// break, the next game and the finished game's score are all left exactly as
    /// they were.
    ///
    /// The order below matters; each step is placed to avoid a specific trap:
    ///
    /// 1. This game's own scheduled slot is read first, because `reset()` clears it.
    /// 2. The game is stored as the next game **before** the reset. `reset()` names the
    ///    fresh stats from `next_game_number()`, which mid-game still reads the game
    ///    AFTER this one — or a blank on the court's last game. Storing first also
    ///    clears `no_next_game`, so a restarted last game has a game to count down to.
    /// 3. A pending score confirmation is dropped. A restart discards the game, so a
    ///    pending score confirmation has nothing left to confirm — and `reset_game`
    ///    does not clear it, so left set it would stop the break clock reading as
    ///    running and stop the restarted game's second half ending on its own.
    /// 4. `reset_game` clears the period, timeouts, scores, penalties, fouls and
    ///    warnings, and any owed re-time.
    /// 5. The Game Block projection is put back to this game's grid slot as it stood at
    ///    kickoff, or to the game's scheduled start when there was no grid then (the
    ///    session's first game). Kickoff moved it on to the following game's slot; left
    ///    there, a game with no published start would count down to the wrong slot, and
    ///    `start_game` would then date the restarted game's DELAY from it. The printed
    ///    start is not used when a grid existed, because it can differ from the slot
    ///    and every later game's slot is projected from this one. The time-jump
    ///    detector is rebased here too, for the reason `start_clock` gives.
    /// 6. `apply_next_game_start` applies the timing rule and sets the break to the
    ///    time until the start, never less than `minimum_break`.
    /// 7. The updater is notified unconditionally. When the clock was already running
    ///    it sleeps until the next whole second of the countdown it last saw — the
    ///    same reason `set_next_game_and_retime` gives — and the paths above only
    ///    notify when the clock was stopped.
    pub fn restart_game(&mut self, info: NextGameInfo, now: Instant) -> Result<()> {
        if self.current_period == GamePeriod::BetweenGames {
            return Err(TournamentManagerError::NotInGame);
        }

        let this_slot = self.current_grid_slot.or(self.current_scheduled_start);
        self.set_next_game(info);
        self.time_pause_confirmation = None;
        self.reset_game(now);
        if this_slot.is_some() {
            self.next_scheduled_start = this_slot;
        }
        // The game is usually stopped before a restart, and no tick runs while the clock
        // is stopped, so the jump detector saw nothing during the hold. Rebasing here
        // stops the held period being reported as lost time on the first tick of the
        // break and re-placing the game the operator has just restarted by hand — the
        // same reason `start_clock` gives.
        self.jump_detector = JumpDetector::default();
        self.apply_next_game_start(now)?;
        self.send_clock_running(true);

        info!(
            "{} Restarted game {}; break set to {:?}",
            self.status_string(now),
            self.next_game_number(),
            self.game_clock_time(now),
        );
        Ok(())
    }

    fn reset(&mut self) {
        self.scores = Default::default();
        self.penalties.iter_mut().for_each(|(_, p)| p.clear());
        self.warnings.iter_mut().for_each(|(_, w)| w.clear());
        self.fouls.iter_mut().for_each(|(_, f)| f.clear());
        self.current_game_stats = GameStats::new(self.next_game_number());
        self.current_scheduled_start = None;
        self.current_grid_slot = None;
        self.has_reset = true;
    }

    /// Returns `Ok` if timeout can be started, otherwise returns `Err` describing why not
    pub fn can_start_team_timeout(&self, color: Color) -> Result<()> {
        if let Some(ts @ TimeoutState::Team(timeout_color, _)) = &self.timeout_state {
            if *timeout_color == color {
                return Err(TournamentManagerError::AlreadyInTimeout(
                    ts.as_snapshot(Instant::now()),
                ));
            }
        };
        match self.current_period {
            GamePeriod::FirstHalf | GamePeriod::SecondHalf => {
                if self.timeouts_used[color] < self.config.num_team_timeouts_allowed {
                    Ok(())
                } else {
                    Err(TournamentManagerError::TooManyTeamTimeouts(color))
                }
            }
            _ => Err(TournamentManagerError::WrongGamePeriod(
                match color {
                    Color::White => TimeoutSnapshot::White(0),
                    Color::Black => TimeoutSnapshot::Black(0),
                },
                self.current_period,
            )),
        }
    }

    /// Returns `Ok` if timeout can be started, otherwise returns `Err` describing why not
    pub fn can_start_ref_timeout(&self) -> Result<()> {
        if let Some(ts @ TimeoutState::Ref(_)) = &self.timeout_state {
            Err(TournamentManagerError::AlreadyInTimeout(
                ts.as_snapshot(Instant::now()),
            ))
        } else {
            Ok(())
        }
    }

    /// Returns `Ok` if penalty shot can be started, otherwise returns `Err` describing why not
    pub fn can_start_penalty_shot(&self) -> Result<()> {
        if let Some(ts @ TimeoutState::PenaltyShot(_)) = &self.timeout_state {
            return Err(TournamentManagerError::AlreadyInTimeout(
                ts.as_snapshot(Instant::now()),
            ));
        } else if let Some(ts @ TimeoutState::RugbyPenaltyShot(_)) = &self.timeout_state {
            return Err(TournamentManagerError::AlreadyInTimeout(
                ts.as_snapshot(Instant::now()),
            ));
        };
        match self.current_period {
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => Ok(()),
            gp => Err(TournamentManagerError::WrongGamePeriod(
                TimeoutSnapshot::PenaltyShot(0),
                gp,
            )),
        }
    }

    /// Returns `Ok` if penalty shot can be started, otherwise returns `Err` describing why not
    pub fn can_start_rugby_penalty_shot(&self) -> Result<()> {
        if let Some(ts @ TimeoutState::RugbyPenaltyShot(_)) = &self.timeout_state {
            return Err(TournamentManagerError::AlreadyInTimeout(
                ts.as_snapshot(Instant::now()),
            ));
        } else if let Some(ts @ TimeoutState::PenaltyShot(_)) = &self.timeout_state {
            return Err(TournamentManagerError::AlreadyInTimeout(
                ts.as_snapshot(Instant::now()),
            ));
        };
        match self.current_period {
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => Ok(()),
            gp => Err(TournamentManagerError::WrongGamePeriod(
                TimeoutSnapshot::PenaltyShot(self.config.penalty_shot_duration.as_secs() as u16),
                gp,
            )),
        }
    }

    /// Returns `Ok` if timeout type can be switched, otherwise returns `Err` describing why not
    pub fn can_switch_to_team_timeout(&self, color: Color) -> Result<()> {
        if let Some(TimeoutState::Team(timeout_color, _)) = &self.timeout_state {
            if color != *timeout_color {
                if self.timeouts_used[color] < self.config.num_team_timeouts_allowed {
                    Ok(())
                } else {
                    Err(TournamentManagerError::TooManyTeamTimeouts(color))
                }
            } else {
                Err(TournamentManagerError::NotInTeamTimeout(color))
            }
        } else {
            Err(TournamentManagerError::NotInTeamTimeout(color))
        }
    }

    /// Returns `Ok` if timeout type can be switched, otherwise returns `Err` describing why not
    pub fn can_switch_to_ref_timeout(&self) -> Result<()> {
        if let Some(TimeoutState::PenaltyShot(_)) = &self.timeout_state {
            Ok(())
        } else if let Some(TimeoutState::RugbyPenaltyShot(_)) = &self.timeout_state {
            Ok(())
        } else {
            Err(TournamentManagerError::NotInPenaltyShot)
        }
    }

    /// Returns `Ok` if timeout type can be switched, otherwise returns `Err` describing why not
    pub fn can_switch_to_penalty_shot(&self) -> Result<()> {
        match self.current_period {
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => {
                if let Some(TimeoutState::Ref(_)) = &self.timeout_state {
                    Ok(())
                } else {
                    Err(TournamentManagerError::NotInRefTimeout)
                }
            }
            gp => Err(TournamentManagerError::WrongGamePeriod(
                TimeoutSnapshot::PenaltyShot(0),
                gp,
            )),
        }
    }

    /// Returns `Ok` if timeout type can be switched, otherwise returns `Err` describing why not
    pub fn can_switch_to_rugby_penalty_shot(&self) -> Result<()> {
        match self.current_period {
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => {
                if let Some(TimeoutState::Ref(_)) = &self.timeout_state {
                    Ok(())
                } else {
                    Err(TournamentManagerError::NotInRefTimeout)
                }
            }
            gp => Err(TournamentManagerError::WrongGamePeriod(
                TimeoutSnapshot::PenaltyShot(self.config.penalty_shot_duration.as_secs() as u16),
                gp,
            )),
        }
    }

    pub fn start_team_timeout(&mut self, color: Color, now: Instant) -> Result<()> {
        self.can_start_team_timeout(color)?;
        info!("{} Starting a {color} timeout", self.status_string(now));
        let cs = if self.clock_is_running() {
            self.stop_game_clock(now)?;
            ClockState::CountingDown {
                start_time: now,
                time_remaining_at_start: self.config.team_timeout_duration,
            }
        } else {
            ClockState::Stopped {
                clock_time: self.config.team_timeout_duration,
            }
        };
        self.timeout_state = Some(TimeoutState::Team(color, cs));
        self.timeouts_used[color] += 1;
        Ok(())
    }

    pub fn start_ref_timeout(&mut self, now: Instant) -> Result<()> {
        self.can_start_ref_timeout()?;
        info!("{} Starting a ref timeout", self.status_string(now));
        if self.clock_is_running() {
            self.stop_game_clock(now)?;
            self.timeout_state = Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: now,
                time_at_start: Duration::ZERO,
            }));
        } else {
            self.timeout_state = Some(TimeoutState::Ref(ClockState::Stopped {
                clock_time: Duration::ZERO,
            }));
        }
        Ok(())
    }

    pub fn start_penalty_shot(&mut self, now: Instant) -> Result<()> {
        self.can_start_penalty_shot()?;
        info!("{} Starting a penalty shot", self.status_string(now));
        if self.clock_is_running() {
            self.stop_game_clock(now)?;
            self.timeout_state = Some(TimeoutState::PenaltyShot(ClockState::CountingUp {
                start_time: now,
                time_at_start: Duration::ZERO,
            }));
        } else {
            self.timeout_state = Some(TimeoutState::PenaltyShot(ClockState::Stopped {
                clock_time: Duration::ZERO,
            }));
        }
        Ok(())
    }

    pub fn start_rugby_penalty_shot(&mut self, now: Instant) -> Result<()> {
        self.can_start_rugby_penalty_shot()?;
        info!("{} Starting a rugby penalty shot", self.status_string(now));
        if self.clock_is_running() {
            self.timeout_state = Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time: now,
                time_remaining_at_start: self.config.penalty_shot_duration,
            }));
        } else {
            self.timeout_state = Some(TimeoutState::RugbyPenaltyShot(ClockState::Stopped {
                clock_time: self.config.penalty_shot_duration,
            }));
        }
        Ok(())
    }

    pub fn switch_to_team_timeout(&mut self, new_color: Color) -> Result<()> {
        self.can_switch_to_team_timeout(new_color)?;
        info!("Switching to a {new_color} timeout");
        if let Some(TimeoutState::Team(color, _)) = &mut self.timeout_state {
            *color = new_color;
        }
        self.timeouts_used[new_color] += 1;
        self.timeouts_used[new_color.other()] =
            self.timeouts_used[new_color.other()].saturating_sub(1);
        Ok(())
    }

    /// Returns `Ok` if a used team timeout can be given back to `color`.
    ///
    /// Only true when the team's timeout button is greyed *specifically because
    /// the team has used its allowed timeout(s)* during a half — i.e. giving one
    /// back would actually make a team timeout startable again. Returns `Err`
    /// when a timeout is running, when not in a half, or when nothing is used.
    pub fn can_revive_team_timeout(&self, color: Color) -> Result<()> {
        if self.timeout_state.is_some() {
            return Err(TournamentManagerError::NoTimeoutToRevive(color));
        }
        match self.current_period {
            GamePeriod::FirstHalf | GamePeriod::SecondHalf
                if self.timeouts_used[color] > 0
                    && self.timeouts_used[color] >= self.config.num_team_timeouts_allowed =>
            {
                Ok(())
            }
            _ => Err(TournamentManagerError::NoTimeoutToRevive(color)),
        }
    }

    /// Give one used team timeout back to `color` (lowers the used count by one,
    /// never below zero). Touches only the used-count — not the clock, period, or
    /// any active timeout. Errors if reviving does not apply (see
    /// `can_revive_team_timeout`).
    pub fn revive_team_timeout(&mut self, color: Color) -> Result<()> {
        self.can_revive_team_timeout(color)?;
        info!("Reviving a {color} team timeout");
        self.timeouts_used[color] = self.timeouts_used[color].saturating_sub(1);
        Ok(())
    }

    pub fn switch_to_ref_timeout(&mut self, now: Instant) -> Result<()> {
        self.can_switch_to_ref_timeout()?;
        info!("Switching to a ref timeout");
        if let Some(TimeoutState::PenaltyShot(cs)) = &self.timeout_state {
            self.timeout_state = Some(TimeoutState::Ref(cs.clone()));
        } else if let Some(TimeoutState::RugbyPenaltyShot(cs)) = &self.timeout_state {
            // A ref timeout stops the game clock. The ref timer runs if the throw's clock
            // was running, and sits at 0:00 if the throw was stopped.
            if cs.is_running() {
                self.stop_game_clock(now)?;
                self.timeout_state = Some(TimeoutState::Ref(ClockState::CountingUp {
                    start_time: now,
                    time_at_start: Duration::ZERO,
                }));
            } else {
                self.timeout_state = Some(TimeoutState::Ref(ClockState::Stopped {
                    clock_time: Duration::ZERO,
                }));
            }
        }
        Ok(())
    }

    pub fn switch_to_penalty_shot(&mut self) -> Result<()> {
        self.can_switch_to_penalty_shot()?;
        info!("Switching to a penalty shot");
        if let Some(TimeoutState::Ref(cs)) = &self.timeout_state {
            self.timeout_state = Some(TimeoutState::PenaltyShot(cs.clone()));
        }
        Ok(())
    }

    pub fn switch_to_rugby_penalty_shot(&mut self, now: Instant) -> Result<()> {
        self.can_switch_to_rugby_penalty_shot()?;
        info!("Switching to a rugby penalty shot");
        if let Some(TimeoutState::Ref(cs)) = &self.timeout_state {
            let new_cs = match cs {
                ClockState::Stopped { .. } => ClockState::Stopped {
                    clock_time: self.config.penalty_shot_duration,
                },
                ClockState::CountingUp { .. } => {
                    if self.clock_state
                        == (ClockState::Stopped {
                            clock_time: Duration::ZERO,
                        })
                    {
                        // The 0:00 hold: the throw is holding a finished period open, so the
                        // game clock stays stopped at 0:00, as an un-switched throw leaves it.
                    } else if !self.start_game_clock(now) {
                        // A rugby throw runs alongside the game clock, which the ref timeout
                        // stopped: start it again, as `start_rugby_penalty_shot` would find it.
                        warn!(
                            "{} Switching to a rugby penalty shot, but the game clock was already running",
                            self.status_string(now)
                        );
                    }
                    ClockState::CountingDown {
                        start_time: now,
                        time_remaining_at_start: self.config.penalty_shot_duration,
                    }
                }
                ClockState::CountingDown { .. } => unreachable!(),
            };

            self.timeout_state = Some(TimeoutState::RugbyPenaltyShot(new_cs));
        }
        Ok(())
    }

    pub fn timeout_end_would_end_game(&self, now: Instant) -> Result<bool> {
        if self.could_end_game(now)? {
            return Ok(true);
        } else if let Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown { .. })) =
            self.timeout_state
        {
            if let ClockState::Stopped { clock_time } = self.clock_state {
                return Ok(clock_time.is_zero()
                    && ((self.current_period == GamePeriod::SecondHalf
                        && (self.scores.are_not_equal()
                            || (!self.config.overtime_allowed
                                && !self.config.sudden_death_allowed)))
                        || (self.current_period == GamePeriod::OvertimeSecondHalf
                            && (self.scores.are_not_equal()
                                || !self.config.sudden_death_allowed))
                        // A sudden death with a maximum has run out at 0:00, whatever the
                        // score. One without a maximum counts up and never stops at 0:00.
                        || self.in_timed_sudden_death()));
            } else if let ClockState::CountingDown {
                start_time,
                time_remaining_at_start,
            } = self.clock_state
            {
                return self.check_time_remaining(now, start_time, time_remaining_at_start);
            }
        };
        Ok(false)
    }

    /// Whether ending the timeout now leads to the score-confirmation window. Unlike
    /// `timeout_end_would_end_game`, the score does not matter: a period that ends level opens
    /// the window too, as it does when it runs out on its own.
    pub fn timeout_end_opens_confirm(&self, now: Instant) -> Result<bool> {
        if self.could_end_game(now)? {
            return Ok(true);
        }
        if let Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown { .. })) =
            self.timeout_state
        {
            match self.clock_state {
                ClockState::Stopped { clock_time } => Ok(clock_time.is_zero()
                    && (self.in_last_scheduled_period() || self.in_timed_sudden_death())),
                ClockState::CountingDown {
                    start_time,
                    time_remaining_at_start,
                } => self.check_time_remaining(now, start_time, time_remaining_at_start),
                ClockState::CountingUp { .. } => Ok(false),
            }
        } else {
            Ok(false)
        }
    }

    pub fn end_timeout(&mut self, now: Instant) -> Result<()> {
        // A court revived under this timeout is owed its break now (PO ruling
        // 2026-11-02; see `revive_court`). This replaces the ordinary restart of the
        // game clock below, which would resume the parked 0:00 countdown and kick off
        // on the next tick (proven order A). The timeout MUST be cleared first:
        // `apply_next_game_start` holds any break countdown while a timeout exists, so
        // with it still set the break would be held again, for good. Clearing it first
        // also matters because `apply_next_game_start` arms the mid-break reset, and
        // tells the time updater the clock runs, only when `clock_is_running` was false
        // on entry, and with a timeout set that reports the timeout clock.
        //
        // A non-zero reset point is kept (review F1): it belongs to a live break, and
        // re-arming it against a freshly floored break moves it, down to 0:00 on a break
        // shorter than `post_game_duration`. A zero one (a parked court, or a break
        // shorter than `post_game_duration`) is armed afresh against the new break.
        if self.break_owed_after_timeout
            && self.current_period == GamePeriod::BetweenGames
            && self.timeout_state.is_some()
        {
            self.timeout_state = None;
            self.break_owed_after_timeout = false;
            let own_reset_point = self.reset_game_time;
            self.apply_next_game_start(now)?;
            if own_reset_point != Duration::ZERO {
                self.reset_game_time = own_reset_point;
            }
            info!(
                "{} Ending timeout; starting the break owed to the game applied under it: {:?}",
                self.status_string(now),
                self.clock_state.clock_time(now).unwrap_or(Duration::ZERO),
            );
            return Ok(());
        }

        match &self.timeout_state {
            None => Err(TournamentManagerError::NotInTimeout),
            Some(TimeoutState::Team(color, cs)) => {
                info!("{} Ending {color} team timeout", self.status_string(now));
                match cs {
                    ClockState::Stopped { .. } => self.timeout_state = None,
                    ClockState::CountingDown { .. } => {
                        self.start_game_clock(now);
                        self.timeout_state = None;
                    }
                    ClockState::CountingUp { .. } => {
                        error!("Invalid timeout state");
                        return Err(TournamentManagerError::InvalidState);
                    }
                };

                Ok(())
            }
            Some(TimeoutState::Ref(cs)) | Some(TimeoutState::PenaltyShot(cs)) => {
                let timeout_time = match cs.clone() {
                    ClockState::Stopped { clock_time } => {
                        self.timeout_state = None;
                        Some(clock_time)
                    }
                    ClockState::CountingUp {
                        start_time,
                        time_at_start,
                    } => {
                        self.start_game_clock(now);
                        self.timeout_state = None;
                        // The updater was redrawing the timeout clock. If the game
                        // clock did not restart (a finished court has nothing to count
                        // down to), nothing runs now and the updater must hear so, or it
                        // wakes at once, forever — see `set_no_next_game`.
                        if !self.clock_state.is_running() {
                            self.send_clock_running(false);
                        }
                        now.checked_duration_since(start_time)
                            .map(|d| d + time_at_start)
                    }
                    ClockState::CountingDown { .. } => panic!("Invalid timeout state"),
                };

                if let Some(dur) = timeout_time {
                    info!(
                        "{} Ending ref timeout or penalty shot. The timeout duration was {:?}",
                        self.status_string(now),
                        dur
                    );
                } else {
                    info!(
                        "{} Ending ref timeout or penalty shot",
                        self.status_string(now)
                    );
                }

                Ok(())
            }
            Some(TimeoutState::RugbyPenaltyShot(cs)) => {
                info!("{} Ending rugby penalty shot", self.status_string(now));
                match cs {
                    ClockState::CountingDown {
                        start_time,
                        time_remaining_at_start,
                    } => {
                        let (start_time, time_remaining_at_start) =
                            (*start_time, *time_remaining_at_start);
                        let waiting_at_zero = self.clock_state
                            == ClockState::Stopped {
                                clock_time: Duration::ZERO,
                            };
                        if waiting_at_zero
                            && (self.in_last_scheduled_period() || self.in_timed_sudden_death())
                        {
                            // The app gets here with CONFIRM SCORE off, when ending the shot
                            // opens no window. The handler would leave the shot running until
                            // a tick, so end it now; the caller's `update` ends the period.
                            self.end_rugby_shot_at_period_zero(
                                now,
                                start_time,
                                time_remaining_at_start,
                            );
                            return Ok(());
                        }
                        self.handle_rugby_pen_shot_end(now, start_time, time_remaining_at_start)
                    }
                    ClockState::Stopped { .. } => {
                        self.timeout_state = None;
                        Ok(())
                    }
                    ClockState::CountingUp { .. } => unreachable!(),
                }
            }
        }
    }

    /// Cancel a team timeout within its grace window: resume the game clock (if it
    /// was running) and refund the team the timeout that `start_team_timeout`
    /// charged. Mirrors `end_timeout`'s team branch plus the refund; only valid
    /// while a team timeout is active.
    pub fn cancel_team_timeout(&mut self, now: Instant) -> Result<()> {
        match &self.timeout_state {
            Some(TimeoutState::Team(color, cs)) => {
                let color = *color;
                info!(
                    "{} Cancelling {color} team timeout",
                    self.status_string(now)
                );
                match cs {
                    ClockState::Stopped { .. } => self.timeout_state = None,
                    ClockState::CountingDown { .. } => {
                        self.start_game_clock(now);
                        self.timeout_state = None;
                    }
                    ClockState::CountingUp { .. } => {
                        error!("Invalid timeout state");
                        return Err(TournamentManagerError::InvalidState);
                    }
                }
                self.timeouts_used[color] = self.timeouts_used[color].saturating_sub(1);
                Ok(())
            }
            _ => Err(TournamentManagerError::NotInTimeout),
        }
    }

    pub fn start_penalty(
        &mut self,
        color: Color,
        player_number: u8,
        kind: PenaltyKind,
        now: Instant,
        infraction: Infraction,
    ) -> Result<()> {
        info!(
            "{} Starting a {kind:?} penalty for {color} player #{player_number}",
            self.status_string(now)
        );
        let start_time = self
            .game_clock_time(now)
            .ok_or(TournamentManagerError::InvalidNowValue)?;

        let penalty = Penalty {
            start_time,
            start_period: self.current_period,
            player_number,
            kind,
            start_instant: now,
            infraction,
        };
        self.penalties[color].push(penalty);
        Ok(())
    }

    pub fn delete_penalty(&mut self, color: Color, index: usize) -> Result<()> {
        if self.penalties[color].len() < index + 1 {
            return Err(TournamentManagerError::InvalidPenIndex(color, index));
        }
        let pen = self.penalties[color].remove(index);
        info!(
            "{} Deleting {color} player #{}'s {:?} penalty",
            self.status_string(Instant::now()),
            pen.player_number,
            pen.kind
        );

        Ok(())
    }

    pub fn edit_penalty(
        &mut self,
        old_color: Color,
        index: usize,
        new_color: Color,
        new_player_number: u8,
        new_kind: PenaltyKind,
        new_infraction: Infraction,
    ) -> Result<()> {
        let status_str = self.status_string(Instant::now());
        let penalty = self.penalties[old_color]
            .get_mut(index)
            .ok_or(TournamentManagerError::InvalidPenIndex(old_color, index))?;
        info!(
            "{status_str} Editing {old_color} player #{}'s {:?} penalty: \
            it is now {new_color} player #{new_player_number}'s {new_kind:?} penalty",
            penalty.player_number, penalty.kind
        );

        penalty.player_number = new_player_number;
        penalty.kind = new_kind;
        penalty.infraction = new_infraction;
        if old_color != new_color {
            let penalty = self.penalties[old_color].remove(index);
            self.penalties[new_color].push(penalty);
        }
        Ok(())
    }

    pub fn limit_pen_list_len(&mut self, color: Color, limit: usize, now: Instant) -> Result<()> {
        let time = self
            .game_clock_time(now)
            .ok_or(TournamentManagerError::InvalidNowValue)?;
        let period = self.current_period;

        while self.penalties[color].len() > limit {
            let mut index = None;
            'inner: for (i, pen) in self.penalties[color].iter().enumerate() {
                if pen.is_complete(period, time, &self.config)? {
                    index = Some(i);
                    break 'inner;
                }
            }

            if let Some(i) = index {
                let removed = self.penalties[color].remove(i);
                self.current_game_stats.add_penalty(&removed, color);
            } else {
                return Err(TournamentManagerError::TooManyPenalties(limit));
            }
        }
        Ok(())
    }

    fn cull_penalties(&mut self, now: Instant) -> Result<()> {
        let time = self
            .game_clock_time(now)
            .ok_or(TournamentManagerError::InvalidNowValue)?;
        let period = self.current_period;

        info!("{} Culling penalties", self.status_string(now));

        for color in [Color::Black, Color::White] {
            let keep = self.penalties[color]
                .iter()
                .map(|pen| pen.is_complete(period, time, &self.config).map(|k| !k))
                .collect::<PenaltyResult<Vec<_>>>()?;
            let mut i = 0;
            self.penalties[color].retain(|pen| {
                let k = keep[i];
                i += 1;
                if !k {
                    self.current_game_stats.add_penalty(pen, color);
                }
                k
            });
        }

        Ok(())
    }

    pub(crate) fn get_penalties(&self) -> &BlackWhiteBundle<Vec<Penalty>> {
        &self.penalties
    }

    pub fn add_warning(
        &mut self,
        color: Color,
        player_number: Option<u8>,
        infraction: Infraction,
        now: Instant,
    ) -> Result<()> {
        info!(
            "{} Adding {color} {} warning for {}",
            self.status_string(now),
            print_p_num_warn(player_number),
            infraction.short_name()
        );
        let start_time = self
            .game_clock_time(now)
            .ok_or(TournamentManagerError::InvalidNowValue)?;

        let warning = InfractionDetails {
            player_number,
            start_period: self.current_period,
            start_time,
            start_instant: now,
            infraction,
        };
        self.warnings[color].push(warning);
        Ok(())
    }

    pub fn add_foul(
        &mut self,
        color: Option<Color>,
        player_number: Option<u8>,
        infraction: Infraction,
        now: Instant,
    ) -> Result<()> {
        info!(
            "{} Adding {}{} foul for {}",
            self.status_string(now),
            print_color(color),
            print_p_num_foul(player_number),
            infraction.short_name()
        );
        let start_time = self
            .game_clock_time(now)
            .ok_or(TournamentManagerError::InvalidNowValue)?;

        let foul = InfractionDetails {
            player_number,
            start_period: self.current_period,
            start_time,
            start_instant: now,
            infraction,
        };
        self.fouls[color].push(foul);
        Ok(())
    }

    pub fn get_warnings(&self) -> &BlackWhiteBundle<Vec<InfractionDetails>> {
        &self.warnings
    }

    pub fn get_fouls(&self) -> &OptColorBundle<Vec<InfractionDetails>> {
        &self.fouls
    }

    /// Every foul of all three lists (Black, White, Equal) in the order it was entered, oldest
    /// first. Editing a foul keeps its `start_instant`, so an edited foul keeps its place even
    /// when its team changes. Equal instants keep the bundle's own order (stable sort): fouls
    /// added together in one EDIT FOULS session share one instant, so that group shows Black's,
    /// then Equal, then White's (PO 2026-12-15: kept as is; the Portal gets one time for them too).
    pub fn fouls_in_entry_order(&self) -> Vec<(Option<Color>, InfractionSnapshot)> {
        in_entry_order(
            self.fouls
                .iter()
                .flat_map(|(color, list)| list.iter().map(move |foul| (color, foul))),
        )
    }

    /// Every warning of both teams in the order it was entered, oldest first, by the same rules
    /// as `fouls_in_entry_order`. The colour is always `Some`; it is optional only so that both
    /// lists have one type.
    pub fn warnings_in_entry_order(&self) -> Vec<(Option<Color>, InfractionSnapshot)> {
        in_entry_order(
            self.warnings
                .iter()
                .flat_map(|(color, list)| list.iter().map(move |warning| (Some(color), warning))),
        )
    }

    pub fn edit_warning(
        &mut self,
        old_color: Color,
        index: usize,
        new_color: Color,
        new_player_number: Option<u8>,
        new_infraction: Infraction,
    ) -> Result<()> {
        let status_str = self.status_string(Instant::now());
        let warning = self.warnings[old_color]
            .get_mut(index)
            .ok_or(TournamentManagerError::InvalidWarnIndex(old_color, index))?;
        info!(
            "{status_str} Editing {old_color} {} warning for {}: \
            it is now {new_color} {} warning for {}",
            print_p_num_warn(warning.player_number),
            warning.infraction.short_name(),
            print_p_num_warn(new_player_number),
            new_infraction.short_name()
        );

        warning.player_number = new_player_number;
        warning.infraction = new_infraction;

        if old_color != new_color {
            let warning = self.warnings[old_color].remove(index);
            self.warnings[new_color].push(warning);
        }

        Ok(())
    }

    pub fn edit_foul(
        &mut self,
        old_color: Option<Color>,
        index: usize,
        new_color: Option<Color>,
        new_player_number: Option<u8>,
        new_infraction: Infraction,
    ) -> Result<()> {
        let status_str = self.status_string(Instant::now());
        let foul = self.fouls[old_color]
            .get_mut(index)
            .ok_or(TournamentManagerError::InvalidFoulIndex(old_color, index))?;
        info!(
            "{status_str} Editing {}{} foul for {}: \
            it is now {}{} foul for {}",
            print_color(old_color),
            print_p_num_foul(foul.player_number),
            foul.infraction.short_name(),
            print_color(new_color),
            print_p_num_foul(new_player_number),
            new_infraction.short_name()
        );

        foul.player_number = new_player_number;
        foul.infraction = new_infraction;

        if old_color != new_color {
            let foul = self.fouls[old_color].remove(index);
            self.fouls[new_color].push(foul);
        }

        Ok(())
    }

    pub fn delete_warning(&mut self, color: Color, index: usize) -> Result<()> {
        if self.warnings[color].len() < index + 1 {
            return Err(TournamentManagerError::InvalidWarnIndex(color, index));
        }
        let warning = self.warnings[color].remove(index);
        info!(
            "{} Deleting {color} {} warning for {}",
            self.status_string(Instant::now()),
            print_p_num_warn(warning.player_number),
            warning.infraction.short_name()
        );

        Ok(())
    }

    pub fn delete_foul(&mut self, color: Option<Color>, index: usize) -> Result<()> {
        if self.fouls[color].len() < index + 1 {
            return Err(TournamentManagerError::InvalidFoulIndex(color, index));
        }
        let foul = self.fouls[color].remove(index);
        info!(
            "{} Deleting {}{} foul for {}",
            self.status_string(Instant::now()),
            print_color(color),
            print_p_num_foul(foul.player_number),
            foul.infraction.short_name()
        );

        Ok(())
    }

    /// The scheduled start of the next (or currently-about-to-start) game as an
    /// `Instant`: the portal/CSV printed `start_time` when present, otherwise the
    /// Game Block grid value `next_scheduled_start`. Returns `None` when neither is
    /// known (manual mode before the first game).
    ///
    /// It remains only for `start_game`'s anchor, `current_scheduled_start`. DELAY no
    /// longer reads it: [`Self::behind_schedule`] uses [`Self::next_start_offset`],
    /// which measures a published start on the wall clock. The past branch here cannot
    /// be exact on Windows, where an `Instant` counts from boot and cannot precede it:
    /// for a published start older than the computer's uptime the subtraction fails
    /// and the result falls back to `now`.
    fn next_game_scheduled_start(&self, now: Instant) -> Option<Instant> {
        if let Some(start_time) = self.next_game.as_ref().and_then(|info| info.start_time) {
            let delta = start_time - OffsetDateTime::now_utc(); // signed time::Duration
            if delta.is_negative() {
                Some(now.checked_sub(delta.unsigned_abs()).unwrap_or(now))
            } else {
                delta
                    .try_into()
                    .ok()
                    .map(|d: Duration| now.checked_add(d).unwrap_or(now))
            }
        } else {
            self.next_scheduled_start
        }
    }

    /// The signed time until the next game's scheduled start: positive while it is
    /// still ahead, negative once it has passed. `None` when no next scheduled start is
    /// known.
    ///
    /// A published start is measured from the present wall-clock time, not from `now`;
    /// only the Game Block route uses `now`. Callers therefore pass the present instant
    /// (`behind_schedule` mixes this with a projection taken at `now`).
    ///
    /// A published `start_time` is measured on the wall clock (`OffsetDateTime`), never
    /// by subtracting from an `Instant`: on Windows an `Instant` cannot precede boot, so
    /// a published start older than the computer's uptime could not be represented. The
    /// Game Block grid slot is already an `Instant`, compared with `now` in whichever
    /// direction it lies.
    fn next_start_offset(&self, now: Instant) -> Option<time::Duration> {
        if let Some(start_time) = self.next_game.as_ref().and_then(|info| info.start_time) {
            return Some(start_time - OffsetDateTime::now_utc());
        }
        let sched = self.next_scheduled_start?;
        match sched.checked_duration_since(now) {
            Some(ahead) => time::Duration::try_from(ahead).ok(),
            None => now
                .checked_duration_since(sched)
                .and_then(|past| time::Duration::try_from(past).ok())
                .map(|past| -past),
        }
    }

    fn calc_time_to_next_game(&self, now: Instant, from_time: Instant) -> Duration {
        info!("Next game info is: {:?}", self.next_game);
        let scheduled_start = if let Some(start_time) =
            self.next_game.as_ref().and_then(|info| info.start_time)
        {
            let cur_time = OffsetDateTime::now_utc();
            info!("Current time is: {cur_time}");
            info!("Start time is: {start_time}");

            let time_to_game = start_time - cur_time;
            info!("Calculated time to next game: {time_to_game}");

            match time_to_game.try_into() {
                // Guard against Instant overflow on an absurd scheduled time;
                // fall back to `now` (matching the conversion-error arm below).
                Ok(dur) => Instant::now().checked_add(dur).unwrap_or(now),
                Err(e) => {
                    warn!(
                        "Next game start time is in the past ({e}); using current time as anchor"
                    );
                    now
                }
            }
        } else {
            self.next_scheduled_start
                .unwrap_or(now + self.config.nominal_break)
        };

        let time_remaining_at_start =
            if let Some(time_until_start) = scheduled_start.checked_duration_since(from_time) {
                max(time_until_start, self.config.minimum_break)
            } else {
                self.config.minimum_break
            };

        // Make sure the value isn't too big
        min(time_remaining_at_start, MAX_TIME_VAL)
    }

    /// Arm the mid-break reset: the point during a between-games countdown at which
    /// the finished game's score and penalties clear from the display,
    /// `post_game_duration` before the next game starts.
    ///
    /// Every place that starts a between-games countdown must arm it. `end_game` is the
    /// ordinary one; `apply_next_game_start` and `start_nominal_break` are a court coming
    /// back to life after being parked as finished, where `reset_game_time` has been left
    /// at zero — and a zero only comes due at 0:00, which would hold the old score on
    /// screen right up to the next kickoff.
    fn arm_mid_break_reset(&mut self, time_remaining_at_start: Duration, now: Instant) {
        self.reset_game_time =
            time_remaining_at_start.saturating_sub(self.config.post_game_duration);
        info!(
            "{} Will reset game at {:?}",
            self.status_string(now),
            self.reset_game_time
        )
    }

    /// Start a fresh nominal between-games break, arming the mid-break reset with it.
    ///
    /// Both `reset_*` methods that revive a court land here, and both can be reached
    /// from a court parked as finished, where `reset_game_time` is zero. A zero only
    /// comes due at 0:00, which would hold the finished game's score and penalties on
    /// screen right up to the next kickoff instead of clearing `post_game_duration`
    /// early. Sharing one method is what keeps a third revive path from forgetting.
    fn start_nominal_break(&mut self, now: Instant) {
        self.clock_state = ClockState::Stopped {
            clock_time: self.config.nominal_break,
        };
        // A fresh break, tied to no schedule start, so nothing is owed to it.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;
        self.arm_mid_break_reset(self.config.nominal_break, now);
        // Start the break counting down, exactly as the app does at startup.
        self.start_clock(now);
    }

    /// Start the break counting down to the next game, timed from its stored start.
    ///
    /// **Under a timeout the countdown waits** (PO rulings 2026-11-02 and 2026-11-03).
    /// Every countdown to a named next game starts here (a Settings pick, a reviving
    /// REFRESH, the restore after a relaunch), so they all follow one rule. The game is recorded
    /// by the caller, so the next-game number shows, but no countdown starts while the
    /// timeout exists: starting it under the timeout was proven order B, a first half
    /// kicking off with REF TIMEOUT still on screen. `end_timeout` then times the break
    /// from the stored start, never shorter than the minimum break — so a timeout that
    /// runs past the start gives the minimum break from the moment it ends.
    ///
    /// **The game's timing is applied now, even when the countdown waits.** The app copies
    /// the engine's config only in the handlers that call this, so a timing rule left for
    /// `end_timeout` to apply would never reach the app's copy.
    pub fn apply_next_game_start(&mut self, now: Instant) -> Result<()> {
        if self.current_period != GamePeriod::BetweenGames {
            return Err(TournamentManagerError::GameInProgress);
        }

        let was_running = self.clock_is_running();

        let next_game_info = if let Some(info) = self.next_game.as_ref() {
            info
        } else {
            return Err(TournamentManagerError::NoNextGameInfo);
        };

        if let Some(ref timing) = next_game_info.timing {
            self.config = timing.clone().into();
        }

        if self.timeout_state.is_some() {
            self.break_owed_after_timeout = true;
            info!(
                "{} Next game applied during a timeout; the break will count down once it ends",
                self.status_string(now),
            );
            return Ok(());
        }

        let time_remaining_at_start = self.calc_time_to_next_game(now, now);

        info!(
            "{} Setting between games time based on uwhportal info: {time_remaining_at_start:?}",
            self.status_string(now),
        );

        self.clock_state = ClockState::CountingDown {
            start_time: now,
            time_remaining_at_start,
        };
        // This break is timed from the stored start, so any owed re-time is paid.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;
        // Only when the clock was parked. A court coming back to life had its reset
        // point zeroed by `end_game`, so it needs arming. An ordinary mid-break game
        // change already has a reset point belonging to the countdown it replaces, and
        // re-arming that against a freshly floored `time_remaining_at_start` moves it —
        // on a break shorter than `post_game_duration`, all the way to 0:00, which
        // holds the old score on screen until kickoff: the bug this arming was added
        // to fix, reintroduced by fixing it too widely.
        if !was_running {
            self.arm_mid_break_reset(time_remaining_at_start, now);
        }

        // The break clock is held stopped at 0:00 when a court's schedule is finished.
        // Applying a game restarts it, and the time updater only wakes on this
        // notification — without it the clock would sit frozen on screen.
        if !was_running {
            self.send_clock_running(true);
        }

        Ok(())
    }

    /// Put the engine at a known position in a known game, in one step.
    ///
    /// Every other way into a game plays forward into it. This is the one place that
    /// jumps: after the machine has been asleep, the true schedule position can be
    /// several games away and there is no time in which to play through to it.
    ///
    /// Games between here and there are NOT played. Nothing is recorded for them and
    /// nothing is enqueued for the portal — deliberately, so a tournament can see
    /// exactly which games a sleep swallowed. In particular this never calls
    /// `end_game`, which is what writes `last_game_info` and so what causes a result
    /// to be submitted.
    ///
    /// A game already in progress that the catch-up lands *inside* is not restarted:
    /// its score, penalties and stats stand. Only the period and clock move.
    ///
    /// The caller is responsible for telling the app a catch-up happened, so it can
    /// refresh the next-game info and rosters — the engine deliberately does not
    /// duplicate the app's schedule lookup here.
    ///
    /// See `docs/superpowers/specs/2026-09-10-sleep-clock-catchup-design.md`.
    pub fn place_at_schedule_position(
        &mut self,
        now: Instant,
        game: &ScheduledGame,
        period: GamePeriod,
        time_remaining: Duration,
    ) -> Result<()> {
        let was_running = self.clock_state.is_running();
        let same_game = self.game_number == game.number;

        info!(
            "{} Catching up: placing at game {} {period:?} with {time_remaining:?} left \
             (already in this game: {same_game})",
            self.status_string(now),
            game.number,
        );

        if !same_game {
            // Route through the ordinary start sequence so a game reached by catching
            // up gets exactly the reset every other new game gets. `start_game` reads
            // the number from `next_game`, and overwrites `self.config` only when
            // `next_game.timing` is `Some` — so passing `None` here lets the config
            // set just below survive. The config is adopted exactly as the schedule
            // supplied it: a timing rule says what is used, and rewriting one here
            // would let a duration override a flag.
            self.set_next_game(NextGameInfo {
                number: game.number.clone(),
                timing: None,
                start_time: Some(game.start_time),
            });
            self.config = game.config.clone();
            self.start_game(now);
        }

        self.current_period = period;
        self.clock_state = ClockState::CountingDown {
            start_time: now,
            time_remaining_at_start: time_remaining,
        };

        // Set BEFORE the fallible call below, and not after it. Everything that moves
        // the engine has already happened by this point, so a `?` that propagated past
        // an unset marker would report the tick failed while leaving the move in place:
        // the retry's snapshot then arrives unmarked, and the app reads the placement as
        // an ordinary game end and publishes a result for a game nobody played.
        self.catch_up_pending = Some(if same_game {
            CatchUp::SameGame
        } else {
            CatchUp::NewGame
        });

        if same_game {
            // Assigning the period directly skips the transition that normally does
            // this. A penalty that ran out during the time we slept through has to
            // leave the active list, or it stays on screen against a player who is
            // long since back in play. Not needed on the fresh-game path above:
            // `start_game` clears the list outright.
            //
            // Deliberately NOT re-basing penalty start times the way
            // `set_game_clock_time` does. That is right for an operator editing the
            // clock; here the penalty genuinely has run for that long.
            self.cull_penalties(now)?;
        }

        if !was_running {
            self.send_clock_running(true);
        }

        Ok(())
    }

    /// What a catch-up did to the engine since the app last asked, if anything.
    /// Reading it clears it.
    pub fn take_catch_up_pending(&mut self) -> Option<CatchUp> {
        self.catch_up_pending.take()
    }

    /// Compare the two clocks and, if the machine lost time, re-place the game at the
    /// true schedule position.
    ///
    /// Called once per tick from the app's clock updater, which is the single seam
    /// between the updater and the engine.
    pub(super) fn observe_time_jump(
        &mut self,
        now: Instant,
        wall_now: OffsetDateTime,
    ) -> Result<()> {
        // `observe` runs BEFORE every guard below and rebases on every call, so a tick
        // that is guarded out still keeps the baseline current. Guarding first would
        // let a held clock accumulate an arbitrary gap and fire one huge spurious
        // catch-up the moment the hold ended.
        let Some(lost) = self.jump_detector.observe(now, wall_now) else {
            return Ok(());
        };

        // A stopped game clock is an operator holding the game on purpose, and a
        // timeout or a score-confirmation pause is the same hold by another name. The
        // schedule has moved on around them, but taking the game out of the operator's
        // hands because a screen went to sleep is worse than a stale clock they can see.
        //
        // `clock_state.is_running()` rather than `clock_is_running()`: the latter reports
        // the TIMEOUT clock whenever a timeout exists, which answers a different question.
        if !self.clock_state.is_running()
            || self.timeout_state.is_some()
            || self.time_pause_confirmation.is_some()
        {
            info!(
                "{} Lost {lost:?} to a clock jump; the clock is being held, leaving it alone",
                self.status_string(now)
            );
            return Ok(());
        }

        // Manual mode is checked BEFORE `place` is consulted: an empty court list and
        // "past the last game" are different situations that `place` reports
        // identically, and treating manual mode as past-the-last would zero a
        // perfectly good manual clock.
        // Overtime and sudden death have no length the schedule can know: overtime
        // depends on the score, and sudden death lasts until somebody scores (or until
        // its maximum runs out, when it has one). There
        // is no "true position" to move to, and treating one as regulation would drop a
        // live knockout game. Leave it alone and say so.
        if !placement::models_period(self.current_period) {
            info!(
                "{} Lost {lost:?} during {:?}, whose length depends on the score; \
                 there is no schedule position to move to, leaving the clock alone",
                self.status_string(now),
                self.current_period
            );
            return Ok(());
        }

        if self.court_schedule.is_empty() {
            info!(
                "{} Lost {lost:?} to a clock jump; no schedule loaded, taking it off the clock",
                self.status_string(now)
            );
            self.absorb_lost_time(now, lost);
            return Ok(());
        }

        match place(&self.court_schedule, wall_now) {
            Placement::BeforeFirstGame { until_start } => {
                self.wait_for_scheduled_game(now, 0, until_start, lost)
            }
            Placement::InBreak {
                next_index,
                until_start,
            } => self.wait_for_scheduled_game(now, next_index, until_start, lost),
            Placement::InGame {
                index,
                period,
                time_remaining,
            } => {
                // Indexing is safe: `place` only returns an index into the slice it was
                // given, and nothing mutates `court_schedule` in between.
                let game = self.court_schedule[index].clone();
                self.place_at_schedule_position(now, &game, period, time_remaining)?;
            }
            Placement::PastLastGame => {
                info!(
                    "{} Lost {lost:?}; past the last game on this court",
                    self.status_string(now)
                );
                self.current_period = GamePeriod::BetweenGames;
                // Not merely "stop the clock": the engine must also stop believing the
                // pre-sleep next game is still coming, or it starts it. This parks the
                // break at 0:00 too.
                self.set_no_next_game();
                // Same game: this arm deliberately leaves the game number alone, so
                // there is no new game for the app to look rosters up for.
                self.catch_up_pending = Some(CatchUp::SameGame);
            }
        }

        Ok(())
    }

    /// Sit between games, counting down to the game at `index`.
    ///
    /// Setting the period matters as much as the clock: left in a play period, the
    /// countdown's expiry runs the end-of-period transition instead of a kickoff.
    /// Setting `next_game` matters more still — without it the engine goes on believing
    /// the game that was next before the sleep is next now, and starts THAT game when
    /// the countdown expires. Its end then posts a result, under the wrong number, for
    /// a game the catch-up passed over.
    fn wait_for_scheduled_game(
        &mut self,
        now: Instant,
        index: usize,
        until_start: Duration,
        lost: Duration,
    ) {
        self.current_period = GamePeriod::BetweenGames;
        self.clock_state = ClockState::CountingDown {
            start_time: now,
            time_remaining_at_start: until_start,
        };
        // Timed from the schedule, so nothing is owed.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;

        if let Some(game) = self.court_schedule.get(index).cloned() {
            info!(
                "{} Lost {lost:?}; game {} is {until_start:?} away",
                self.status_string(now),
                game.number
            );
            self.set_next_game(NextGameInfo {
                number: game.number.clone(),
                timing: game.timing.clone(),
                start_time: Some(game.start_time),
            });
        }

        // Same game: a break countdown moves the period and the next-game info, never
        // the game number, so the app has no new game to refresh for.
        self.catch_up_pending = Some(CatchUp::SameGame);
    }

    /// Manual mode: no schedule to jump to, so just consume the lost time on whatever
    /// clock is running. Never starts a game.
    fn absorb_lost_time(&mut self, now: Instant, lost: Duration) {
        match self.clock_state {
            ClockState::CountingDown { .. } => {
                // Measured against what the clock reads NOW, not against the figure it
                // was armed with. A countdown that has already run for longer than
                // `time_remaining_at_start - lost` would otherwise be re-armed with a
                // remainder smaller than its own elapsed time: the clock then reads
                // negative, so `clock_time` returns `None` and every snapshot fails, and
                // `update` sees the countdown as expired and auto-starts a game — the one
                // thing this function exists to prevent.
                let remaining = self
                    .clock_state
                    .clock_time(now)
                    .unwrap_or_default()
                    .saturating_sub(lost);
                if remaining.is_zero() {
                    // Parked at zero rather than allowed to expire. Letting a
                    // between-games countdown run out would auto-start a game, and with
                    // no schedule there is nothing to justify starting one.
                    self.clock_state = ClockState::Stopped {
                        clock_time: Duration::ZERO,
                    };
                    self.send_clock_running(false);
                } else {
                    // Re-anchored at `now`, because `remaining` is measured from this
                    // instant. Keeping the original `start_time` would take the already
                    // elapsed time off the clock a second time.
                    self.clock_state = ClockState::CountingDown {
                        start_time: now,
                        time_remaining_at_start: remaining,
                    };
                }
            }
            ClockState::CountingUp {
                start_time,
                time_at_start,
            } => {
                self.clock_state = ClockState::CountingUp {
                    start_time,
                    time_at_start: time_at_start + lost,
                };
            }
            ClockState::Stopped { .. } => {}
        }
    }

    fn end_game(&mut self, now: Instant) {
        let was_running = self.clock_is_running();
        // A new break is set below, from the schedule, so nothing is owed.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;

        self.current_period = GamePeriod::BetweenGames;

        info!(
            "{} Ending game {}. Score is {}",
            self.status_string(now),
            self.game_number,
            self.scores,
        );

        for color in [Color::Black, Color::White] {
            for penalty in self.penalties[color].iter() {
                self.current_game_stats.add_penalty(penalty, color);
            }
        }

        // Every foul is sent to the portal: a foul with no player recorded goes with a null
        // player, and an equal ("both teams at fault") foul with a null side. A portal without
        // uwhportal#564 rejects the whole upload for either, so this must not reach a release
        // before that portal change is live in production.
        for color in [Some(Color::Black), Some(Color::White), None] {
            for foul in self.fouls[color].iter() {
                self.current_game_stats.add_foul(foul, color);
            }
        }

        self.current_game_stats.add_end_time(now);
        self.last_game_info = Some(LastGameInfo {
            game_number: self.game_number.clone(),
            scores: self.scores,
            stats: self.current_game_stats.clone(),
        });

        let game_end = if let Some(pause_conf) = &self.time_pause_confirmation {
            pause_conf.pause_began
        } else {
            match self.clock_state {
                ClockState::CountingDown {
                    start_time,
                    time_remaining_at_start,
                } => start_time + time_remaining_at_start,
                ClockState::CountingUp { .. } | ClockState::Stopped { .. } => now,
            }
        };

        let time_remaining_at_start = if let Some(pause_conf) = &self.time_pause_confirmation {
            self.calc_time_to_next_game(now, pause_conf.pause_began)
        } else {
            self.calc_time_to_next_game(now, game_end)
        };

        if self.no_startable_next_game() {
            // No next game this engine can identify, so there is nothing to count down
            // TO. Stop the clock outright instead of running a break down to zero:
            // nothing can expire and nothing can auto-start. The final score also stays
            // on screen, because the mid-break `reset()` only runs while a countdown is
            // active, so it never fires here — a later `start_game` still resets before
            // the next game.
            info!(
                "{} Last game on this court is over; stopping the clock",
                self.status_string(now),
            );
            self.clock_state = ClockState::Stopped {
                clock_time: Duration::ZERO,
            };
            // Unconditionally, unlike the ordinary paths in this function: on the
            // confirm-pause route the clock is already Stopped (pause_for_confirm parked
            // it without notifying), so `was_running` is false while the updater still
            // has it cached as running. Skipping the notification there would leave the
            // updater waking on a stopped clock whose next-update instant is `now` —
            // a hot loop. Mirrors the between-games expiry guard, which also sends
            // unconditionally.
            self.send_clock_running(false);
            self.reset_game_time = Duration::ZERO;
            // As in `set_no_next_game`: no next game means no scheduled start to be
            // behind. This branch is also reached without it, when the engine is linked
            // and the schedule simply names nothing more.
            self.next_scheduled_start = None;
            return;
        }

        info!(
            "{} Entering between games, time to next game is {time_remaining_at_start:?}",
            self.status_string(now),
        );

        self.clock_state = ClockState::CountingDown {
            start_time: game_end,
            time_remaining_at_start,
        };

        if !was_running {
            self.send_clock_running(true);
        }

        self.arm_mid_break_reset(time_remaining_at_start, now);
    }

    fn start_game(&mut self, start_time: Instant) {
        if !self.has_reset {
            info!("Resetting game");
            self.reset();
        }

        // The scheduled start of the game we're starting: portal time if present,
        // else this game's Game Block grid slot (`next_scheduled_start` still holds
        // it here — it is reassigned to the *next* game's slot below). Fall back to
        // the actual start for the very first manual game (=> no inherited lateness).
        // Set after the reset above (which clears `current_scheduled_start`) and
        // before `next_game.take()` / the `next_scheduled_start` reassignment below.
        self.current_scheduled_start = Some(
            self.next_game_scheduled_start(start_time)
                .unwrap_or(start_time),
        );
        // The grid slot as it stands before the reassignment below, for a RESTART.
        self.current_grid_slot = self.next_scheduled_start;

        self.game_number = self.next_game_number();
        self.no_next_game = false;
        // The break is over; a re-time owed to it has nothing left to apply to.
        self.retime_owed = false;
        self.break_owed_after_timeout = false;

        if let Some(timing) = self.next_game.take().and_then(|info| info.timing) {
            self.config = timing.into();
        }

        info!(
            "{} Entering first half of game {}",
            self.status_string(start_time),
            self.game_number
        );
        self.current_game_stats.add_start_time(start_time);
        self.current_period = GamePeriod::FirstHalf;
        self.game_start_time = start_time;
        self.timeouts_used.black = 0;
        self.timeouts_used.white = 0;
        self.has_reset = false;

        let sched_start = self.next_scheduled_start.unwrap_or(start_time);
        // The next game starts one Game Block (the authoritative start-to-start
        // slot duration) after this game's scheduled start.
        self.next_scheduled_start = Some(sched_start + self.config.game_block);
    }

    pub fn could_end_game(&self, now: Instant) -> Result<bool> {
        if self.time_pause_confirmation.is_some() {
            Ok(false)
        } else {
            if let Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time,
                time_remaining_at_start,
            })) = self.timeout_state
            {
                if !self.check_time_remaining(now, start_time, time_remaining_at_start)? {
                    return Ok(false);
                } else if let ClockState::Stopped { clock_time } = self.clock_state {
                    if clock_time.is_zero() {
                        return Ok(true);
                    }
                }
            };

            if let ClockState::CountingUp { .. } = self.clock_state {
                if (self.current_period == GamePeriod::SuddenDeath) & (self.scores.are_not_equal())
                {
                    return Ok(true);
                } else {
                    return Ok(false);
                }
            }

            if let ClockState::CountingDown {
                start_time,
                time_remaining_at_start,
            } = self.clock_state
            {
                self.check_time_remaining(now, start_time, time_remaining_at_start)
            } else {
                // The clock is neither counting up (handled above, which always returns) nor
                // counting down, so it is stopped. The rugby-penalty-shot check above has
                // already run against this same unchanged state, so repeating it here could
                // only reach the same non-returning outcome.
                Ok(false)
            }
        }
    }

    fn check_time_remaining(
        &self,
        now: Instant,
        start_time: Instant,
        time_remaining_at_start: Duration,
    ) -> Result<bool> {
        let time = now
            .checked_duration_since(start_time)
            .ok_or(TournamentManagerError::InvalidNowValue)?;

        // A sudden death with a maximum ends at 0:00 like the second half does. One without a
        // maximum counts up and never runs out, so it is never accepted here.
        Ok(time >= time_remaining_at_start
            && (self.in_last_scheduled_period() || self.in_timed_sudden_death()))
    }

    pub fn pause_has_ended(&self, now: Instant) -> bool {
        if let Some(ref pause_conf) = self.time_pause_confirmation {
            let elapsed = now.duration_since(pause_conf.pause_began);
            elapsed >= pause_conf.duration_of_pause
        } else {
            false
        }
    }

    pub(super) fn update(&mut self, now: Instant) -> Result<()> {
        // Case of clock running, with no timeout and not SD
        if let ClockState::CountingDown {
            start_time,
            time_remaining_at_start,
        } = self.clock_state
        {
            let time = now
                .checked_duration_since(start_time)
                .ok_or(TournamentManagerError::InvalidNowValue)?;

            if !self.has_reset
                && self.current_period == GamePeriod::BetweenGames
                && self.game_clock_time(now).unwrap_or(Duration::ZERO) <= self.reset_game_time
            {
                info!("{} Resetting game", self.status_string(now));
                self.reset();
            };

            // Check if there is a penalty shot that is not finished
            let unfinished_penalty_shot =
                if let Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                    start_time,
                    time_remaining_at_start,
                })) = self.timeout_state
                {
                    let elapsed = now
                        .checked_duration_since(start_time)
                        .ok_or(TournamentManagerError::InvalidNowValue)?;
                    if elapsed < time_remaining_at_start {
                        true
                    } else {
                        self.handle_rugby_pen_shot_end(now, start_time, time_remaining_at_start)?;
                        false
                    }
                } else {
                    false
                };

            if time >= time_remaining_at_start {
                let mut need_cull = false;
                let mut leave_game_clock_running = true;
                match (self.current_period, unfinished_penalty_shot) {
                    (GamePeriod::BetweenGames, _) => {
                        if self.no_startable_next_game() {
                            // No next game this engine can identify. Hold at 0:00 rather
                            // than start a game we cannot identify: a guessed number is
                            // another court's game, and playing it out would post a
                            // result against it.
                            info!(
                                "{} Between games time expired with no next game on this court; holding at 0:00",
                                self.status_string(now)
                            );
                            leave_game_clock_running = false;
                            // Or the updater keeps waking for a clock it believes is
                            // running. But not while a ref timeout clock still counts up on
                            // screen: telling the updater "stopped" froze it, as in
                            // `set_no_next_game`. The game clock is still `CountingDown`
                            // here, so `clock_is_running` alone cannot tell. `end_timeout`
                            // notifies once that timeout ends with nothing left to restart.
                            if !(self.timeout_state.is_some() && self.clock_is_running()) {
                                self.send_clock_running(false);
                            }
                            // The third of the three sites that park this court, and the
                            // last to forget the Game Block slot the game would have used.
                            // Since the 2026-11-30 DELAY rules this clear is load-bearing:
                            // `behind_schedule` no longer stops at the mid-break reset, so
                            // a stale slot left here would read as a growing DELAY on a
                            // parked court. Cleared, no next start is known and DELAY is
                            // blank (rule 4). The three sites give one answer.
                            self.next_scheduled_start = None;
                        } else {
                            self.start_game(start_time + time_remaining_at_start);
                        }
                    }
                    (GamePeriod::FirstHalf, false) => {
                        self.end_first_half(now);
                    }
                    (GamePeriod::FirstHalf, true) => {
                        info!(
                            "{} Extending First Half for unfinished penalty shot",
                            self.status_string(now)
                        );
                        leave_game_clock_running = false;
                    }
                    (GamePeriod::HalfTime, _) => {
                        info!("{} Entering second half", self.status_string(now));
                        self.current_period = GamePeriod::SecondHalf;
                        if self.config.timeouts_counted_per_half {
                            self.timeouts_used.white = 0;
                            self.timeouts_used.black = 0;
                        }
                        need_cull = true;
                    }
                    (GamePeriod::SecondHalf, false) => {
                        self.end_second_half(now);
                    }
                    (GamePeriod::SecondHalf, true) => {
                        info!(
                            "{} Extending Second Half for unfinished penalty shot",
                            self.status_string(now)
                        );
                        leave_game_clock_running = false;
                    }
                    (GamePeriod::PreOvertime, _) => {
                        info!("{} Entering overtime first half", self.status_string(now));
                        self.current_period = GamePeriod::OvertimeFirstHalf;
                        need_cull = true;
                    }
                    (GamePeriod::OvertimeFirstHalf, false) => {
                        self.end_overtime_first_half(now);
                    }
                    (GamePeriod::OvertimeFirstHalf, true) => {
                        info!(
                            "{} Extending Overtime First Half for unfinished penalty shot",
                            self.status_string(now)
                        );
                        leave_game_clock_running = false;
                    }
                    (GamePeriod::OvertimeHalfTime, _) => {
                        info!("{} Entering overtime second half", self.status_string(now));
                        self.current_period = GamePeriod::OvertimeSecondHalf;
                        need_cull = true;
                    }
                    (GamePeriod::OvertimeSecondHalf, false) => {
                        self.end_overtime_second_half(now);
                    }
                    (GamePeriod::OvertimeSecondHalf, true) => {
                        info!(
                            "{} Extending Overtime Second Half for unfinished penalty shot",
                            self.status_string(now)
                        );
                        leave_game_clock_running = false;
                    }
                    (GamePeriod::PreSuddenDeath, _) => {
                        info!("{} Entering sudden death", self.status_string(now));
                        self.current_period = GamePeriod::SuddenDeath;
                        need_cull = true;
                    }
                    (GamePeriod::SuddenDeath, true) => {
                        info!(
                            "{} Extending Sudden Death for unfinished penalty shot",
                            self.status_string(now)
                        );
                        leave_game_clock_running = false;
                    }
                    (GamePeriod::SuddenDeath, false) => {
                        // Only a sudden death with a maximum counts down. `could_end_game`
                        // normally catches its 0:00 first and opens the score-confirmation
                        // window; this is the backstop, ending the game level.
                        self.end_game(now);
                    }
                }
                if leave_game_clock_running {
                    if self.current_period != GamePeriod::BetweenGames {
                        self.clock_state =
                            self.fresh_period_clock(start_time + time_remaining_at_start);
                        if need_cull {
                            self.cull_penalties(now)?;
                        }
                    }
                } else {
                    self.clock_state = ClockState::Stopped {
                        clock_time: Duration::ZERO,
                    };
                }
            }
        } else if let ClockState::CountingUp { .. } = self.clock_state {
            // In sudden death, check if in socre confirmation pause
            if self.time_pause_confirmation.is_some() & self.pause_has_ended(now) {
                self.end_confirm_pause(now)?;
            }
        } else {
            // We are either in a timeout, sudden death, or stopped clock. Sudden death and
            // stopped clock don't need anything done
            match &self.timeout_state {
                Some(TimeoutState::Team(color, cs)) => match cs {
                    ClockState::CountingDown {
                        start_time,
                        time_remaining_at_start,
                    } => {
                        if now.duration_since(*start_time) >= *time_remaining_at_start {
                            if let ClockState::Stopped { clock_time } = self.clock_state {
                                info!("{} Ending {color} team timeout", self.status_string(now));
                                self.clock_state = ClockState::CountingDown {
                                    start_time: *start_time + *time_remaining_at_start,
                                    time_remaining_at_start: clock_time,
                                }
                            } else {
                                panic!(
                                    "Cannot end {color} team timeout because game clock isn't stopped"
                                );
                            }
                            self.timeout_state = None;
                        }
                    }
                    ClockState::CountingUp { .. } | ClockState::Stopped { .. } => {}
                },
                Some(TimeoutState::RugbyPenaltyShot(cs)) => match cs {
                    ClockState::CountingDown {
                        start_time,
                        time_remaining_at_start,
                    } => {
                        if now.duration_since(*start_time) >= *time_remaining_at_start {
                            self.handle_rugby_pen_shot_end(
                                now,
                                *start_time,
                                *time_remaining_at_start,
                            )?;
                        }
                    }
                    ClockState::CountingUp { .. } | ClockState::Stopped { .. } => (),
                },
                Some(TimeoutState::Ref(_)) | Some(TimeoutState::PenaltyShot(_)) | None => {}
            };
        };

        Ok(())
    }

    /// One background tick of the game clock, as driven by the app's `time_updater`.
    ///
    /// This is the single seam between the clock updater and the engine. The updater
    /// makes exactly this one call, so there is nowhere for it to force-unwrap an
    /// engine failure — the shape prevents the mistake rather than patching each
    /// instance of it. Every step that can fail returns its error.
    ///
    /// Behaviour on a healthy game is identical to the sequence this replaces.
    ///
    /// KNOWN LIMITATION — a failed tick emits no snapshot, and some app behaviour is
    /// edge-triggered on snapshots, so that beat is dropped rather than delayed:
    ///
    /// - **The end-of-period horn and the countdown beeps.** `maybe_play_sound` fires only
    ///   on the one snapshot where `secs_in_period` reaches zero. If the tick that would
    ///   have produced it fails, the retry reports the next period with a full clock and
    ///   that edge never arrives — no horn, and nothing on screen saying a beat was lost.
    ///   This is the case a zero-length half actually hits.
    /// - **The score-confirmation prompt.** If a transition succeeds and the snapshot then
    ///   fails, the `TickKind` is lost with the error, so an end-of-game `ConfirmScores`
    ///   prompt could be skipped in favour of the later automatic confirmation. Very close
    ///   to unreachable: `pause_for_confirm` always leaves the clock `Stopped`, and a
    ///   `Stopped` clock always yields a clock time, so it needs a simultaneous
    ///   penalty-snapshot error.
    ///
    /// Both are recorded rather than engineered around: the behaviour they replace on
    /// these paths was an outright crash, and carrying a pending outcome across retries
    /// adds state to the very path that must stay simple. Revisit if a missed horn is
    /// judged worse than a dropped application.
    pub(super) fn updater_tick(&mut self, now: Instant) -> Result<(TickKind, GameSnapshot)> {
        let kind = if self.could_end_game(now)? {
            self.pause_for_confirm(now)?;
            TickKind::ConfirmScores
        } else if self.pause_has_ended(now) {
            self.end_confirm_pause(now)?;
            TickKind::AutoConfirmScores
        } else {
            self.update(now)?;
            TickKind::NewSnapshot
        };

        let mut attempts = 1;
        let snapshot = loop {
            match self.generate_snapshot(now) {
                Some(snapshot) => break snapshot,
                None if attempts >= SNAPSHOT_ATTEMPTS => {
                    // Deliberately silent. The clock updater owns reporting for this path
                    // and rate-limits it; logging here as well put five lines per failed
                    // tick straight past that limit, which is how a repeating fault used
                    // to roll its own evidence out of a size-rotated log file. The error
                    // returned below carries the attempt count to the one reporter.
                    return Err(TournamentManagerError::SnapshotUnavailable(
                        SNAPSHOT_ATTEMPTS,
                    ));
                }
                None => {
                    trace!("Failed to generate snapshot. Updating and trying again");
                    self.update(now)?;
                    attempts += 1;
                }
            }
        };

        Ok((kind, snapshot))
    }

    fn end_first_half(&mut self, now: Instant) {
        if self.config.single_half {
            if self.scores.are_not_equal()
                || (!self.config.overtime_allowed && !self.config.sudden_death_allowed)
            {
                self.end_game(now);
            } else if self.config.overtime_allowed {
                info!(
                    "{} Entering pre-overtime. Score is {}",
                    self.status_string(now),
                    self.scores
                );
                self.current_period = GamePeriod::PreOvertime;
            } else {
                info!(
                    "{} Entering pre-sudden death. Score is {}",
                    self.status_string(now),
                    self.scores
                );
                self.current_period = GamePeriod::PreSuddenDeath;
            }
        } else {
            info!("{} Entering half time", self.status_string(now));
            self.current_period = GamePeriod::HalfTime;
        }
    }

    fn end_second_half(&mut self, now: Instant) {
        if self.scores.are_not_equal()
            || (!self.config.overtime_allowed && !self.config.sudden_death_allowed)
        {
            self.end_game(now);
        } else if self.config.overtime_allowed {
            info!(
                "{} Entering pre-overtime. Score is {}",
                self.status_string(now),
                self.scores
            );
            self.current_period = GamePeriod::PreOvertime;
        } else {
            info!(
                "{} Entering pre-sudden death. Score is {}",
                self.status_string(now),
                self.scores
            );
            self.current_period = GamePeriod::PreSuddenDeath;
        }
    }

    fn end_overtime_first_half(&mut self, now: Instant) {
        info!("{} Entering overtime half time", self.status_string(now));
        self.current_period = GamePeriod::OvertimeHalfTime;
    }

    fn end_overtime_second_half(&mut self, now: Instant) {
        if self.scores.are_not_equal() || !self.config.sudden_death_allowed {
            self.end_game(now);
        } else {
            info!(
                "{} Entering pre-sudden death. Score is {}",
                self.status_string(now),
                self.scores
            );
            self.current_period = GamePeriod::PreSuddenDeath;
        }
    }

    fn handle_rugby_pen_shot_end(
        &mut self,
        now: Instant,
        start_time: Instant,
        time_remaining_at_start: Duration,
    ) -> Result<()> {
        info!(
            "{} Handling end of rugby penalty shot",
            self.status_string(now)
        );
        if let ClockState::Stopped { clock_time } = self.clock_state {
            if clock_time != Duration::ZERO {
                warn!(
                    "{} Unexpected state: a rugby penalty shot ended while the half was stopped part-way through",
                    self.status_string(now)
                );
            }
            if clock_time == Duration::ZERO {
                match self.current_period {
                    // The score-confirmation window comes next, and only the clock updater's
                    // tick opens it: `could_end_game` sees this state, and the tick tells the
                    // app, which then follows the CONFIRM SCORE setting. Leave the shot and the
                    // stopped clock as they are for it. A shot the operator ends by hand does
                    // not come here (see `end_timeout`).
                    _ if self.in_last_scheduled_period() || self.in_timed_sudden_death() => {
                        return Ok(());
                    }
                    GamePeriod::FirstHalf => {
                        self.end_first_half(now);
                    }
                    GamePeriod::OvertimeFirstHalf => {
                        self.end_overtime_first_half(now);
                    }
                    GamePeriod::SuddenDeath => {
                        error!(
                            "{} Penalty shot ended during sudden death with clock stopped",
                            self.status_string(now)
                        );
                        return Err(TournamentManagerError::InvalidState);
                    }
                    // The second halves are listed only to complete the match: the first arm
                    // takes them.
                    GamePeriod::SecondHalf
                    | GamePeriod::OvertimeSecondHalf
                    | GamePeriod::BetweenGames
                    | GamePeriod::HalfTime
                    | GamePeriod::PreOvertime
                    | GamePeriod::OvertimeHalfTime
                    | GamePeriod::PreSuddenDeath => {
                        error!(
                            "{} Impossible state: penalty shot ended during non-play period",
                            self.status_string(now)
                        );
                        return Err(TournamentManagerError::InvalidState);
                    }
                }
                // This starts the NEXT period, so it must never run for a half stopped
                // part-way through: that clock is left exactly as it is.
                self.clock_state = ClockState::CountingDown {
                    start_time: min(now, start_time + time_remaining_at_start),
                    // Always has a duration: only the first half of a two-half game and the
                    // overtime first half get here, and each leads to its half time.
                    time_remaining_at_start: self.current_period.duration(&self.config).unwrap(),
                }
            }
        }
        self.timeout_state = None;
        if !self.clock_is_running() {
            // Only a half stopped part-way through gets here with no clock running: tell the
            // updater, or it keeps waking for a clock that no longer runs.
            self.send_clock_running(false);
        }

        Ok(())
    }

    /// A rugby penalty shot that kept a period open at 0:00 is over: leave the game clock as a
    /// countdown that reached 0:00 at the shot's end (or at `now`, if the operator ended it
    /// early), and clear the shot, so that the period ends from that instant.
    /// Callers: `pause_for_confirm` (a last scheduled period waiting at 0:00, reached from the
    /// clock updater; the score-confirmation window opens whatever the score, as at the end of
    /// any such period without a shot) and `end_timeout` (a shot ended by hand with no window,
    /// where the `update` that follows ends the period).
    fn end_rugby_shot_at_period_zero(
        &mut self,
        now: Instant,
        start_time: Instant,
        time_remaining_at_start: Duration,
    ) {
        self.clock_state = ClockState::CountingDown {
            start_time: min(now, start_time + time_remaining_at_start),
            time_remaining_at_start: Duration::ZERO,
        };
        self.timeout_state = None;
    }

    pub fn get_start_stop_rx(&self) -> watch::Receiver<bool> {
        self.start_stop_rx.clone()
    }

    /// The running game clock for the current period, showing `clock_time` at `start_time`:
    /// counting up for a sudden death with no maximum, counting down for everything else
    /// (including a sudden death with a maximum, where `clock_time` is the time left).
    fn play_clock(&self, start_time: Instant, clock_time: Duration) -> ClockState {
        if self.current_period.counts_up(&self.config) {
            ClockState::CountingUp {
                start_time,
                time_at_start: clock_time,
            }
        } else {
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: clock_time,
            }
        }
    }

    /// The clock for a period that has just begun at `start_time`: its full length counting
    /// down, or 0:00 counting up for a sudden death with no maximum. Call it once, on entering
    /// the period.
    fn fresh_period_clock(&self, start_time: Instant) -> ClockState {
        if self.current_period == GamePeriod::SuddenDeath
            && self.config.sudden_death_max.is_some()
            && self.config.sudden_death_limit().is_none()
        {
            warn!(
                "Sudden death maximum is 0:00, which is not a real length: playing sudden death without a maximum"
            );
        }
        self.play_clock(
            start_time,
            self.current_period
                .duration(&self.config)
                .unwrap_or_default(),
        )
    }

    // Returns true if the clock was started, false if it was already running
    fn start_game_clock(&mut self, now: Instant) -> bool {
        if self.current_period == GamePeriod::BetweenGames && self.no_startable_next_game() {
            // No next game this engine can identify, so the clock is parked dead at
            // 0:00 and there is nothing to count down to. Refuse here rather than at each
            // caller: with CONFIRM SCORE off the app calls `start_clock` immediately
            // after `end_confirm_pause`, and restarting a zero-length countdown makes it
            // expire at once, which fires the mid-break reset and wipes the finished
            // game's score off the screen.
            info!(
                "{} Not starting the game clock: no further games on this court",
                self.status_string(now)
            );
            return false;
        }

        if let ClockState::Stopped { clock_time } = self.clock_state {
            info!("{} Starting the game clock", self.status_string(now));
            self.clock_state = self.play_clock(now, clock_time);
            true
        } else {
            false
        }
    }

    // Returns true if the clock was stopped, false if it was already stopped
    fn stop_game_clock(&mut self, now: Instant) -> Result<bool> {
        match self.clock_state {
            ClockState::CountingDown { .. } | ClockState::CountingUp { .. } => {
                info!("{} Stopping the game clock", self.status_string(now));
                self.clock_state = ClockState::Stopped {
                    clock_time: self
                        .clock_state
                        .clock_time(now)
                        .ok_or(TournamentManagerError::NeedsUpdate)?,
                };
                Ok(true)
            }
            ClockState::Stopped { .. } => Ok(false),
        }
    }

    fn send_clock_running(&self, running: bool) {
        self.start_stop_tx.send(running).unwrap();
    }

    pub fn start_clock(&mut self, now: Instant) {
        // No tick runs while the clock is stopped — `next_updater_wake` returns `None`
        // and the updater waits on the start/stop latch with no timer — so the jump
        // detector sees nothing during a hold. Rebasing here stops the whole held
        // period being reported as lost time and re-placing the game the operator has
        // just started by hand.
        self.jump_detector = JumpDetector::default();
        let mut need_to_send = false;
        let status_str = self.status_string(now);
        match &mut self.timeout_state {
            None => need_to_send = self.start_game_clock(now),
            Some(TimeoutState::Team(_, cs)) => {
                if let ClockState::Stopped { clock_time } = cs {
                    info!("{status_str} Starting the timeout clock");
                    *cs = ClockState::CountingDown {
                        start_time: now,
                        time_remaining_at_start: *clock_time,
                    };
                    need_to_send = true;
                }
            }
            Some(TimeoutState::RugbyPenaltyShot(cs)) => {
                if let ClockState::Stopped { clock_time } = cs {
                    info!("{status_str} Starting the penalty shot clock");
                    *cs = ClockState::CountingDown {
                        start_time: now,
                        time_remaining_at_start: *clock_time,
                    };
                    if !self.start_game_clock(now) {
                        warn!(
                            "{status_str} Starting the penalty shot clock, but the game clock was already running"
                        )
                    }
                    need_to_send = true;
                }
            }
            Some(TimeoutState::Ref(cs)) | Some(TimeoutState::PenaltyShot(cs)) => {
                if let ClockState::Stopped { clock_time } = cs {
                    info!("{status_str} Starting the timeout clock");
                    *cs = ClockState::CountingUp {
                        start_time: now,
                        time_at_start: *clock_time,
                    };
                    need_to_send = true;
                }
            }
        };
        if need_to_send {
            self.send_clock_running(true);
        }
    }

    pub fn stop_clock(&mut self, now: Instant) -> Result<()> {
        let mut need_to_send = false;
        let status_str = self.status_string(now);
        match &mut self.timeout_state {
            None => need_to_send = self.stop_game_clock(now)?,
            Some(TimeoutState::Team(_, cs)) => {
                if let ClockState::CountingDown { .. } = cs {
                    info!("{status_str} Stopping the timeout clock");
                    *cs = ClockState::Stopped {
                        clock_time: cs
                            .clock_time(now)
                            .ok_or(TournamentManagerError::NeedsUpdate)?,
                    };
                    need_to_send = true;
                }
            }
            Some(TimeoutState::RugbyPenaltyShot(cs)) => {
                if let ClockState::CountingDown { .. } = cs {
                    info!("{status_str} Stopping the timeout clock");
                    *cs = ClockState::Stopped {
                        clock_time: cs
                            .clock_time(now)
                            .ok_or(TournamentManagerError::NeedsUpdate)?,
                    };
                    if !self.stop_game_clock(now)? {
                        warn!(
                            "{status_str} Stopping the penalty shot clock, but the game clock was not running"
                        );
                    }
                    need_to_send = true;
                }
            }
            Some(TimeoutState::Ref(cs)) | Some(TimeoutState::PenaltyShot(cs)) => {
                if let ClockState::CountingUp { .. } = cs {
                    info!("{status_str} Stopping the timeout clock");
                    *cs = ClockState::Stopped {
                        clock_time: cs
                            .clock_time(now)
                            .ok_or(TournamentManagerError::NeedsUpdate)?,
                    };
                    need_to_send = true;
                }
            }
        };
        if need_to_send {
            self.send_clock_running(false);
        }
        Ok(())
    }

    pub fn halt_clock(&mut self, now: Instant, mut end_timeout: bool) -> Result<()> {
        if end_timeout {
            self.timeout_state = None;
        }

        match self.timeout_state {
            None => {}
            Some(TimeoutState::RugbyPenaltyShot(_)) => {
                end_timeout = true;
                self.timeout_state = None;
            }
            Some(ref ts @ TimeoutState::Team(_, _))
            | Some(ref ts @ TimeoutState::Ref(_))
            | Some(ref ts @ TimeoutState::PenaltyShot(_)) => {
                return Err(TournamentManagerError::AlreadyInTimeout(
                    ts.as_snapshot(now),
                ));
            }
        }

        if let ClockState::CountingDown {
            start_time,
            time_remaining_at_start,
        } = self.clock_state
        {
            let clock_time = if let Some(time) = self.clock_state.clock_time(now) {
                info!("{} Halting the game clock", self.status_string(now));
                time
            } else {
                let lost_time = now
                    .checked_duration_since(start_time)
                    .ok_or(TournamentManagerError::InvalidNowValue)?
                    .checked_sub(time_remaining_at_start)
                    .unwrap(); // Guaranteed not to panic beacuse `self.clock_state.clock_time(now)` was `None`
                info!(
                    "{} Halting the game clock, lost time: {lost_time:?}",
                    self.status_string(now)
                );

                Duration::from_nanos(1)
            };

            self.clock_state = ClockState::Stopped { clock_time };
            self.send_clock_running(false);

            Ok(())
        } else if end_timeout {
            if let ClockState::Stopped { ref mut clock_time } = self.clock_state {
                *clock_time = Duration::from_nanos(1);
                self.send_clock_running(false);
                Ok(())
            } else {
                Err(TournamentManagerError::InvalidState)
            }
        } else {
            Err(TournamentManagerError::InvalidState)
        }
    }

    /// End a timeout that kept the last period open (a rugby penalty shot at 0:00), arming the
    /// confirm pause so the confirm screen finishes the period cleanly (R6). Mirrors the pause the
    /// clock updater arms via `pause_for_confirm` at a normal end of regulation; without it the
    /// confirm handler's `end_confirm_pause` would return `NotPaused` and the app would panic.
    ///
    /// Precondition: only call when `timeout_end_opens_confirm` or `timeout_end_would_end_game`
    /// returned true, which guarantees the period is a last scheduled one (see
    /// [`Self::in_last_scheduled_period`]) or Sudden Death; in any other period
    /// `end_confirm_pause` would only clear the window, without ending the period.
    pub fn end_game_ending_timeout(&mut self, now: Instant) -> Result<()> {
        self.halt_clock(now, true)?;
        // `halt_clock` reported a stopped clock, but nobody stopped this one by hand: the window
        // counts down, and the clock updater only wakes for it while told that a clock runs.
        self.send_clock_running(true);
        // The clock reading the window resumes from if the score is put back level. In a
        // sudden death with a maximum, a game-ending timeout means the maximum ran out at 0:00,
        // so record 0:00: then a level score ends the game (`sudden_death_resumes_after_confirm`)
        // rather than restarting sudden death for a few milliseconds. Everywhere else this is
        // the 10 ms placeholder it has always been (`end_confirm_pause` reads it only to resume
        // sudden death).
        let clock_time = if self.in_timed_sudden_death() {
            Duration::ZERO
        } else {
            Duration::from_millis(10)
        };
        self.time_pause_confirmation = Some(ConfirmPause {
            pause_began: now,
            duration_of_pause: self.confirm_pause_duration(),
            clock_time,
        });
        Ok(())
    }

    pub fn start_play_now(&mut self, now: Instant) -> Result<()> {
        if let Some(ref ts) = self.timeout_state {
            return Err(TournamentManagerError::AlreadyInTimeout(
                ts.as_snapshot(Instant::now()),
            ));
        }

        let was_running = self.clock_is_running();

        let mut need_cull = false;
        match self.current_period {
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => return Err(TournamentManagerError::AlreadyInPlayPeriod),
            GamePeriod::BetweenGames => {
                if self.no_startable_next_game() {
                    // No next game this engine can identify. Refuse rather than invent
                    // a game number. The main page greys START NOW in this state, so
                    // this guard is the backstop.
                    return Err(TournamentManagerError::NoNextGameOnCourt);
                }
                self.start_game(now);
            }
            GamePeriod::HalfTime => {
                info!("{} Entering second half", self.status_string(now));
                self.current_period = GamePeriod::SecondHalf;
                if self.config.timeouts_counted_per_half {
                    self.timeouts_used.white = 0;
                    self.timeouts_used.black = 0;
                }
                need_cull = true;
            }
            GamePeriod::PreOvertime => {
                info!("{} Entering overtime first half", self.status_string(now));
                self.current_period = GamePeriod::OvertimeFirstHalf;
                need_cull = true;
            }
            GamePeriod::OvertimeHalfTime => {
                info!("{} Entering overtime second half", self.status_string(now));
                self.current_period = GamePeriod::OvertimeSecondHalf;
                need_cull = true;
            }
            GamePeriod::PreSuddenDeath => {
                info!("{} Entering sudden death", self.status_string(now));
                self.current_period = GamePeriod::SuddenDeath;
                need_cull = true;
            }
        }
        self.clock_state = match self.current_period {
            GamePeriod::FirstHalf
            | GamePeriod::SecondHalf
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::SuddenDeath => self.fresh_period_clock(now),
            _ => unreachable!(),
        };
        if need_cull {
            self.cull_penalties(now)?;
        }

        info!(
            "{} {} manually started by refs",
            self.status_string(now),
            self.current_period
        );

        if !was_running {
            self.send_clock_running(true);
        }

        Ok(())
    }

    pub fn set_game_clock_time(&mut self, clock_time: Duration) -> Result<()> {
        if !self.clock_is_running() {
            let time = clock_time.as_secs_f64();
            info!(
                "Setting game clock to {:02.0}:{:06.3}",
                (time / 60.0).floor(),
                time % 60.0
            );

            for pen in self
                .penalties
                .black
                .iter_mut()
                .chain(self.penalties.white.iter_mut())
            {
                if (pen.kind != PenaltyKind::TotalDismissal)
                    && (pen.time_remaining(self.current_period, clock_time, &self.config)?
                        > pen.kind.as_duration().unwrap())
                {
                    pen.start_period = self.current_period;
                    pen.start_time = clock_time;
                }
            }

            // Only when the break time actually changes. TIME EDIT calls this on every
            // DONE, including one that edited only the timeout clock or nothing at all,
            // and that operator has not chosen a break time over the moved start.
            let break_time_changed = !matches!(
                self.clock_state,
                ClockState::Stopped { clock_time: old } if old == clock_time
            );
            self.clock_state = ClockState::Stopped { clock_time };
            if self.current_period == GamePeriod::BetweenGames && break_time_changed {
                // TIME EDIT: the operator's time stands, as it does over any refresh
                // that leaves the start unchanged.
                self.retime_owed = false;
                self.break_owed_after_timeout = false;
            }
            Ok(())
        } else {
            Err(TournamentManagerError::ClockIsRunning)
        }
    }

    pub fn set_timeout_clock_time(&mut self, clock_time: Duration) -> Result<()> {
        if !self.clock_is_running() {
            let time = clock_time.as_secs_f64();
            info!(
                "Setting Timeout clock to {:02.0}:{:06.3} ",
                (time / 60.0).floor(),
                time % 60.0
            );
            let new_cs = ClockState::Stopped { clock_time };
            match self.timeout_state {
                Some(TimeoutState::Team(_, ref mut cs))
                | Some(TimeoutState::Ref(ref mut cs))
                | Some(TimeoutState::PenaltyShot(ref mut cs))
                | Some(TimeoutState::RugbyPenaltyShot(ref mut cs)) => *cs = new_cs,
                None => {
                    return Err(TournamentManagerError::NotInTimeout);
                }
            };
            Ok(())
        } else {
            Err(TournamentManagerError::ClockIsRunning)
        }
    }

    /// Whether the current period is the last one the game is scheduled to play before its score
    /// is confirmed. The first half is one only in a one-period game.
    pub fn in_last_scheduled_period(&self) -> bool {
        match self.current_period {
            GamePeriod::SecondHalf | GamePeriod::OvertimeSecondHalf => true,
            GamePeriod::FirstHalf => self.config.single_half,
            GamePeriod::BetweenGames
            | GamePeriod::HalfTime
            | GamePeriod::PreOvertime
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeHalfTime
            | GamePeriod::PreSuddenDeath
            | GamePeriod::SuddenDeath => false,
        }
    }

    /// The break a level score leads to from the current period, or `None` if no extra time
    /// can follow it. Sudden death gives `None`: when it carries on there is no break first.
    fn extra_time_after_period(&self) -> Option<GamePeriod> {
        if !self.in_last_scheduled_period() {
            None
        } else if self.config.overtime_allowed
            && self.current_period != GamePeriod::OvertimeSecondHalf
        {
            Some(GamePeriod::PreOvertime)
        } else if self.config.sudden_death_allowed {
            Some(GamePeriod::PreSuddenDeath)
        } else {
            None
        }
    }

    /// What confirming the score would do now. `None` when no score-confirmation window is
    /// open, or when one was left open in a period that cannot end the game.
    pub fn confirm_outcome(&self) -> Option<ConfirmOutcome> {
        let confirm_pause = self.time_pause_confirmation.as_ref()?;
        let extra_time = if self.current_period == GamePeriod::SuddenDeath {
            sudden_death_resumes_after_confirm(
                self.scores,
                self.sd_counts_down(),
                confirm_pause.clock_time,
            )
        } else if self.in_last_scheduled_period() {
            self.extra_time_after_period().is_some()
        } else {
            return None;
        };

        Some(if self.scores.are_not_equal() {
            ConfirmOutcome::GameEnds
        } else if extra_time {
            ConfirmOutcome::ExtraTime
        } else {
            ConfirmOutcome::EndsTied
        })
    }

    /// Length of the score-confirmation window for the current period and score. Shared by
    /// the normal confirm pause (`pause_for_confirm`) and the game-ending-timeout confirm pause
    /// (`end_game_ending_timeout`) so both windows count down for the same duration.
    fn confirm_pause_duration(&self) -> Duration {
        let minimum_break = self.config.minimum_break;
        let Some(coming_break) = self
            .extra_time_after_period()
            .and_then(|period| period.duration(&self.config))
        else {
            return minimum_break / 2;
        };

        // The shorter of the two, or a tie broken late could leave the next game no break.
        let usable_break = min(coming_break, minimum_break);
        let tie = if usable_break >= MIN_BREAK_TO_LEAVE_TIME {
            usable_break - BREAK_LEFT_AFTER_TIE
        } else {
            usable_break / 2
        };

        if self.scores.are_not_equal() {
            // Never longer than a tie gets, so an edit that makes a tie still leaves its time.
            min(usable_break / 2, tie)
        } else {
            tie
        }
    }

    /// Gives an open score-confirmation window the length the score now calls for, if that is
    /// longer. Never shorter, or an edit could close the page right after the tap.
    fn lengthen_confirm_pause(&mut self) {
        let duration = self.confirm_pause_duration();
        if let Some(confirm_pause) = &mut self.time_pause_confirmation {
            confirm_pause.duration_of_pause = max(confirm_pause.duration_of_pause, duration);
        }
    }

    pub fn pause_for_confirm(&mut self, now: Instant) -> Result<()> {
        // A deciding sudden-death goal must always go through the confirm window, even when the
        // game clock is stopped or a referee timeout / penalty shot is active (R2). Outside sudden
        // death the confirm pause is only ever armed by the clock updater with the clock running
        // and no timeout, so the strict guards remain there as backstops.
        let in_sudden_death = self.current_period == GamePeriod::SuddenDeath;
        if !in_sudden_death {
            // A rugby shot that has run out with the last period is over, so the guards below
            // pass as for any period ending, whatever the score.
            if let Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time,
                time_remaining_at_start,
            })) = self.timeout_state
            {
                if now >= start_time + time_remaining_at_start && self.in_last_scheduled_period() {
                    match self.clock_state {
                        // It kept the period open at 0:00: end it at its own end instant, so
                        // that the window begins there.
                        ClockState::Stopped { clock_time } if clock_time.is_zero() => self
                            .end_rugby_shot_at_period_zero(
                                now,
                                start_time,
                                time_remaining_at_start,
                            ),
                        // Both ran out since the last tick, so the clock never waited for it.
                        ClockState::CountingDown {
                            start_time,
                            time_remaining_at_start,
                        } if now >= start_time + time_remaining_at_start => {
                            self.timeout_state = None;
                        }
                        _ => {}
                    }
                }
            }
            if self.timeout_state.is_some() {
                return Err(TournamentManagerError::PausingDuringTimeout);
            }
            if !self.clock_state.is_running() {
                return Err(TournamentManagerError::ClockStopped);
            }
        } else if self.timeout_state.is_some() {
            // The deciding goal ends the game, so any active referee timeout / penalty shot is over.
            self.timeout_state = None;
        }
        info!("Pausing for Confirmation");
        let pause_inst = match self.clock_state {
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start,
            } => min(start_time + time_remaining_at_start, now),
            ClockState::CountingUp { .. } => now,
            // Sudden-death goal recorded with the game clock stopped (R2); non-sudden-death
            // callers are rejected above while the clock is stopped, so this is SD-only.
            ClockState::Stopped { .. } => now,
        };

        let dur_pause = self.confirm_pause_duration();

        info!("Current Period: {}", self.current_period);

        let clock_at_pause = match self.current_period {
            // A sudden death counting down to its maximum reads `None` once `now` is past its
            // 0:00, and that is exactly when expiry pauses it: read that as 0:00.
            GamePeriod::SuddenDeath => self.clock_state.clock_time(now).unwrap_or(Duration::ZERO),
            _ if self.in_last_scheduled_period() => Duration::from_millis(10),
            // The second halves are listed only to complete the match: the arm above takes them.
            GamePeriod::SecondHalf
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::BetweenGames
            | GamePeriod::FirstHalf
            | GamePeriod::HalfTime
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeHalfTime
            | GamePeriod::PreOvertime
            | GamePeriod::PreSuddenDeath => unreachable!(),
        };

        // The clock shown while the window is open. A sudden death with a maximum keeps the
        // time that was left: dropping to 0:00 would read as the maximum running out (the
        // app buzzes on it) and would count its penalties as nearly served. Elsewhere this
        // is the 10 ms placeholder it has always been.
        let parked_clock = if self.in_timed_sudden_death() {
            clock_at_pause
        } else {
            Duration::from_millis(10)
        };
        self.clock_state = ClockState::Stopped {
            clock_time: parked_clock,
        };

        self.time_pause_confirmation = Some(ConfirmPause {
            pause_began: pause_inst,
            duration_of_pause: dur_pause,
            clock_time: clock_at_pause,
        });

        Ok(())
    }

    /// Scores must be accurately set before calling this
    pub fn end_confirm_pause(&mut self, now: Instant) -> Result<()> {
        info!(
            "Ending Pause, Pause Duration: {:?}",
            self.time_pause_confirmation
        );
        if let Some(confirm_pause) = &self.time_pause_confirmation {
            self.current_period = match self.confirm_outcome() {
                Some(ConfirmOutcome::GameEnds | ConfirmOutcome::EndsTied) => {
                    GamePeriod::BetweenGames
                }
                Some(ConfirmOutcome::ExtraTime) => match self.extra_time_after_period() {
                    Some(break_period) => break_period,
                    // Only a sudden death carries on without a break.
                    None => {
                        // The tie was restored, so the deciding goal was disallowed. Clear its
                        // scorer: the recent-goal expiry in `generate_snapshot` only works on a
                        // clock counting down, so on a sudden death without a maximum it would
                        // never fire, and on one with a maximum the disallowed scorer would
                        // stay on screen for up to 15 more seconds.
                        self.recent_goal = None;
                        GamePeriod::SuddenDeath
                    }
                },
                None => {
                    warn!(
                        "end_confirm_pause called while in unexpected period {:?}, clearing pause state",
                        self.current_period
                    );
                    self.time_pause_confirmation = None;
                    return Ok(());
                }
            };

            info!("Current Period: {}", self.current_period);

            let pause_duration = now.duration_since(confirm_pause.pause_began);
            // The sudden death clock as it read when paused (time played without a maximum,
            // time left with one), copied out because `end_game` below needs `self` mutably.
            let sd_clock_at_pause = confirm_pause.clock_time;

            let next_period_remaining_duration = if self.current_period == GamePeriod::BetweenGames
            {
                self.calc_time_to_next_game(now, confirm_pause.pause_began)
                    .saturating_sub(pause_duration)
            } else {
                self.current_period
                    .duration(&self.config)
                    .map(|d| d.saturating_sub(pause_duration))
                    .unwrap_or(Duration::ZERO)
            };

            // Read before `end_game`, so this cannot drift if `end_game` ever clears the
            // flag. When there is no next game this engine can identify, `end_game`
            // parks the clock dead at 0:00 — and the assignment below would immediately
            // undo that, restarting a countdown toward a game that is never coming. This
            // is the path a normal game end actually takes in the app, so the guard has
            // to be here as well as in `end_game`.
            let court_finished = self.no_startable_next_game();

            if self.current_period == GamePeriod::BetweenGames {
                self.end_game(now)
            } else {
                self.send_clock_running(true);
            }

            info!(
                "Next period remaining duration: {:?}",
                next_period_remaining_duration
            );

            if !(court_finished && self.current_period == GamePeriod::BetweenGames) {
                self.clock_state = match self.current_period {
                    GamePeriod::PreOvertime
                    | GamePeriod::PreSuddenDeath
                    | GamePeriod::BetweenGames => ClockState::CountingDown {
                        start_time: now,
                        time_remaining_at_start: next_period_remaining_duration,
                    },
                    GamePeriod::SuddenDeath => self.play_clock(now, sd_clock_at_pause),
                    _ => unreachable!(),
                };
            }

            self.time_pause_confirmation = None;

            return Ok(());
        }
        Err(TournamentManagerError::NotPaused)
    }

    #[cfg(test)]
    pub(super) fn set_period_and_game_clock_time(
        &mut self,
        period: GamePeriod,
        clock_time: Duration,
    ) {
        if let ClockState::Stopped { .. } = self.clock_state {
            self.current_period = period;
            self.clock_state = ClockState::Stopped { clock_time }
        } else {
            panic!("Can't edit period and remaining time while clock is running");
        }
    }

    #[cfg(test)]
    pub(super) fn set_game_start(&mut self, time: Instant) {
        if let ClockState::Stopped { .. } = self.clock_state {
            self.game_start_time = time;
            self.next_scheduled_start = Some(time + self.config.game_block);
        } else {
            panic!("Can't edit game start time while clock is running");
        }
    }

    #[cfg(test)]
    fn set_timeout_state(&mut self, state: Option<TimeoutState>) {
        if let ClockState::Stopped { .. } = self.clock_state {
            self.timeout_state = state;
        } else {
            panic!("Can't edit timeout state while clock is running");
        }
    }

    pub(crate) fn printable_penalty_time(
        &self,
        pen: &Penalty,
        now: Instant,
    ) -> Option<PenaltyTimePrintable> {
        let cur_time = self.game_clock_time(now)?;
        if pen
            .is_complete(self.current_period, cur_time, &self.config)
            .ok()?
        {
            return Some(PenaltyTimePrintable::Served);
        }
        if let Ok(time) = pen.time_remaining(self.current_period, cur_time, &self.config) {
            let time = time.whole_seconds();
            Some(PenaltyTimePrintable::Remaining(time))
        } else {
            Some(PenaltyTimePrintable::TotalDismissal)
        }
    }

    /// Returns `None` if the clock time would be negative, or if `now` is before the start
    /// of the current period
    pub fn game_clock_time(&self, now: Instant) -> Option<Duration> {
        trace!(
            "Getting game clock time with clock state {:?} and now time {now:?}",
            self.clock_state
        );
        self.clock_state.clock_time(now)
    }

    /// Scheduled regulation play still to come before the game reaches the end of
    /// regulation: the live remaining on the current regulation period plus the full
    /// length of any regulation periods after it. ZERO in extra time (overtime /
    /// sudden death and their breaks) and between games. Lets `behind_schedule`
    /// project when the game will end, so a clock edit moves the figure immediately.
    fn remaining_regulation(&self, now: Instant) -> Duration {
        let remaining_current = self.clock_state.clock_time(now).unwrap_or(Duration::ZERO);
        match self.current_period {
            GamePeriod::FirstHalf => {
                if self.config.single_half {
                    remaining_current
                } else {
                    remaining_current
                        + self.config.half_time_duration
                        + self.config.half_play_duration
                }
            }
            GamePeriod::HalfTime => remaining_current + self.config.half_play_duration,
            GamePeriod::SecondHalf => remaining_current,
            _ => Duration::ZERO,
        }
    }

    /// Play time left before this game can end, including overtime once it is under
    /// way. Sudden death contributes nothing, not even the time left on a maximum: it
    /// stays outside the schedule arithmetic on purpose (see the sudden-death maximum
    /// spec), so a limited sudden death is under-counted here. Overtime is only counted
    /// from the pre-overtime break onwards, because until then it is not known whether
    /// it will be played at all.
    fn remaining_play(&self, now: Instant) -> Duration {
        let remaining_current = self.clock_state.clock_time(now).unwrap_or(Duration::ZERO);
        let cfg = &self.config;
        match self.current_period {
            GamePeriod::FirstHalf | GamePeriod::HalfTime | GamePeriod::SecondHalf => {
                self.remaining_regulation(now)
            }
            GamePeriod::PreOvertime => {
                remaining_current
                    + cfg.ot_half_play_duration
                    + cfg.ot_half_time_duration
                    + cfg.ot_half_play_duration
            }
            GamePeriod::OvertimeFirstHalf => {
                remaining_current + cfg.ot_half_time_duration + cfg.ot_half_play_duration
            }
            GamePeriod::OvertimeHalfTime => remaining_current + cfg.ot_half_play_duration,
            GamePeriod::OvertimeSecondHalf | GamePeriod::PreSuddenDeath => remaining_current,
            GamePeriod::SuddenDeath | GamePeriod::BetweenGames => Duration::ZERO,
        }
    }

    /// How late the NEXT game is projected to start, measured against its scheduled
    /// start time, in whole seconds: `Some(ZERO)` when on time or ahead, and `None`
    /// when no next scheduled start is known.
    ///
    /// In a game, a game must END by `next scheduled start - minimum_break` for the next
    /// game to begin on time; this reports how far past that deadline the current game
    /// is projected to run. Between games the break clock projects the next start
    /// directly. Lateness is absorbed only by the real gap between scheduled start
    /// times -- the Game Block plays no part. Where no published start time is known --
    /// manual mode, and portal mode whenever the next game has not been identified --
    /// the Game Block grid slot `next_scheduled_start` stands in; that is the only route
    /// by which the Game Block reaches this figure.
    ///
    /// The rules it implements (PO rulings 2026-11-30):
    /// - **Rule 3, the whole break:** between games the figure is measured from the
    ///   break clock for as long as a next start is known, so it stays up through the
    ///   mid-break reset that clears this game's own scheduled start.
    /// - **Rule 4, the last game on a court:** with no next scheduled start known the
    ///   figure is `None` (blank), in the game and after it. That is also any point at
    ///   which the operator has cleared the portal's next-game information mid-game;
    ///   the two cannot be told apart.
    /// - **Rule 5, before the first game and after a restart:** measured exactly as
    ///   between any two games. Whole-second flooring keeps a break that projects onto
    ///   the scheduled start at `ZERO` rather than leaking a sub-second figure.
    /// - **Rule 9, the wall clock:** a published start is measured as a signed offset
    ///   from the wall clock (see [`Self::next_start_offset`]), so a start older than
    ///   the computer's uptime still reads true on Windows.
    ///
    /// Whether the figure is shown at all is the app's job, not this function's: see
    /// `delay_label` in `app/view_builders/main_view.rs`.
    pub fn behind_schedule(&self, now: Instant) -> Option<Duration> {
        let next_start = self.next_start_offset(now)?;

        // How far from `now` the next game can start at the earliest.
        let projected = if self.current_period == GamePeriod::BetweenGames {
            // The break clock is already running and is floored at the minimum break,
            // so it projects the next start directly. Pausing it, sitting past zero, or
            // editing it slides the projection -- and the figure -- by exactly that amount.
            self.clock_state.clock_time(now).unwrap_or(Duration::ZERO)
        } else {
            // Project this game's end, then add the break that must follow it. Stoppages
            // and edit-ups push the end out in real time; edit-downs and skipping a half
            // early pull it in.
            self.remaining_play(now)
                .saturating_add(self.config.minimum_break)
        };
        let projected = time::Duration::try_from(projected).unwrap_or(time::Duration::MAX);

        // Report whole seconds, so this figure is exactly the one the operator's label
        // renders. (A scheduled start taken from the portal carries sub-second
        // precision, so the raw value is fractional as a matter of course, not as an
        // edge case.)
        let behind = projected.saturating_sub(next_start);
        if behind.is_positive() {
            Some(Duration::from_secs(behind.unsigned_abs().as_secs()))
        } else {
            Some(Duration::ZERO)
        }
    }

    /// Returns `None` if there is no timeout, if the clock time would be negative, or if `now` is
    /// before the start of the current timeout
    pub fn timeout_clock_time(&self, now: Instant) -> Option<Duration> {
        match self.timeout_state {
            None => None,
            Some(TimeoutState::Team(_, ref cs))
            | Some(TimeoutState::Ref(ref cs))
            | Some(TimeoutState::PenaltyShot(ref cs))
            | Some(TimeoutState::RugbyPenaltyShot(ref cs)) => cs.clock_time(now),
        }
    }

    /// Whether any timeout (team, ref, penalty shot) is in progress. Read-only.
    pub fn timeout_is_active(&self) -> bool {
        self.timeout_state.is_some()
    }

    /// Whether the timeout in progress is a team timeout (not ref or penalty shot). Read-only.
    pub fn in_team_timeout(&self) -> bool {
        matches!(self.timeout_state, Some(TimeoutState::Team(..)))
    }

    pub fn in_score_confirm_pause(&self) -> bool {
        self.time_pause_confirmation.is_some()
    }

    /// Whether the open score-confirmation window will close on its own. Not when the operator
    /// had stopped the clock before the goal that opened it: the clock updater is then asleep,
    /// so the window waits for the operator and the app has no countdown to show.
    pub fn confirm_countdown_running(&self) -> bool {
        self.in_score_confirm_pause() && *self.start_stop_rx.borrow()
    }

    pub fn generate_snapshot(&mut self, now: Instant) -> Option<GameSnapshot> {
        trace!("Generating snapshot");
        let cur_time = self.game_clock_time(now)?;
        trace!("Got current time: {cur_time:?}");
        let secs_in_period = cur_time.as_secs().try_into().ok()?;

        trace!("Got seconds remaining: {secs_in_period}");

        let penalties = self
            .penalties
            .iter()
            .map(|(c, pens)| {
                (
                    c,
                    pens.iter()
                        .map(|p| p.as_snapshot(self.current_period, cur_time, &self.config))
                        .collect::<PenaltyResult<Vec<_>>>()
                        .ok(),
                )
            })
            .collect::<BlackWhiteBundle<_>>()
            .complete()?;
        trace!("Got penalties");

        let warnings = self
            .warnings
            .iter()
            .map(|(c, warns)| (c, warns.iter().map(|war| war.as_snapshot()).collect()))
            .collect();
        trace!("Got warnings");

        let fouls = self
            .fouls
            .iter()
            .map(|(c, fouls)| (c, fouls.iter().map(|foul| foul.as_snapshot()).collect()))
            .collect();
        trace!("Got fouls");

        if let Some((_, _, goal_per, goal_time)) = self.recent_goal {
            let goal_clock = self.recent_goal_clock(cur_time);
            if !recent_goal_showing(goal_per, goal_time, self.current_period, goal_clock) {
                self.recent_goal = None;
            }
        }

        let next_period_len_secs = self
            .current_period
            .next_period_dur(&displayed_game_config(
                self.current_period,
                self.next_game.as_ref(),
                &self.config,
            ))
            .map(|dur| dur.as_secs().try_into().unwrap_or(0));

        let conf_pause_time = self.time_pause_confirmation.as_ref().map(|p| {
            p.duration_of_pause
                .saturating_sub(now.duration_since(p.pause_began))
                .as_secs()
                .try_into()
                .unwrap_or(0)
        });

        Some(GameSnapshot {
            current_period: self.current_period,
            secs_in_period,
            timeout: self.timeout_state.as_ref().map(|t| t.as_snapshot(now)),
            scores: self.scores,
            penalties,
            warnings,
            fouls,
            is_old_game: !self.has_reset,
            game_number: self.game_number(),
            next_game_number: self.next_game_number(),
            event_id: None,
            portal_base_url: None,
            recent_goal: self.recent_goal.map(|(c, n, _, _)| (c, n)),
            next_period_len_secs,
            conf_pause_time,
        })
    }

    /// The clock a recent goal's age is judged against. While the score-confirmation window is
    /// open this is the reading the clock stopped at: an unlimited sudden death shows a 10 ms
    /// placeholder instead, which made any goal more than 15 s in look old at once.
    fn recent_goal_clock(&self, cur_time: Duration) -> Duration {
        self.time_pause_confirmation
            .as_ref()
            .map_or(cur_time, |pause| pause.clock_time)
    }

    /// Read-only. The in-play list of goals and penalties (served or still running) and its
    /// change key. Only meaningful while a game is in play: see `GameStats::running_list`.
    pub fn running_stats(&self) -> RunningStats {
        self.current_game_stats.running_list(&self.penalties)
    }

    /// Read-only. `None` when the game clock time or any penalty's time cannot be computed (the
    /// same failures that make `generate_snapshot` return `None`).
    pub fn live_details(&self, now: Instant) -> Option<LiveDetails> {
        let cur_time = self.game_clock_time(now)?;

        let recent_goal = match self.recent_goal {
            Some((color, cap, goal_per, goal_time))
                if recent_goal_showing(
                    goal_per,
                    goal_time,
                    self.current_period,
                    self.recent_goal_clock(cur_time),
                ) =>
            {
                Some((color, cap, goal_time.as_secs().try_into().ok()?))
            }
            _ => None,
        };

        let mut penalties = Vec::new();
        for color in [Color::Black, Color::White] {
            for p in &self.penalties[color] {
                let snapshot = p
                    .as_snapshot(self.current_period, cur_time, &self.config)
                    .ok()?;
                penalties.push(EnginePenalty {
                    team: color,
                    cap: p.player_number,
                    kind: p.kind,
                    time: snapshot.time,
                    given: (p.start_period, p.start_time),
                });
            }
        }

        let team_timeout = match &self.timeout_state {
            Some(TimeoutState::Team(_, cs)) => Some(TeamTimeout {
                running: cs.is_running(),
                // A countdown past zero has no clock time: 0 left, as in the snapshot.
                seconds_left: cs
                    .clock_time(now)
                    .map_or(0, |t| t.as_secs().try_into().unwrap_or(u16::MAX)),
            }),
            _ => None,
        };

        Some(LiveDetails {
            recent_goal,
            penalties,
            team_timeout,
        })
    }

    pub fn next_update_time(&self, now: Instant) -> Option<Instant> {
        let now_plus_subsec = |d: Duration| now + Duration::from_nanos(d.subsec_nanos() as u64);
        let now_plus_invert_subsec =
            |d: Duration| now + Duration::from_nanos(1_000_000_000 - d.subsec_nanos() as u64);

        if let Some(ref pause_conf) = self.time_pause_confirmation {
            return now
                .checked_duration_since(pause_conf.pause_began)
                .and_then(|d| pause_conf.duration_of_pause.checked_sub(d))
                .map(now_plus_subsec);
        };

        match (&self.timeout_state, self.current_period) {
            // cases where the clock is counting up
            (Some(TimeoutState::Ref(cs)), _) | (Some(TimeoutState::PenaltyShot(cs)), _) => {
                cs.clock_time(now).map(now_plus_invert_subsec)
            }
            (None, period) if period.counts_up(&self.config) => {
                self.clock_state.clock_time(now).map(now_plus_invert_subsec)
            }
            // cases where the clock is counting down
            (Some(TimeoutState::Team(_, cs)), _) => cs.clock_time(now).map(now_plus_subsec),
            (Some(TimeoutState::RugbyPenaltyShot(cs)), period) => {
                let time_to_pen_update = cs.clock_time(now).map(now_plus_subsec);
                let time_to_period_update = self.clock_state.clock_time(now).map(|ct| {
                    if period.counts_up(&self.config) {
                        now_plus_invert_subsec(ct)
                    } else {
                        now_plus_subsec(ct)
                    }
                });
                if cs.is_running() && !self.clock_state.is_running() {
                    time_to_pen_update
                } else {
                    match (time_to_period_update, time_to_pen_update) {
                        (Some(period), Some(pen)) => Some(std::cmp::min(period, pen)),
                        _ => time_to_period_update.or(time_to_pen_update),
                    }
                }
            }
            (None, _) => self.clock_state.clock_time(now).map(now_plus_subsec),
        }
    }

    fn status_string(&self, now: Instant) -> String {
        use std::fmt::Write;

        let mut string = String::new();

        if let Some(time) = self.game_clock_time(now).map(|dur| dur.as_secs_f64()) {
            if let Err(e) = write!(
                &mut string,
                "[{:02.0}:{:06.3} ",
                (time / 60.0).floor(),
                time % 60.0
            ) {
                error!("Error with time string: {}", e);
            }
        } else {
            string.push_str("[XX:XX.XXX ");
        }

        string.push_str(match self.current_period {
            GamePeriod::BetweenGames => "BTWNGMS]",
            GamePeriod::FirstHalf => "FRSTHLF]",
            GamePeriod::HalfTime => "HLFTIME]",
            GamePeriod::SecondHalf => "SCNDHLF]",
            GamePeriod::PreOvertime => "PREOVTM]",
            GamePeriod::OvertimeFirstHalf => "OTFRSTH]",
            GamePeriod::OvertimeHalfTime => "OTHLFTM]",
            GamePeriod::OvertimeSecondHalf => "OTSCNDH]",
            GamePeriod::PreSuddenDeath => "PRESDND]",
            GamePeriod::SuddenDeath => "SUDNDTH]",
        });

        string
    }
}

#[derive(Debug, Clone, PartialEq)]
enum ClockState {
    Stopped {
        clock_time: Duration,
    },
    CountingDown {
        start_time: Instant,
        time_remaining_at_start: Duration,
    },
    CountingUp {
        start_time: Instant,
        time_at_start: Duration,
    },
}

impl ClockState {
    fn is_running(&self) -> bool {
        match self {
            ClockState::CountingDown { .. } | ClockState::CountingUp { .. } => true,
            ClockState::Stopped { .. } => false,
        }
    }

    /// Returns `None` if the clock time would be negative, or if `now` is before the start
    /// of the clock
    fn clock_time(&self, now: Instant) -> Option<Duration> {
        match self {
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start,
            } => now
                .checked_duration_since(*start_time)
                .and_then(|s| time_remaining_at_start.checked_sub(s)),
            ClockState::CountingUp {
                start_time,
                time_at_start,
            } => now
                .checked_duration_since(*start_time)
                .map(|s| s + *time_at_start),
            ClockState::Stopped { clock_time } => Some(*clock_time),
        }
    }

    /// A countdown that has run out reads 0 until something ends it. `u16::MAX` stands in for
    /// any other clock with no reading.
    fn as_secs_u16(&self, now: Instant) -> u16 {
        if let ClockState::CountingDown { start_time, .. } = self {
            if now >= *start_time && self.clock_time(now).is_none() {
                return 0;
            }
        }
        self.clock_time(now)
            .unwrap_or_else(|| Duration::from_secs(u16::MAX.into()))
            .as_secs()
            .try_into()
            .unwrap()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TimeoutState {
    Team(Color, ClockState),
    Ref(ClockState),
    PenaltyShot(ClockState),
    RugbyPenaltyShot(ClockState),
}

impl TimeoutState {
    fn as_snapshot(&self, now: Instant) -> TimeoutSnapshot {
        match self {
            TimeoutState::Team(Color::Black, cs) => TimeoutSnapshot::Black(cs.as_secs_u16(now)),
            TimeoutState::Team(Color::White, cs) => TimeoutSnapshot::White(cs.as_secs_u16(now)),
            TimeoutState::Ref(cs) => TimeoutSnapshot::Ref(cs.as_secs_u16(now)),
            TimeoutState::PenaltyShot(cs) | TimeoutState::RugbyPenaltyShot(cs) => {
                TimeoutSnapshot::PenaltyShot(cs.as_secs_u16(now))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextGameInfo {
    pub number: GameNumber,
    pub timing: Option<TimingRule>,
    pub start_time: Option<OffsetDateTime>,
}

/// The game timing the main screen, Game Info and the snapshot's next period
/// length must all describe.
///
/// They have to describe the same game. Between games that is the
/// upcoming game (see `upcoming_game_config`). During a game it is the game in
/// progress, which the committed config already holds.
pub fn displayed_game_config<'a>(
    period: GamePeriod,
    next_game: Option<&NextGameInfo>,
    committed: &'a GameConfig,
) -> Cow<'a, GameConfig> {
    if period == GamePeriod::BetweenGames {
        upcoming_game_config(next_game, committed)
    } else {
        Cow::Borrowed(committed)
    }
}

/// The timing the upcoming game will be played with, whatever the current period.
///
/// The engine only adopts the upcoming game's timing rule at kickoff, so until then
/// the committed config holds the game in progress or just played. When the upcoming
/// game is unknown or carries no rule (court finished, manual mode), kickoff keeps the
/// committed config, so that is the upcoming game's timing.
pub fn upcoming_game_config<'a>(
    next_game: Option<&NextGameInfo>,
    committed: &'a GameConfig,
) -> Cow<'a, GameConfig> {
    match next_game.and_then(|info| info.timing.as_ref()) {
        Some(timing) => Cow::Owned(timing.clone().into()),
        None => Cow::Borrowed(committed),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LastGameInfo {
    /// The game that produced this result. A recorded result belongs to exactly one game,
    /// and only `end_game` writes one — abandoning a game (`reset_game`) records nothing.
    /// Consumers compare this against the game they are reporting on, so a result can never
    /// be submitted or displayed under another game's number.
    pub game_number: GameNumber,
    pub scores: BlackWhiteBundle<u8>,
    pub stats: GameStats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmPause {
    pub pause_began: Instant,
    pub duration_of_pause: Duration,
    pub clock_time: Duration,
}

#[derive(Debug, PartialEq, Eq, Error)]
pub enum TournamentManagerError {
    #[error("Can't edit clock time while clock is running")]
    ClockIsRunning,
    #[error("Can't start a {0} during {1}")]
    WrongGamePeriod(TimeoutSnapshot, GamePeriod),
    #[error("The {0} team has no more timeouts to use")]
    TooManyTeamTimeouts(Color),
    #[error("The {0} team has no timeout to revive")]
    NoTimeoutToRevive(Color),
    #[error("Already in a {0}")]
    AlreadyInTimeout(TimeoutSnapshot),
    #[error("Can only switch to Penalty Shot from Ref Timeout")]
    NotInRefTimeout,
    #[error("Can only switch to Ref Timeout from Penalty Shot")]
    NotInPenaltyShot,
    #[error("Can only switch to {0} Timeout from another team Timeout")]
    NotInTeamTimeout(Color),
    #[error("Need to be in a timeout to end it")]
    NotInTimeout,
    #[error("`update()` needs to be called before this action can be performed")]
    NeedsUpdate,
    #[error("The `now` value passed is not valid")]
    InvalidNowValue,
    #[error("Can't 'start now' when in a play period")]
    AlreadyInPlayPeriod,
    #[error("Action impossible unless in BetweenGames period")]
    GameInProgress,
    #[error("Too many active penalties, can't limit list to {0} values")]
    TooManyPenalties(usize),
    #[error("No {0} penalty exists at the index {1}")]
    InvalidPenIndex(Color, usize),
    #[error("No {0} warning exists at the index {1}")]
    InvalidWarnIndex(Color, usize),
    #[error("No {0:?} penalty exists at the index {1}")]
    InvalidFoulIndex(Option<Color>, usize),
    #[error("Can't halt game from the current state")]
    InvalidState,
    #[error("Next Game Info is needed to perform this action")]
    NoNextGameInfo,
    #[error("Penalty error: {0}")]
    PenaltyError(#[from] PenaltyError),
    #[error("Time not paused")]
    NotPaused,
    #[error("Cannot pause during timeout")]
    PausingDuringTimeout,
    #[error("The clock is already stopped")]
    ClockStopped,
    #[error("Could not build a game snapshot after {0} attempts")]
    SnapshotUnavailable(u32),
    #[error("There is no next game scheduled on this court")]
    NoNextGameOnCourt,
    #[error("No game is in progress to restart")]
    NotInGame,
}

pub type Result<T> = std::result::Result<T, TournamentManagerError>;

/// Sorts fouls or warnings by when they were entered, oldest first. The sort is stable, so
/// entries with equal instants keep the order `infractions` gives them in.
fn in_entry_order<'a>(
    infractions: impl Iterator<Item = (Option<Color>, &'a InfractionDetails)>,
) -> Vec<(Option<Color>, InfractionSnapshot)> {
    let mut infractions: Vec<_> = infractions.collect();
    infractions.sort_by_key(|(_, infraction)| infraction.start_instant);
    infractions
        .into_iter()
        .map(|(color, infraction)| (color, infraction.as_snapshot()))
        .collect()
}

fn print_color(color: Option<Color>) -> &'static str {
    match color {
        Some(Color::Black) => "Black",
        Some(Color::White) => "White",
        None => "Equal",
    }
}

fn print_p_num_warn(num: Option<u8>) -> String {
    if let Some(n) = num {
        format!("player #{n}'s")
    } else {
        "team's".to_string()
    }
}

fn print_p_num_foul(num: Option<u8>) -> String {
    if let Some(n) = num {
        format!(" player #{n}'s")
    } else {
        String::new()
    }
}

#[cfg(test)]
mod displayed_game_config_tests {
    use super::*;
    use uwh_common::uwhportal::schedule::TimingRule;

    fn next_timing_rule() -> TimingRule {
        TimingRule {
            name: "PLAYOFF".to_string(),
            team_timeout_count: 1,
            team_timeouts_counted_per_half: true,
            overtime_allowed: false,
            sudden_death_allowed: true,
            single_period: false,
            last_2_min_stop_time: false,
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(120),
            team_timeout_duration: Duration::from_secs(60),
            ot_half_play_duration: Duration::from_secs(300),
            ot_half_time_duration: Duration::from_secs(60),
            pre_overtime_break: Duration::from_secs(180),
            pre_sudden_death_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(180),
            game_block: None,
            sudden_death_max_duration: None,
        }
    }

    fn committed() -> GameConfig {
        GameConfig {
            half_play_duration: Duration::from_secs(420),
            ..Default::default()
        }
    }

    fn next_game(timing: Option<TimingRule>) -> NextGameInfo {
        NextGameInfo {
            number: "2".to_string(),
            timing,
            start_time: None,
        }
    }

    #[test]
    fn between_games_shows_the_next_games_timing() {
        let committed = committed();
        let next = next_game(Some(next_timing_rule()));
        let shown = displayed_game_config(GamePeriod::BetweenGames, Some(&next), &committed);
        assert_eq!(shown.half_play_duration, Duration::from_secs(900));
    }

    #[test]
    fn between_games_without_a_timing_rule_shows_the_committed_config() {
        let committed = committed();
        let shown = displayed_game_config(GamePeriod::BetweenGames, None, &committed);
        assert_eq!(shown.half_play_duration, Duration::from_secs(420));

        let next = next_game(None);
        let shown = displayed_game_config(GamePeriod::BetweenGames, Some(&next), &committed);
        assert_eq!(shown.half_play_duration, Duration::from_secs(420));
    }

    #[test]
    fn during_a_game_shows_the_game_in_progress() {
        let committed = committed();
        let next = next_game(Some(next_timing_rule()));
        let shown = displayed_game_config(GamePeriod::FirstHalf, Some(&next), &committed);
        assert_eq!(shown.half_play_duration, Duration::from_secs(420));
    }

    #[test]
    fn upcoming_game_with_a_timing_rule_uses_the_rule() {
        let committed = committed();
        let next = next_game(Some(next_timing_rule()));
        let upcoming = upcoming_game_config(Some(&next), &committed);
        assert_eq!(upcoming.half_play_duration, Duration::from_secs(900));
    }

    #[test]
    fn unknown_upcoming_game_uses_the_committed_config() {
        let committed = committed();
        let upcoming = upcoming_game_config(None, &committed);
        assert_eq!(upcoming.half_play_duration, Duration::from_secs(420));
    }

    #[test]
    fn upcoming_game_without_a_timing_rule_uses_the_committed_config() {
        let committed = committed();
        let next = next_game(None);
        let upcoming = upcoming_game_config(Some(&next), &committed);
        assert_eq!(upcoming.half_play_duration, Duration::from_secs(420));
    }
}

#[cfg(test)]
mod golden;

#[cfg(test)]
mod zero_probe;

#[cfg(test)]
mod test {
    use super::TournamentManagerError as TMErr;
    use super::*;
    use std::convert::TryInto;
    use std::sync::Once;
    use uwh_common::game_snapshot::{PenaltySnapshot, PenaltyTime};

    static INIT: Once = Once::new();

    pub fn initialize() {
        INIT.call_once(|| {
            env_logger::init();
        });
    }

    /// NOTE: this test deliberately panics in a helper thread. The panic message it
    /// prints in the test output is expected, not a failure.
    ///
    /// A `std::sync::Mutex` marks itself contaminated when a thread panics while
    /// holding it, and every later `lock().unwrap()` then panics too. That is how a
    /// single recoverable fault in the clock updater used to kill the whole app.
    #[test]
    fn shared_game_survives_a_contaminated_lock() {
        let game = SharedGame::new(TournamentManager::new(GameConfig::default()));

        let contaminate = game.raw_for_test();
        let handle = std::thread::spawn(move || {
            let _guard = contaminate.lock().unwrap();
            panic!("simulated crash while holding the game state");
        });
        assert!(
            handle.join().is_err(),
            "the helper thread must have panicked"
        );
        assert!(game.is_poisoned(), "the lock must now be contaminated");

        // The whole point of this type: this line must not panic.
        assert_eq!(game.lock().current_period(), GamePeriod::BetweenGames);
    }

    /// A tick that cannot complete must REPORT the failure, never crash. Before this
    /// change the same sequence force-unwrapped inside `time_updater`, which panicked
    /// while holding the shared lock and took the whole application down.
    ///
    /// A zero-length half is the configuration that did it in the field three times.
    #[test]
    fn updater_tick_reports_failure_instead_of_panicking() {
        let config = GameConfig {
            half_play_duration: Duration::ZERO,
            half_time_duration: Duration::from_secs(4),
            pre_overtime_break: Duration::from_secs(3),
            ot_half_play_duration: Duration::from_secs(4),
            ot_half_time_duration: Duration::from_secs(2),
            pre_sudden_death_duration: Duration::from_secs(2),
            minimum_break: Duration::from_secs(5),
            nominal_break: Duration::from_secs(6),
            post_game_duration: Duration::from_secs(3),
            game_block: Duration::from_secs(40),
            overtime_allowed: true,
            sudden_death_allowed: true,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_play_now(start).unwrap();

        // Drive the tick the way the real updater does: wake at the engine's own
        // next-update instant, not on a fixed cadence. This matters — stepping time
        // in even 100ms jumps walks straight past the degenerate transitions and
        // never reproduces the fault. The assertion is that we get here at all;
        // on the old code path this sequence panicked.
        let mut now = start;
        let mut saw_failure = false;
        for _ in 0..2000 {
            match tm.updater_tick(now) {
                Ok(_) => {}
                Err(e) => {
                    saw_failure = true;
                    // Any reported failure is a pass; the point is that it is
                    // reported rather than crashed on.
                    assert!(
                        matches!(
                            e,
                            TMErr::InvalidNowValue
                                | TMErr::SnapshotUnavailable(_)
                                | TMErr::PenaltyError(_)
                        ),
                        "unexpected failure kind: {e:?}"
                    );
                    break;
                }
            }
            if !*tm.get_start_stop_rx().borrow() {
                break;
            }
            let next = tm
                .next_update_time(now)
                .unwrap_or(now + Duration::from_millis(100));
            now = max(next, now) + Duration::from_micros(250);
            if now.duration_since(start) > Duration::from_secs(90) {
                break;
            }
        }
        // This encodes the presence of a still-open engine defect as a requirement. If
        // someone fixes the engine so a zero-length half ticks cleanly, this fires even
        // though behaviour improved — which is intended, so the fix cannot land without
        // someone revisiting what this test is for. Update the expectation; do not delete
        // it. `zero_probe::measure_what_a_failed_cull_leaves_behind` carries the same note.
        assert!(
            saw_failure,
            "the zero-length-half config no longer reports a tick failure — if the engine \
             defect was fixed, update this test instead of removing it"
        );
    }

    /// A normally-configured game must tick exactly as it does today: the ordinary
    /// path reports `NewSnapshot` and hands back a usable snapshot.
    #[test]
    fn updater_tick_normal_game_is_unchanged() {
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.start_play_now(start).unwrap();

        let (kind, snapshot) = tm
            .updater_tick(start + Duration::from_secs(1))
            .expect("a normal game must tick without failing");

        assert!(matches!(kind, TickKind::NewSnapshot));
        assert_eq!(snapshot.current_period, GamePeriod::FirstHalf);
    }

    /// A rugby penalty shot (45 s) started with 7 s left in `period`, so it outlasts the
    /// half: once the clock reaches 0:00 the half waits there for the shot. `decided` puts
    /// Black one goal up. Returns the game and its start instant `g`; the shot runs out at
    /// `g + 50 s`.
    fn rugby_shot_outlasts_half(period: GamePeriod, decided: bool) -> (TournamentManager, Instant) {
        rugby_shot_outlasts_half_with(GameConfig::default(), period, decided)
    }

    /// As `rugby_shot_outlasts_half`, starting from `config` (its shot length is set to 45 s).
    fn rugby_shot_outlasts_half_with(
        config: GameConfig,
        period: GamePeriod,
        decided: bool,
    ) -> (TournamentManager, Instant) {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(45),
            ..config
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        let s = Duration::from_secs;
        tm.start_play_now(g).unwrap();
        tm.stop_clock(g + s(1)).unwrap();
        tm.set_period_and_game_clock_time(period, s(10));
        tm.start_clock(g + s(2));
        if decided {
            tm.add_score(Color::Black, 1, g + s(3));
        }
        tm.start_rugby_penalty_shot(g + s(5)).unwrap();

        assert!(tm.updater_tick(g + s(13)).is_ok());
        assert_eq!(tm.current_period(), period);
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the half must be waiting at 0:00 for the shot"
        );
        (tm, g)
    }

    /// Tick one second after the open confirm window ends and return the tick's kind.
    fn tick_after_confirm_window(tm: &mut TournamentManager) -> TickKind {
        let pause = tm
            .time_pause_confirmation
            .as_ref()
            .expect("the confirm window must be open");
        let after = pause.pause_began + pause.duration_of_pause + Duration::from_secs(1);
        tm.updater_tick(after)
            .expect("the tick after the window must succeed")
            .0
    }

    #[test]
    fn rugby_shot_ending_a_decided_second_half_opens_the_confirm_window() {
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, true);
        let s = Duration::from_secs;

        let (kind, _) = tm
            .updater_tick(g + s(51))
            .expect("the tick after the shot must succeed");
        assert!(matches!(kind, TickKind::ConfirmScores));
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.timeout_state, None);
        assert_eq!(
            tm.time_pause_confirmation.as_ref().unwrap().pause_began,
            g + s(50)
        );

        assert!(matches!(
            tick_after_confirm_window(&mut tm),
            TickKind::AutoConfirmScores
        ));
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
    }

    #[test]
    fn rugby_shot_ending_a_level_second_half_opens_the_window_then_overtime() {
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, false);
        let s = Duration::from_secs;

        let (kind, _) = tm
            .updater_tick(g + s(51))
            .expect("the tick after the shot must succeed");
        assert!(matches!(kind, TickKind::ConfirmScores));
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.timeout_state, None);
        assert_eq!(
            tm.time_pause_confirmation.as_ref().unwrap().pause_began,
            g + s(50)
        );

        assert!(matches!(
            tick_after_confirm_window(&mut tm),
            TickKind::AutoConfirmScores
        ));
        assert_eq!(tm.current_period(), GamePeriod::PreOvertime);
    }

    #[test]
    fn rugby_shot_ending_a_decided_overtime_second_half_opens_the_confirm_window() {
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::OvertimeSecondHalf, true);
        let s = Duration::from_secs;

        let (kind, _) = tm
            .updater_tick(g + s(51))
            .expect("the tick after the shot must succeed");
        assert!(matches!(kind, TickKind::ConfirmScores));
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.timeout_state, None);
        assert_eq!(
            tm.time_pause_confirmation.as_ref().unwrap().pause_began,
            g + s(50)
        );

        assert!(matches!(
            tick_after_confirm_window(&mut tm),
            TickKind::AutoConfirmScores
        ));
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
    }

    /// Default config allows sudden death, so a level overtime second half goes to the
    /// pre-sudden-death break once the window closes.
    #[test]
    fn rugby_shot_ending_a_level_overtime_second_half_opens_the_window_then_sudden_death() {
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::OvertimeSecondHalf, false);
        let s = Duration::from_secs;

        let (kind, _) = tm
            .updater_tick(g + s(51))
            .expect("the tick after the shot must succeed");
        assert!(matches!(kind, TickKind::ConfirmScores));
        assert_eq!(
            tm.time_pause_confirmation.as_ref().unwrap().pause_began,
            g + s(50)
        );
        assert_eq!(tm.timeout_state, None);

        assert!(matches!(
            tick_after_confirm_window(&mut tm),
            TickKind::AutoConfirmScores
        ));
        assert_eq!(tm.current_period(), GamePeriod::PreSuddenDeath);
    }

    /// END TIMEOUT by hand while a decided second half waits for the shot: the app checks
    /// `timeout_end_would_end_game` and opens the confirm window instead of `end_timeout`.
    #[test]
    fn rugby_shot_end_timeout_by_hand_on_a_decided_second_half_would_end_the_game() {
        let (tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, true);

        assert_eq!(
            tm.timeout_end_would_end_game(g + Duration::from_secs(20)),
            Ok(true)
        );
    }

    /// END TIMEOUT by hand on a LEVEL second half waiting for the shot does not end the game:
    /// with CONFIRM SCORE off the app calls `end_timeout`, which goes straight to overtime with
    /// no window. With it on, the app asks `timeout_end_opens_confirm` instead.
    #[test]
    fn rugby_shot_end_timeout_by_hand_on_a_level_second_half_would_not_end_the_game() {
        let (tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, false);

        assert_eq!(
            tm.timeout_end_would_end_game(g + Duration::from_secs(20)),
            Ok(false)
        );
    }

    #[test]
    fn rugby_shot_ending_exactly_on_a_tick_opens_the_confirm_window() {
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, true);

        let (kind, _) = tm
            .updater_tick(g + Duration::from_secs(50))
            .expect("the tick at the shot's end must succeed");
        assert!(matches!(kind, TickKind::ConfirmScores));
    }

    /// A one-period game ends like any other: its only period waits for the shot, then the
    /// window opens from the shot's end.
    #[test]
    fn rugby_shot_ending_a_one_period_game_opens_the_confirm_window() {
        let s = Duration::from_secs;
        for (decided, next) in [
            (true, GamePeriod::BetweenGames),
            (false, GamePeriod::PreOvertime),
        ] {
            let (mut tm, g) = rugby_shot_outlasts_last_period(GamePeriod::FirstHalf, decided);

            let (kind, _) = tm.updater_tick(g + s(51)).unwrap();
            assert_eq!(kind, TickKind::ConfirmScores, "decided {decided}");
            assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
            assert_eq!(tm.timeout_state, None);
            assert_eq!(
                tm.time_pause_confirmation.as_ref().unwrap().pause_began,
                g + s(50)
            );

            assert_eq!(
                tick_after_confirm_window(&mut tm),
                TickKind::AutoConfirmScores
            );
            assert_eq!(tm.current_period(), next);
        }
    }

    /// As `rugby_shot_outlasts_half`; the first half is that of a one-period game.
    fn rugby_shot_outlasts_last_period(
        period: GamePeriod,
        decided: bool,
    ) -> (TournamentManager, Instant) {
        let config = GameConfig {
            single_half: period == GamePeriod::FirstHalf,
            ..Default::default()
        };
        rugby_shot_outlasts_half_with(config, period, decided)
    }

    /// Where a last scheduled period leads with the default config, and how long that break
    /// still has at `played` after the game's start.
    fn break_after(
        period: GamePeriod,
        decided: bool,
        break_began: Duration,
        played: Duration,
    ) -> (GamePeriod, Duration) {
        let config = GameConfig::default();
        let gone = played - break_began;
        if decided {
            (GamePeriod::BetweenGames, config.game_block - played)
        } else if period == GamePeriod::OvertimeSecondHalf {
            (
                GamePeriod::PreSuddenDeath,
                config.pre_sudden_death_duration - gone,
            )
        } else {
            (GamePeriod::PreOvertime, config.pre_overtime_break - gone)
        }
    }

    /// END TIMEOUT with CONFIRM SCORE off, on a shot still running at 0:00 that the app does not
    /// open the page for: the same two calls as the app's handler. The period ends at once.
    #[test]
    fn ending_a_shot_by_hand_with_confirm_score_off_ends_the_period_at_once() {
        let s = Duration::from_secs;
        for (period, decided) in [
            (GamePeriod::SecondHalf, false),
            (GamePeriod::OvertimeSecondHalf, false),
            (GamePeriod::FirstHalf, false),
            (GamePeriod::FirstHalf, true),
        ] {
            let label = format!("{period}, decided {decided}");
            let (mut tm, g) = rugby_shot_outlasts_last_period(period, decided);
            let pressed = g + s(20);
            assert_eq!(tm.timeout_end_would_end_game(pressed), Ok(false), "{label}");

            tm.end_timeout(pressed).unwrap();
            tm.update(pressed).unwrap();

            let (next, left) = break_after(period, decided, s(20), s(20));
            assert_eq!(tm.current_period(), next, "{label}");
            assert_eq!(tm.game_clock_time(pressed), Some(left), "{label}");
            assert!(tm.game_clock_running(), "{label}");
            assert!(!tm.in_score_confirm_pause(), "{label}");
            assert_eq!(tm.timeout_state, None, "{label}");
            assert!(*tm.get_start_stop_rx().borrow(), "{label}");
        }
    }

    /// Ticks at `now`, and if that opens the score-confirmation window, closes it at once with
    /// the calls the app's `Message::ConfirmScores` handler makes when CONFIRM SCORE is off.
    fn tick_with_confirm_score_off(tm: &mut TournamentManager, now: Instant) {
        let (kind, _) = tm.updater_tick(now).unwrap();
        if kind == TickKind::ConfirmScores {
            tm.end_confirm_pause(now).unwrap();
            tm.start_clock(now);
            tm.update(now + Duration::from_millis(2)).unwrap();
        }
    }

    /// With CONFIRM SCORE off, a last period that runs out leads to the same break, with the
    /// same time left in it, whether or not the engine opened a window on the way.
    #[test]
    fn a_last_period_running_out_with_confirm_score_off_goes_straight_to_the_break() {
        let s = Duration::from_secs;
        for period in [GamePeriod::FirstHalf, GamePeriod::SecondHalf] {
            for decided in [false, true] {
                // The shot runs out at 50 s and the tick comes a second later.
                let label = format!("{period}, decided {decided}, after a shot");
                let (mut tm, g) = rugby_shot_outlasts_last_period(period, decided);
                tick_with_confirm_score_off(&mut tm, g + s(51));
                let (next, left) = break_after(period, decided, s(50), s(55));
                assert_eq!(tm.current_period(), next, "{label}");
                assert_eq!(tm.game_clock_time(g + s(55)), Some(left), "{label}");
                assert!(!tm.in_score_confirm_pause(), "{label}");
                assert_eq!(tm.timeout_state, None, "{label}");

                // No shot: the clock itself reaches 0:00, at 12 s.
                let label = format!("{period}, decided {decided}, no shot");
                let config = GameConfig {
                    single_half: period == GamePeriod::FirstHalf,
                    ..Default::default()
                };
                let mut tm = TournamentManager::new(config);
                let g = Instant::now();
                tm.start_play_now(g).unwrap();
                tm.stop_clock(g + s(1)).unwrap();
                tm.set_period_and_game_clock_time(period, s(10));
                tm.start_clock(g + s(2));
                if decided {
                    tm.add_score(Color::Black, 1, g + s(3));
                }
                tick_with_confirm_score_off(&mut tm, g + s(12));
                let (next, left) = break_after(period, decided, s(12), s(17));
                assert_eq!(tm.current_period(), next, "{label}");
                assert_eq!(tm.game_clock_time(g + s(17)), Some(left), "{label}");
                assert!(!tm.in_score_confirm_pause(), "{label}");
            }
        }
    }

    /// A shot that outlasts a last scheduled period is left to the clock updater's tick by a
    /// direct `update`, so that one place opens the window and the app hears about it.
    #[test]
    fn update_leaves_an_expired_shot_to_the_tick() {
        let s = Duration::from_secs;
        for period in [
            GamePeriod::FirstHalf,
            GamePeriod::SecondHalf,
            GamePeriod::OvertimeSecondHalf,
        ] {
            for decided in [false, true] {
                let label = format!("{period}, decided {decided}");
                let (mut tm, g) = rugby_shot_outlasts_last_period(period, decided);

                // The shot ran out at 50 s.
                assert_eq!(tm.update(g + s(58)), Ok(()), "{label}");
                assert_eq!(tm.current_period(), period, "{label}");
                assert!(!tm.in_score_confirm_pause(), "{label}");
                let snapshot = tm.generate_snapshot(g + s(58)).unwrap();
                assert_eq!(snapshot.secs_in_period, 0, "{label}");
                assert_eq!(
                    snapshot.timeout,
                    Some(TimeoutSnapshot::PenaltyShot(0)),
                    "{label}"
                );

                let (kind, _) = tm.updater_tick(g + s(59)).unwrap();
                assert_eq!(kind, TickKind::ConfirmScores, "{label}");
                assert_eq!(tm.timeout_state, None, "{label}");
                assert_eq!(
                    tm.time_pause_confirmation.as_ref().unwrap().pause_began,
                    g + s(50),
                    "{label}"
                );

                assert_eq!(
                    tick_after_confirm_window(&mut tm),
                    TickKind::AutoConfirmScores,
                    "{label}"
                );
                let next = break_after(period, decided, s(0), s(0)).0;
                assert_eq!(tm.current_period(), next, "{label}");
            }
        }
    }

    /// A shot and the last period can run out on the same tick: a stopped clock set to the
    /// shot's own length starts both together. The window must open, not fail on every tick.
    #[test]
    fn a_rugby_shot_ending_with_the_last_period_opens_the_window() {
        let s = Duration::from_secs;
        let ms = Duration::from_millis;
        for period in [
            GamePeriod::FirstHalf,
            GamePeriod::SecondHalf,
            GamePeriod::OvertimeSecondHalf,
        ] {
            // How long after the period's 0:00 the shot runs out, all within one tick.
            for shot_after in [ms(0), ms(3)] {
                let label = format!("{period}, shot {shot_after:?} after the clock");
                let (mut tm, g) = rugby_shot_outlasts_last_period(period, false);
                let began = g + s(60);
                tm.clock_state = ClockState::CountingDown {
                    start_time: began,
                    time_remaining_at_start: s(45),
                };
                tm.timeout_state = Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                    start_time: began,
                    time_remaining_at_start: s(45) + shot_after,
                }));

                let tick = tm.updater_tick(began + s(45) + ms(5));
                assert_eq!(
                    tick.map(|(kind, _)| kind),
                    Ok(TickKind::ConfirmScores),
                    "{label}"
                );
                assert_eq!(tm.timeout_state, None, "{label}");
                assert_eq!(
                    tm.time_pause_confirmation.as_ref().unwrap().pause_began,
                    began + s(45),
                    "{label}"
                );
                assert_eq!(
                    tick_after_confirm_window(&mut tm),
                    TickKind::AutoConfirmScores,
                    "{label}"
                );
                let next = break_after(period, false, s(0), s(0)).0;
                assert_eq!(tm.current_period(), next, "{label}");
            }
        }
    }

    /// END TIMEOUT on a level shot at 0:00 opens the window, as the same shot running out does.
    #[test]
    fn ending_a_level_rugby_shot_by_hand_opens_the_window() {
        let s = Duration::from_secs;
        for period in [
            GamePeriod::FirstHalf,
            GamePeriod::SecondHalf,
            GamePeriod::OvertimeSecondHalf,
        ] {
            let (mut tm, g) = rugby_shot_outlasts_last_period(period, false);
            let pressed = g + s(20);
            assert_eq!(tm.timeout_end_opens_confirm(pressed), Ok(true), "{period}");
            assert_eq!(
                tm.timeout_end_would_end_game(pressed),
                Ok(false),
                "{period}"
            );

            tm.end_game_ending_timeout(pressed).unwrap();
            assert!(tm.in_score_confirm_pause(), "{period}");
            assert_eq!(tm.timeout_state, None, "{period}");
            assert_eq!(
                tick_after_confirm_window(&mut tm),
                TickKind::AutoConfirmScores,
                "{period}"
            );
            let next = break_after(period, false, s(0), s(0)).0;
            assert_eq!(tm.current_period(), next, "{period}");
        }
    }

    #[test]
    fn ending_a_shot_by_hand_opens_no_window_before_the_last_period_is_over() {
        let s = Duration::from_secs;
        for period in [GamePeriod::FirstHalf, GamePeriod::OvertimeFirstHalf] {
            for decided in [false, true] {
                let (tm, g) = rugby_shot_outlasts_half(period, decided);
                assert_eq!(
                    tm.timeout_end_opens_confirm(g + s(20)),
                    Ok(false),
                    "{period}, decided {decided}"
                );
            }
        }

        // A one-period game with time left on its clock: the shot ends and play goes on.
        let mut tm = TournamentManager::new(GameConfig {
            single_half: true,
            ..Default::default()
        });
        let g = Instant::now();
        tm.start_play_now(g).unwrap();
        tm.start_rugby_penalty_shot(g + s(1)).unwrap();
        assert_eq!(tm.timeout_end_opens_confirm(g + s(2)), Ok(false));
    }

    /// Nobody stopped the clock by hand, so the window must count down: the clock updater only
    /// wakes while it is told that a clock runs.
    #[test]
    fn ending_a_shot_by_hand_starts_the_countdown() {
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, true);
        tm.end_game_ending_timeout(g + Duration::from_secs(20))
            .unwrap();
        assert!(*tm.get_start_stop_rx().borrow());
    }

    /// A timeout clock past 0:00 that no tick has ended yet reads 0: the screen cannot draw the
    /// large stand-in an unreadable clock gets.
    #[test]
    fn an_expired_timeout_countdown_reads_zero_in_the_snapshot() {
        let start = Instant::now();
        let countdown = ClockState::CountingDown {
            start_time: start,
            time_remaining_at_start: Duration::from_secs(10),
        };
        for (after, expected) in [(4, 6), (10, 0), (11, 0), (500, 0)] {
            let now = start + Duration::from_secs(after);
            let timeouts = [
                (
                    TimeoutState::Team(Color::Black, countdown.clone()),
                    TimeoutSnapshot::Black(expected),
                ),
                (
                    TimeoutState::Team(Color::White, countdown.clone()),
                    TimeoutSnapshot::White(expected),
                ),
                (
                    TimeoutState::RugbyPenaltyShot(countdown.clone()),
                    TimeoutSnapshot::PenaltyShot(expected),
                ),
            ];
            for (timeout, snapshot) in timeouts {
                assert_eq!(timeout.as_snapshot(now), snapshot, "after {after} s");
            }
        }
    }

    /// A FirstHalf game with a 900 s half, started at the returned instant.
    fn running_stats_game() -> (TournamentManager, Instant) {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        tm.start_play_now(g).unwrap();
        (tm, g)
    }

    /// Stop the first half at `at` and start the second half one second later, which culls
    /// every penalty served by then.
    fn running_stats_to_second_half(tm: &mut TournamentManager, at: Instant) {
        tm.stop_clock(at).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::HalfTime, Duration::from_secs(60));
        tm.start_play_now(at + Duration::from_secs(1)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::SecondHalf);
    }

    fn running_events(stats: &RunningStats) -> Vec<serde_json::Value> {
        serde_json::from_str(&stats.body).unwrap()
    }

    #[test]
    fn running_stats_lists_goals_and_given_penalties_without_fouls() {
        let (mut tm, g) = running_stats_game();
        let s = Duration::from_secs;

        tm.start_penalty(
            Color::Black,
            3,
            PenaltyKind::TwoMinute,
            g + s(10),
            Infraction::Unknown,
        )
        .unwrap();
        tm.add_score(Color::White, 9, g + s(20));
        tm.add_foul(
            Some(Color::White),
            Some(7),
            Infraction::Obstruction,
            g + s(30),
        )
        .unwrap();
        // The TwoMinute is long served by the end of the half, so this cull moves it into
        // the game's record.
        running_stats_to_second_half(&mut tm, g + s(700));
        assert!(tm.penalties.black.is_empty(), "precondition: the cull ran");
        tm.start_penalty(
            Color::White,
            4,
            PenaltyKind::OneMinute,
            g + s(720),
            Infraction::Unknown,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            5,
            PenaltyKind::TotalDismissal,
            g + s(730),
            Infraction::Unknown,
        )
        .unwrap();

        let events = running_events(&tm.running_stats());
        assert_eq!(events.len(), 4, "{events:?}");
        assert!(events.iter().all(|e| e["$type"] != "foul"));

        let types: Vec<&str> = events
            .iter()
            .map(|e| e["$type"].as_str().unwrap())
            .collect();
        assert_eq!(types, ["penalty", "goal", "penalty", "penalty"]);
        let caps: Vec<u64> = events
            .iter()
            .map(|e| e["playerCapNumber"].as_u64().unwrap())
            .collect();
        assert_eq!(caps, [3, 9, 4, 5]);
        let sides: Vec<&str> = events.iter().map(|e| e["side"].as_str().unwrap()).collect();
        assert_eq!(sides, ["dark", "light", "light", "dark"]);

        let pens: Vec<&serde_json::Value> =
            events.iter().filter(|e| e["$type"] == "penalty").collect();
        assert_eq!(pens[0]["duration"], 120);
        assert_eq!(pens[1]["duration"], 60);
        assert!(pens[2]["duration"].is_null());
        assert_eq!(pens[0]["isTotalDismissal"], false);
        assert_eq!(pens[1]["isTotalDismissal"], false);
        assert_eq!(pens[2]["isTotalDismissal"], true);

        let times: Vec<OffsetDateTime> = events
            .iter()
            .map(|e| {
                OffsetDateTime::parse(
                    e["occurredOn"].as_str().unwrap(),
                    &time::format_description::well_known::Iso8601::DEFAULT,
                )
                .unwrap()
            })
            .collect();
        assert!(
            times.windows(2).all(|w| w[0] <= w[1]),
            "not in occurredOn order: {times:?}"
        );
    }

    #[test]
    fn running_stats_empty_list_at_game_start() {
        let (tm, _) = running_stats_game();
        assert_eq!(tm.running_stats().body, "[]");
    }

    #[test]
    fn running_stats_key_ignores_wall_clock_jitter() {
        let (mut tm, g) = running_stats_game();
        let s = Duration::from_secs;
        tm.add_score(Color::Black, 2, g + s(5));
        tm.start_penalty(
            Color::White,
            6,
            PenaltyKind::OneMinute,
            g + s(15),
            Infraction::Unknown,
        )
        .unwrap();

        let first = tm.running_stats();
        // Each call re-reads the wall clock for every timestamp, so give it time to move.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = tm.running_stats();
        assert_eq!(first.key, second.key);
        assert!(!first.key.contains("occurredOn"));
    }

    #[test]
    fn running_stats_key_unchanged_across_cull() {
        let (mut tm, g) = running_stats_game();
        let s = Duration::from_secs;
        tm.start_penalty(
            Color::Black,
            3,
            PenaltyKind::TwoMinute,
            g + s(10),
            Infraction::Unknown,
        )
        .unwrap();
        tm.add_score(Color::White, 9, g + s(20));

        tm.stop_clock(g + s(700)).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::HalfTime, Duration::from_secs(60));
        let before = tm.running_stats();
        assert_eq!(tm.penalties.black.len(), 1, "precondition: not yet culled");

        tm.start_play_now(g + s(701)).unwrap();
        assert!(tm.penalties.black.is_empty(), "precondition: the cull ran");
        let after = tm.running_stats();

        assert_eq!(before.key, after.key);
    }

    #[test]
    fn running_stats_keeps_a_goal_taken_back_by_a_score_edit() {
        let (mut tm, g) = running_stats_game();
        let s = Duration::from_secs;

        tm.add_score(Color::Black, 4, g + s(10));
        let before = tm.running_stats();
        assert_eq!(tm.get_scores().black, 1);

        // The operator's score edit lowers Black back to 0; the recorded goal is not removed.
        tm.set_scores(BlackWhiteBundle { black: 0, white: 0 }, g + s(20));
        assert_eq!(tm.get_scores().black, 0);

        let after = tm.running_stats();
        let events = running_events(&after);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["$type"], "goal");
        assert_eq!(events[0]["playerCapNumber"], 4);
        assert_eq!(after.key, before.key);
    }

    #[test]
    fn running_stats_key_changes_on_goal_penalty_edit_delete() {
        let (mut tm, g) = running_stats_game();
        let s = Duration::from_secs;
        let k0 = tm.running_stats().key;

        tm.add_score(Color::Black, 2, g + s(5));
        let k1 = tm.running_stats().key;
        assert_ne!(k0, k1, "a goal must change the key");

        tm.start_penalty(
            Color::White,
            6,
            PenaltyKind::OneMinute,
            g + s(15),
            Infraction::Unknown,
        )
        .unwrap();
        let k2 = tm.running_stats().key;
        assert_ne!(k1, k2, "a penalty must change the key");

        tm.edit_penalty(
            Color::White,
            0,
            Color::White,
            8,
            PenaltyKind::TwoMinute,
            Infraction::Unknown,
        )
        .unwrap();
        let k3 = tm.running_stats().key;
        assert_ne!(k2, k3, "an edited penalty must change the key");

        tm.delete_penalty(Color::White, 0).unwrap();
        let k4 = tm.running_stats().key;
        assert_ne!(k3, k4, "a deleted penalty must change the key");
        assert_eq!(k1, k4, "deleting the only penalty leaves the goal alone");
    }

    #[test]
    fn running_stats_penalty_listed_once() {
        let (mut tm, g) = running_stats_game();
        let s = Duration::from_secs;
        let penalties = |tm: &TournamentManager| -> usize {
            running_events(&tm.running_stats())
                .iter()
                .filter(|e| e["$type"] == "penalty")
                .count()
        };

        tm.start_penalty(
            Color::Black,
            3,
            PenaltyKind::TwoMinute,
            g + s(10),
            Infraction::Unknown,
        )
        .unwrap();
        assert_eq!(penalties(&tm), 1, "once while running");

        running_stats_to_second_half(&mut tm, g + s(700));
        assert!(tm.penalties.black.is_empty(), "precondition: the cull ran");
        assert_eq!(penalties(&tm), 1, "once after the cull");

        // End the game the way `end_game_sends_every_foul` does, then
        // start the next one: it must begin with an empty list.
        tm.add_score(Color::White, 9, g + s(710));
        let end = g + s(720);
        tm.stop_clock(end).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(end);
        tm.start_play_now(end + s(1)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.running_stats().body, "[]");
    }

    fn four_fouls_in_entry_order() -> TournamentManager {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        tm.start_play_now(g).unwrap();
        tm.add_foul(
            Some(Color::Black),
            Some(4),
            Infraction::StickInfringement,
            g,
        )
        .unwrap();
        tm.add_foul(
            Some(Color::White),
            Some(7),
            Infraction::Obstruction,
            g + Duration::from_secs(1),
        )
        .unwrap();
        tm.add_foul(
            None,
            None,
            Infraction::OutOfBounds,
            g + Duration::from_secs(2),
        )
        .unwrap();
        tm.add_foul(
            Some(Color::Black),
            Some(2),
            Infraction::FreeArm,
            g + Duration::from_secs(3),
        )
        .unwrap();
        tm
    }

    fn order_of(tm: &TournamentManager) -> Vec<(Option<Color>, Option<u8>)> {
        tm.fouls_in_entry_order()
            .into_iter()
            .map(|(color, foul)| (color, foul.player_number))
            .collect()
    }

    #[test]
    fn fouls_in_entry_order_merges_teams() {
        let tm = four_fouls_in_entry_order();
        assert_eq!(
            order_of(&tm),
            vec![
                (Some(Color::Black), Some(4)),
                (Some(Color::White), Some(7)),
                (None, None),
                (Some(Color::Black), Some(2)),
            ]
        );
    }

    #[test]
    fn fouls_added_at_one_instant_go_black_equal_white() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let g = Instant::now();
        tm.start_play_now(g).unwrap();
        tm.add_foul(Some(Color::White), Some(7), Infraction::Obstruction, g)
            .unwrap();
        tm.add_foul(None, None, Infraction::OutOfBounds, g).unwrap();
        tm.add_foul(Some(Color::Black), Some(4), Infraction::DelayOfGame, g)
            .unwrap();
        assert_eq!(
            order_of(&tm),
            vec![
                (Some(Color::Black), Some(4)),
                (None, None),
                (Some(Color::White), Some(7)),
            ]
        );
    }

    #[test]
    fn edited_colour_keeps_entry_position() {
        let mut tm = four_fouls_in_entry_order();
        // The first Black foul (#4) becomes White: it must stay first.
        tm.edit_foul(
            Some(Color::Black),
            0,
            Some(Color::White),
            Some(4),
            Infraction::StickInfringement,
        )
        .unwrap();
        assert_eq!(
            order_of(&tm),
            vec![
                (Some(Color::White), Some(4)),
                (Some(Color::White), Some(7)),
                (None, None),
                (Some(Color::Black), Some(2)),
            ]
        );
    }

    #[test]
    fn deleted_foul_leaves_the_rest_in_order() {
        let mut tm = four_fouls_in_entry_order();
        tm.delete_foul(Some(Color::White), 0).unwrap();
        assert_eq!(
            order_of(&tm),
            vec![
                (Some(Color::Black), Some(4)),
                (None, None),
                (Some(Color::Black), Some(2)),
            ]
        );
    }

    fn four_warnings_in_entry_order() -> TournamentManager {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        tm.start_play_now(g).unwrap();
        for (secs, color, player_number) in [
            (0, Color::White, Some(7)),
            (1, Color::Black, Some(4)),
            (2, Color::White, None),
            (3, Color::Black, Some(2)),
        ] {
            tm.add_warning(
                color,
                player_number,
                Infraction::Obstruction,
                g + Duration::from_secs(secs),
            )
            .unwrap();
        }
        tm
    }

    fn warning_order_of(tm: &TournamentManager) -> Vec<(Option<Color>, Option<u8>)> {
        tm.warnings_in_entry_order()
            .into_iter()
            .map(|(color, warning)| (color, warning.player_number))
            .collect()
    }

    #[test]
    fn warnings_in_entry_order_merges_teams() {
        let tm = four_warnings_in_entry_order();
        assert_eq!(
            warning_order_of(&tm),
            vec![
                (Some(Color::White), Some(7)),
                (Some(Color::Black), Some(4)),
                (Some(Color::White), None),
                (Some(Color::Black), Some(2)),
            ]
        );
    }

    #[test]
    fn an_edited_warning_keeps_its_place() {
        let mut tm = four_warnings_in_entry_order();
        tm.edit_warning(
            Color::White,
            0,
            Color::Black,
            Some(7),
            Infraction::Obstruction,
        )
        .unwrap();
        assert_eq!(
            warning_order_of(&tm),
            vec![
                (Some(Color::Black), Some(7)),
                (Some(Color::Black), Some(4)),
                (Some(Color::White), None),
                (Some(Color::Black), Some(2)),
            ]
        );
    }

    #[test]
    fn warnings_added_at_one_instant_go_black_then_white() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let g = Instant::now();
        tm.start_play_now(g).unwrap();
        tm.add_warning(Color::White, Some(7), Infraction::Obstruction, g)
            .unwrap();
        tm.add_warning(Color::Black, Some(4), Infraction::DelayOfGame, g)
            .unwrap();
        assert_eq!(
            warning_order_of(&tm),
            vec![(Some(Color::Black), Some(4)), (Some(Color::White), Some(7)),]
        );
    }

    #[test]
    fn end_game_sends_every_foul() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        tm.start_play_now(g).unwrap();

        // Warning: tracked, never sent to the portal.
        tm.add_warning(Color::Black, Some(5), Infraction::Unknown, g)
            .unwrap();
        // Foul with a player and a team.
        tm.add_foul(Some(Color::White), Some(7), Infraction::Obstruction, g)
            .unwrap();
        // Foul with a team but no player recorded.
        tm.add_foul(Some(Color::Black), None, Infraction::DelayOfGame, g)
            .unwrap();
        // Equal ("both teams at fault") foul: no team, no player.
        tm.add_foul(None, None, Infraction::FreeArm, g).unwrap();

        tm.stop_clock(g).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g);

        let json = tm.last_game_info().unwrap().stats.as_json();
        let events: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();

        assert!(events.iter().all(|e| e["$type"] != "warning"));

        let fouls: Vec<&serde_json::Value> =
            events.iter().filter(|e| e["$type"] == "foul").collect();
        assert_eq!(fouls.len(), 3, "every foul is sent: {fouls:?}");

        let player = fouls.iter().find(|e| e["side"] == "light").unwrap();
        assert_eq!(player["playerCapNumber"], 7);
        assert_eq!(player["called"], "Obstruction");

        let no_player = fouls.iter().find(|e| e["side"] == "dark").unwrap();
        assert!(no_player["playerCapNumber"].is_null());
        assert_eq!(no_player["called"], "DelayOfGame");

        let equal = fouls.iter().find(|e| e["side"].is_null()).unwrap();
        assert!(equal["playerCapNumber"].is_null());
        assert_eq!(equal["called"], "FreeArm");
    }

    #[test]
    fn end_game_labels_the_result_with_the_game_that_ended() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        tm.set_next_game(NextGameInfo {
            number: "16".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(g).unwrap();
        assert_eq!(tm.game_number(), "16");

        tm.add_score(Color::Black, 5, g);
        tm.stop_clock(g).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g);

        let info = tm.last_game_info().unwrap();
        assert_eq!(info.game_number, "16");
        assert_eq!(info.scores.black, 1);
    }

    #[test]
    fn abandoning_a_game_leaves_the_result_labelled_with_the_earlier_game() {
        // The forfeit incident: game 16 finishes normally, game 18 starts and is abandoned
        // in the first half via END CURRENT GAME AND APPLY, which calls reset_game rather
        // than end_game. No result is recorded for 18, so the newest recorded result must
        // still belong to 16 — while the engine still reports 18 as the current game. That
        // mismatch is what the app-side guard detects.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let g16 = Instant::now();
        tm.set_next_game(NextGameInfo {
            number: "16".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(g16).unwrap();
        tm.add_score(Color::White, 3, g16);
        tm.stop_clock(g16).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g16);
        assert_eq!(tm.last_game_info().unwrap().game_number, "16");

        let g18 = g16 + Duration::from_secs(600);
        tm.set_next_game(NextGameInfo {
            number: "18".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(g18).unwrap();
        assert_eq!(tm.game_number(), "18");

        tm.reset_game(g18 + Duration::from_secs(60));

        let info = tm.last_game_info().unwrap();
        assert_eq!(info.game_number, "16", "no result was recorded for game 18");
        assert_eq!(info.scores.white, 1, "game 16's score is untouched");
        assert_eq!(tm.game_number(), "18", "the clock still reports game 18");
    }

    // TODO: test correct sending of time start/stop signals

    #[test]
    fn test_clock_start_stop() {
        initialize();
        let config = GameConfig {
            nominal_break: Duration::from_secs(13),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(13)));
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(13)));

        let next_time = start + Duration::from_secs(2);
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(11)));
        tm.stop_game_clock(next_time).unwrap();
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(11)));

        let next_time = next_time + Duration::from_secs(3);
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(18));
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(18)));
        tm.start_game_clock(next_time);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(18)));

        let next_time = next_time + Duration::from_secs(5);
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(23)));
        tm.stop_game_clock(next_time).unwrap();
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(23)));
    }

    #[test]
    fn test_clock_start_stop_with_timeouts() {
        initialize();
        let config = GameConfig {
            nominal_break: Duration::from_secs(13),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let stop = start + Duration::from_secs(2);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(18));
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::Stopped {
                clock_time: Duration::from_secs(5),
            },
        )));

        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.start_clock(start);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.stop_clock(stop).unwrap();
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(stop), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(stop), Some(Duration::from_secs(3)));

        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::Stopped {
                clock_time: Duration::from_secs(5),
            },
        )));

        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.start_clock(start);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.stop_clock(stop).unwrap();
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(stop), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(stop), Some(Duration::from_secs(3)));

        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::Stopped {
            clock_time: Duration::from_secs(5),
        })));

        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.start_clock(start);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.stop_clock(stop).unwrap();
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(stop), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(stop), Some(Duration::from_secs(7)));

        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::Stopped {
            clock_time: Duration::from_secs(5),
        })));

        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.start_clock(start);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(start), Some(Duration::from_secs(5)));
        tm.stop_clock(stop).unwrap();
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(stop), Some(Duration::from_secs(18)));
        assert_eq!(tm.timeout_clock_time(stop), Some(Duration::from_secs(7)));
    }

    #[test]
    fn test_between_game_timing_single_half() {
        initialize();
        // Single-period game: the next start is one play period + nominal break
        // (no half-time, no second half). 10 + 9 = 19s, versus 2*10 + 3 + 9 = 32s
        // for a two-period game with the same durations.
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            nominal_break: Duration::from_secs(9),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(19),
            single_half: true,
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let now = Instant::now();
        tm.start_clock(now);
        assert_eq!(tm.next_scheduled_start, None);
        tm.start_play_now(now).unwrap();
        assert_eq!(tm.next_scheduled_start, Some(now + Duration::from_secs(19)));
    }

    #[test]
    fn test_between_game_timing_game_block() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40), // start-to-start slot
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let now = Instant::now();
        tm.start_clock(now);
        tm.start_play_now(now).unwrap();
        assert_eq!(tm.next_scheduled_start, Some(now + Duration::from_secs(40)));
    }

    #[test]
    fn test_between_game_timing() {
        initialize();
        // Total time between starts of games is nominally 32s
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            nominal_break: Duration::from_secs(9),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(32),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let mut now = Instant::now();
        tm.start_clock(now);
        assert_eq!(tm.next_scheduled_start, None);
        tm.start_play_now(now).unwrap();
        assert_eq!(tm.next_scheduled_start, Some(now + Duration::from_secs(32)));

        now += Duration::from_secs(1);
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(1));
        tm.start_clock(now);

        now += Duration::from_secs(2);
        tm.update(now).unwrap();
        // Check that when a game runs short, the between games is lengthened to compensate
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(29)));

        now += Duration::from_secs(30);
        tm.update(now).unwrap();
        assert_eq!(tm.next_scheduled_start, Some(now + Duration::from_secs(31)));

        tm.stop_clock(now).unwrap();
        now += Duration::from_secs(35);
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(1));
        tm.start_clock(now);

        now += Duration::from_secs(2);
        tm.update(now).unwrap();
        // Check that when a game runs long, the between games is shortened to match, down to the
        // minimum break length
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(1)));

        now += Duration::from_secs(10);
        tm.update(now).unwrap();
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(1));
        tm.start_clock(now);

        now += Duration::from_secs(2);
        tm.update(now).unwrap();
        // Check that after falling behind the system tries to catch up
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(14)));
    }

    #[test]
    fn test_behind_schedule_late_start_alone_is_absorbed_by_the_grid() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g1 = Instant::now();
        tm.start_clock(g1);
        tm.start_play_now(g1).unwrap(); // game 1 on time -> anchor; next_scheduled_start = g1+40
        // Take game 1 to BetweenGames so the next start_play_now begins a NEW game.
        tm.stop_clock(g1).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g1);
        let g2 = g1 + Duration::from_secs(46);
        tm.start_play_now(g2).unwrap(); // game 2 begins 6s late; next slot = g1+80
        // Deadline for game 3 = (g1+80) - 2 = g1+78. Projected end = g2 + 23 = g1+69,
        // plus the 2s break = g1+71, comfortably inside the deadline. A late start that
        // the grid can still absorb is not a delay.
        assert_eq!(tm.behind_schedule(g2), Some(Duration::ZERO));
        assert_eq!(
            tm.behind_schedule(g2 + Duration::from_secs(5)),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn test_behind_schedule_frozen_while_running_clock_exceeds_period_len() {
        // Reproduces the live bug: clock reading (40s) greater than the configured
        // half length (10s). The old reconstruction (period_len − clock) saturated to
        // zero and made the figure climb with real time while the clock ran.
        initialize();
        // Slot 40; regulation 2*10+3 = 23; min_break 2 => buffer 15.
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, clock = 10, running
        tm.stop_clock(start).unwrap(); // must be stopped to set the clock
        tm.set_game_clock_time(Duration::from_secs(40)).unwrap(); // clock = 40 > half len
        tm.start_clock(start); // resume: counting down from 40, running

        let a = tm.behind_schedule(start + Duration::from_secs(16));
        let b = tm.behind_schedule(start + Duration::from_secs(19));
        assert_eq!(a, b, "figure climbed while the clock was running");
        // A 40s clock in a 10s half projects ~30s of extra play. Projected end at +16 is
        // 16 + (24+3+10) = 53, plus the 2s break = 55, against a g1+38 deadline => 15.
        assert_eq!(a, Some(Duration::from_secs(15)));
    }

    #[test]
    fn test_behind_schedule_in_game_edit_up_raises_figure_immediately() {
        initialize();
        // half 60, ht 10, sh 60 => regulation 130; block 180, min_break 5 => buffer 45.
        let config = GameConfig {
            half_play_duration: Duration::from_secs(60),
            half_time_duration: Duration::from_secs(10),
            minimum_break: Duration::from_secs(5),
            game_block: Duration::from_secs(180),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start + Duration::from_secs(10)).unwrap();
        let t = start + Duration::from_secs(60); // 50s stopped
        // Projected end = 60 + 120 = 180, plus the 5s break = 185, against the
        // (180 - 5) = 175 deadline => 5s past it.
        let before = tm.behind_schedule(t);
        assert_eq!(before, Some(Duration::from_secs(5)));
        tm.set_game_clock_time(tm.game_clock_time(t).unwrap() + Duration::from_secs(30))
            .unwrap();
        let after = tm.behind_schedule(t);
        assert_eq!(
            after,
            before.map(|b| b + Duration::from_secs(30)),
            "edit up did not raise the figure by the edited amount"
        );
    }

    #[test]
    fn test_behind_schedule_in_game_edit_down_lowers_figure_immediately() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(60),
            half_time_duration: Duration::from_secs(10),
            minimum_break: Duration::from_secs(5),
            game_block: Duration::from_secs(180),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start + Duration::from_secs(10)).unwrap();
        let t = start + Duration::from_secs(100); // 90s stopped
        // Projected end = 100 + 120 = 220, plus the 5s break = 225, against 175 => 45.
        let before = tm.behind_schedule(t);
        assert_eq!(before, Some(Duration::from_secs(45)));
        tm.set_game_clock_time(tm.game_clock_time(t).unwrap() - Duration::from_secs(30))
            .unwrap();
        let after = tm.behind_schedule(t);
        assert_eq!(
            after,
            before.map(|b| b - Duration::from_secs(30)),
            "edit down did not lower the figure by the edited amount"
        );
    }

    #[test]
    fn test_behind_schedule_grows_with_in_game_stoppage() {
        initialize();
        // Slot 40; regulation 2*10+3=23; min_break 2 => buffer 15.
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        let t1 = start + Duration::from_secs(5);
        tm.stop_clock(t1).unwrap();
        // Deadline = (start+40) - 2 = start+38.
        // After 5s of play the clock holds 5, so remaining regulation is 5+3+10 = 18.
        let t2 = t1 + Duration::from_secs(20); // start+25: end 25+18 = 43, +2 = 45 => 5.
        assert_eq!(tm.behind_schedule(t2), Some(Duration::from_secs(5)));
        // 30s after the stop (start+35): projected end 35+18 = 53, +2 = 55 => 15.
        assert_eq!(
            tm.behind_schedule(t1 + Duration::from_secs(30)),
            Some(Duration::from_secs(15))
        );
    }

    #[test]
    fn test_behind_schedule_start_now_during_halftime_reduces_delay() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(60),
            half_time_duration: Duration::from_secs(10),
            minimum_break: Duration::from_secs(5),
            game_block: Duration::from_secs(180),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start + Duration::from_secs(10)).unwrap();
        tm.start_clock(start + Duration::from_secs(70)); // resume after a 60s stoppage
        tm.update(start + Duration::from_secs(120)).unwrap(); // first half hits 0 -> HalfTime
        let t = start + Duration::from_secs(120);
        // Next slot starts at start+180. In HalfTime the clock holds 10 and the second
        // half is 60, so projected end = 120 + 70 = 190, +5 break = 195 => 15.
        let before = tm.behind_schedule(t);
        assert_eq!(before, Some(Duration::from_secs(15)));
        tm.start_play_now(t).unwrap(); // skip the remaining 10s of half-time
        // Skipping 10s of half-time pulls the projected end in by 10 => 5.
        let after = tm.behind_schedule(t);
        assert_eq!(after, Some(Duration::from_secs(5)));
    }

    #[test]
    fn test_behind_schedule_blank_with_no_schedule_before_first_game() {
        // Manual mode before the first game: no published start and no Game Block slot
        // yet. Nothing is known to be late against, so the figure is blank -- never an
        // invented start time.
        initialize();
        let tm = TournamentManager::new(GameConfig::default());
        assert_eq!(tm.behind_schedule(Instant::now()), None);
    }

    #[test]
    fn test_behind_schedule_recovered_by_long_break() {
        // A deliberately long scheduled break (large Game Block slot) pushes the next
        // game's scheduled start far enough out that an ended game is no longer behind:
        // the long break absorbs the delay and the figure reads zero.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(600), // long slot => long break before next game
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // next_scheduled_start = start + 600
        let end = start + Duration::from_secs(30);
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(end);
        // earliest next = max(end + min_break(2), now=end) = start+32; sched_next = start+600.
        // 32 is well before 600 => on schedule => ZERO.
        assert_eq!(tm.behind_schedule(end), Some(Duration::ZERO));
    }

    #[test]
    fn test_behind_schedule_between_games_follows_break_edit() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        let end = start + Duration::from_secs(30);
        tm.end_game(end);

        // The break clock is CountingDown (running) between games, and
        // `set_game_clock_time` requires a stopped clock. Stop the break first
        // (freezing it at its current remaining value), then sample `before`
        // AFTER stopping so the comparison isolates the edit's effect: a stopped
        // break with the same remaining value yields the same projection at the
        // same `now`, so only the +10s edit can move the figure.
        tm.stop_clock(end).unwrap();
        let before = tm.behind_schedule(end);
        tm.set_game_clock_time(tm.game_clock_time(end).unwrap() + Duration::from_secs(10))
            .unwrap();
        let after = tm.behind_schedule(end);
        assert_eq!(after, before.map(|b| b + Duration::from_secs(10)));
    }

    /// Builds a manual-mode config with a 40s Game Block slot: regulation 2*10+3 = 23,
    /// minimum break 2 => slot buffer 15.
    #[cfg(test)]
    fn behind_test_config() -> GameConfig {
        GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        }
    }

    #[test]
    fn test_behind_schedule_accrues_during_time_pause() {
        // Pausing the clock (the time-edit screen stops it) lets real time pass while the
        // game clock is frozen, pushing the projected end -- and so the delay -- out
        // second-for-second once the schedule can no longer absorb it.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // on time; next slot = start+40
        // Run 5s on schedule, then pause (stop the clock) as the time-edit screen does.
        let pause_at = start + Duration::from_secs(5);
        tm.stop_clock(pause_at).unwrap();
        // Next slot starts at start+40. The clock holds 5, so remaining regulation holds
        // at 5+3+10 = 18 for the whole pause, and the figure is
        // (projected end + 2s break) - (start+40).
        // 20s paused (start+25): end 25+18 = 43, +2 = 45 => 5.
        assert_eq!(
            tm.behind_schedule(pause_at + Duration::from_secs(20)),
            Some(Duration::from_secs(5))
        );
        // 25s paused (start+30): end 48, +2 = 50 => 10.
        assert_eq!(
            tm.behind_schedule(pause_at + Duration::from_secs(25)),
            Some(Duration::from_secs(10))
        );
        // Resume; running back on schedule must NOT grow the figure further. At
        // start+33 the clock reads 2, so remaining is 15 and the projected end is
        // still 48 => 10, exactly as it was at the moment of resuming.
        let resume = pause_at + Duration::from_secs(25);
        tm.start_clock(resume);
        assert_eq!(
            tm.behind_schedule(resume + Duration::from_secs(3)),
            Some(Duration::from_secs(10))
        );
    }

    #[test]
    fn test_behind_schedule_accrues_during_ref_timeout() {
        // A referee timeout freezes the game clock the same way, so real time spent in
        // the timeout pushes the projected end out second-for-second.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        let to_at = start + Duration::from_secs(5);
        tm.start_ref_timeout(to_at).unwrap();
        // Next slot starts at start+40; remaining regulation holds at 18.
        // 20s in (start+25): end 43, +2 break = 45 => 5.
        assert_eq!(
            tm.behind_schedule(to_at + Duration::from_secs(20)),
            Some(Duration::from_secs(5))
        );
        // 30s in (start+35): end 53, +2 = 55 => 15.
        assert_eq!(
            tm.behind_schedule(to_at + Duration::from_secs(30)),
            Some(Duration::from_secs(15))
        );
    }

    #[test]
    fn test_behind_schedule_continuous_across_game_end() {
        // Both sides of the game-end boundary answer the same question against the same
        // next scheduled start: in-game via the projected end plus the break, between
        // games via the running break clock. So the figure does not jump at the break.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // next_scheduled_start = start + 40
        // Play the full regulation (FirstHalf 10 + HalfTime 3 + SecondHalf 10 = 23s)
        // by advancing through each period boundary, then stop the clock at the end of
        // the second half. Ending it at +50 leaves it genuinely behind. Ending from a
        // stopped clock anchors the break at `end`, so the in-game and between-games
        // readings come from one consistent state.
        tm.update(start + Duration::from_secs(10)).unwrap(); // FirstHalf -> HalfTime
        tm.update(start + Duration::from_secs(13)).unwrap(); // HalfTime -> SecondHalf
        tm.stop_clock(start + Duration::from_secs(23)).unwrap(); // full regulation played
        let end = start + Duration::from_secs(50); // game took 50s real vs its 40s slot
        // In-game: projected end = start+50 (nothing left to play), +2s break = start+52,
        // against the start+40 slot => 12.
        let v_in_game = tm.behind_schedule(end); // sampled while still in the game
        assert_eq!(v_in_game, Some(Duration::from_secs(12)));
        tm.end_game(end);
        // Between games: earliest next = end + min_break(2) = start+52; same slot => 12.
        let v_between = tm.behind_schedule(end); // sampled immediately after, same instant
        assert_eq!(v_between, Some(Duration::from_secs(12)));
        assert_eq!(
            v_in_game, v_between,
            "figure jumped at the game-end boundary"
        );
    }

    #[test]
    fn test_behind_schedule_long_portal_gap_absorbs_overrun() {
        // Portal mode: a deliberately long gap before the next game (e.g. a lunch break).
        // The next game cannot start late because of this one, so the figure reads zero
        // DURING the game as well as after it -- no phantom delay before a lunch break.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // no next_game set yet => scheduled start = actual => inherited 0
        // Now a portal schedule says the next game is an hour away (long break).
        tm.set_next_game(NextGameInfo {
            number: "2".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::hours(1)),
        });
        // Pause for 100s (a long stoppage) to build an overrun.
        tm.stop_clock(start).unwrap();
        // Even after a 100s stoppage the projected end is ~an hour inside the next
        // scheduled start, so nothing is genuinely delayed.
        assert_eq!(
            tm.behind_schedule(start + Duration::from_secs(100)),
            Some(Duration::ZERO),
            "a long scheduled gap should absorb the overrun in-game, not just at the break"
        );
        // End the game into the long gap. Because the next game is ~1h out, the
        // between-games figure reads zero.
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        let end = start + Duration::from_secs(100);
        tm.end_game(end);
        assert_eq!(tm.behind_schedule(end), Some(Duration::ZERO));
    }

    /// A published start is set from the wall clock and read back from it a moment
    /// later, so a test runner that stalls for a second in between reads one second
    /// later. The wall clock only moves forward: allow exactly `secs` or one more, and
    /// nothing else -- a fractional figure still fails.
    fn assert_behind_about(actual: Option<Duration>, secs: u64) {
        assert!(
            actual == Some(Duration::from_secs(secs))
                || actual == Some(Duration::from_secs(secs + 1)),
            "expected {secs}s (or {}s after a stall), got {actual:?}",
            secs + 1
        );
    }

    #[test]
    fn test_behind_schedule_in_game_against_a_portal_published_start() {
        // The portal path, in game, producing a NONZERO figure. The other portal tests
        // all assert ZERO, so without this one a sign error or a wrong anchor in
        // `next_game_scheduled_start` would ship green.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config()); // reg 23, min break 2
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap(); // hold remaining regulation at 10 + 3 + 10 = 23

        // The portal says the next game starts in 10s. This game needs 23 more to play
        // plus a 2s break before that game can start: 25 against 10 => 15s late.
        tm.set_next_game(NextGameInfo {
            number: "2".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::seconds(10)),
        });
        assert_behind_about(tm.behind_schedule(start + Duration::from_secs(5)), 15);

        // Bring the published start five seconds nearer and the figure grows by exactly
        // five. A fixed offset or an inverted sign cannot satisfy both readings.
        tm.set_next_game(NextGameInfo {
            number: "2".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::seconds(5)),
        });
        assert_behind_about(tm.behind_schedule(start + Duration::from_secs(5)), 20);
    }

    #[test]
    fn test_behind_schedule_far_future_portal_time_is_safe() {
        // A portal scheduled start an extreme distance in the future (e.g. a fat-fingered
        // date) must never panic and must produce a finite, sensible figure. With the next
        // game ~1000 years out, an ended game is trivially "on time" => ZERO. This exercises
        // the `now + d` path in next_game_scheduled_start with a very large positive delta.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.set_next_game(NextGameInfo {
            number: "2".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::days(365 * 1000)),
        });
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        let end = start + Duration::from_secs(30);
        tm.end_game(end);
        // No panic, and the absurdly-distant next start reads as on-time.
        assert_eq!(tm.behind_schedule(end), Some(Duration::ZERO));
    }

    #[test]
    fn test_behind_schedule_before_first_game_measures_against_the_grid() {
        // Pre-first-game: the between-games countdown is running toward game 1 but NO
        // game has started yet (current_scheduled_start is None). The first game can
        // still start late -- the refbox opened after its start, or the break is longer
        // than the time left -- so the figure is measured against its scheduled start
        // exactly as it is between any two games (rule 5, PO 2026-11-30).
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let now = Instant::now();
        assert!(
            tm.current_scheduled_start.is_none(),
            "no game has started yet"
        );
        // In the between-games countdown to the first game, with 20s left on the break...
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(20));
        // ...and the grid saying the first game is scheduled 5s from now: projected
        // (now+20) is 15s past the scheduled start (now+5) => 15s behind.
        tm.next_scheduled_start = Some(now + Duration::from_secs(5));
        assert_eq!(tm.behind_schedule(now), Some(Duration::from_secs(15)));
    }

    #[test]
    fn test_behind_schedule_shown_before_first_game_against_a_past_portal_start() {
        // Rule 5, the PO's example: the refbox is opened ten minutes after the first
        // game's published start, with a 3:00 break on the clock (stopped). The first
        // game can start no sooner than 3:00 from now, 13:00 after its published start.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(180));
        tm.set_next_game(NextGameInfo {
            number: "1".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() - time::Duration::minutes(10)),
        });
        assert_behind_about(tm.behind_schedule(now), 13 * 60);
    }

    #[test]
    fn test_behind_schedule_before_first_game_on_time_is_zero_not_a_leak() {
        // The guard rule 5 removed existed for a "granularity leak": a break that
        // projects exactly onto the scheduled start reading a sub-second positive value.
        // Whole-second flooring keeps an on-time first game at ZERO, on both routes.
        initialize();

        // Portal: the published start is 3:00 away, and so is the break. The wall clock
        // moves on a little between setting it and reading it; that must not show.
        let mut tm = TournamentManager::new(behind_test_config());
        let now = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(180));
        tm.set_next_game(NextGameInfo {
            number: "1".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::seconds(180)),
        });
        assert_behind_about(tm.behind_schedule(now), 0);

        // Grid: no published start, the Game Block slot is 3:00 away.
        let mut tm = TournamentManager::new(behind_test_config());
        let now = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(180));
        tm.next_scheduled_start = Some(now + Duration::from_secs(180));
        assert_eq!(tm.behind_schedule(now), Some(Duration::ZERO));
    }

    #[test]
    fn test_behind_schedule_stays_up_through_the_mid_break_reset() {
        // Rule 3: DELAY stays up for the WHOLE break. The mid-break reset clears this
        // game's state, `current_scheduled_start` included, `post_game_duration` before
        // the break ends; the figure must not blank there. A late game ends with a grid
        // next start (deterministic, no portal time) and the break clock RUNNING, so
        // `now + break remaining` -- and so the figure -- is constant through the break.
        // Minimum break 10 s and post-game 5 s, so the reset fires mid-break, 5 s in,
        // rather than at the break's expiry.
        initialize();
        let config = GameConfig {
            minimum_break: Duration::from_secs(10),
            post_game_duration: Duration::from_secs(5),
            ..behind_test_config()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // next_scheduled_start = start + 40
        tm.update(start + Duration::from_secs(10)).unwrap(); // FirstHalf -> HalfTime
        tm.update(start + Duration::from_secs(13)).unwrap(); // HalfTime -> SecondHalf
        tm.stop_clock(start + Duration::from_secs(23)).unwrap(); // full regulation played
        let end = start + Duration::from_secs(50); // ends 10s after the next slot
        tm.end_game(end); // break = minimum 10s, running; reset armed at 10 - 5 = 5s left
        assert!(
            tm.clock_is_running(),
            "fixture check: the break must be running"
        );
        // Projected next start = end + 10 = start+60, against the start+40 slot => 20.
        let before = tm.behind_schedule(end);
        assert_eq!(before, Some(Duration::from_secs(20)));

        let t = end + Duration::from_secs(6); // 4s left on the break: past the reset point
        tm.update(t).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert!(
            tm.current_scheduled_start.is_none(),
            "fixture check: the mid-break reset must have run"
        );
        assert!(before > Some(Duration::ZERO));
        assert_eq!(tm.behind_schedule(t), before);
    }

    #[test]
    fn test_behind_schedule_blank_on_last_game() {
        // Rule 4: on a court's last game there is no next game to be late for, so the
        // figure is blank, in the game and after it ends.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.set_no_next_game(); // this is the last game on the court
        let t = start + Duration::from_secs(5);
        assert_eq!(tm.behind_schedule(t), None);

        tm.stop_clock(t).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        let t2 = start + Duration::from_secs(60);
        tm.end_game(t2);
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.behind_schedule(t2), None);
    }

    #[test]
    fn test_behind_schedule_returns_when_next_game_arrives_after_last() {
        // A court parked as finished that then gets a next game (the schedule changed)
        // measures against it again.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        tm.set_no_next_game();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        let t = start + Duration::from_secs(30);
        tm.end_game(t);
        assert_eq!(tm.behind_schedule(t), None);

        tm.set_next_game(NextGameInfo {
            number: "2".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() - time::Duration::seconds(60)),
        });
        let back = tm.behind_schedule(t);
        assert!(back.is_some());
        assert!(back > Some(Duration::ZERO));
    }

    #[test]
    fn test_behind_schedule_portal_start_older_than_uptime() {
        // Rule 9: a published start older than the computer's uptime. On Windows an
        // `Instant` cannot precede boot, so subtracting the age from `now` failed and
        // the figure collapsed to about the break. Measured on the wall clock, it is
        // the true lateness on every OS.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let now = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(180));
        tm.set_next_game(NextGameInfo {
            number: "1".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() - time::Duration::days(30)),
        });
        assert!(tm.behind_schedule(now) >= Some(Duration::from_secs(30 * 24 * 3600)));

        // An absurdly old start (a fat-fingered date) must not panic.
        tm.set_next_game(NextGameInfo {
            number: "1".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() - time::Duration::days(365 * 1000)),
        });
        assert!(tm.behind_schedule(now).is_some());
    }

    #[test]
    fn test_behind_schedule_zero_length_regulation_is_safe() {
        // Degenerate config: zero-length halves and half-time => regulation_play() == 0.
        // The in-game raw tally is real_elapsed + remaining_regulation(=0) - reg(=0), all
        // via guarded/saturating arithmetic: must not panic and must equal real elapsed.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(0),
            half_time_duration: Duration::from_secs(0),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(10),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // on time => inherited 0
        tm.stop_clock(start).unwrap();
        // remaining_regulation is 0, so the projected end is `now` and the figure is
        // (now + 2s break) - the start+10 slot, saturating at zero.
        assert_eq!(
            tm.behind_schedule(start + Duration::from_secs(7)),
            Some(Duration::ZERO)
        );
        assert_eq!(
            tm.behind_schedule(start + Duration::from_secs(12)),
            Some(Duration::from_secs(4))
        );
        assert_eq!(
            tm.behind_schedule(start + Duration::from_secs(20)),
            Some(Duration::from_secs(12))
        );
    }

    #[test]
    fn test_behind_schedule_single_period_game() {
        // Single-period ("1 Period") game: regulation is just the one play period.
        // game_block 30, half_play 20, min 2 => slot buffer = 30 - 20 - 2 = 8.
        initialize();
        let config = GameConfig {
            single_half: true,
            half_play_duration: Duration::from_secs(20),
            half_time_duration: Duration::from_secs(3), // ignored when single_half
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(30),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        let pause_at = start + Duration::from_secs(5);
        tm.stop_clock(pause_at).unwrap();
        // Single-period: remaining regulation is just the clock, 15. The slot is
        // start+30, so the figure is (projected end + 2s break) - (start+30).
        // 8s paused (start+13): end 13+15 = 28, +2 = 30 => exactly on time, blank.
        assert_eq!(
            tm.behind_schedule(pause_at + Duration::from_secs(8)),
            Some(Duration::ZERO)
        );
        // 12s paused (start+17): end 32, +2 = 34 => 4.
        assert_eq!(
            tm.behind_schedule(pause_at + Duration::from_secs(12)),
            Some(Duration::from_secs(4))
        );
        // 20s paused (start+25): end 40, +2 = 42 => 12.
        assert_eq!(
            tm.behind_schedule(pause_at + Duration::from_secs(20)),
            Some(Duration::from_secs(12))
        );
    }

    #[test]
    fn test_behind_schedule_frozen_through_half_time() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(6),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40), // buffer 12
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        // Advance into half-time (first half 10s, then half-time begins).
        tm.update(start + Duration::from_secs(11)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::HalfTime);
        // Half-time is scheduled time => figure frozen while it counts down.
        let a = tm.behind_schedule(start + Duration::from_secs(12));
        let b = tm.behind_schedule(start + Duration::from_secs(14));
        assert_eq!(a, b);
        assert_eq!(a, Some(Duration::ZERO));
    }

    #[test]
    fn test_behind_schedule_frozen_in_overtime_until_the_clock_stops() {
        initialize();
        // regulation = 2*10 + 4 = 24; block 30, min_break 2 => buffer 4.
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(4),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(30),
            overtime_allowed: true,
            pre_overtime_break: Duration::from_secs(2),
            ot_half_play_duration: Duration::from_secs(10),
            ot_half_time_duration: Duration::from_secs(2),
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        // Scores stay level (default 0-0) so the game enters overtime rather than
        // ending at the close of regulation. A single `update` advances at most one
        // period boundary, so step the clock through the chain with no stoppage:
        // FirstHalf 0..10, HalfTime 10..14, SecondHalf 14..24, PreOvertime 24..26,
        // then OvertimeFirstHalf from 26.
        tm.update(start + Duration::from_secs(11)).unwrap(); // -> HalfTime
        tm.update(start + Duration::from_secs(15)).unwrap(); // -> SecondHalf
        tm.update(start + Duration::from_secs(25)).unwrap(); // -> PreOvertime
        tm.update(start + Duration::from_secs(27)).unwrap(); // -> OvertimeFirstHalf
        let in_ot = start + Duration::from_secs(24 + 8);
        tm.update(in_ot).unwrap();
        assert_eq!(tm.current_period, GamePeriod::OvertimeFirstHalf);
        // Overtime running normally has a fixed end, so the figure holds steady --
        // the clock counts down exactly as fast as real time passes.
        let v1 = tm.behind_schedule(in_ot);
        let v2 = tm.behind_schedule(in_ot + Duration::from_secs(3));
        assert!(
            v1 > Some(Duration::ZERO),
            "overtime did not register as a delay"
        );
        assert_eq!(v1, v2, "figure moved while overtime ran on schedule");
        // Stopping the clock in overtime does push the projected end out, second for
        // second, exactly as it does during regulation.
        tm.stop_clock(in_ot).unwrap();
        assert_eq!(
            tm.behind_schedule(in_ot + Duration::from_secs(5)),
            v1.map(|v| v + Duration::from_secs(5))
        );
    }

    #[test]
    fn test_behind_schedule_robust_to_midgame_half_length_change() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        // Shrink the half length before play starts (config can only change between
        // games, the real API). This leaves a configured half (5) shorter than the
        // clock reading we then load (10) — the period-length-vs-clock mismatch that
        // triggered the original bug. Once running in regulation the figure must stay
        // frozen rather than climbing with real time.
        let mut shrunk = tm.config().clone();
        shrunk.half_play_duration = Duration::from_secs(5);
        tm.set_config(shrunk).unwrap();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, running
        tm.stop_clock(start).unwrap(); // must be stopped to set the clock
        tm.set_game_clock_time(Duration::from_secs(10)).unwrap(); // clock 10 > half 5
        tm.start_clock(start); // resume: counting down from 10, running
        let a = tm.behind_schedule(start + Duration::from_secs(2));
        let b = tm.behind_schedule(start + Duration::from_secs(4));
        assert_eq!(
            a, b,
            "figure climbed while running after a half-length change"
        );
    }

    /// Real-slack manual-mode config: half 60, half-time 10, second half 60 =>
    /// regulation 130; game_block 180, minimum_break 5 => slot slack
    /// 180 - 130 - 5 = 45.
    #[cfg(test)]
    fn behind_real_slack_config() -> GameConfig {
        GameConfig {
            half_play_duration: Duration::from_secs(60),
            half_time_duration: Duration::from_secs(10),
            minimum_break: Duration::from_secs(5),
            game_block: Duration::from_secs(180),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        }
    }

    #[test]
    fn test_behind_schedule_rugby_penalty_shot_frozen() {
        // A rugby penalty shot keeps the MAIN game clock running (unlike a team
        // timeout or a normal penalty shot, which stop it). Because the scheduled
        // clock keeps advancing, the behind-schedule figure must stay frozen at
        // whatever value it had reached -- this is the rugby-PS exception.
        initialize();
        let mut tm = TournamentManager::new(behind_real_slack_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, clock 60, on time
        // 60s of stoppage builds the figure: stop at +10 (clock frozen at 50),
        // resume at +70, where remaining regulation is
        // 50 (first half) + 10 (half-time) + 60 (second half) = 120.
        tm.stop_clock(start + Duration::from_secs(10)).unwrap();
        tm.start_clock(start + Duration::from_secs(70)); // resume, main clock running
        tm.start_rugby_penalty_shot(start + Duration::from_secs(70))
            .unwrap(); // main clock KEEPS running
        // During the shot the main clock advances, so real_elapsed grows while
        // remaining_regulation shrinks by the same amount: the figure is frozen.
        // At start+71 the clock reads 49, so remaining is 49+10+60 = 119 and the
        // projected end is 190; +5 break = 195 against the start+180 slot => 15.
        let a = tm.behind_schedule(start + Duration::from_secs(71));
        let b = tm.behind_schedule(start + Duration::from_secs(73));
        assert_eq!(a, b, "figure moved during a rugby penalty shot");
        assert_eq!(a, Some(Duration::from_secs(15)));
    }

    #[test]
    fn test_behind_schedule_climbs_during_team_timeout() {
        // A team timeout STOPS the main game clock, so real time spent in it feeds
        // the raw tally second-for-second: the figure climbs.
        initialize();
        let mut tm = TournamentManager::new(behind_real_slack_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, clock 60, inherited 0
        let to_at = start + Duration::from_secs(5); // clock frozen at 55
        tm.start_team_timeout(Color::Black, to_at).unwrap();
        // remaining_regulation stays 55 + 10 + 60 = 125 while the main clock is frozen,
        // and the next slot starts at start+180.
        // 60s into the timeout (start+65): end 65+125 = 190, +5 break = 195 => 15.
        assert_eq!(
            tm.behind_schedule(to_at + Duration::from_secs(60)),
            Some(Duration::from_secs(15))
        );
        // 70s into the timeout (start+75): end 200, +5 = 205 => 25.
        assert_eq!(
            tm.behind_schedule(to_at + Duration::from_secs(70)),
            Some(Duration::from_secs(25))
        );
    }

    #[test]
    fn test_behind_schedule_reports_whole_seconds() {
        // The figure is reported in whole seconds, so it matches what the label would
        // render. A portal scheduled start carries sub-second precision, so a fractional
        // raw value is the ordinary case there, not an edge one.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // next slot = start+40
        tm.stop_clock(start).unwrap(); // remaining regulation holds at 10+3+10 = 23
        // The figure is (now + 23 + 2s break) - 40 = now - 15.
        // At 15.3s that is 300ms, which rounds down to nothing.
        assert_eq!(
            tm.behind_schedule(start + Duration::from_millis(15_300)),
            Some(Duration::ZERO)
        );
        // At 16.4s it is 1.4s, reported as one whole second.
        assert_eq!(
            tm.behind_schedule(start + Duration::from_millis(16_400)),
            Some(Duration::from_secs(1))
        );
    }

    #[test]
    fn test_behind_schedule_projects_through_remaining_overtime() {
        // In overtime the game plainly has time left to run, so the projected end must
        // include it. Otherwise the figure assumes the game ends now and under-reports
        // by the whole of the remaining overtime -- worst exactly where it matters, in
        // a final.
        initialize();
        // regulation = 2*10 + 4 = 24; slot 30, min_break 2.
        // Overtime: pre-break 2, halves 10 with 2 between.
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(4),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(30),
            overtime_allowed: true,
            pre_overtime_break: Duration::from_secs(2),
            ot_half_play_duration: Duration::from_secs(10),
            ot_half_time_duration: Duration::from_secs(2),
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // slot start..start+30
        // Level scores send it to overtime. FirstHalf 0..10, HalfTime 10..14,
        // SecondHalf 14..24, PreOvertime 24..26, OvertimeFirstHalf from 26.
        tm.update(start + Duration::from_secs(11)).unwrap();
        tm.update(start + Duration::from_secs(15)).unwrap();
        tm.update(start + Duration::from_secs(25)).unwrap();
        tm.update(start + Duration::from_secs(27)).unwrap();
        let in_ot = start + Duration::from_secs(32); // 6s into the overtime first half
        tm.update(in_ot).unwrap();
        assert_eq!(tm.current_period, GamePeriod::OvertimeFirstHalf);
        // Still to play: 4 left of this half + 2 half-time + 10 second half = 16.
        // Projected end start+48, +2s break = start+50, against the start+30 slot => 20.
        assert_eq!(tm.behind_schedule(in_ot), Some(Duration::from_secs(20)));
    }

    #[test]
    fn test_behind_schedule_measures_against_next_start_minus_minimum_break() {
        // The delay is how far this game's projected END falls past the deadline it must
        // meet for the NEXT game to start on time: `next scheduled start - minimum_break`.
        // Nothing else absorbs lateness -- not the Game Block, not a deviation tally.
        initialize();
        let mut tm = TournamentManager::new(behind_test_config()); // reg 23, min break 2
        let g1 = Instant::now();
        tm.start_clock(g1);
        tm.start_play_now(g1).unwrap(); // game 1 anchors; next scheduled start = g1 + 40
        tm.stop_clock(g1).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g1);

        let g2 = g1 + Duration::from_secs(46); // game 2 starts 6s after its g1+40 slot
        tm.start_play_now(g2).unwrap(); // next scheduled start = (g1+40) + 40 = g1+80
        tm.stop_clock(g2).unwrap(); // hold the clock so real time accrues

        // Deadline for game 3 to start on time: (g1+80) - 2 = g1+78.
        // At g2+15 the projected end is g2 + 15 + remaining 23 = g1 + 84.
        // 84 - 78 = 6. The 6s late start alone is absorbed by the schedule; only the
        // part that eats into the minimum break is delay.
        assert_eq!(
            tm.behind_schedule(g2 + Duration::from_secs(15)),
            Some(Duration::from_secs(6))
        );

        // Nine seconds earlier the projected end exactly meets the deadline -> blank.
        assert_eq!(
            tm.behind_schedule(g2 + Duration::from_secs(9)),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn test_behind_schedule_climbs_during_penalty_shot() {
        // A normal penalty shot STOPS the main game clock (counting up), so the raw
        // tally climbs with real time spent on the shot.
        initialize();
        let mut tm = TournamentManager::new(behind_real_slack_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, clock 60, inherited 0
        let ps_at = start + Duration::from_secs(5); // clock frozen at 55
        tm.start_penalty_shot(ps_at).unwrap();
        // remaining_regulation stays 55 + 10 + 60 = 125 while the main clock is frozen,
        // and the next slot starts at start+180.
        // 60s into the shot (start+65): end 190, +5 break = 195 => 15.
        assert_eq!(
            tm.behind_schedule(ps_at + Duration::from_secs(60)),
            Some(Duration::from_secs(15))
        );
        // 70s into the shot (start+75): end 200, +5 = 205 => 25.
        assert_eq!(
            tm.behind_schedule(ps_at + Duration::from_secs(70)),
            Some(Duration::from_secs(25))
        );
    }

    #[test]
    fn test_behind_schedule_climbs_during_confirm_pause() {
        // The score-confirmation pause stops the main clock (sets it to a 10ms stub)
        // while leaving the period at SecondHalf. remaining_regulation in SecondHalf is
        // just the (now ~0) clock reading, so the raw tally is driven by real_elapsed
        // and climbs while the pause is held.
        initialize();
        let mut tm = TournamentManager::new(behind_real_slack_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, game_start_time = start
        tm.update(start + Duration::from_secs(61)).unwrap(); // FirstHalf -> HalfTime
        tm.update(start + Duration::from_secs(71)).unwrap(); // HalfTime -> SecondHalf
        // pause_for_confirm requires the clock running and SecondHalf here.
        tm.pause_for_confirm(start + Duration::from_secs(125))
            .unwrap();
        assert_eq!(tm.current_period, GamePeriod::SecondHalf);
        // During the pause the main clock is a frozen 10ms stub, so for any sample `t`:
        // real_elapsed = t - start, remaining_regulation = 10ms, reg = 130 =>
        // figure = (t - start) + 10ms - 130s.
        let a = tm.behind_schedule(start + Duration::from_secs(180));
        let b = tm.behind_schedule(start + Duration::from_secs(185));
        // (t + 0.010 + 5s break) - 180s slot: 180 => 5.010s; 185 => 10.010s, each
        // floored to the whole second the DELAY label shows.
        assert_eq!(a, Some(Duration::from_secs(5)));
        assert_eq!(b, Some(Duration::from_secs(10)));
        assert!(b > a, "figure did not climb during the confirm pause");
    }

    #[test]
    fn test_behind_schedule_climbs_during_sudden_death() {
        // In sudden death remaining_regulation is ZERO (it is past regulation), so the
        // raw tally is inherited + real_elapsed - regulation. With the clock held, the
        // figure climbs second-for-second with real time.
        initialize();
        let config = GameConfig {
            sudden_death_allowed: true,
            ..behind_real_slack_config()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // FirstHalf, game_start_time = start, inherited 0
        tm.stop_clock(start).unwrap(); // must be stopped to set the period
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        // remaining_regulation is ZERO in SuddenDeath, so the projected end is `now`
        // and the figure is (now + 5s break) - the start+180 slot.
        // 180s elapsed: 180 + 5 - 180 = 5.
        assert_eq!(
            tm.behind_schedule(start + Duration::from_secs(180)),
            Some(Duration::from_secs(5))
        );
        // 195s elapsed: 195 + 5 - 180 = 20.
        assert_eq!(
            tm.behind_schedule(start + Duration::from_secs(195)),
            Some(Duration::from_secs(20))
        );
    }

    #[test]
    fn test_behind_schedule_multi_game_accumulate_then_recover() {
        // Full lifecycle: a game runs long, falls behind, then clean games claw the
        // lateness back down one slot-slack at a time until the run is on time again.
        // Config: regulation 130, game_block 180, minimum_break 5 => slot slack 45.
        initialize();
        let mut tm = TournamentManager::new(behind_real_slack_config());
        let g1 = Instant::now();

        // --- Game 1: on time, then overruns well past the slack. ---
        tm.start_clock(g1);
        tm.start_play_now(g1).unwrap(); // inherited 0; next_scheduled_start = g1 + 180
        tm.stop_clock(g1).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        let end1 = g1 + Duration::from_secs(230); // game took 230s real vs its 180s slot
        // In-game just before end: projected end g1+230, +5s break = g1+235, against the
        // g1+180 slot => 55.
        let in_game1 = tm.behind_schedule(end1);
        assert_eq!(in_game1, Some(Duration::from_secs(55)));
        tm.end_game(end1);
        // Between games: break = max(min_break 5, sched_next g1+180 - end1) = 5;
        // projected next = end1 + 5 = g1+235; sched_next = g1+180 => residual 55.
        let residual1 = tm.behind_schedule(end1);
        assert_eq!(residual1, Some(Duration::from_secs(55)));
        assert_eq!(
            in_game1, residual1,
            "figure jumped at the game-end boundary"
        );

        // --- Game 2: starts at the compressed break (g1+235), plays clean. ---
        let g2 = g1 + Duration::from_secs(235);
        tm.start_play_now(g2).unwrap(); // current_scheduled_start g1+180 => inherited 55
        // Playing cleanly, its projected end is g1+365; +5s break = g1+370 against the
        // g1+360 slot => 10. The compressed break has already clawed most of it back.
        assert_eq!(
            tm.behind_schedule(g2 + Duration::from_secs(10)),
            Some(Duration::from_secs(10))
        );
        tm.stop_clock(g2).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        let end2 = g2 + Duration::from_secs(130); // clean: exactly one regulation = g1+365
        tm.end_game(end2);
        // Game 2 slot was g1+180..g1+360; next_scheduled_start = g1+360.
        // break = max(5, (g1+360) - end2) = max(5, -5) = 5; projected = end2+5 = g1+370;
        // sched_next = g1+360 => residual 10. Step-down from 55 is exactly one slack (45).
        let residual2 = tm.behind_schedule(end2);
        assert_eq!(residual2, Some(Duration::from_secs(10)));
        assert_eq!(
            residual1.zip(residual2).map(|(r1, r2)| r1 - r2),
            Some(Duration::from_secs(45))
        );

        // --- Game 3: starts at g1+370, plays clean; the run recovers to ZERO. ---
        let g3 = g1 + Duration::from_secs(370);
        tm.start_play_now(g3).unwrap(); // slot g1+360..g1+540
        // Projected end g1+500, +5s break = g1+505 against the g1+540 slot => on time.
        assert_eq!(
            tm.behind_schedule(g3 + Duration::from_secs(10)),
            Some(Duration::ZERO)
        );
        tm.stop_clock(g3).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        let end3 = g3 + Duration::from_secs(130); // clean = g1+500
        tm.end_game(end3);
        // Game 3 slot was g1+360..g1+540; next_scheduled_start = g1+540.
        // break = max(5, (g1+540) - end3) = max(5, 40) = 40; projected = end3+40 = g1+540;
        // sched_next = g1+540 => behind 0. Residual 10 (< slack 45) is fully absorbed.
        let residual3 = tm.behind_schedule(end3);
        assert_eq!(residual3, Some(Duration::ZERO));
        // Monotonic decrease across the clean games, ending on time.
        assert!(residual2 < residual1);
        assert!(residual3 < residual2);
    }

    #[test]
    fn test_behind_schedule_between_games_climbs_when_break_paused() {
        // The live app auto-starts the next game when the break elapses, so "sitting
        // idle past zero between games" never actually persists. The realistic cause of
        // a between-games figure that keeps climbing is the operator PAUSING the break
        // (stopping the break clock): the projected next start then slides out with real
        // time. (The edit case is covered by between_games_follows_break_edit.)
        initialize();
        let mut tm = TournamentManager::new(behind_test_config()); // block 40, reg 23, min 2
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap(); // next_scheduled_start = start + 40
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        let end = start + Duration::from_secs(60); // ended behind
        tm.end_game(end);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        // break = max(min_break 2, (start+40) - end) = 2; pause it now (freeze at 2).
        tm.stop_clock(end).unwrap();
        // Paused break stays frozen at 2s remaining; sched_next = start+40.
        // projected next = now + 2. At end (start+60): 62 - 40 = 22.
        assert_eq!(tm.behind_schedule(end), Some(Duration::from_secs(22)));
        // 10s later: (start+70) + 2 - (start+40) = 32.
        assert_eq!(
            tm.behind_schedule(end + Duration::from_secs(10)),
            Some(Duration::from_secs(32))
        );
        // 20s later: (start+80) + 2 - (start+40) = 42.
        assert_eq!(
            tm.behind_schedule(end + Duration::from_secs(20)),
            Some(Duration::from_secs(42))
        );
    }

    #[test]
    fn test_reset() {
        initialize();
        let config = GameConfig {
            post_game_duration: Duration::from_secs(4),
            minimum_break: Duration::from_secs(3),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let mut now = Instant::now();

        let b_pen = Penalty {
            kind: PenaltyKind::OneMinute,
            player_number: 12,
            start_period: GamePeriod::SecondHalf,
            start_time: Duration::from_secs(234),
            start_instant: now,
            infraction: Infraction::Unknown,
        };
        let w_pen = Penalty {
            kind: PenaltyKind::TotalDismissal,
            player_number: 3,
            start_period: GamePeriod::FirstHalf,
            start_time: Duration::from_secs(413),
            start_instant: now,
            infraction: Infraction::Unknown,
        };

        // Test the internal automatic reset during the BetweenGame Period
        assert!(tm.has_reset);
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(1));
        tm.start_clock(now);
        now += Duration::from_secs(2);
        tm.update(now).unwrap();
        assert!(!tm.has_reset);

        tm.scores.black = 2;
        tm.scores.white = 3;
        tm.penalties.black.push(b_pen.clone());
        tm.penalties.white.push(w_pen.clone());
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(2));
        tm.next_scheduled_start = Some(now + Duration::from_secs(12));
        tm.start_clock(now);

        assert_eq!(tm.scores.black, 2);
        assert_eq!(tm.scores.white, 3);
        assert_eq!(tm.penalties.black, vec![b_pen.clone()]);
        assert_eq!(tm.penalties.white, vec![w_pen.clone()]);
        assert!(!tm.has_reset);

        now += Duration::from_secs(1);
        tm.update(now).unwrap();

        assert_eq!(tm.scores.black, 2);
        assert_eq!(tm.scores.white, 3);
        assert_eq!(tm.penalties.black, vec![b_pen.clone()]);
        assert_eq!(tm.penalties.white, vec![w_pen.clone()]);
        assert!(!tm.has_reset);

        now += Duration::from_secs(2);
        tm.update(now).unwrap();

        assert_eq!(tm.scores.black, 2);
        assert_eq!(tm.scores.white, 3);
        assert_eq!(tm.penalties.black, vec![b_pen.clone()]);
        assert_eq!(tm.penalties.white, vec![w_pen.clone()]);
        assert!(!tm.has_reset);
        // 10s between games, 4s before reset
        assert_eq!(tm.reset_game_time, Duration::from_secs(6));

        now += Duration::from_secs(1);
        tm.update(now).unwrap();

        assert_eq!(tm.scores.black, 2);
        assert_eq!(tm.scores.white, 3);
        assert_eq!(tm.penalties.black, vec![b_pen.clone()]);
        assert_eq!(tm.penalties.white, vec![w_pen.clone()]);
        assert!(!tm.has_reset);

        now += Duration::from_secs(5);
        tm.update(now).unwrap();

        assert_eq!(tm.scores.black, 0);
        assert_eq!(tm.scores.white, 0);
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(tm.penalties.white, vec![]);
        assert!(tm.has_reset);

        // Test manual reset by the user
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(5));
        tm.scores.black = 2;
        tm.scores.white = 3;
        tm.penalties.black.push(b_pen.clone());
        tm.penalties.white.push(w_pen.clone());
        tm.has_reset = false;

        tm.reset_game(now);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(3)));
        assert_eq!(tm.scores.black, 0);
        assert_eq!(tm.scores.white, 0);
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(tm.penalties.white, vec![]);
        assert!(tm.has_reset);

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(5));
        tm.scores.black = 2;
        tm.scores.white = 3;
        tm.penalties.black.push(b_pen);
        tm.penalties.white.push(w_pen);
        tm.has_reset = false;
        tm.start_clock(now);

        now += Duration::from_secs(1);
        tm.update(now).unwrap();

        tm.reset_game(now);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(3)));
        assert_eq!(tm.scores.black, 0);
        assert_eq!(tm.scores.white, 0);
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(tm.penalties.white, vec![]);
        assert!(tm.has_reset);
    }

    fn sched(number: &str, offset_secs: i64) -> ScheduledGame {
        ScheduledGame {
            number: number.into(),
            start_time: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(offset_secs),
            config: GameConfig::default(),
            timing: None,
        }
    }

    #[test]
    fn the_court_schedule_round_trips() {
        let mut tm = TournamentManager::new(GameConfig::default());
        assert!(
            tm.court_schedule().is_empty(),
            "a fresh engine is in manual mode until told otherwise"
        );
        let games = vec![sched("1", 0), sched("2", 1800)];
        tm.set_court_schedule(games.clone());
        assert_eq!(tm.court_schedule(), games.as_slice());
    }

    #[test]
    fn the_court_schedule_is_sorted_by_start_time() {
        // `placement::place` walks the slice in order; an out-of-order list would
        // make it report a break where a game actually is.
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_court_schedule(vec![sched("3", 3600), sched("1", 0), sched("2", 1800)]);
        let order: Vec<&str> = tm
            .court_schedule()
            .iter()
            .map(|game| game.number.as_str())
            .collect();
        assert_eq!(order, vec!["1", "2", "3"]);
    }

    #[test]
    fn placing_inside_the_running_game_keeps_its_score() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        tm.start_play_now(now).unwrap();
        tm.set_scores(BlackWhiteBundle { black: 3, white: 1 }, now);
        let number = tm.game_number();

        let game = ScheduledGame {
            number: number.clone(),
            start_time: OffsetDateTime::UNIX_EPOCH,
            config: GameConfig::default(),
            timing: None,
        };
        tm.place_at_schedule_position(now, &game, GamePeriod::SecondHalf, Duration::from_secs(120))
            .unwrap();

        assert_eq!(tm.current_period(), GamePeriod::SecondHalf);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(120)));
        assert_eq!(tm.game_number(), number, "the game itself must not change");
        assert_eq!(
            tm.get_scores(),
            BlackWhiteBundle { black: 3, white: 1 },
            "a game the catch-up lands inside keeps the score already recorded"
        );
    }

    #[test]
    fn placing_into_a_later_game_starts_it_fresh() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        tm.start_play_now(now).unwrap();
        tm.set_scores(BlackWhiteBundle { black: 3, white: 1 }, now);

        let game = ScheduledGame {
            number: "77".into(),
            start_time: OffsetDateTime::UNIX_EPOCH,
            config: GameConfig::default(),
            timing: None,
        };
        tm.place_at_schedule_position(now, &game, GamePeriod::FirstHalf, Duration::from_secs(300))
            .unwrap();

        assert_eq!(tm.game_number(), "77");
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(300)));
        assert_eq!(
            tm.get_scores(),
            BlackWhiteBundle { black: 0, white: 0 },
            "the abandoned game's score must not carry into the new one"
        );
        assert!(
            tm.clock_is_running(),
            "a placed game runs, it is not parked"
        );
    }

    #[test]
    fn placing_into_a_later_game_adopts_its_timing_rule() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        tm.start_play_now(now).unwrap();

        let game = ScheduledGame {
            number: "77".into(),
            start_time: OffsetDateTime::UNIX_EPOCH,
            config: GameConfig {
                half_play_duration: Duration::from_secs(999),
                ..Default::default()
            },
            timing: None,
        };
        tm.place_at_schedule_position(now, &game, GamePeriod::FirstHalf, Duration::from_secs(300))
            .unwrap();

        assert_eq!(
            tm.config().half_play_duration,
            Duration::from_secs(999),
            "the placed game must run under its own timing rule, not the old game's"
        );
    }

    #[test]
    fn the_catch_up_marker_survives_a_failed_penalty_cull() {
        // `place_at_schedule_position` moves the engine and THEN culls penalties, and
        // the cull can fail. A failed tick is reported and retried, so if the marker
        // were set after the cull the engine would already be re-placed with nothing to
        // say so: the retry's snapshot arrives unmarked, its move reads as an ordinary
        // game end, and a result is published for a game nobody played.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        tm.start_play_now(now).unwrap();

        // A penalty whose recorded start time cannot be converted for the arithmetic.
        // The value is unreachable in practice; what matters is that the cull returns
        // an error, which is the only thing the marker has to survive.
        tm.penalties[Color::Black].push(penalty::Penalty {
            kind: penalty::PenaltyKind::OneMinute,
            player_number: 4,
            start_period: GamePeriod::FirstHalf,
            start_time: Duration::MAX,
            start_instant: now,
            infraction: Infraction::Unknown,
        });

        let game = ScheduledGame {
            number: tm.game_number().to_string(),
            start_time: OffsetDateTime::UNIX_EPOCH,
            config: GameConfig::default(),
            timing: None,
        };
        let result = tm.place_at_schedule_position(
            now,
            &game,
            GamePeriod::FirstHalf,
            Duration::from_secs(300),
        );

        assert!(
            result.is_err(),
            "precondition: this placement's penalty cull must fail"
        );
        assert_eq!(
            tm.current_period(),
            GamePeriod::FirstHalf,
            "precondition: the engine has already been moved by the time the cull runs"
        );
        assert_eq!(
            tm.take_catch_up_pending(),
            Some(CatchUp::SameGame),
            "the engine moved, so the marker saying so must be set even though the \
             call went on to fail"
        );
    }

    /// A running game with a one-game court schedule, primed so the next
    /// `observe_time_jump` is a comparison rather than a baseline.
    fn running_with_schedule(now: Instant, wall: OffsetDateTime) -> TournamentManager {
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_court_schedule(vec![ScheduledGame {
            number: "1".into(),
            start_time: wall + time::Duration::hours(1),
            config: GameConfig::default(),
            timing: None,
        }]);
        tm.start_play_now(now).unwrap();
        tm.start_clock(now);
        tm.observe_time_jump(now, wall).unwrap();
        tm
    }

    #[test]
    fn a_sleep_before_the_first_game_corrects_the_countdown() {
        // The reported fault: the countdown read ~146 minutes when the game was
        // ~20 minutes away, after the Mac had been asleep about two hours.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let kickoff = wall + time::Duration::minutes(146);

        tm.set_court_schedule(vec![ScheduledGame {
            number: "1".into(),
            start_time: kickoff,
            config: GameConfig::default(),
            timing: None,
        }]);
        tm.set_next_game(NextGameInfo {
            number: "1".into(),
            timing: None,
            start_time: Some(kickoff),
        });
        tm.apply_next_game_start(now).unwrap();
        tm.observe_time_jump(now, wall).unwrap();

        // Two hours asleep: the wall clock moves, the monotonic clock does not.
        let woke = now + Duration::from_millis(20);
        tm.observe_time_jump(woke, wall + time::Duration::minutes(126))
            .unwrap();

        let remaining = tm
            .game_clock_time(woke)
            .expect("a running countdown has a time");
        assert!(
            remaining.abs_diff(Duration::from_secs(20 * 60)) < Duration::from_secs(5),
            "countdown should read ~20 min after catching up, read {remaining:?}"
        );
    }

    #[test]
    fn a_catch_up_into_a_break_waits_for_the_right_next_game() {
        // Waking in the gap between games. Getting the countdown right is not enough:
        // the engine is still holding the next-game info from before the sleep, so if
        // that is left alone it starts THAT game when the countdown expires, and its
        // end posts a result — under the wrong number — for a game that was never
        // played. Game numbers here are deliberately non-consecutive: with 1/2/3 the
        // engine's fallback of incrementing the current number would give the right
        // answer by accident and the test would pass with the fix removed.
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let game = |number: &str, mins: i64| ScheduledGame {
            number: number.into(),
            start_time: wall + time::Duration::minutes(mins),
            config: GameConfig::default(),
            timing: None,
        };

        let mut tm = TournamentManager::new(GameConfig::default());
        // Regulation is 33 min on the default config: game 1 runs 0..33,
        // game 4 runs 40..73, game 9 starts at 120.
        tm.set_court_schedule(vec![game("1", 0), game("4", 40), game("9", 120)]);
        tm.set_next_game(NextGameInfo {
            number: "1".into(),
            timing: None,
            start_time: Some(wall),
        });
        tm.start_play_now(now).unwrap();
        tm.start_clock(now);
        // What the app does at kickoff: point the engine at the following game.
        tm.set_next_game(NextGameInfo {
            number: "4".into(),
            timing: None,
            start_time: Some(wall + time::Duration::minutes(40)),
        });
        tm.observe_time_jump(now, wall).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf, "precondition");
        assert_eq!(tm.next_game_number(), "4", "precondition: game 4 was next");

        // Sleep through game 4 entirely, landing in the break before game 9.
        tm.observe_time_jump(now, wall + time::Duration::minutes(80))
            .unwrap();

        assert_eq!(
            tm.current_period(),
            GamePeriod::BetweenGames,
            "landing in a break must move the PERIOD too — left in a play period the \
             countdown's expiry runs the end-of-period transition instead of a kickoff"
        );
        assert_eq!(
            tm.next_game_number(),
            "9",
            "the countdown must now be counting down to game 9. Left pointing at game \
             4, the engine starts a game that was slept through and posts a result for it"
        );
    }

    #[test]
    fn a_small_clock_step_does_not_abandon_a_late_running_game() {
        // Tournaments run late, and a machine's clock can step by seconds on its own —
        // a Raspberry Pi has no battery-backed clock and takes its time from the
        // network. When the schedule already says a later game should be under way, a
        // correction would throw the live game into that later slot and discard its
        // score. The threshold is what stops it: nothing short of a real suspend is
        // allowed to reach the schedule.
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_court_schedule(vec![
            ScheduledGame {
                number: "1".into(),
                start_time: wall - time::Duration::minutes(40),
                config: GameConfig::default(),
                timing: None,
            },
            ScheduledGame {
                number: "2".into(),
                start_time: wall - time::Duration::minutes(5),
                config: GameConfig::default(),
                timing: None,
            },
        ]);
        // Game 1 is still being played, 40 minutes into its slot: the tournament is
        // running late, so the schedule already says game 2 should be under way.
        tm.set_next_game(NextGameInfo {
            number: "1".into(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(now).unwrap();
        tm.start_clock(now);
        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, now);
        tm.observe_time_jump(now, wall).unwrap();

        tm.observe_time_jump(now, wall + time::Duration::seconds(12))
            .unwrap();

        assert_eq!(
            tm.game_number(),
            "1",
            "a 12-second clock step is far below the threshold and must not abandon \
             the game being played, even though the schedule says game 2 is due"
        );
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(
            tm.get_scores(),
            BlackWhiteBundle { black: 2, white: 1 },
            "and must not discard its score"
        );
    }

    #[test]
    fn a_jump_during_sudden_death_changes_nothing() {
        // Sudden death counts UP with no length at all, and overtime's length depends
        // on the score. The placement arithmetic models regulation only, so applying it
        // to one of these periods would conclude a live knockout game had finished.
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_court_schedule(vec![ScheduledGame {
            number: "1".into(),
            start_time: wall - time::Duration::minutes(40),
            config: GameConfig::default(),
            timing: None,
        }]);
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.start_clock(now);
        tm.observe_time_jump(now, wall).unwrap();
        let before = tm.game_clock_time(now);

        tm.observe_time_jump(now, wall + time::Duration::hours(2))
            .unwrap();

        assert_eq!(
            tm.current_period(),
            GamePeriod::SuddenDeath,
            "a live sudden-death game must never be dropped by a catch-up"
        );
        assert_eq!(tm.game_clock_time(now), before);
    }

    #[test]
    fn a_held_clock_is_left_alone() {
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let jumped = wall + time::Duration::hours(2);

        // Each hold is a separate reason the operator is deliberately holding the game.
        // None of them may be overridden because a screen went to sleep.
        let mut stopped = running_with_schedule(now, wall);
        stopped.stop_clock(now).unwrap();
        let stopped_before = stopped.game_clock_time(now);
        stopped.observe_time_jump(now, jumped).unwrap();
        assert_eq!(
            stopped.game_clock_time(now),
            stopped_before,
            "stopped clock"
        );
        assert_eq!(
            stopped.current_period(),
            GamePeriod::FirstHalf,
            "stopped clock"
        );

        let mut timeout = running_with_schedule(now, wall);
        timeout.start_ref_timeout(now).unwrap();
        let timeout_before = timeout.game_clock_time(now);
        timeout.observe_time_jump(now, jumped).unwrap();
        assert_eq!(
            timeout.game_clock_time(now),
            timeout_before,
            "during a timeout"
        );
        assert_eq!(
            timeout.current_period(),
            GamePeriod::FirstHalf,
            "during a timeout"
        );

        // A confirmation pause is only reachable at a period end, so this one is set
        // up in the second half rather than through `running_with_schedule`.
        let mut pause = TournamentManager::new(GameConfig::default());
        pause.set_court_schedule(vec![ScheduledGame {
            number: "1".into(),
            start_time: wall + time::Duration::hours(1),
            config: GameConfig::default(),
            timing: None,
        }]);
        pause.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        pause.start_clock(now);
        pause.observe_time_jump(now, wall).unwrap();
        pause.pause_for_confirm(now).unwrap();
        let pause_before = pause.game_clock_time(now);
        pause.observe_time_jump(now, jumped).unwrap();
        assert_eq!(
            pause.game_clock_time(now),
            pause_before,
            "confirmation pause"
        );
        assert_eq!(
            pause.current_period(),
            GamePeriod::SecondHalf,
            "confirmation pause"
        );
    }

    #[test]
    fn resuming_after_a_stop_does_not_fire_a_catch_up() {
        // No tick runs while the clock is stopped, so the detector sees nothing during
        // a hold. Without rebasing on resume, the first tick after the operator presses
        // start reports the whole stopped period as lost and re-places the game they
        // just started.
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let mut tm = running_with_schedule(now, wall);

        tm.stop_clock(now).unwrap();
        let woke = now + Duration::from_millis(20);
        tm.start_clock(woke);
        let before = tm.game_clock_time(woke);

        tm.observe_time_jump(woke, wall + time::Duration::hours(2))
            .unwrap();

        assert_eq!(
            tm.game_clock_time(woke),
            before,
            "pressing start after a long hold must not trigger a catch-up"
        );
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
    }

    #[test]
    fn manual_mode_takes_the_lost_time_off_and_starts_nothing() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        tm.start_play_now(now).unwrap();
        tm.start_clock(now);
        assert!(tm.court_schedule().is_empty(), "precondition: manual mode");
        let before = tm.game_clock_time(now).unwrap();

        tm.observe_time_jump(now, wall).unwrap();
        tm.observe_time_jump(now, wall + time::Duration::minutes(10))
            .unwrap();

        assert_eq!(
            tm.game_clock_time(now).unwrap(),
            before - Duration::from_secs(600),
            "manual mode absorbs the lost time onto the running clock"
        );
        assert_eq!(
            tm.current_period(),
            GamePeriod::FirstHalf,
            "manual mode never starts a game of its own"
        );
    }

    #[test]
    fn manual_mode_parks_at_zero_when_the_lost_time_outruns_the_clock() {
        // The countdown has already been running a while when the machine sleeps.
        // Taking the lost time off the figure the clock was ARMED with, instead of off
        // what it reads now, leaves a remainder smaller than the time already elapsed:
        // the clock goes negative, so it reads as no time at all and every snapshot
        // after it fails, and the countdown looks expired — which in manual mode starts
        // a game nothing asked for.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();

        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(900));
        tm.start_clock(now);
        assert!(tm.court_schedule().is_empty(), "precondition: manual mode");
        tm.observe_time_jump(now, wall).unwrap();

        // Ten minutes into the countdown, so 5 minutes are left — and the machine loses
        // 400 seconds, more than that. 900 - 400 = 500 is still positive, which is what
        // made the old arithmetic take the wrong branch.
        let woke = now + Duration::from_secs(600);
        tm.observe_time_jump(woke, wall + time::Duration::seconds(1000))
            .unwrap();

        assert_eq!(
            tm.game_clock_time(woke),
            Some(Duration::ZERO),
            "a countdown outrun by the lost time must park at 0:00, not run past it"
        );

        tm.update(woke).unwrap();
        assert_eq!(
            tm.current_period(),
            GamePeriod::BetweenGames,
            "manual mode must not start a game after absorbing the lost time"
        );
    }

    #[test]
    fn no_jump_leaves_every_clock_alone() {
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        // 299 seconds, not 5: the threshold is 5 minutes, and a 5-second case left it
        // free to be set to anything from 10 seconds to 2 hours with the whole suite
        // still green. Paired with `a_gap_just_over_the_threshold_is_acted_on` below.
        let cases: &[(time::Duration, &str)] = &[
            (
                time::Duration::seconds(299),
                "a gap one second below the threshold",
            ),
            (time::Duration::hours(-3), "a backwards wall clock"),
        ];
        for (step, what) in cases {
            let mut tm = running_with_schedule(now, wall);
            let before = tm.game_clock_time(now);
            let period_before = tm.current_period();
            tm.observe_time_jump(now, wall + *step).unwrap();
            assert_eq!(tm.game_clock_time(now), before, "{what}");
            assert_eq!(tm.current_period(), period_before, "{what}");
        }
    }

    #[test]
    fn a_gap_just_over_the_threshold_is_acted_on() {
        // The other half of the boundary. Without this, the threshold could be raised
        // to any value at all — or the comparison loosened — and nothing would notice.
        initialize();
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();
        let mut tm = running_with_schedule(now, wall);
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf, "precondition");

        tm.observe_time_jump(now, wall + time::Duration::seconds(301))
            .unwrap();

        assert_eq!(
            tm.current_period(),
            GamePeriod::BetweenGames,
            "a gap one second OVER the threshold must reach the schedule: the court's \
             only game is still an hour away, so the engine belongs in a countdown to it"
        );
    }

    #[test]
    fn a_game_slept_through_records_no_result() {
        // The consequence that matters at a tournament: a phantom result on the portal
        // moves points, standings and goal difference.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();

        tm.set_court_schedule(vec![
            ScheduledGame {
                number: "1".into(),
                start_time: wall,
                config: GameConfig::default(),
                timing: None,
            },
            ScheduledGame {
                number: "2".into(),
                start_time: wall + time::Duration::hours(1),
                config: GameConfig::default(),
                timing: None,
            },
        ]);
        tm.set_next_game(NextGameInfo {
            number: "1".into(),
            timing: None,
            start_time: Some(wall),
        });
        tm.start_play_now(now).unwrap();
        tm.start_clock(now);
        tm.set_scores(BlackWhiteBundle { black: 5, white: 2 }, now);
        assert_eq!(tm.game_number(), "1", "precondition: game 1 is running");
        tm.observe_time_jump(now, wall).unwrap();

        // Sleep past the end of game 1 and into game 2.
        tm.observe_time_jump(now, wall + time::Duration::minutes(65))
            .unwrap();

        assert_eq!(tm.game_number(), "2", "the catch-up should land in game 2");
        assert_eq!(
            tm.last_game_info(),
            None,
            "a game the catch-up passed over must record no result"
        );
        assert_eq!(
            tm.get_scores(),
            BlackWhiteBundle { black: 0, white: 0 },
            "the passed-over game's score must be discarded, not carried forward"
        );
    }

    #[test]
    fn a_finished_games_pending_result_survives_a_catch_up() {
        // The mirror of the test above, and the reason requirement 3 must NOT be
        // satisfied by clearing `last_game_info`: a genuinely finished game's result
        // may still be waiting to be submitted when a catch-up happens.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();

        tm.set_court_schedule(vec![ScheduledGame {
            number: "2".into(),
            start_time: wall + time::Duration::hours(1),
            config: GameConfig::default(),
            timing: None,
        }]);
        tm.set_next_game(NextGameInfo {
            number: "1".into(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(now).unwrap();
        tm.add_score(Color::White, 3, now);
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        tm.end_game(now);
        let recorded = tm.last_game_info().cloned();
        assert!(
            recorded.is_some(),
            "precondition: a real result was recorded"
        );

        tm.start_clock(now);
        tm.observe_time_jump(now, wall).unwrap();
        tm.observe_time_jump(now, wall + time::Duration::minutes(65))
            .unwrap();

        assert_eq!(
            tm.last_game_info().cloned(),
            recorded,
            "a real result must survive a later catch-up"
        );
    }

    #[test]
    fn test_next_update_time() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(10),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let now = Instant::now();

        // Case 1: Time pause confirmation is active
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        tm.start_clock(now);
        tm.time_pause_confirmation = Some(ConfirmPause {
            pause_began: now,
            duration_of_pause: Duration::from_secs(5),
            clock_time: Duration::ZERO,
        });
        assert_eq!(tm.next_update_time(now), Some(now));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_0000)),
            Some(now + Duration::from_secs(1))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_secs(2))
        );

        // Case 2: TimeoutState::Ref with clock counting up
        tm.time_pause_confirmation = None;
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));
        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::Stopped {
            clock_time: Duration::ZERO,
        })));
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now + Duration::from_secs(1)));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_secs(1))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_secs(2))
        );

        // Case 3: TimeoutState::PenaltyShot with clock counting up
        tm.stop_clock(now).unwrap();
        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::Stopped {
            clock_time: Duration::ZERO,
        })));
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now + Duration::from_secs(1)));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_secs(1))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_secs(2))
        );

        // Case 4: GamePeriod::SuddenDeath with clock counting up
        tm.set_timeout_state(None);
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::ZERO);
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now + Duration::from_secs(1)));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_secs(1))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_secs(2))
        );

        // Case 5: TimeoutState::Team with clock counting down
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(10));
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::Stopped {
                clock_time: Duration::from_secs(5),
            },
        )));
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_secs(1))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_secs(2))
        );

        // Case 6: TimeoutState::RugbyPenaltyShot with clock counting down, Rugby penalty shot is cause of update time
        tm.stop_clock(now).unwrap();
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(ClockState::Stopped {
            clock_time: Duration::from_millis(5_500),
        })));
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_millis(500))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_millis(1_500))
        );

        // Case 7: TimeoutState::RugbyPenaltyShot with clock counting down, Game clock is cause of update time
        tm.stop_clock(now).unwrap();
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(ClockState::Stopped {
            clock_time: Duration::from_secs(5),
        })));
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_millis(10_500));
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_millis(500))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_millis(1_500))
        );

        // Case 8: ClockState::CountingDown with no timeout
        tm.stop_clock(now).unwrap();
        tm.set_timeout_state(None);
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));
        tm.start_clock(now);
        assert_eq!(tm.next_update_time(now), Some(now));
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(8_000)),
            Some(now + Duration::from_secs(1))
        );
        assert_eq!(
            tm.next_update_time(now + Duration::from_nanos(1_000_008_000)),
            Some(now + Duration::from_secs(2))
        );

        // Case 9: ClockState::Stopped
        tm.stop_clock(now).unwrap();
        assert_eq!(tm.next_update_time(now), Some(now));
    }

    #[test]
    fn test_change_config() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let other_config = GameConfig {
            half_play_duration: Duration::from_secs(40),
            ..config
        };
        let mut tm = TournamentManager::new(config);

        tm.current_period = GamePeriod::FirstHalf;
        assert_eq!(
            tm.set_config(other_config.clone()),
            Err(TMErr::GameInProgress)
        );

        tm.current_period = GamePeriod::BetweenGames;
        assert_eq!(tm.set_config(other_config), Ok(()));
    }

    #[test]
    fn test_can_start_timeouts() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            penalty_shot_duration: Duration::from_secs(45),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let to_b = TimeoutSnapshot::Black(0);
        let to_w = TimeoutSnapshot::White(0);
        let to_r = TimeoutSnapshot::Ref(0);
        let to_ps = TimeoutSnapshot::PenaltyShot(0);
        let to_rps = TimeoutSnapshot::PenaltyShot(45);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(tm.can_start_team_timeout(Color::White), Ok(()));
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(10));
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(tm.can_start_team_timeout(Color::White), Ok(()));
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        let otfh = GamePeriod::OvertimeFirstHalf;
        tm.set_period_and_game_clock_time(otfh, Duration::from_secs(10));
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TMErr::WrongGamePeriod(to_b, otfh))
        );
        assert_eq!(
            tm.can_start_team_timeout(Color::White),
            Err(TMErr::WrongGamePeriod(to_w, otfh))
        );
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        let otsh = GamePeriod::OvertimeSecondHalf;
        tm.set_period_and_game_clock_time(otsh, Duration::from_secs(10));
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TMErr::WrongGamePeriod(to_b, otsh))
        );
        assert_eq!(
            tm.can_start_team_timeout(Color::White),
            Err(TournamentManagerError::WrongGamePeriod(to_w, otsh))
        );
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        let otsd = GamePeriod::SuddenDeath;
        tm.set_period_and_game_clock_time(otsd, Duration::from_secs(10));
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TournamentManagerError::WrongGamePeriod(to_b, otsd))
        );
        assert_eq!(
            tm.can_start_team_timeout(Color::White),
            Err(TournamentManagerError::WrongGamePeriod(to_w, otsd))
        );
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        let ht = GamePeriod::HalfTime;
        tm.set_period_and_game_clock_time(ht, Duration::from_secs(10));
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TournamentManagerError::WrongGamePeriod(to_b, ht))
        );
        assert_eq!(
            tm.can_start_team_timeout(Color::White),
            Err(TournamentManagerError::WrongGamePeriod(to_w, ht))
        );
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(
            tm.can_start_penalty_shot(),
            Err(TournamentManagerError::WrongGamePeriod(to_ps, ht))
        );
        assert_eq!(
            tm.can_start_rugby_penalty_shot(),
            Err(TournamentManagerError::WrongGamePeriod(to_rps, ht))
        );

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::Stopped {
                clock_time: Duration::from_secs(0),
            },
        )));
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TournamentManagerError::AlreadyInTimeout(to_b))
        );
        assert_eq!(tm.can_start_team_timeout(Color::White), Ok(()));
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::Stopped {
                clock_time: Duration::from_secs(0),
            },
        )));
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(
            tm.can_start_team_timeout(Color::White),
            Err(TournamentManagerError::AlreadyInTimeout(to_w))
        );
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::Stopped {
            clock_time: Duration::from_secs(0),
        })));
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(tm.can_start_team_timeout(Color::White), Ok(()));
        assert_eq!(
            tm.can_start_ref_timeout(),
            Err(TournamentManagerError::AlreadyInTimeout(to_r))
        );
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));

        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::Stopped {
            clock_time: Duration::from_secs(0),
        })));
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(tm.can_start_team_timeout(Color::White), Ok(()));
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(
            tm.can_start_penalty_shot(),
            Err(TournamentManagerError::AlreadyInTimeout(to_ps))
        );
        assert_eq!(
            tm.can_start_rugby_penalty_shot(),
            Err(TournamentManagerError::AlreadyInTimeout(to_ps))
        );

        tm.set_timeout_state(None);
        tm.timeouts_used.black = 1;
        tm.timeouts_used.white = 1;
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TournamentManagerError::TooManyTeamTimeouts(Color::Black))
        );
        assert_eq!(
            tm.can_start_team_timeout(Color::White),
            Err(TournamentManagerError::TooManyTeamTimeouts(Color::White))
        );
        assert_eq!(tm.can_start_ref_timeout(), Ok(()));
        assert_eq!(tm.can_start_penalty_shot(), Ok(()));
        assert_eq!(tm.can_start_rugby_penalty_shot(), Ok(()));
    }

    #[test]
    fn test_start_timeouts() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            team_timeout_duration: Duration::from_secs(10),
            penalty_shot_duration: Duration::from_secs(25),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let t_o_start = start + Duration::from_secs(2);
        let mid_t_o = t_o_start + Duration::from_secs(3);
        let t_o_end = t_o_start + Duration::from_secs(10);
        let r_ps_end = t_o_start + Duration::from_secs(25);
        let after_t_o = t_o_end + Duration::from_secs(2);
        let after_r_ps = r_ps_end + Duration::from_secs(2);

        // Test starting timeouts with the clock stopped
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        assert_eq!(tm.start_team_timeout(Color::Black, start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::Black,
                ClockState::Stopped {
                    clock_time: Duration::from_secs(10)
                }
            ))
        );

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        assert_eq!(tm.start_team_timeout(Color::White, start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::White,
                ClockState::Stopped {
                    clock_time: Duration::from_secs(10)
                }
            ))
        );

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        assert_eq!(tm.start_ref_timeout(start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::Stopped {
                clock_time: Duration::from_secs(0)
            }))
        );

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        assert_eq!(tm.start_penalty_shot(start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::PenaltyShot(ClockState::Stopped {
                clock_time: Duration::from_secs(0)
            }))
        );

        tm.end_timeout(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        assert_eq!(tm.start_rugby_penalty_shot(start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::RugbyPenaltyShot(ClockState::Stopped {
                clock_time: Duration::from_secs(25)
            }))
        );

        // Test starting timeouts with clock running, and test team timeouts ending
        tm.timeouts_used.black = 0;
        tm.timeouts_used.white = 0;
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(None);
        tm.start_clock(start);
        assert_eq!(tm.start_team_timeout(Color::Black, t_o_start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::Black,
                ClockState::CountingDown {
                    start_time: t_o_start,
                    time_remaining_at_start: Duration::from_secs(10)
                }
            ))
        );
        assert_eq!(tm.game_clock_time(t_o_start), Some(Duration::from_secs(28)));
        assert_eq!(tm.timeout_clock_time(mid_t_o), Some(Duration::from_secs(7)));
        assert_eq!(tm.game_clock_time(mid_t_o), Some(Duration::from_secs(28)));
        tm.update(mid_t_o).unwrap();
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::Black,
                ClockState::CountingDown {
                    start_time: t_o_start,
                    time_remaining_at_start: Duration::from_secs(10)
                }
            ))
        );
        assert_eq!(tm.timeout_clock_time(t_o_end), Some(Duration::from_secs(0)));
        assert_eq!(tm.timeout_clock_time(after_t_o), None);
        tm.update(after_t_o).unwrap();
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.timeout_clock_time(after_t_o), None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(Duration::from_secs(26)));
        assert_eq!(
            tm.start_team_timeout(Color::Black, t_o_start),
            Err(TournamentManagerError::TooManyTeamTimeouts(Color::Black))
        );

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(None);
        tm.start_clock(start);
        assert_eq!(tm.start_team_timeout(Color::White, t_o_start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::White,
                ClockState::CountingDown {
                    start_time: t_o_start,
                    time_remaining_at_start: Duration::from_secs(10)
                }
            ))
        );
        assert_eq!(tm.game_clock_time(t_o_start), Some(Duration::from_secs(28)));
        assert_eq!(tm.timeout_clock_time(mid_t_o), Some(Duration::from_secs(7)));
        assert_eq!(tm.game_clock_time(mid_t_o), Some(Duration::from_secs(28)));
        tm.update(mid_t_o).unwrap();
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::White,
                ClockState::CountingDown {
                    start_time: t_o_start,
                    time_remaining_at_start: Duration::from_secs(10)
                }
            ))
        );
        assert_eq!(tm.timeout_clock_time(t_o_end), Some(Duration::from_secs(0)));
        assert_eq!(tm.timeout_clock_time(after_t_o), None);
        tm.update(after_t_o).unwrap();
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.timeout_clock_time(after_t_o), None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(Duration::from_secs(26)));
        assert_eq!(
            tm.start_team_timeout(Color::White, t_o_start),
            Err(TournamentManagerError::TooManyTeamTimeouts(Color::White))
        );

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(None);
        tm.start_clock(start);
        assert_eq!(tm.start_ref_timeout(t_o_start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: t_o_start,
                time_at_start: Duration::from_secs(0)
            }))
        );
        assert_eq!(tm.game_clock_time(t_o_start), Some(Duration::from_secs(28)));
        assert_eq!(tm.timeout_clock_time(mid_t_o), Some(Duration::from_secs(3)));
        assert_eq!(tm.game_clock_time(mid_t_o), Some(Duration::from_secs(28)));
        tm.update(mid_t_o).unwrap();
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: t_o_start,
                time_at_start: Duration::from_secs(0)
            }))
        );
        assert_eq!(
            tm.timeout_clock_time(t_o_end),
            Some(Duration::from_secs(10))
        );

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(None);
        tm.start_clock(start);
        assert_eq!(tm.start_penalty_shot(t_o_start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::PenaltyShot(ClockState::CountingUp {
                start_time: t_o_start,
                time_at_start: Duration::from_secs(0)
            }))
        );
        assert_eq!(tm.game_clock_time(t_o_start), Some(Duration::from_secs(28)));
        assert_eq!(tm.timeout_clock_time(mid_t_o), Some(Duration::from_secs(3)));
        assert_eq!(tm.game_clock_time(mid_t_o), Some(Duration::from_secs(28)));
        tm.update(mid_t_o).unwrap();
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::PenaltyShot(ClockState::CountingUp {
                start_time: t_o_start,
                time_at_start: Duration::from_secs(0)
            }))
        );
        assert_eq!(
            tm.timeout_clock_time(t_o_end),
            Some(Duration::from_secs(10))
        );

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(None);
        tm.start_clock(start);
        assert_eq!(tm.start_rugby_penalty_shot(t_o_start), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time: t_o_start,
                time_remaining_at_start: Duration::from_secs(25)
            }))
        );
        assert_eq!(tm.game_clock_time(t_o_start), Some(Duration::from_secs(28)));
        assert_eq!(
            tm.timeout_clock_time(mid_t_o),
            Some(Duration::from_secs(22))
        );
        assert_eq!(tm.game_clock_time(mid_t_o), Some(Duration::from_secs(25)));
        tm.update(mid_t_o).unwrap();
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time: t_o_start,
                time_remaining_at_start: Duration::from_secs(25)
            }))
        );
        assert_eq!(
            tm.timeout_clock_time(r_ps_end),
            Some(Duration::from_secs(0))
        );
        assert_eq!(tm.timeout_clock_time(after_r_ps), None);
        tm.update(after_r_ps).unwrap();
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.timeout_clock_time(after_r_ps), None);
        assert_eq!(tm.game_clock_time(after_r_ps), Some(Duration::from_secs(1)));
    }

    #[test]
    fn test_end_timeouts() {
        initialize();
        let config = GameConfig::default();
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let t_o_start = start - Duration::from_secs(2);
        let t_o_end = start + Duration::from_secs(5);
        let after_t_o = t_o_end + Duration::from_secs(10);

        let two_secs = Duration::from_secs(2);
        let ten_secs = Duration::from_secs(10);
        let fifteen_secs = Duration::from_secs(15);
        let twenty_secs = Duration::from_secs(20);
        let thirty_secs = Duration::from_secs(30);

        // Test ending timeouts with the clock stopped
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        assert_eq!(tm.end_timeout(t_o_end), Err(TMErr::NotInTimeout));
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::Stopped {
                clock_time: two_secs,
            },
        )));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(t_o_end), Some(thirty_secs));
        assert!(!tm.clock_is_running());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::Stopped {
                clock_time: two_secs,
            },
        )));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(t_o_end), Some(thirty_secs));
        assert!(!tm.clock_is_running());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::Stopped {
            clock_time: two_secs,
        })));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(t_o_end), Some(thirty_secs));
        assert!(!tm.clock_is_running());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::Stopped {
            clock_time: two_secs,
        })));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(t_o_end), Some(thirty_secs));
        assert!(!tm.clock_is_running());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(ClockState::Stopped {
            clock_time: two_secs,
        })));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(t_o_end), Some(thirty_secs));
        assert!(!tm.clock_is_running());

        // Test ending timeouts with the clock running
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::CountingDown {
                start_time: t_o_start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert!(tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(twenty_secs));
        assert!(tm.clock_is_running());

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::CountingDown {
                start_time: t_o_start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert!(tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(twenty_secs));
        assert!(tm.clock_is_running());

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time: t_o_start,
            time_at_start: ten_secs,
        })));
        assert!(tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(twenty_secs));
        assert!(tm.clock_is_running());

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::CountingUp {
            start_time: t_o_start,
            time_at_start: ten_secs,
        })));
        assert!(tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(twenty_secs));
        assert!(tm.clock_is_running());

        tm.stop_clock(after_t_o).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, thirty_secs);
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(ClockState::Stopped {
            clock_time: ten_secs,
        })));
        tm.start_clock(start);
        assert!(tm.clock_is_running());
        assert_eq!(tm.end_timeout(t_o_end), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.game_clock_time(after_t_o), Some(fifteen_secs));
        assert!(tm.clock_is_running());
    }

    #[test]
    fn test_in_team_timeout_only_for_a_team_timeout() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        assert!(!tm.in_team_timeout());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(300));
        tm.start_team_timeout(Color::White, start).unwrap();
        assert!(tm.in_team_timeout());

        let cs = ClockState::Stopped {
            clock_time: Duration::from_secs(30),
        };
        tm.timeout_state = Some(TimeoutState::Ref(cs.clone()));
        assert!(!tm.in_team_timeout());
        tm.timeout_state = Some(TimeoutState::PenaltyShot(cs.clone()));
        assert!(!tm.in_team_timeout());
        tm.timeout_state = Some(TimeoutState::RugbyPenaltyShot(cs));
        assert!(!tm.in_team_timeout());
    }

    #[test]
    fn test_cancel_team_timeout_refunds_and_resumes() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            team_timeout_duration: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(300));
        tm.start_clock(start);
        assert_eq!(tm.start_team_timeout(Color::Black, start), Ok(()));
        assert_eq!(tm.timeouts_used.black, 1);

        // Cancel within the grace window: clock resumes, the team is refunded.
        let cancel_at = start + Duration::from_secs(5);
        assert_eq!(tm.cancel_team_timeout(cancel_at), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.timeouts_used.black, 0);
        assert!(tm.clock_is_running());

        // Cancel with no timeout, or a non-team timeout, is an error.
        assert_eq!(tm.cancel_team_timeout(cancel_at), Err(TMErr::NotInTimeout));

        // Stop the (resumed) game clock before re-staging state for the edge cases.
        tm.stop_clock(start + Duration::from_secs(6)).unwrap();

        // Clock-stopped team timeout (started while the game clock was stopped):
        // cancel clears it and refunds, but does NOT resume the clock.
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(300));
        tm.timeouts_used.white = 1;
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::Stopped {
                clock_time: Duration::from_secs(60),
            },
        )));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.cancel_team_timeout(start), Ok(()));
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.timeouts_used.white, 0);
        assert!(!tm.clock_is_running());

        // Refund saturates at zero: cancelling a team timeout whose charge is
        // already 0 must not underflow.
        tm.timeouts_used.black = 0;
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::Stopped {
                clock_time: Duration::from_secs(60),
            },
        )));
        assert_eq!(tm.cancel_team_timeout(start), Ok(()));
        assert_eq!(tm.timeouts_used.black, 0);
    }

    #[test]
    fn test_can_switch_timeouts() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            penalty_shot_duration: Duration::from_secs(45),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let ten_secs = Duration::from_secs(10);

        tm.timeouts_used.black = 1;
        tm.timeouts_used.white = 1;

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::White),
            Err(TMErr::TooManyTeamTimeouts(Color::White))
        );
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::Black),
            Err(TMErr::TooManyTeamTimeouts(Color::Black))
        );

        tm.timeouts_used.black = 0;
        tm.timeouts_used.white = 0;

        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(tm.can_switch_to_team_timeout(Color::White), Ok(()));
        assert_eq!(tm.can_switch_to_ref_timeout(), Err(TMErr::NotInPenaltyShot));
        assert_eq!(tm.can_switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.can_switch_to_rugby_penalty_shot(),
            Err(TMErr::NotInRefTimeout)
        );

        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert_eq!(tm.can_switch_to_team_timeout(Color::Black), Ok(()));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(tm.can_switch_to_ref_timeout(), Err(TMErr::NotInPenaltyShot));
        assert_eq!(tm.can_switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.can_switch_to_rugby_penalty_shot(),
            Err(TMErr::NotInRefTimeout)
        );

        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time: start,
            time_at_start: ten_secs,
        })));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(tm.can_switch_to_ref_timeout(), Err(TMErr::NotInPenaltyShot));
        assert_eq!(tm.can_switch_to_penalty_shot(), Ok(()));
        assert_eq!(tm.can_switch_to_rugby_penalty_shot(), Ok(()));

        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::CountingUp {
            start_time: start,
            time_at_start: ten_secs,
        })));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(tm.can_switch_to_ref_timeout(), Ok(()));
        assert_eq!(tm.can_switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.can_switch_to_rugby_penalty_shot(),
            Err(TMErr::NotInRefTimeout)
        );

        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.can_switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(tm.can_switch_to_ref_timeout(), Ok(()));
        assert_eq!(tm.can_switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.can_switch_to_rugby_penalty_shot(),
            Err(TMErr::NotInRefTimeout)
        );

        tm.set_period_and_game_clock_time(GamePeriod::HalfTime, Duration::from_secs(30));
        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time: start,
            time_at_start: ten_secs,
        })));
        assert_eq!(
            tm.can_switch_to_penalty_shot(),
            Err(TournamentManagerError::WrongGamePeriod(
                TimeoutSnapshot::PenaltyShot(0),
                GamePeriod::HalfTime
            ))
        );
        assert_eq!(
            tm.can_switch_to_rugby_penalty_shot(),
            Err(TournamentManagerError::WrongGamePeriod(
                TimeoutSnapshot::PenaltyShot(45),
                GamePeriod::HalfTime
            ))
        );
    }

    #[test]
    fn test_switch_timeouts() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            penalty_shot_duration: Duration::from_secs(25),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let later = start + Duration::from_secs(2);
        let ten_secs = Duration::from_secs(10);
        let twenty_five_seconds = Duration::from_secs(25);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(30));
        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: ten_secs,
            },
        )));
        assert_eq!(
            tm.switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.switch_to_ref_timeout(later),
            Err(TMErr::NotInPenaltyShot)
        );
        assert_eq!(tm.switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.switch_to_rugby_penalty_shot(later),
            Err(TMErr::NotInRefTimeout)
        );
        assert_eq!(tm.switch_to_team_timeout(Color::White), Ok(()));

        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::White,
                ClockState::CountingDown {
                    start_time: start,
                    time_remaining_at_start: ten_secs,
                }
            ))
        );
        assert_eq!(
            tm.switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(
            tm.switch_to_ref_timeout(later),
            Err(TMErr::NotInPenaltyShot)
        );
        assert_eq!(tm.switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.switch_to_rugby_penalty_shot(later),
            Err(TMErr::NotInRefTimeout)
        );
        assert_eq!(tm.switch_to_team_timeout(Color::Black), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Team(
                Color::Black,
                ClockState::CountingDown {
                    start_time: start,
                    time_remaining_at_start: ten_secs,
                }
            ))
        );

        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time: start,
            time_at_start: ten_secs,
        })));
        assert_eq!(
            tm.switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(
            tm.switch_to_ref_timeout(later),
            Err(TMErr::NotInPenaltyShot)
        );
        assert_eq!(tm.switch_to_penalty_shot(), Ok(()));

        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::PenaltyShot(ClockState::CountingUp {
                start_time: start,
                time_at_start: ten_secs,
            }))
        );
        assert_eq!(
            tm.switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(tm.switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.switch_to_rugby_penalty_shot(later),
            Err(TMErr::NotInRefTimeout)
        );
        assert_eq!(tm.switch_to_ref_timeout(later), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: start,
                time_at_start: ten_secs,
            }))
        );

        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time: start,
            time_at_start: ten_secs,
        })));
        assert_eq!(tm.switch_to_rugby_penalty_shot(later), Ok(()));

        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time: later,
                time_remaining_at_start: twenty_five_seconds,
            }))
        );
        assert_eq!(
            tm.switch_to_team_timeout(Color::Black),
            Err(TMErr::NotInTeamTimeout(Color::Black))
        );
        assert_eq!(
            tm.switch_to_team_timeout(Color::White),
            Err(TMErr::NotInTeamTimeout(Color::White))
        );
        assert_eq!(tm.switch_to_penalty_shot(), Err(TMErr::NotInRefTimeout));
        assert_eq!(
            tm.switch_to_rugby_penalty_shot(later),
            Err(TMErr::NotInRefTimeout)
        );
        assert_eq!(tm.switch_to_ref_timeout(later), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: later,
                time_at_start: Duration::ZERO,
            }))
        );
    }

    /// A rugby game in `period` with the game clock running and `remaining` left at the
    /// returned instant. Penalty shots last 45 s.
    fn rugby_game_running(
        config: GameConfig,
        period: GamePeriod,
        remaining: Duration,
    ) -> (TournamentManager, Instant) {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(45),
            ..config
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        let s = Duration::from_secs;
        tm.start_play_now(g).unwrap();
        tm.stop_clock(g + s(1)).unwrap();
        tm.set_period_and_game_clock_time(period, remaining);
        let t0 = g + s(2);
        tm.start_clock(t0);
        (tm, t0)
    }

    #[test]
    fn rugby_switch_to_ref_stops_game_clock() {
        let s = Duration::from_secs;
        let (mut tm, t0) = rugby_game_running(GameConfig::default(), GamePeriod::SecondHalf, s(40));
        tm.start_rugby_penalty_shot(t0).unwrap();
        assert!(tm.clock_is_running());

        let switch_at = t0 + s(5);
        assert_eq!(tm.switch_to_ref_timeout(switch_at), Ok(()));
        assert_eq!(tm.clock_state, ClockState::Stopped { clock_time: s(35) });
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: switch_at,
                time_at_start: Duration::ZERO,
            }))
        );

        for n in 1..=600u64 {
            let now = switch_at + Duration::from_millis(n * 100);
            assert!(
                tm.updater_tick(now).is_ok(),
                "tick {n} must not fail during the ref timeout"
            );
            assert_eq!(tm.game_clock_time(now), Some(s(35)));
        }
    }

    #[test]
    fn rugby_switch_to_ref_from_stopped_shot_is_stopped() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(45),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let t0 = Instant::now();
        let five_min = Duration::from_secs(300);
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, five_min);
        tm.start_rugby_penalty_shot(t0).unwrap();
        assert!(!tm.clock_is_running());

        assert_eq!(
            tm.switch_to_ref_timeout(t0 + Duration::from_secs(3)),
            Ok(())
        );
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::Stopped {
                clock_time: Duration::ZERO,
            }))
        );
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: five_min
            }
        );
        assert!(!tm.clock_is_running());
    }

    #[test]
    fn rugby_switch_to_ref_during_zero_hold_does_not_freeze() {
        let s = Duration::from_secs;
        let config = GameConfig {
            overtime_allowed: true,
            ..Default::default()
        };
        let (mut tm, t0) = rugby_game_running(config, GamePeriod::SecondHalf, s(3));
        tm.start_rugby_penalty_shot(t0).unwrap();

        assert!(tm.updater_tick(t0 + s(5)).is_ok());
        assert_eq!(tm.current_period(), GamePeriod::SecondHalf);
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the half must be held at 0:00 for the shot"
        );

        let switch_at = t0 + s(6);
        assert_eq!(tm.switch_to_ref_timeout(switch_at), Ok(()));
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp {
                start_time: switch_at,
                time_at_start: Duration::ZERO,
            }))
        );

        for n in 1..=300u64 {
            let now = switch_at + Duration::from_millis(n * 100);
            assert!(
                tm.updater_tick(now).is_ok(),
                "tick {n} must not fail during the ref timeout"
            );
            assert_eq!(tm.game_clock_time(now), Some(Duration::ZERO));
        }
    }

    #[test]
    fn rugby_switch_to_pen_shot_restarts_game_clock() {
        let s = Duration::from_secs;
        let (mut tm, t0) =
            rugby_game_running(GameConfig::default(), GamePeriod::FirstHalf, s(5 * 60 + 23));
        assert_eq!(tm.start_ref_timeout(t0), Ok(()));
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: s(5 * 60 + 23)
            }
        );

        let switch_at = t0 + s(10);
        assert_eq!(tm.switch_to_rugby_penalty_shot(switch_at), Ok(()));
        assert_eq!(
            tm.clock_state,
            ClockState::CountingDown {
                start_time: switch_at,
                time_remaining_at_start: s(5 * 60 + 23),
            }
        );
        assert_eq!(
            tm.timeout_state,
            Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
                start_time: switch_at,
                time_remaining_at_start: s(45),
            }))
        );

        for n in 1..=460u64 {
            let now = switch_at + Duration::from_millis(n * 100);
            assert!(tm.updater_tick(now).is_ok(), "tick {n} must not fail");
        }
        let end = switch_at + s(46);
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.game_clock_time(end), Some(s(5 * 60 + 23) - s(46)));
    }

    #[test]
    fn rugby_shot_end_never_resets_a_stopped_mid_half_clock() {
        initialize();
        let s = Duration::from_secs;
        let config = GameConfig {
            penalty_shot_duration: s(45),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let t0 = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, s(5 * 60 + 23));
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time: t0,
                time_remaining_at_start: s(45),
            },
        )));
        // The running throw had told the updater a clock runs.
        tm.send_clock_running(true);

        assert_eq!(tm.update(t0 + s(46)), Ok(()));
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: s(5 * 60 + 23)
            }
        );
        assert_eq!(tm.timeout_state, None);
        assert!(
            !*tm.get_start_stop_rx().borrow(),
            "the updater must be told no clock runs once the throw has ended"
        );
    }

    #[test]
    fn rugby_switch_round_trip_keeps_game_time() {
        let s = Duration::from_secs;
        let (mut tm, t0) =
            rugby_game_running(GameConfig::default(), GamePeriod::FirstHalf, s(5 * 60));
        assert_eq!(tm.start_rugby_penalty_shot(t0), Ok(()));
        assert_eq!(tm.switch_to_ref_timeout(t0 + s(10)), Ok(()));
        assert_eq!(tm.switch_to_rugby_penalty_shot(t0 + s(20)), Ok(()));
        assert_eq!(tm.switch_to_ref_timeout(t0 + s(25)), Ok(()));
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: s(5 * 60) - s(15)
            }
        );
    }

    #[test]
    fn rugby_switch_round_trip_in_untimed_sudden_death() {
        let s = Duration::from_secs;
        let config = GameConfig {
            sudden_death_max: None,
            ..Default::default()
        };
        let (mut tm, t0) = rugby_game_running(config, GamePeriod::SuddenDeath, s(60));
        assert!(!tm.sd_counts_down());
        assert_eq!(tm.start_rugby_penalty_shot(t0), Ok(()));
        assert_eq!(tm.switch_to_ref_timeout(t0 + s(10)), Ok(()));
        assert_eq!(tm.clock_state, ClockState::Stopped { clock_time: s(70) });

        let switch_at = t0 + s(20);
        assert_eq!(tm.switch_to_rugby_penalty_shot(switch_at), Ok(()));
        assert_eq!(
            tm.clock_state,
            ClockState::CountingUp {
                start_time: switch_at,
                time_at_start: s(70),
            }
        );
    }

    #[test]
    fn rugby_switch_round_trip_during_zero_hold() {
        let s = Duration::from_secs;
        let config = GameConfig {
            overtime_allowed: true,
            ..Default::default()
        };

        // Control: the same throw, never switched, run past its end.
        let (mut control, c0) = rugby_game_running(config.clone(), GamePeriod::SecondHalf, s(3));
        assert_eq!(control.start_rugby_penalty_shot(c0), Ok(()));
        for n in 1..=460u64 {
            let now = c0 + Duration::from_millis(n * 100);
            assert!(control.updater_tick(now).is_ok(), "control tick {n} failed");
        }
        assert_eq!(control.timeout_state, None);
        let expected_period = control.current_period();
        let expected_confirm = control.in_score_confirm_pause();

        let (mut tm, t0) = rugby_game_running(config, GamePeriod::SecondHalf, s(3));
        assert_eq!(tm.start_rugby_penalty_shot(t0), Ok(()));
        assert!(tm.updater_tick(t0 + s(5)).is_ok());
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the half must be held at 0:00 for the shot"
        );
        assert_eq!(tm.switch_to_ref_timeout(t0 + s(6)), Ok(()));
        let switch_at = t0 + s(8);
        assert_eq!(tm.switch_to_rugby_penalty_shot(switch_at), Ok(()));
        // Before any tick: the finished half is still held at 0:00, not an expired countdown.
        let just_after = switch_at + Duration::from_millis(50);
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            }
        );
        assert_eq!(tm.game_clock_time(just_after), Some(Duration::ZERO));
        assert_eq!(tm.timeout_end_would_end_game(just_after), Ok(false));

        for n in 1..=460u64 {
            let now = switch_at + Duration::from_millis(n * 100);
            assert!(tm.updater_tick(now).is_ok(), "tick {n} must not fail");
            if now < switch_at + s(45) {
                assert_eq!(
                    tm.game_clock_time(now),
                    Some(Duration::ZERO),
                    "tick {n}: the half stays at 0:00 while the throw runs"
                );
            }
        }
        assert_eq!(tm.timeout_state, None);
        assert_eq!(tm.current_period(), expected_period);
        assert_eq!(tm.in_score_confirm_pause(), expected_confirm);
    }

    #[test]
    fn test_revive_team_timeout() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));

        // Nothing used yet: button is enabled, so there is nothing to revive.
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(
            tm.can_revive_team_timeout(Color::Black),
            Err(TMErr::NoTimeoutToRevive(Color::Black))
        );
        assert_eq!(
            tm.revive_team_timeout(Color::Black),
            Err(TMErr::NoTimeoutToRevive(Color::Black))
        );
        assert_eq!(tm.timeouts_used.black, 0);

        // Use Black's timeout: button greys (TooManyTeamTimeouts) and revive applies.
        tm.timeouts_used.black = 1;
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TMErr::TooManyTeamTimeouts(Color::Black))
        );
        assert_eq!(tm.can_revive_team_timeout(Color::Black), Ok(()));

        // Revive gives one back; the button is enabled again.
        assert_eq!(tm.revive_team_timeout(Color::Black), Ok(()));
        assert_eq!(tm.timeouts_used.black, 0);
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));

        // White is untouched.
        assert_eq!(tm.timeouts_used.white, 0);
    }

    #[test]
    fn test_revive_team_timeout_guards() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 1,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        // Used up, but in a non-play period -> no revive (button greys for the
        // period, not the count, so giving one back would not re-enable it).
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeFirstHalf, Duration::from_secs(10));
        tm.timeouts_used.black = 1;
        assert_eq!(
            tm.can_revive_team_timeout(Color::Black),
            Err(TMErr::NoTimeoutToRevive(Color::Black))
        );

        // Used up and in a half, but a timeout is currently running -> no revive.
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));
        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::Stopped {
            clock_time: Duration::from_secs(0),
        })));
        assert_eq!(
            tm.can_revive_team_timeout(Color::Black),
            Err(TMErr::NoTimeoutToRevive(Color::Black))
        );

        // No timeout running, in a half, used up -> revive applies.
        tm.set_timeout_state(None);
        assert_eq!(tm.can_revive_team_timeout(Color::Black), Ok(()));
    }

    #[test]
    fn test_revive_team_timeout_respects_cap() {
        initialize();
        let config = GameConfig {
            num_team_timeouts_allowed: 2,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(10));

        // One of two used: button still enabled, so no revive is offered.
        tm.timeouts_used.black = 1;
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
        assert_eq!(
            tm.can_revive_team_timeout(Color::Black),
            Err(TMErr::NoTimeoutToRevive(Color::Black))
        );

        // Both used: button greys; revive gives back exactly one.
        tm.timeouts_used.black = 2;
        assert_eq!(
            tm.can_start_team_timeout(Color::Black),
            Err(TMErr::TooManyTeamTimeouts(Color::Black))
        );
        assert_eq!(tm.revive_team_timeout(Color::Black), Ok(()));
        assert_eq!(tm.timeouts_used.black, 1);
        assert_eq!(tm.can_start_team_timeout(Color::Black), Ok(()));
    }

    #[test]
    fn test_start_play_now() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            overtime_allowed: true,
            ot_half_play_duration: Duration::from_secs(300),
            sudden_death_allowed: true,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let mut now = Instant::now();

        let fifteen_secs = Duration::from_secs(15);

        let to_b = TimeoutSnapshot::Black(0);
        let to_w = TimeoutSnapshot::White(0);
        let to_r = TimeoutSnapshot::Ref(0);
        let to_ps = TimeoutSnapshot::PenaltyShot(0);

        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::Black,
            ClockState::Stopped {
                clock_time: Duration::from_secs(0),
            },
        )));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInTimeout(to_b)));

        tm.set_timeout_state(Some(TimeoutState::Team(
            Color::White,
            ClockState::Stopped {
                clock_time: Duration::from_secs(0),
            },
        )));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInTimeout(to_w)));

        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::Stopped {
            clock_time: Duration::from_secs(0),
        })));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInTimeout(to_r)));

        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::Stopped {
            clock_time: Duration::from_secs(0),
        })));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInTimeout(to_ps)));

        tm.set_timeout_state(None);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.start_play_now(now), Ok(()));
        assert_eq!(tm.current_period, GamePeriod::FirstHalf);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(900)));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInPlayPeriod));

        now += Duration::from_secs(10);
        tm.stop_game_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::HalfTime, fifteen_secs);
        assert_eq!(tm.start_play_now(now), Ok(()));
        assert_eq!(tm.current_period, GamePeriod::SecondHalf);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(900)));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInPlayPeriod));

        now += Duration::from_secs(10);
        tm.stop_game_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::PreOvertime, fifteen_secs);
        assert_eq!(tm.start_play_now(now), Ok(()));
        assert_eq!(tm.current_period, GamePeriod::OvertimeFirstHalf);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(300)));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInPlayPeriod));

        now += Duration::from_secs(10);
        tm.stop_game_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeHalfTime, fifteen_secs);
        assert_eq!(tm.start_play_now(now), Ok(()));
        assert_eq!(tm.current_period, GamePeriod::OvertimeSecondHalf);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(300)));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInPlayPeriod));

        now += Duration::from_secs(10);
        tm.stop_game_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::PreSuddenDeath, fifteen_secs);
        assert_eq!(tm.start_play_now(now), Ok(()));
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(0)));
        assert_eq!(tm.start_play_now(now), Err(TMErr::AlreadyInPlayPeriod));
    }

    struct TransitionTestSetup {
        config: GameConfig,
        game_start_offset: i64,
        start_period: GamePeriod,
        remaining: u64,
        score: Option<BlackWhiteBundle<u8>>,
        time_delay: u64,
        end_period: GamePeriod,
        end_clock_time: u64,
    }

    fn test_transition(setup: TransitionTestSetup) {
        let TransitionTestSetup {
            config,
            game_start_offset,
            start_period,
            remaining,
            score,
            time_delay,
            end_period,
            end_clock_time,
        } = setup;

        let start = Instant::now();
        let next_time = start + Duration::from_secs(time_delay);
        let game_start = if game_start_offset < 0 {
            start - Duration::from_secs((-game_start_offset).try_into().unwrap())
        } else {
            start + Duration::from_secs(game_start_offset.try_into().unwrap())
        };

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(start_period, Duration::from_secs(remaining));
        tm.set_game_start(game_start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        if let Some(scores) = score {
            tm.set_scores(scores, start);
        }
        tm.update(next_time).unwrap();

        assert_eq!(tm.current_period, end_period);
        assert_eq!(
            tm.game_clock_time(next_time),
            Some(Duration::from_secs(end_clock_time)),
        );
    }

    #[test]
    fn test_transition_bg_to_fh() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(3),
            ..Default::default()
        };

        let start = Instant::now();
        let next_time = start + Duration::from_secs(1);

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(1));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        tm.update(next_time).unwrap();

        assert_eq!(GamePeriod::FirstHalf, tm.current_period);
        assert_eq!(tm.game_clock_time(next_time), Some(Duration::from_secs(3)));
        assert_eq!(tm.game_number(), "1");
        assert_eq!(tm.game_start_time, next_time);
    }

    #[test]
    fn test_transition_bg_to_fh_delayed() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(3),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::BetweenGames,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::FirstHalf,
            end_clock_time: 2,
        });
    }

    #[test]
    fn test_transition_fh_to_ht() {
        initialize();
        let config = GameConfig {
            half_time_duration: Duration::from_secs(5),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::FirstHalf,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::HalfTime,
            end_clock_time: 4,
        });
    }

    #[test]
    fn test_transition_ht_to_sh() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(6),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::HalfTime,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::SecondHalf,
            end_clock_time: 5,
        });
    }

    #[test]
    fn test_transition_sh_to_pot() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            pre_overtime_break: Duration::from_secs(7),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::SecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 1, white: 1 }),
            time_delay: 2,
            end_period: GamePeriod::PreOvertime,
            end_clock_time: 6,
        });
    }

    #[test]
    fn test_transition_sh_to_psd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(8),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::SecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 1, white: 1 }),
            time_delay: 2,
            end_period: GamePeriod::PreSuddenDeath,
            end_clock_time: 7,
        });
    }

    #[test]
    fn test_transition_sh_to_bg_tied_no_ot_no_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(5),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(25),
            ..Default::default()
        };
        // 2*9 + 2 + 5 = 25 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -20,
            start_period: GamePeriod::SecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 1, white: 1 }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 3,
        });
    }

    #[test]
    fn test_transition_sh_to_bg_tied_no_ot_no_sd_use_min_break() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(7),
            minimum_break: Duration::from_secs(5),
            game_block: Duration::from_secs(27),
            ..Default::default()
        };
        // 2*9 + 2 + 7 = 27 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -30,
            start_period: GamePeriod::SecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 1, white: 1 }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 4,
        });
    }

    #[test]
    fn test_transition_sh_to_bg_not_tied_no_ot_no_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(6),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(26),
            ..Default::default()
        };
        // 2*9 + 2 + 6 = 26 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -20,
            start_period: GamePeriod::SecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 2, white: 4 }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 4,
        });
    }

    #[test]
    fn test_transition_sh_to_bg_not_tied_with_ot() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(28),
            ..Default::default()
        };
        // 2*9 + 2 + 8 = 28 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -20,
            start_period: GamePeriod::SecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 3, white: 2 }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 6,
        });
    }

    #[test]
    fn test_transition_pot_to_otfh() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            ot_half_play_duration: Duration::from_secs(4),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::PreOvertime,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::OvertimeFirstHalf,
            end_clock_time: 3,
        });
    }

    #[test]
    fn test_transition_otfh_to_otht() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            ot_half_time_duration: Duration::from_secs(5),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::OvertimeFirstHalf,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::OvertimeHalfTime,
            end_clock_time: 4,
        });
    }

    #[test]
    fn test_transition_otht_to_otsh() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            ot_half_play_duration: Duration::from_secs(7),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::OvertimeHalfTime,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::OvertimeSecondHalf,
            end_clock_time: 6,
        });
    }

    #[test]
    fn test_transition_otsh_to_psd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(9),
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::OvertimeSecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 1, white: 1 }),
            time_delay: 2,
            end_period: GamePeriod::PreSuddenDeath,
            end_clock_time: 8,
        });
    }

    #[test]
    fn test_transition_otsh_to_bg_tied_no_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: false,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(28),
            ..Default::default()
        };
        // 2*9 + 2 + 8 = 28 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -20,
            start_period: GamePeriod::OvertimeSecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle { black: 1, white: 1 }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 6,
        });
    }

    #[test]
    fn test_transition_otsh_to_bg_not_tied_no_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: false,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(28),
            ..Default::default()
        };
        // 2*9 + 2 + 8 = 28 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -18,
            start_period: GamePeriod::OvertimeSecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle {
                black: 10,
                white: 1,
            }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 8,
        });
    }

    #[test]
    fn test_transition_otsh_to_bg_not_tied_with_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(28),
            ..Default::default()
        };
        // 2*9 + 2 + 8 = 28 sec from game start to game start
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: -21,
            start_period: GamePeriod::OvertimeSecondHalf,
            remaining: 1,
            score: Some(BlackWhiteBundle {
                black: 11,
                white: 9,
            }),
            time_delay: 2,
            end_period: GamePeriod::BetweenGames,
            end_clock_time: 5,
        });
    }

    #[test]
    fn test_transition_psd_to_sd() {
        initialize();
        let config = GameConfig {
            sudden_death_allowed: true,
            ..Default::default()
        };
        test_transition(TransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::PreSuddenDeath,
            remaining: 1,
            score: None,
            time_delay: 2,
            end_period: GamePeriod::SuddenDeath,
            end_clock_time: 1,
        });
    }

    #[test]
    fn test_end_sd() {
        initialize();
        let config = GameConfig {
            sudden_death_allowed: true,
            half_play_duration: Duration::from_secs(9),
            half_time_duration: Duration::from_secs(2),
            nominal_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(1),
            game_block: Duration::from_secs(28),
            ..Default::default()
        };
        // 2*9 + 2 + 8 = 28 sec from game start to game start

        let start = Instant::now();
        let game_start = start - Duration::from_secs(17);
        let second_time = start + Duration::from_secs(2);
        let third_time = second_time + Duration::from_secs(2);
        let fourth_time = third_time + Duration::from_secs(3);

        let mut tm = TournamentManager::new(config);

        let setup_tm = |tm: &mut TournamentManager| {
            tm.stop_game_clock(fourth_time).unwrap();
            tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(5));
            tm.set_game_start(game_start);
            tm.start_game_clock(start);
            tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);
            tm.update(second_time).unwrap()
        };

        setup_tm(&mut tm);

        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(
            tm.game_clock_time(second_time),
            Some(Duration::from_secs(7))
        );

        setup_tm(&mut tm);

        tm.set_scores(BlackWhiteBundle { black: 3, white: 2 }, third_time);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(
            tm.game_clock_time(fourth_time),
            Some(Duration::from_secs(4))
        );

        setup_tm(&mut tm);

        tm.add_score(Color::Black, 1, third_time);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(
            tm.game_clock_time(fourth_time),
            Some(Duration::from_secs(4))
        );

        setup_tm(&mut tm);

        tm.add_score(Color::White, 1, third_time);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(
            tm.game_clock_time(fourth_time),
            Some(Duration::from_secs(4))
        );
    }

    // Test setup with rugby penalties that are incomplete when the period ends
    struct PenaltyTransitionTestSetup {
        config: GameConfig,
        game_start_offset: i64,
        start_period: GamePeriod,
        remaining: u64,
        start_penalty_after: u64,
        first_check: u64,
        second_check: u64,
        end_period: GamePeriod,
        end_clock_time: u64,
    }

    fn test_penalty_transition(setup: PenaltyTransitionTestSetup) {
        let PenaltyTransitionTestSetup {
            config,
            game_start_offset,
            start_period,
            remaining,
            start_penalty_after,
            first_check,
            second_check,
            end_period,
            end_clock_time,
        } = setup;

        let start = Instant::now();
        let start_penalty_at = start + Duration::from_secs(start_penalty_after);
        let first_time = start + Duration::from_secs(first_check);
        let second_time = start + Duration::from_secs(second_check);
        let game_start = if game_start_offset < 0 {
            start - Duration::from_secs((-game_start_offset).try_into().unwrap())
        } else {
            start + Duration::from_secs(game_start_offset.try_into().unwrap())
        };

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(start_period, Duration::from_secs(remaining));
        tm.set_game_start(game_start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.start_rugby_penalty_shot(start_penalty_at).unwrap();
        tm.update(first_time).unwrap();

        assert!(tm.clock_is_running());
        assert_eq!(tm.current_period, start_period);
        assert_eq!(tm.game_clock_time(first_time), Some(Duration::ZERO));

        // The tick, not a bare `update`, is what ends a last period.
        tick_with_confirm_score_off(&mut tm, second_time);

        assert!(tm.clock_is_running());
        assert_eq!(tm.current_period, end_period);
        assert_eq!(
            tm.game_clock_time(second_time),
            Some(Duration::from_secs(end_clock_time)),
        );
    }

    #[test]
    fn test_transition_fh_to_ht_rugby_pen() {
        initialize();
        let config = GameConfig {
            half_time_duration: Duration::from_secs(5),
            penalty_shot_duration: Duration::from_secs(3),
            ..Default::default()
        };
        test_penalty_transition(PenaltyTransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::FirstHalf,
            remaining: 3,
            start_penalty_after: 2,
            first_check: 4,
            second_check: 7,
            end_period: GamePeriod::HalfTime,
            end_clock_time: 3,
        });
    }

    #[test]
    fn test_transition_sh_to_pot_rugby_pen() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(10),
            overtime_allowed: true,
            pre_overtime_break: Duration::from_secs(5),
            ..Default::default()
        };
        test_penalty_transition(PenaltyTransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::SecondHalf,
            remaining: 4,
            start_penalty_after: 2,
            first_check: 5,
            second_check: 14,
            end_period: GamePeriod::PreOvertime,
            end_clock_time: 3,
        });
    }

    #[test]
    fn test_transition_ot_fh_to_ot_ht_rugby_pen() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(13),
            overtime_allowed: true,
            ot_half_time_duration: Duration::from_secs(7),
            ..Default::default()
        };
        test_penalty_transition(PenaltyTransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::OvertimeFirstHalf,
            remaining: 5,
            start_penalty_after: 1,
            first_check: 7,
            second_check: 15,
            end_period: GamePeriod::OvertimeHalfTime,
            end_clock_time: 6,
        });
    }

    #[test]
    fn test_transition_ot_sh_to_psd_rugby_pen() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(9),
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(14),
            ..Default::default()
        };
        test_penalty_transition(PenaltyTransitionTestSetup {
            config,
            game_start_offset: 0,
            start_period: GamePeriod::OvertimeSecondHalf,
            remaining: 17,
            start_penalty_after: 15,
            first_check: 18,
            second_check: 27,
            end_period: GamePeriod::PreSuddenDeath,
            end_clock_time: 11,
        });
    }

    #[test]
    fn test_start_penalty() {
        initialize();
        let start = Instant::now();
        let first_time = start + Duration::from_secs(1);
        let time = first_time;

        let mut tm = TournamentManager::new(Default::default());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(25));
        tm.start_game_clock(start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            first_time,
            Infraction::StickInfringement,
        )
        .unwrap();

        let next_time = time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![Penalty {
                kind: PenaltyKind::OneMinute,
                player_number: 2,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: first_time,
                infraction: Infraction::StickInfringement,
            }]
        );
        assert_eq!(tm.penalties.white, vec![]);

        let time = next_time + Duration::from_secs(1);
        let next_time = time + Duration::from_secs(1);
        tm.start_penalty(
            Color::Black,
            3,
            PenaltyKind::TwoMinute,
            time,
            Infraction::DelayOfGame,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            4,
            PenaltyKind::FiveMinute,
            time,
            Infraction::FalseStart,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            5,
            PenaltyKind::TotalDismissal,
            time,
            Infraction::FreeArm,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            6,
            PenaltyKind::OneMinute,
            time,
            Infraction::GrabbingTheBarrier,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            7,
            PenaltyKind::TwoMinute,
            time,
            Infraction::IllegalAdvancement,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            8,
            PenaltyKind::FiveMinute,
            time,
            Infraction::IllegalSubstitution,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            9,
            PenaltyKind::TotalDismissal,
            time,
            Infraction::IllegallyStoppingThePuck,
        )
        .unwrap();

        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![
                Penalty {
                    kind: PenaltyKind::OneMinute,
                    player_number: 2,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(24),
                    start_instant: first_time,
                    infraction: Infraction::StickInfringement,
                },
                Penalty {
                    kind: PenaltyKind::TwoMinute,
                    player_number: 3,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::DelayOfGame,
                },
                Penalty {
                    kind: PenaltyKind::FiveMinute,
                    player_number: 4,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::FalseStart,
                },
                Penalty {
                    kind: PenaltyKind::TotalDismissal,
                    player_number: 5,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::FreeArm,
                },
            ]
        );
        assert_eq!(
            tm.penalties.white,
            vec![
                Penalty {
                    kind: PenaltyKind::OneMinute,
                    player_number: 6,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::GrabbingTheBarrier,
                },
                Penalty {
                    kind: PenaltyKind::TwoMinute,
                    player_number: 7,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::IllegalAdvancement,
                },
                Penalty {
                    kind: PenaltyKind::FiveMinute,
                    player_number: 8,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::IllegalSubstitution,
                },
                Penalty {
                    kind: PenaltyKind::TotalDismissal,
                    player_number: 9,
                    start_period: GamePeriod::FirstHalf,
                    start_time: Duration::from_secs(22),
                    start_instant: time,
                    infraction: Infraction::IllegallyStoppingThePuck,
                },
            ]
        );
    }

    #[test]
    fn test_delete_penalty() {
        initialize();
        let start = Instant::now();
        let time = start + Duration::from_secs(1);

        let mut tm = TournamentManager::new(Default::default());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(25));
        tm.start_game_clock(start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            time,
            Infraction::StickInfringement,
        )
        .unwrap();

        let next_time = time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![Penalty {
                kind: PenaltyKind::OneMinute,
                player_number: 2,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: time,
                infraction: Infraction::StickInfringement,
            }],
        );
        assert_eq!(tm.penalties.white, vec![]);

        let time = next_time;
        let next_time = time + Duration::from_secs(1);
        assert_eq!(
            tm.delete_penalty(Color::Black, 1,),
            Err(TournamentManagerError::InvalidPenIndex(Color::Black, 1))
        );
        assert_eq!(
            tm.delete_penalty(Color::White, 0,),
            Err(TournamentManagerError::InvalidPenIndex(Color::White, 0))
        );
        assert_eq!(
            tm.delete_penalty(Color::White, 1,),
            Err(TournamentManagerError::InvalidPenIndex(Color::White, 1))
        );
        tm.delete_penalty(Color::Black, 0).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(tm.penalties.white, vec![]);

        let time = next_time + Duration::from_secs(1);
        let next_time = time + Duration::from_secs(1);
        tm.start_penalty(
            Color::White,
            3,
            PenaltyKind::OneMinute,
            time,
            Infraction::Obstruction,
        )
        .unwrap();

        tm.update(next_time).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(
            tm.penalties.white,
            vec![Penalty {
                kind: PenaltyKind::OneMinute,
                player_number: 3,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(21),
                start_instant: time,
                infraction: Infraction::Obstruction,
            }],
        );

        assert_eq!(
            tm.delete_penalty(Color::White, 1,),
            Err(TournamentManagerError::InvalidPenIndex(Color::White, 1))
        );
        assert_eq!(
            tm.delete_penalty(Color::Black, 0),
            Err(TournamentManagerError::InvalidPenIndex(Color::Black, 0))
        );
        assert_eq!(
            tm.delete_penalty(Color::Black, 1),
            Err(TournamentManagerError::InvalidPenIndex(Color::Black, 1))
        );
        tm.delete_penalty(Color::White, 0).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(tm.penalties.white, vec![]);
    }

    #[test]
    fn test_edit_penalty() {
        initialize();
        let start = Instant::now();
        let pen_start_time = start + Duration::from_secs(1);

        let mut tm = TournamentManager::new(Default::default());

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(25));
        tm.start_game_clock(start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            pen_start_time,
            Infraction::OutOfBounds,
        )
        .unwrap();

        let next_time = pen_start_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![Penalty {
                kind: PenaltyKind::OneMinute,
                player_number: 2,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::OutOfBounds,
            }],
        );
        assert_eq!(tm.penalties.white, vec![]);

        let next_time = next_time + Duration::from_secs(1);
        assert_eq!(
            tm.edit_penalty(
                Color::Black,
                1,
                Color::Black,
                2,
                PenaltyKind::TwoMinute,
                Infraction::IllegalAdvancement
            ),
            Err(TournamentManagerError::InvalidPenIndex(Color::Black, 1))
        );
        assert_eq!(
            tm.edit_penalty(
                Color::White,
                0,
                Color::Black,
                2,
                PenaltyKind::TwoMinute,
                Infraction::IllegalAdvancement
            ),
            Err(TournamentManagerError::InvalidPenIndex(Color::White, 0))
        );
        assert_eq!(
            tm.edit_penalty(
                Color::White,
                1,
                Color::Black,
                2,
                PenaltyKind::TwoMinute,
                Infraction::IllegalAdvancement
            ),
            Err(TournamentManagerError::InvalidPenIndex(Color::White, 1))
        );
        tm.edit_penalty(
            Color::Black,
            0,
            Color::Black,
            3,
            PenaltyKind::TwoMinute,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![Penalty {
                kind: PenaltyKind::TwoMinute,
                player_number: 3,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );
        assert_eq!(tm.penalties.white, vec![]);

        let next_time = next_time + Duration::from_secs(1);
        tm.edit_penalty(
            Color::Black,
            0,
            Color::Black,
            4,
            PenaltyKind::FiveMinute,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![Penalty {
                kind: PenaltyKind::FiveMinute,
                player_number: 4,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );
        assert_eq!(tm.penalties.white, vec![]);

        let next_time = next_time + Duration::from_secs(1);
        tm.edit_penalty(
            Color::Black,
            0,
            Color::Black,
            5,
            PenaltyKind::TotalDismissal,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(
            tm.penalties.black,
            vec![Penalty {
                kind: PenaltyKind::TotalDismissal,
                player_number: 5,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );
        assert_eq!(tm.penalties.white, vec![]);

        let next_time = next_time + Duration::from_secs(1);
        tm.edit_penalty(
            Color::Black,
            0,
            Color::White,
            6,
            PenaltyKind::TotalDismissal,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(
            tm.penalties.white,
            vec![Penalty {
                kind: PenaltyKind::TotalDismissal,
                player_number: 6,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );

        let next_time = next_time + Duration::from_secs(1);
        assert_eq!(
            tm.edit_penalty(
                Color::White,
                1,
                Color::White,
                2,
                PenaltyKind::TwoMinute,
                Infraction::Unknown
            ),
            Err(TournamentManagerError::InvalidPenIndex(Color::White, 1))
        );
        assert_eq!(
            tm.edit_penalty(
                Color::Black,
                0,
                Color::Black,
                2,
                PenaltyKind::TwoMinute,
                Infraction::Unknown
            ),
            Err(TournamentManagerError::InvalidPenIndex(Color::Black, 0))
        );
        assert_eq!(
            tm.edit_penalty(
                Color::Black,
                1,
                Color::Black,
                2,
                PenaltyKind::TwoMinute,
                Infraction::Unknown
            ),
            Err(TournamentManagerError::InvalidPenIndex(Color::Black, 1))
        );
        tm.edit_penalty(
            Color::White,
            0,
            Color::White,
            7,
            PenaltyKind::FiveMinute,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(
            tm.penalties.white,
            vec![Penalty {
                kind: PenaltyKind::FiveMinute,
                player_number: 7,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.edit_penalty(
            Color::White,
            0,
            Color::White,
            8,
            PenaltyKind::TwoMinute,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(
            tm.penalties.white,
            vec![Penalty {
                kind: PenaltyKind::TwoMinute,
                player_number: 8,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.edit_penalty(
            Color::White,
            0,
            Color::White,
            10,
            PenaltyKind::OneMinute,
            Infraction::Unknown,
        )
        .unwrap();
        tm.update(next_time).unwrap();
        assert_eq!(tm.penalties.black, vec![]);
        assert_eq!(
            tm.penalties.white,
            vec![Penalty {
                kind: PenaltyKind::OneMinute,
                player_number: 10,
                start_period: GamePeriod::FirstHalf,
                start_time: Duration::from_secs(24),
                start_instant: pen_start_time,
                infraction: Infraction::Unknown,
            }],
        );
    }

    #[test]
    fn test_snapshot_penalty() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(180),
            ..Default::default()
        };

        let start = Instant::now();
        let next_time = start + Duration::from_secs(1);

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(25));
        tm.start_game_clock(start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            next_time,
            Infraction::Unknown,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![PenaltySnapshot {
                    player_number: 2,
                    time: PenaltyTime::Seconds(59),
                    infraction: Infraction::Unknown,
                }],
                white: vec![]
            }
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.start_penalty(
            Color::White,
            3,
            PenaltyKind::OneMinute,
            next_time,
            Infraction::UnsportsmanlikeConduct,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![PenaltySnapshot {
                    player_number: 2,
                    time: PenaltyTime::Seconds(57),
                    infraction: Infraction::Unknown,
                }],
                white: vec![PenaltySnapshot {
                    player_number: 3,
                    time: PenaltyTime::Seconds(59),
                    infraction: Infraction::UnsportsmanlikeConduct,
                }]
            }
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.start_penalty(
            Color::Black,
            4,
            PenaltyKind::TwoMinute,
            next_time,
            Infraction::DelayOfGame,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            5,
            PenaltyKind::TwoMinute,
            next_time,
            Infraction::FalseStart,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(55),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(119),
                        infraction: Infraction::DelayOfGame,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(57),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(119),
                        infraction: Infraction::FalseStart,
                    },
                ]
            }
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.start_penalty(
            Color::Black,
            6,
            PenaltyKind::FiveMinute,
            next_time,
            Infraction::IllegalAdvancement,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            7,
            PenaltyKind::FiveMinute,
            next_time,
            Infraction::IllegallyStoppingThePuck,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(53),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(117),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::Seconds(299),
                        infraction: Infraction::IllegalAdvancement,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(55),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(117),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::Seconds(299),
                        infraction: Infraction::IllegallyStoppingThePuck,
                    },
                ]
            }
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.start_penalty(
            Color::Black,
            8,
            PenaltyKind::TotalDismissal,
            next_time,
            Infraction::IllegalSubstitution,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            9,
            PenaltyKind::TotalDismissal,
            next_time,
            Infraction::Obstruction,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(51),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(115),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::Seconds(297),
                        infraction: Infraction::IllegalAdvancement,
                    },
                    PenaltySnapshot {
                        player_number: 8,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalSubstitution,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(53),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(115),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::Seconds(297),
                        infraction: Infraction::IllegallyStoppingThePuck,
                    },
                    PenaltySnapshot {
                        player_number: 9,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::Obstruction,
                    },
                ]
            }
        );

        // Check 5 seconds after Half Time has started (there were 15s remaining in first half)
        let next_time = next_time + Duration::from_secs(20);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(36),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(100),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::Seconds(282),
                        infraction: Infraction::IllegalAdvancement,
                    },
                    PenaltySnapshot {
                        player_number: 8,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalSubstitution,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(38),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(100),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::Seconds(282),
                        infraction: Infraction::IllegallyStoppingThePuck,
                    },
                    PenaltySnapshot {
                        player_number: 9,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::Obstruction,
                    },
                ]
            }
        );

        // Check 10 seconds after Second Half has started (there were 175s remaining in Half Time)
        let next_time = next_time + Duration::from_secs(185);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(26),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(90),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::Seconds(272),
                        infraction: Infraction::IllegalAdvancement,
                    },
                    PenaltySnapshot {
                        player_number: 8,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalSubstitution,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(28),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(90),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::Seconds(272),
                        infraction: Infraction::IllegallyStoppingThePuck,
                    },
                    PenaltySnapshot {
                        player_number: 9,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::Obstruction,
                    },
                ]
            }
        );

        // Check after the first two penalties have finished
        let next_time = next_time + Duration::from_secs(30);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(60),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::Seconds(242),
                        infraction: Infraction::IllegalAdvancement,
                    },
                    PenaltySnapshot {
                        player_number: 8,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalSubstitution,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(60),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::Seconds(242),
                        infraction: Infraction::IllegallyStoppingThePuck,
                    },
                    PenaltySnapshot {
                        player_number: 9,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::Obstruction,
                    },
                ]
            }
        );

        // Check after all the penalties have finished
        let next_time = next_time + Duration::from_secs(250);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::IllegalAdvancement,
                    },
                    PenaltySnapshot {
                        player_number: 8,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalSubstitution,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::UnsportsmanlikeConduct,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::IllegallyStoppingThePuck,
                    },
                    PenaltySnapshot {
                        player_number: 9,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::Obstruction,
                    },
                ]
            }
        );
    }

    #[test]
    fn test_snapshot_penalty_new_game() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };

        let start = Instant::now();
        let next_time = start + Duration::from_secs(1);

        let mut tm = TournamentManager::new(config);

        tm.scores.black = 1;
        tm.scores.white = 5;
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(25));
        tm.start_game_clock(start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            next_time,
            Infraction::Unknown,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![PenaltySnapshot {
                    player_number: 2,
                    time: PenaltyTime::Seconds(59),
                    infraction: Infraction::Unknown,
                }],
                white: vec![]
            }
        );

        let next_time = next_time + Duration::from_secs(1);
        tm.start_penalty(
            Color::White,
            3,
            PenaltyKind::TwoMinute,
            next_time,
            Infraction::DelayOfGame,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            5,
            PenaltyKind::TotalDismissal,
            next_time,
            Infraction::FalseStart,
        )
        .unwrap();

        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(57),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::FalseStart,
                    }
                ],
                white: vec![PenaltySnapshot {
                    player_number: 3,
                    time: PenaltyTime::Seconds(119),
                    infraction: Infraction::DelayOfGame,
                }]
            }
        );

        // Check after the game has ended
        let next_time = next_time + Duration::from_secs(30);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(snapshot.current_period, GamePeriod::BetweenGames);
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::FalseStart,
                    },
                ],
                white: vec![PenaltySnapshot {
                    player_number: 3,
                    time: PenaltyTime::Seconds(0),
                    infraction: Infraction::DelayOfGame,
                },]
            }
        );
    }

    #[test]
    fn test_snapshot_penalty_before_penalty_start() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(180),
            ..Default::default()
        };

        let tm_start = Instant::now();
        let earlier_time = tm_start + Duration::from_secs(1);
        let pen_start = tm_start + Duration::from_secs(2);

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(25));
        tm.start_game_clock(tm_start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            pen_start,
            Infraction::Unknown,
        )
        .unwrap();

        let snapshot = tm.generate_snapshot(earlier_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![PenaltySnapshot {
                    player_number: 2,
                    time: PenaltyTime::Seconds(61),
                    infraction: Infraction::Unknown,
                }],
                white: vec![]
            }
        );
    }

    #[test]
    fn test_time_edit_limits_penalty_duration() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(180),
            ..Default::default()
        };

        let tm_start = Instant::now();
        let pen_start = tm_start + Duration::from_secs(20);
        let clock_stop = tm_start + Duration::from_secs(30);
        let clock_restart = tm_start + Duration::from_secs(40);
        let check_time = tm_start + Duration::from_secs(50);

        let start_clock_time = Duration::from_secs(180);
        let edited_clock_time = Duration::from_secs(240);

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, start_clock_time);
        tm.start_game_clock(tm_start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            pen_start,
            Infraction::Unknown,
        )
        .unwrap();

        tm.stop_clock(clock_stop).unwrap(); // At this point the game clock reads 150s, the penalty has 50s left
        tm.set_game_clock_time(edited_clock_time).unwrap();
        tm.start_game_clock(clock_restart);

        // The penalty should have 50s left, without the limiting it would have 130s left
        let snapshot = tm.generate_snapshot(check_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![PenaltySnapshot {
                    player_number: 2,
                    time: PenaltyTime::Seconds(50),
                    infraction: Infraction::Unknown,
                }],
                white: vec![]
            }
        );
    }

    #[test]
    fn test_cull_penalties() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            half_time_duration: Duration::from_secs(180),
            ..Default::default()
        };

        let start = Instant::now();
        let next_time = start + Duration::from_secs(1);

        let mut tm = TournamentManager::new(config);

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(71));
        tm.start_game_clock(start);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            next_time,
            Infraction::Unknown,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            3,
            PenaltyKind::OneMinute,
            next_time,
            Infraction::DelayOfGame,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            4,
            PenaltyKind::TwoMinute,
            next_time,
            Infraction::FalseStart,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            5,
            PenaltyKind::TwoMinute,
            next_time,
            Infraction::FreeArm,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            6,
            PenaltyKind::TotalDismissal,
            next_time,
            Infraction::GrabbingTheBarrier,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            7,
            PenaltyKind::TotalDismissal,
            next_time,
            Infraction::IllegalAdvancement,
        )
        .unwrap();

        // Check before culling
        let next_time = next_time + Duration::from_secs(1);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(59),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(119),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::GrabbingTheBarrier,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(59),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(119),
                        infraction: Infraction::FreeArm,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalAdvancement,
                    },
                ]
            }
        );

        // Check during half time (pre-culling)
        let next_time = next_time + Duration::from_secs(75);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 2,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(50),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::GrabbingTheBarrier,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 3,
                        time: PenaltyTime::Seconds(0),
                        infraction: Infraction::DelayOfGame,
                    },
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(50),
                        infraction: Infraction::FreeArm,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalAdvancement,
                    },
                ]
            }
        );

        // Check 6s after half time (post-culling)
        let next_time = next_time + Duration::from_secs(180);
        tm.update(next_time).unwrap();
        let snapshot = tm.generate_snapshot(next_time).unwrap();
        assert_eq!(
            snapshot.penalties,
            BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        player_number: 4,
                        time: PenaltyTime::Seconds(44),
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        player_number: 6,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::GrabbingTheBarrier,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        player_number: 5,
                        time: PenaltyTime::Seconds(44),
                        infraction: Infraction::FreeArm,
                    },
                    PenaltySnapshot {
                        player_number: 7,
                        time: PenaltyTime::TotalDismissal,
                        infraction: Infraction::IllegalAdvancement,
                    },
                ]
            }
        );
    }

    #[test]
    fn test_limit_penalty_list_length() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        };

        let mut tm = TournamentManager::new(config);

        let mut now = Instant::now();

        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(900));
        tm.start_game_clock(now);

        let pen_start = now + Duration::from_secs(30);
        tm.start_penalty(
            Color::Black,
            2,
            PenaltyKind::OneMinute,
            pen_start,
            Infraction::Unknown,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            3,
            PenaltyKind::OneMinute,
            pen_start,
            Infraction::DelayOfGame,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            4,
            PenaltyKind::TwoMinute,
            pen_start,
            Infraction::FalseStart,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            5,
            PenaltyKind::TwoMinute,
            pen_start,
            Infraction::FreeArm,
        )
        .unwrap();
        tm.start_penalty(
            Color::Black,
            6,
            PenaltyKind::TotalDismissal,
            pen_start,
            Infraction::GrabbingTheBarrier,
        )
        .unwrap();
        tm.start_penalty(
            Color::White,
            7,
            PenaltyKind::TotalDismissal,
            pen_start,
            Infraction::IllegalAdvancement,
        )
        .unwrap();

        // Check while all penalties are still running, too many
        now += Duration::from_secs(60);
        assert_eq!(
            tm.limit_pen_list_len(Color::Black, 2, now),
            Err(TMErr::TooManyPenalties(2))
        );
        assert_eq!(
            tm.limit_pen_list_len(Color::White, 2, now),
            Err(TMErr::TooManyPenalties(2))
        );
        assert_eq!(tm.penalties.black.len(), 3);
        assert_eq!(tm.penalties.white.len(), 3);

        // Check while two penalties are still running per color
        now += Duration::from_secs(60);
        assert_eq!(tm.limit_pen_list_len(Color::Black, 2, now), Ok(()));
        assert_eq!(tm.limit_pen_list_len(Color::White, 2, now), Ok(()));
        assert_eq!(tm.penalties.black.len(), 2);
        assert_eq!(tm.penalties.white.len(), 2);

        // Check while one penalty is still running per color
        now += Duration::from_secs(60);
        assert_eq!(tm.limit_pen_list_len(Color::Black, 2, now), Ok(()));
        assert_eq!(tm.limit_pen_list_len(Color::White, 2, now), Ok(()));
        assert_eq!(tm.penalties.black.len(), 2);
        assert_eq!(tm.penalties.white.len(), 2);
    }

    #[test]
    fn test_could_end_game() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start_time = Instant::now();
        let next_time = start_time + Duration::from_secs(1);

        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_nanos(10));
        tm.start_clock(start_time);
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::FirstHalf;
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::HalfTime;
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::SecondHalf;
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.set_scores(BlackWhiteBundle { black: 3, white: 4 }, start_time);
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.config.sudden_death_allowed = true;
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.config.overtime_allowed = true;
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.set_scores(BlackWhiteBundle { black: 4, white: 4 }, start_time);
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::PreOvertime;
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::OvertimeFirstHalf;
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::OvertimeHalfTime;
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::OvertimeSecondHalf;
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.config.sudden_death_allowed = false;
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.set_scores(BlackWhiteBundle { black: 4, white: 5 }, start_time);
        tm.config.sudden_death_allowed = true;
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.stop_clock(start_time).unwrap();
        tm.config.overtime_allowed = false;
        tm.config.sudden_death_allowed = false;
        tm.current_period = GamePeriod::SecondHalf;
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_secs(20),
            },
        )));
        tm.clock_state = ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_nanos(10),
        };
        assert_eq!(Ok(false), tm.could_end_game(next_time));
        tm.clock_state = ClockState::Stopped {
            clock_time: Duration::ZERO,
        };
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.current_period = GamePeriod::FirstHalf;
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_secs(20),
            },
        )));
        tm.clock_state = ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_nanos(10),
        };
        assert_eq!(Ok(false), tm.could_end_game(next_time));
        tm.clock_state = ClockState::Stopped {
            clock_time: Duration::ZERO,
        };
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.stop_clock(start_time).unwrap();
        tm.current_period = GamePeriod::SecondHalf;
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_nanos(10),
            },
        )));
        tm.clock_state = ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_secs(20),
        };
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.stop_clock(start_time).unwrap();
        tm.set_game_clock_time(Duration::ZERO).unwrap();
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_nanos(10),
            },
        )));
        assert_eq!(Ok(true), tm.could_end_game(next_time));

        tm.clock_state = ClockState::CountingUp {
            start_time,
            time_at_start: Duration::ZERO,
        };
        tm.set_scores(BlackWhiteBundle { black: 4, white: 5 }, start_time);
        assert_eq!(Ok(false), tm.could_end_game(next_time));
    }

    // Pins the path where the game clock is stopped and a rugby penalty shot's time HAS
    // elapsed. The assertions above cover the not-yet-elapsed case, which returns early;
    // this one falls past every early return, so it characterises the tail of
    // could_end_game.
    #[test]
    fn test_could_end_game_stopped_clock_with_elapsed_rugby_penalty_shot() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start_time = Instant::now();
        let now = start_time + Duration::from_secs(10);

        // SecondHalf so that check_time_remaining can return true at all.
        tm.current_period = GamePeriod::SecondHalf;
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_secs(5),
            },
        )));

        // Stopped but NOT at zero: the shot's time has elapsed, yet the game cannot end.
        tm.clock_state = ClockState::Stopped {
            clock_time: Duration::from_secs(5),
        };
        assert_eq!(Ok(false), tm.could_end_game(now));

        // Stopped AT zero is the boundary, and returns true from the earlier check.
        tm.clock_state = ClockState::Stopped {
            clock_time: Duration::ZERO,
        };
        assert_eq!(Ok(true), tm.could_end_game(now));
    }

    #[test]
    fn test_timeout_end_would_end_game() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start_time = Instant::now();
        let next_time = start_time + Duration::from_secs(1);

        tm.stop_clock(start_time).unwrap();
        tm.current_period = GamePeriod::SecondHalf;
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_secs(20),
            },
        )));
        tm.clock_state = ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_nanos(10),
        };
        assert_eq!(Ok(true), tm.timeout_end_would_end_game(next_time));
        tm.clock_state = ClockState::Stopped {
            clock_time: Duration::ZERO,
        };
        assert_eq!(Ok(true), tm.timeout_end_would_end_game(next_time));

        tm.current_period = GamePeriod::FirstHalf;
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_secs(20),
            },
        )));
        tm.clock_state = ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_nanos(10),
        };
        assert_eq!(Ok(false), tm.timeout_end_would_end_game(next_time));
        tm.clock_state = ClockState::Stopped {
            clock_time: Duration::ZERO,
        };
        assert_eq!(Ok(false), tm.timeout_end_would_end_game(next_time));

        tm.stop_clock(start_time).unwrap();
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_nanos(10),
            },
        )));
        tm.clock_state = ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_secs(20),
        };
        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.stop_clock(start_time).unwrap();
        tm.current_period = GamePeriod::SecondHalf;
        tm.set_game_clock_time(Duration::ZERO).unwrap();
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time,
                time_remaining_at_start: Duration::from_nanos(10),
            },
        )));
        assert_eq!(Ok(true), tm.could_end_game(next_time));
    }

    #[test]
    fn test_halt_clock() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start_time = Instant::now();
        let next_time = start_time + Duration::from_secs(1);

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_millis(500));
        tm.start_clock(start_time);
        tm.halt_clock(next_time, false).unwrap();
        assert_eq!(
            ClockState::Stopped {
                clock_time: Duration::from_nanos(1)
            },
            tm.clock_state
        );

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_millis(500));
        tm.timeout_state = Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time,
            time_at_start: Duration::ZERO,
        }));
        assert_eq!(
            Err(TMErr::AlreadyInTimeout(TimeoutSnapshot::Ref(1))),
            tm.halt_clock(next_time, false)
        );

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_millis(500));
        tm.timeout_state = Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_secs(20),
        }));
        tm.halt_clock(next_time, false).unwrap();
        assert_eq!(
            ClockState::Stopped {
                clock_time: Duration::from_nanos(1)
            },
            tm.clock_state
        );

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        tm.timeout_state = Some(TimeoutState::RugbyPenaltyShot(ClockState::CountingDown {
            start_time,
            time_remaining_at_start: Duration::from_secs(20),
        }));
        tm.halt_clock(next_time, true).unwrap();
        assert_eq!(
            ClockState::Stopped {
                clock_time: Duration::from_nanos(1)
            },
            tm.clock_state
        );

        tm.timeout_state = None;
        assert_eq!(Err(TMErr::InvalidState), tm.halt_clock(next_time, false));
    }

    /// `clock_is_running()` reports the timeout clock whenever a timeout exists;
    /// `game_clock_running()` must report the game clock alone.
    #[test]
    fn game_clock_running_ignores_timeout_clock() {
        initialize();
        let mut tm = TournamentManager::new(behind_test_config());
        let start = Instant::now();
        tm.start_clock(start);
        tm.start_play_now(start).unwrap();
        assert!(tm.game_clock_running());

        // A ref timeout started while play runs stops the game clock and runs
        // the timeout clock instead.
        tm.start_ref_timeout(start + Duration::from_secs(5))
            .unwrap();
        assert!(tm.clock_is_running(), "the timeout clock is running");
        assert!(!tm.game_clock_running(), "the game clock is not");
    }

    /// The score-confirmation pause holds the game clock, so it must never be
    /// reported as running while that pause is open.
    #[test]
    fn game_clock_running_false_during_score_confirmation() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let game_end = start + Duration::from_secs(30);
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        assert!(tm.game_clock_running());

        tm.pause_for_confirm(game_end).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert!(!tm.game_clock_running());

        // Even if the game clock state were running, an open confirmation
        // pause still means the game clock is held.
        tm.clock_state = ClockState::CountingDown {
            start_time: game_end,
            time_remaining_at_start: Duration::from_secs(10),
        };
        assert!(tm.clock_state.is_running());
        assert!(!tm.game_clock_running());
    }

    #[test]
    fn test_pause_score_confirm_with_ot_and_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_1_end = game_end + Duration::from_secs(4);

        // Coming out of second half, with overtime and sd, pause_duration should be 4
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(4));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(3);
        let after_end = game_end + Duration::from_secs(5);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_1_end).unwrap();

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());
    }

    #[test]
    fn test_finals_template_yields_empty_next_update_time() {
        initialize();
        // A FINALS-style timing rule: overtime enabled, but the pre-overtime
        // break is zero. This is the degenerate config that crashed the refbox.
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_overtime_break: Duration::ZERO,
            pre_sudden_death_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(180),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let game_end = start + Duration::from_secs(30);

        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(true), tm.could_end_game(game_end));
        tm.pause_for_confirm(game_end).unwrap();

        // Confirm pause is zero-length: min(pre_overtime_break, minimum_break)/2 == 0.
        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::ZERO);

        // One tick after the pause begins, the remaining-pause computation
        // underflows, so there is no concrete next-update instant. The app must
        // tolerate this empty value instead of unwrapping it.
        let after = game_end + Duration::from_millis(1);
        assert_eq!(tm.next_update_time(after), None);
    }

    /// A finals timing rule as it must now be authored: sudden death decides a
    /// tie, so overtime is switched OFF by its own flag and every duration
    /// carries a real number whether or not it is used.
    ///
    /// It used to be a copy of the portal rule that crashed the app — overtime
    /// "allowed" with every overtime period zero-length — which the engine
    /// absorbed by quietly switching overtime off. That shape is now refused at
    /// authoring time, so the engine adopts a timing rule exactly as sent.
    fn finals_timing_rule() -> TimingRule {
        TimingRule {
            name: "FINALS".to_string(),
            team_timeout_count: 1,
            team_timeouts_counted_per_half: true,
            overtime_allowed: false,
            sudden_death_allowed: true,
            single_period: false,
            last_2_min_stop_time: false,
            half_play_duration: Duration::from_secs(600),
            half_time_duration: Duration::from_secs(120),
            team_timeout_duration: Duration::from_secs(60),
            ot_half_play_duration: Duration::from_secs(300),
            ot_half_time_duration: Duration::from_secs(60),
            pre_overtime_break: Duration::from_secs(180),
            pre_sudden_death_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(180),
            game_block: None,
            sudden_death_max_duration: None,
        }
    }

    #[test]
    fn test_finals_next_game_adopts_the_rule_as_sent() {
        // The actual production path: a FINALS rule arrives as the next game and
        // is adopted via apply_next_game_start. The flags are taken exactly as
        // authored — nothing infers them from a duration.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(60));
        tm.set_next_game(NextGameInfo {
            number: "53".to_string(),
            timing: Some(finals_timing_rule()),
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::minutes(30)),
        });
        tm.apply_next_game_start(Instant::now()).unwrap();
        assert!(!tm.config.overtime_allowed);
        assert!(tm.config.sudden_death_allowed);
    }

    #[test]
    fn test_finals_nonzero_pause_and_tie_to_sudden_death() {
        initialize();
        let config: GameConfig = finals_timing_rule().into();
        assert!(!config.overtime_allowed);
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let game_end = start + Duration::from_secs(600); // half_play_duration
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(600));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start); // tie

        assert_eq!(Ok(true), tm.could_end_game(game_end));
        tm.pause_for_confirm(game_end).unwrap();

        // No longer a zero-length pause: derived from sudden-death / break timing.
        let pause_dur = tm
            .time_pause_confirmation
            .as_ref()
            .unwrap()
            .duration_of_pause;
        assert!(pause_dur > Duration::ZERO);
        // The clock now has a concrete next-update instant (crash condition gone).
        assert!(
            tm.next_update_time(game_end + Duration::from_millis(1))
                .is_some()
        );

        // A tie ends in sudden death, not zero-length overtime.
        tm.end_confirm_pause(game_end + pause_dur).unwrap();
        assert_eq!(tm.current_period, GamePeriod::PreSuddenDeath);
    }

    #[test]
    fn test_pause_score_confirm_with_only_sd_score_changed_to_tie() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_2_end = game_end + Duration::from_secs(6);

        // No overtime, only sd allowed, pause_duration should be 6
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(6));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(5);
        let after_end = game_end + Duration::from_secs(7);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        tm.end_confirm_pause(pause_2_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::PreSuddenDeath);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_pause_score_confirm_no_ot_and_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_3_end = game_end + Duration::from_secs(10);

        // No overtime or sd, pause_duration should be 10
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(10));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(9);
        let after_end = game_end + Duration::from_secs(11);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_3_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_pause_score_confirm_with_ot_and_sd_btwn_games_shortest() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(4),
            post_game_duration: Duration::from_secs(4),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_4_end = game_end + Duration::from_secs(2);

        // With OT and SD, between games is shortest period, pause_duration should be 2
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(2));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(1);
        let after_end = game_end + Duration::from_secs(3);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_4_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_pause_score_confirm_from_ot_with_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            ot_half_play_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_ot_end = start + Duration::from_secs(29);
        let ot_end = start + Duration::from_secs(30);
        let pause_5_end = ot_end + Duration::from_secs(6);

        // Coming out of OT, pause should be 6
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeSecondHalf, Duration::from_secs(30));
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_ot_end));
        assert_eq!(Ok(true), tm.could_end_game(ot_end));

        tm.pause_for_confirm(ot_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(6));
        assert_eq!(confirm.pause_began, ot_end);

        let before_end = ot_end + Duration::from_secs(5);
        let after_end = ot_end + Duration::from_secs(7);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_5_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_pause_score_confirm_from_ot_no_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: false,
            pre_overtime_break: Duration::from_secs(8),
            ot_half_play_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_ot_end = start + Duration::from_secs(29);
        let ot_end = start + Duration::from_secs(30);
        let pause_6_end = ot_end + Duration::from_secs(10);

        // Coming out of OT, pause should be 10
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeSecondHalf, Duration::from_secs(30));
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 1, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_ot_end));
        assert_eq!(Ok(true), tm.could_end_game(ot_end));

        tm.pause_for_confirm(ot_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(10));
        assert_eq!(confirm.pause_began, ot_end);

        let before_end = ot_end + Duration::from_secs(9);
        let after_end = ot_end + Duration::from_secs(11);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_6_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_pause_score_confirm_from_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_overtime_break: Duration::from_secs(8),
            ot_half_play_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let next_time = start + Duration::from_secs(1);
        let pause_7_end = next_time + Duration::from_secs(10);

        // Coming out of SD, pause should be 10
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_micros(10));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());

        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.pause_for_confirm(next_time).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(10));
        assert_eq!(confirm.pause_began, next_time);

        let before_end = next_time + Duration::from_secs(9);
        let after_end = next_time + Duration::from_secs(11);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, start);

        tm.end_confirm_pause(pause_7_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    // ── Deciding sudden-death goal (2026-08-28) ───────────────────────────────
    // A goal that ends sudden death must reach the engine when it is SCORED, not when the
    // operator confirms it. Before this fix the three score handlers in app/mod.rs held the
    // new score in UI state; the background clock task that resolves the confirmation window
    // cannot see UI state, so a window that expired untouched discarded the goal and
    // end_confirm_pause's SuddenDeath arm kept the period at SuddenDeath forever.

    /// Shared setup: sudden death, tied 1-1, clock counting up from 30 s, window = 10 s.
    fn sd_tied_at_30s() -> (TournamentManager, Instant, Instant) {
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20), // → confirm window = 20/2 = 10 s
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        tm.start_game_clock(start);

        (tm, start, now)
    }

    #[test]
    fn test_deciding_goal_is_recorded_without_ending_the_game() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        tm.add_deciding_goal(Color::Black, 7, now).unwrap();

        // The score reaches the engine straight away and the window is open...
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert!(tm.in_score_confirm_pause());
        // ...but the game has NOT ended. Ending it is the window's job, either route.
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
    }

    /// The reported bug. The operator scores the deciding goal and never taps CORRECT; only the
    /// clock updater's `end_confirm_pause` runs. That must end the game exactly as CORRECT does.
    #[test]
    fn test_deciding_goal_ends_game_when_window_expires_untouched() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        tm.add_deciding_goal(Color::Black, 7, now).unwrap();

        let before_end = now + Duration::from_secs(9);
        let after_end = now + Duration::from_secs(11);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        // No operator input at all.
        tm.end_confirm_pause(after_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert!(!tm.in_score_confirm_pause());
    }

    /// Guards the "read the clock BEFORE arming the window" half of `add_deciding_goal`:
    /// `pause_for_confirm` freezes `clock_state` at 10 ms, so recording the goal afterwards
    /// would stamp it 0.01 s into sudden death instead of its real reading.
    #[test]
    fn test_deciding_goal_records_scorer_and_real_clock_reading() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        // The sudden-death clock was 30 s and has run 1 s, so the goal is 31 s into sudden death.
        tm.add_deciding_goal(Color::Black, 7, now).unwrap();

        let goals = tm.current_game_stats.goals();
        assert_eq!(goals.len(), 1, "the deciding goal was not recorded");
        let (cap_number, side, period, period_time) = &goals[0];
        assert_eq!(*cap_number, 7, "the scorer's cap number was dropped");
        assert_eq!(side.as_str(), "dark");
        assert_eq!(*period, GamePeriod::SuddenDeath);
        assert!(
            (*period_time - 31.0).abs() < 0.001,
            "expected the real sudden-death reading of 31 s, got {period_time} \
             (0.01 means the frozen confirm-window clock was recorded)"
        );
    }

    /// A deciding goal scored while the operator has STOPPED the game clock is still recorded in
    /// full — that is the half of this fix that matters there.
    ///
    /// What deliberately does NOT happen is the window resolving itself: the clock updater
    /// schedules no wake-ups while the clock is stopped (`next_updater_wake` returns `None`, and
    /// `app::updater_wake_tests::stopped_clock_has_no_scheduled_wake` locks that), so the window
    /// waits for the operator. Stopping the clock is a deliberate act by the operator and the app
    /// does not override it by ending the game during a stoppage — a tournament-organiser ruling,
    /// 2026-08-28, not an oversight. See the golden scenario
    /// `sudden_death_score_stopped_clock_waits` for the same rule at trace level.
    #[test]
    fn test_deciding_goal_with_clock_stopped_is_recorded_and_waits() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        // Sudden death, tied, and the operator has NOT started the clock.
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        assert!(!tm.clock_is_running());

        tm.add_deciding_goal(Color::Black, 7, now).unwrap();

        // Recorded in full, window open, game not ended.
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert_eq!(tm.current_game_stats.goals().len(), 1);
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);

        // The "waits" half. Time passes well beyond the 10 s window, so it is ripe, and `update`
        // — the plain engine tick — leaves it alone.
        //
        // Be precise about what that does and does not prove: `update` cannot resolve a confirm
        // pause in ANY clock state, because its `end_confirm_pause` call sits behind
        // `else if let ClockState::CountingUp { .. }` while `pause_for_confirm` always parks the
        // clock at `Stopped { 10 ms }`. So this says nothing on its own about stoppages.
        // `test_stopped_clock_ruling_rests_on_the_updater_never_waking` below pins where the
        // ruling is actually enforced.
        let past_window = now + Duration::from_secs(30);
        assert!(tm.pause_has_ended(past_window));
        tm.update(past_window).unwrap();
        assert_eq!(
            tm.current_period,
            GamePeriod::SuddenDeath,
            "a plain engine tick resolved the confirm window"
        );
        assert!(
            tm.in_score_confirm_pause(),
            "a plain engine tick resolved the confirm window"
        );
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });

        // The operator's confirm still ends it whenever they get to it.
        tm.end_confirm_pause(past_window).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
    }

    /// Where the stopped-clock ruling is ACTUALLY enforced — and it is not in the engine.
    ///
    /// The organiser ruled that a deliberate clock stoppage must not be overridden by the app
    /// ending the game (2026-08-28). It is tempting to read that as an engine rule. It is not: the
    /// engine's real tick seam, `updater_tick`, resolves any ripe confirm window with no reference
    /// to clock state at all, as this test shows by calling it. The ruling holds only because the
    /// app never *calls* it during a stoppage — `next_updater_wake` returns `None` while the
    /// clock-running latch is false, locked by
    /// `app::updater_wake_tests::stopped_clock_has_no_scheduled_wake`.
    ///
    /// This is written as a characterisation test on purpose. If someone later makes the engine
    /// itself refuse during a stoppage — a reasonable thing to want — this test fails, and that
    /// failure is the prompt to move the ruling's documentation with it rather than leaving two
    /// half-guards. It also states plainly, for the next reader, that anything else which wakes
    /// the updater while a window is ripe will end the game mid-stoppage.
    #[test]
    fn test_stopped_clock_ruling_rests_on_the_updater_never_waking() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        assert!(!tm.clock_is_running());

        tm.add_deciding_goal(Color::Black, 7, now).unwrap();
        assert!(tm.in_score_confirm_pause());

        // The clock is STOPPED and the window is ripe. The engine does not care.
        let past_window = now + Duration::from_secs(30);
        assert!(tm.pause_has_ended(past_window));
        tm.updater_tick(past_window).unwrap();

        assert_eq!(
            tm.current_period,
            GamePeriod::BetweenGames,
            "updater_tick grew a clock-state condition — the engine now guards the stoppage \
             itself, so the ruling's enforcement point has moved and the comments that say it \
             lives in next_updater_wake must be updated"
        );
        assert!(!tm.in_score_confirm_pause());
    }

    /// Committing the goal at scoring time made the operation non-idempotent, where the old
    /// hold-it-in-the-UI code was safe to run twice. `Message::AddNewScore`'s sudden-death branch
    /// has no `app_state` guard (unlike the keypad and score-edit routes, which destructure it),
    /// so a touchscreen bounce delivering it twice before the view rebuilds reached the engine
    /// twice. Found by code review, 2026-09-15.
    #[test]
    fn test_repeat_deciding_goal_does_not_score_twice() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        tm.add_deciding_goal(Color::Black, 7, now).unwrap();
        tm.add_deciding_goal(Color::Black, 7, now).unwrap();

        assert_eq!(
            tm.get_scores(),
            BlackWhiteBundle { black: 2, white: 1 },
            "a repeat delivery scored a second goal"
        );
        let goals = tm.current_game_stats.goals();
        assert_eq!(goals.len(), 1, "a repeat delivery recorded a phantom goal");
        assert!(
            (goals[0].3 - 31.0).abs() < 0.001,
            "expected the real sudden-death reading of 31 s, got {} — re-arming the window \
             recomputes it from the frozen 10 ms clock",
            goals[0].3
        );
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);

        // The window still ends the game once, on the real score.
        tm.end_confirm_pause(now + Duration::from_secs(11)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
    }

    /// `set_deciding_scores` is named for a score that ends sudden death, but nothing stopped a
    /// TIED score going through it. That armed a window which decides nothing, while freezing the
    /// sudden-death clock at 10 ms — the game would sit stopped with a wrong clock. Guarded on the
    /// operation rather than the call site. Found by code review, 2026-09-15.
    #[test]
    fn test_tied_deciding_score_does_not_open_a_window() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        tm.set_deciding_scores(BlackWhiteBundle { black: 2, white: 2 }, now)
            .unwrap();

        assert_eq!(
            tm.get_scores(),
            BlackWhiteBundle { black: 2, white: 2 },
            "the operator's edit must still be applied"
        );
        assert!(
            !tm.in_score_confirm_pause(),
            "a tie decides nothing, so no confirmation window should open"
        );
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert!(
            tm.clock_is_running(),
            "the sudden-death clock must not be frozen behind a pointless window"
        );
    }

    /// The score-edit route into the window has the same defect and the same fix. An edit is the
    /// operator stating a score, not scoring one, so no goal is recorded for it.
    #[test]
    fn test_deciding_score_edit_is_recorded_without_ending_the_game() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        tm.set_deciding_scores(BlackWhiteBundle { black: 3, white: 1 }, now)
            .unwrap();

        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 3, white: 1 });
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert!(
            tm.current_game_stats.goals().is_empty(),
            "an edited score must not fabricate a goal"
        );

        tm.end_confirm_pause(now + Duration::from_secs(11)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
    }

    /// Acceptance criterion 4, and the one arm of `end_confirm_pause` whose meaning this branch
    /// inverted. `SuddenDeath` -> `SuddenDeath` used to be the BUG's resting state: every
    /// unattended window landed there, because the engine still held a tie. Now it is reached only
    /// deliberately — the operator taps INCORRECT, puts the score back to the tie, and play
    /// continues. Nothing tested that arm before or after, in either role.
    ///
    /// What matters is WHERE play resumes. The window parks the clock at 10 ms, and only
    /// `sd_clock_at_pause` carries the real sudden-death reading across it; lose that and a
    /// restored tie silently restarts sudden death from zero, handing both teams back the time
    /// they had already played. Found by code review, 2026-09-15.
    #[test]
    fn test_restoring_a_tie_resumes_sudden_death_where_it_left_off() {
        initialize();
        let (mut tm, _start, now) = sd_tied_at_30s();

        // The deciding goal is scored 31 s into sudden death, opening the window.
        tm.add_deciding_goal(Color::Black, 7, now).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });

        // The operator taps INCORRECT, restores the tie, and confirms 4 s later.
        let corrected = now + Duration::from_secs(4);
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, corrected);
        tm.end_confirm_pause(corrected).unwrap();

        // Play continues in sudden death — the game is NOT over.
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert!(!tm.in_score_confirm_pause());
        assert!(
            tm.clock_is_running(),
            "play did not resume after the tie was restored"
        );

        // And it resumes where sudden death had got to, not from zero.
        assert_eq!(
            tm.game_clock_time(corrected).unwrap(),
            Duration::from_secs(31),
            "sudden death restarted its clock instead of resuming at the reading it had when \
             the goal was scored"
        );
    }

    /// The window parks an unlimited sudden death's clock at 10 ms. Judged against that, a goal
    /// more than 15 s in read as old, and its scorer left the stream the moment it was scored.
    #[test]
    fn the_deciding_scorer_shows_until_the_window_closes() {
        initialize();
        for secs_in in [10, 80] {
            let (mut tm, _, _) = sd_tied_at_30s();
            let start = Instant::now();
            tm.stop_game_clock(start).unwrap();
            tm.set_period_and_game_clock_time(
                GamePeriod::SuddenDeath,
                Duration::from_secs(secs_in),
            );
            tm.start_game_clock(start);

            let goal_at = start + Duration::from_millis(100);
            tm.add_deciding_goal(Color::Black, 7, goal_at).unwrap();
            for t in [goal_at, goal_at + Duration::from_secs(9)] {
                let live = tm.live_details(t).unwrap().recent_goal;
                assert_eq!(
                    live.map(|(color, cap, _)| (color, cap)),
                    Some((Color::Black, 7)),
                    "live updates, goal {secs_in} s in"
                );
                assert_eq!(
                    tm.generate_snapshot(t).unwrap().recent_goal,
                    Some((Color::Black, 7)),
                    "stream, goal {secs_in} s in"
                );
            }

            let closed = goal_at + Duration::from_secs(11);
            tm.end_confirm_pause(closed).unwrap();
            assert_eq!(tm.current_period, GamePeriod::BetweenGames);
            assert_eq!(tm.generate_snapshot(closed).unwrap().recent_goal, None);
        }
    }

    // A deciding goal that the operator disallows by restoring the tie must not stay on the
    // overlay. The recent-goal expiry test assumes a clock counting DOWN, so on sudden death's
    // up-counting clock it never fires, and only a period change would clear the flag. Found by
    // code review, 2026-10-12.
    #[test]
    fn test_restoring_a_tie_clears_the_disallowed_scorer() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let now = start + Duration::from_secs(1);
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(10));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        tm.start_game_clock(start);

        tm.add_deciding_goal(Color::Black, 7, now).unwrap();
        assert_eq!(
            tm.generate_snapshot(now).unwrap().recent_goal,
            Some((Color::Black, 7)),
            "the scorer should show while the goal is awaiting confirmation"
        );

        let corrected = now + Duration::from_secs(4);
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, corrected);
        tm.end_confirm_pause(corrected).unwrap();
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);

        let later = corrected + Duration::from_secs(60);
        assert_eq!(
            tm.generate_snapshot(later).unwrap().recent_goal,
            None,
            "a disallowed deciding goal is still credited on the overlay a minute later"
        );
    }

    // R2 (ruling 6.10 / edit 7.4): scoring or editing a deciding sudden-death goal while the
    // game clock is stopped or a timeout is active must NOT crash — it must open the sudden-death
    // confirm window, then end the game cleanly on confirm. These tests drive the engine
    // primitives directly rather than via `add_deciding_goal`, which is what the app now calls;
    // they are kept in that form because what they guard is `pause_for_confirm` surviving a
    // stopped clock / active timeout, and driving it directly is the sharper test of that.
    #[test]
    fn test_sd_score_confirm_with_clock_stopped_does_not_crash() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        // In sudden death with the game clock STOPPED (operator stopped it).
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        assert!(!tm.clock_is_running());

        // Scoring must open the confirm window rather than panic.
        tm.pause_for_confirm(now).unwrap();
        assert!(tm.in_score_confirm_pause());

        // Setting the deciding score inside the window does not end the game; confirming does.
        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, now);
        tm.end_confirm_pause(now + Duration::from_secs(1)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert!(!tm.in_score_confirm_pause());
    }

    #[test]
    fn test_sd_score_confirm_during_ref_timeout_does_not_crash() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        // In sudden death with a referee timeout active (game clock frozen).
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        tm.set_timeout_state(Some(TimeoutState::Ref(ClockState::CountingUp {
            start_time: start,
            time_at_start: Duration::ZERO,
        })));

        // Scoring must open the confirm window and end the deciding timeout, not panic.
        tm.pause_for_confirm(now).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert!(tm.timeout_state.is_none());

        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, now);
        tm.end_confirm_pause(now + Duration::from_secs(1)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert!(!tm.in_score_confirm_pause());
    }

    #[test]
    fn test_sd_score_confirm_during_penalty_shot_does_not_crash() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        // In sudden death with a penalty shot active (game clock frozen).
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        tm.set_timeout_state(Some(TimeoutState::PenaltyShot(ClockState::Stopped {
            clock_time: Duration::ZERO,
        })));

        tm.pause_for_confirm(now).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert!(tm.timeout_state.is_none());

        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, now);
        tm.end_confirm_pause(now + Duration::from_secs(1)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert!(!tm.in_score_confirm_pause());
    }

    // R6 (ruling 3.37 = 7.11): ending a game-ending rugby penalty shot then confirming the score
    // must end the game cleanly. Previously the confirm path armed no pause, so end_confirm_pause
    // returned NotPaused and the app panicked.
    #[test]
    fn test_game_ending_rugby_penalty_shot_confirm_ends_game() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let now = start + Duration::from_secs(1);

        // Second half ran out (clock at zero) with a rugby penalty shot still running, decisive
        // score: ending the timeout would end the game.
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, start);
        tm.set_timeout_state(Some(TimeoutState::RugbyPenaltyShot(
            ClockState::CountingDown {
                start_time: start,
                time_remaining_at_start: Duration::from_secs(20),
            },
        )));
        assert!(tm.timeout_end_would_end_game(now).unwrap());

        // Operator ends the game-ending timeout; the confirm screen is then shown.
        tm.end_game_ending_timeout(now).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert!(tm.timeout_state.is_none());

        // Confirming ends the game cleanly (no NotPaused panic).
        tm.set_scores(BlackWhiteBundle { black: 2, white: 1 }, now);
        tm.end_confirm_pause(now + Duration::from_secs(1)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 2, white: 1 });
        assert!(!tm.in_score_confirm_pause());
    }

    #[test]
    fn test_tied_pause_score_confirm_with_ot_and_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_8_end = game_end + Duration::from_secs(4);

        // Coming out of second half, with overtime and sd, pause_duration should be 4
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(4));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(3);
        let after_end = game_end + Duration::from_secs(5);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_8_end).unwrap();

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);

        assert_eq!(tm.current_period, GamePeriod::PreOvertime);
        assert!(tm.clock_is_running());
    }

    #[test]
    fn test_tied_pause_score_confirm_with_only_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_9_end = game_end + Duration::from_secs(6);

        // No overtime, only sd allowed, pause_duration should be 6
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(6));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(5);
        let after_end = game_end + Duration::from_secs(7);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_9_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::PreSuddenDeath);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_tied_pause_score_confirm_no_ot_and_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: false,
            sudden_death_allowed: false,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_10_end = game_end + Duration::from_secs(10);

        // No overtime or sd, pause_duration should be 10
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(10));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(9);
        let after_end = game_end + Duration::from_secs(11);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_10_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    // End of OT with SD
    #[test]
    fn test_tied_pause_score_confirm_from_ot_to_sd() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let pause_11_end = game_end + Duration::from_secs(6);

        // Overtime into SD, pause_duration should be 6
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeSecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(6));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(5);
        let after_end = game_end + Duration::from_secs(7);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.end_confirm_pause(pause_11_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::PreSuddenDeath);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_tied_pause_score_confirm_from_game_to_ot_changed_to_not_tied() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let mid_pause = game_end + Duration::from_secs(2);

        // Game into Overtime, pause_duration should be 4
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(4));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(3);
        let after_end = game_end + Duration::from_secs(5);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.set_scores(BlackWhiteBundle { black: 2, white: 3 }, mid_pause);

        assert_eq!(tm.current_period, GamePeriod::SecondHalf);

        tm.end_confirm_pause(mid_pause).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_tied_pause_score_confirm_from_ot_to_sd_changed_to_not_tied() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_sudden_death_duration: Duration::from_secs(12),
            pre_overtime_break: Duration::from_secs(8),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let pre_game_end = start + Duration::from_secs(29);
        let game_end = start + Duration::from_secs(30);
        let mid_pause = game_end + Duration::from_secs(3);
        let pause_13_end = game_end + Duration::from_secs(6);

        // Overtime into SD, pause_duration should be 6
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeSecondHalf, Duration::from_secs(30));
        tm.set_game_start(start);
        assert!(!tm.clock_is_running());
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());
        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, start);

        assert_eq!(Ok(false), tm.could_end_game(pre_game_end));
        assert_eq!(Ok(true), tm.could_end_game(game_end));

        tm.pause_for_confirm(game_end).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(6));
        assert_eq!(confirm.pause_began, game_end);

        let before_end = game_end + Duration::from_secs(5);
        let after_end = game_end + Duration::from_secs(7);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.set_scores(BlackWhiteBundle { black: 2, white: 3 }, mid_pause);

        tm.end_confirm_pause(pause_13_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_pause_score_confirm_from_sd_changed_back_to_tie_in_pause() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_overtime_break: Duration::from_secs(8),
            ot_half_play_duration: Duration::from_secs(60),
            minimum_break: Duration::from_secs(20),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let next_time = start + Duration::from_secs(1);
        let mid_pause = next_time + Duration::from_secs(5);
        let pause_14_end = next_time + Duration::from_secs(10);

        // Coming out of SD, pause should be 10
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_secs(30));
        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, start);
        tm.start_game_clock(start);
        assert!(tm.clock_is_running());

        assert_eq!(Ok(false), tm.could_end_game(next_time));

        tm.pause_for_confirm(next_time).unwrap();

        assert!(tm.in_score_confirm_pause());

        let confirm = tm.time_pause_confirmation.as_ref().unwrap();
        assert_eq!(confirm.duration_of_pause, Duration::from_secs(10));
        assert_eq!(confirm.pause_began, next_time);

        let before_end = next_time + Duration::from_secs(9);
        let after_end = next_time + Duration::from_secs(11);
        assert!(!tm.pause_has_ended(before_end));
        assert!(tm.pause_has_ended(after_end));

        tm.set_scores(BlackWhiteBundle { black: 1, white: 1 }, mid_pause);

        tm.end_confirm_pause(pause_14_end).unwrap();

        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        let clock_time = Duration::from_secs(31);
        assert_eq!(tm.game_clock_time(pause_14_end), Some(clock_time));
        assert!(tm.clock_is_running());

        assert!(!tm.in_score_confirm_pause());
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_end_confirm_pause_recovers_gracefully_from_unexpected_period() {
        // Regression test for the confirm-score timing fix (commit 0d895ca).
        //
        // Before the fix in app/mod.rs Message::ConfirmScores, the confirm-pause
        // state was left dangling: start_clock advanced the period to BetweenGames
        // while time_pause_confirmation remained Some. ~90 seconds later, the
        // async "pause over?" loop in app/mod.rs called end_confirm_pause from
        // GamePeriod::BetweenGames - a case the function's match did not cover.
        // The unreachable!() branch panicked, poisoning the tm mutex and making
        // the refbox unusable until restart.
        //
        // The defensive fix (B1.2 in the audit) replaces unreachable!() with a
        // warn + graceful state-clear. This test constructs the regression
        // precondition (BetweenGames + stale pause) and calls end_confirm_pause
        // directly, mirroring what the async loop does. Pre-fix this panicked;
        // post-fix it returns Ok and clears the stale state.
        initialize();
        let config = GameConfig::default();
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();

        // Broken precondition: period has advanced to BetweenGames while a
        // confirm-pause is still pending.
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(60));
        tm.time_pause_confirmation = Some(ConfirmPause {
            pause_began: start,
            duration_of_pause: Duration::from_secs(5),
            clock_time: Duration::ZERO,
        });

        // Pre-fix: unreachable!() panic. Post-fix (B1.2): warn + Ok.
        tm.end_confirm_pause(start + Duration::from_secs(10))
            .unwrap();

        // Recovery must clear the stale pause state.
        assert_eq!(tm.time_pause_confirmation, None);
    }

    #[test]
    fn test_clear_portal_next_game_leaves_clock_untouched() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        tm.start_clock(now);
        tm.start_play_now(now).unwrap(); // FirstHalf, clock running, next_scheduled_start set
        tm.set_next_game(NextGameInfo {
            number: "5".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc()),
        });
        let before = tm.clock_state.clone();

        tm.clear_portal_next_game();

        assert!(tm.next_game.is_none(), "next_game should be cleared");
        assert_eq!(tm.next_scheduled_start, None, "grid slot should be cleared");
        assert_eq!(tm.clock_state, before, "clock must not change");
    }

    #[test]
    fn test_reset_to_manual_break_sets_nominal_break_and_clears_schedule() {
        initialize();
        let config = GameConfig {
            nominal_break: Duration::from_secs(180),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        // Load portal-style next-game info and a grid slot, as if a schedule were active.
        tm.set_next_game(NextGameInfo {
            number: "5".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc()),
        });
        tm.set_game_start(Instant::now()); // test helper sets next_scheduled_start = Some(..)
        // Simulate a leftover portal game number (e.g. game 5 was running).
        tm.set_game_number("5");

        let now = Instant::now();
        tm.reset_to_manual_break(now);

        assert!(tm.next_game.is_none(), "next_game should be cleared");
        assert_eq!(tm.next_scheduled_start, None, "grid slot should be cleared");
        assert_eq!(
            tm.game_number, "0",
            "game number should reset to the fresh-launch default"
        );
        assert!(
            tm.clock_is_running(),
            "the break clock should be running (counting down) like a fresh launch",
        );
        assert_eq!(
            tm.game_clock_time(now),
            Some(Duration::from_secs(180)),
            "the break clock should start at the nominal break",
        );
        assert_eq!(
            tm.game_clock_time(now + Duration::from_secs(10)),
            Some(Duration::from_secs(170)),
            "the break clock should count down",
        );
    }

    /// Regression test for the switch-to-manual path out of a finished court.
    ///
    /// The operator's escape from "this court has no more games" is to turn the
    /// site off. That path resets the engine to a manual break — which must
    /// actually start counting down. While the engine still believes a schedule
    /// owns it, `start_clock` refuses (there is no next game a schedule has
    /// named), so the break would sit frozen and START NOW would stay greyed:
    /// the very trap the operator switched the portal off to escape.
    #[test]
    fn test_reset_to_manual_break_starts_the_break_when_schedule_linked() {
        initialize();
        let config = GameConfig {
            nominal_break: Duration::from_secs(180),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        // The state a court that has played its last game is left in: linked to a
        // site's schedule, with no next game named and the break clock stopped.
        tm.set_schedule_linked(true);
        tm.set_game_number("5");
        assert!(
            tm.next_game_number().is_empty(),
            "fixture check: a schedule-linked engine with no next game names none",
        );

        let now = Instant::now();
        tm.reset_to_manual_break(now);

        assert!(
            tm.clock_is_running(),
            "the break clock should be running (counting down) even when the engine was schedule-linked",
        );
        assert_eq!(
            tm.game_clock_time(now),
            Some(Duration::from_secs(180)),
            "the break clock should start at the nominal break",
        );
        assert_eq!(
            tm.game_clock_time(now + Duration::from_secs(10)),
            Some(Duration::from_secs(170)),
            "the break clock should count down",
        );
        assert_eq!(
            tm.next_game_number(),
            "1",
            "manual numbering should resume from the fresh-launch default",
        );
    }

    #[test]
    fn test_kept_game_break_falls_back_to_nominal_after_clear() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            nominal_break: Duration::from_secs(30),
            minimum_break: Duration::from_secs(2),
            game_block: Duration::from_secs(40),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let now = Instant::now();
        tm.start_clock(now);
        tm.start_play_now(now).unwrap(); // next_scheduled_start = now + 40 (grid)
        tm.clear_portal_next_game(); // operator switched to manual, kept the running game
        tm.stop_clock(now).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        tm.end_game(now);

        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        // No leftover grid/portal time: the break falls back to the nominal break (30s), not 40s.
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(30)));
    }

    #[test]
    fn no_next_game_reports_a_blank_number() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("9");

        // Default: the old arithmetic guess.
        assert_eq!(tm.next_game_number(), "10");

        tm.set_no_next_game();
        // Blank, never "10" — on a two-court event game 10 belongs to the other court.
        assert_eq!(tm.next_game_number(), "");
    }

    #[test]
    fn the_first_game_of_a_session_is_game_one_whatever_the_court_count() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());

        tm.set_game_number_step(3);

        // "0" is the no-game-played-yet marker every session starts on. On any
        // court the first game of the day is game 1 -- never game 3, which is
        // the last court's number.
        assert_eq!(tm.next_game_number(), "1");
    }

    #[test]
    fn next_game_number_steps_by_the_court_count() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("1");

        tm.set_game_number_step(2);

        // Two courts: this box runs the odd-numbered games, the other box the even.
        assert_eq!(tm.next_game_number(), "3");
    }

    #[test]
    fn the_court_count_step_carries_across_a_game_start() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("1");
        tm.set_game_number_step(3);

        tm.start_play_now(Instant::now()).unwrap();

        assert_eq!(tm.game_number(), "4");
        assert_eq!(tm.next_game_number(), "7");
    }

    #[test]
    fn a_zero_court_count_cannot_freeze_the_numbering() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("5");

        tm.set_game_number_step(0);

        // A step of zero would hand out game 5 for the rest of the day.
        assert_eq!(tm.next_game_number(), "6");
    }

    #[test]
    fn an_explicit_next_game_ignores_the_court_count_step() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("1");
        tm.set_game_number_step(2);

        tm.set_next_game(NextGameInfo {
            number: "8".to_string(),
            timing: None,
            start_time: None,
        });

        // The operator named game 8; the step governs only the automatic advance.
        assert_eq!(tm.next_game_number(), "8");
    }

    #[test]
    fn the_court_count_step_invents_no_number_while_schedule_linked() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("1");
        tm.set_game_number_step(2);

        tm.set_schedule_linked(true);

        // Still blank: a schedule decides the numbers, and a guess would name
        // another court's game.
        assert_eq!(tm.next_game_number(), "");
    }

    #[test]
    fn setting_a_next_game_clears_the_no_next_game_state() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("9");
        tm.set_no_next_game();

        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });

        assert_eq!(tm.next_game_number(), "11");
    }

    #[test]
    fn clearing_portal_next_game_clears_the_no_next_game_state() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("9");
        tm.set_no_next_game();

        // Switching back to manual returns to "unknown", not "finished".
        tm.clear_portal_next_game();

        assert_eq!(tm.next_game_number(), "10");
    }

    #[test]
    fn starting_a_game_returns_to_the_unknown_state() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("8");
        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });

        tm.start_play_now(Instant::now()).unwrap();

        // Game 9 is now in progress and nothing is known about what follows it,
        // which is the state the app immediately resolves via handle_game_start.
        assert_eq!(tm.game_number(), "9");
        assert_eq!(tm.next_game_number(), "10");
    }

    #[test]
    fn start_play_now_is_refused_when_the_court_is_finished() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("9");
        tm.set_no_next_game();

        let now = Instant::now();
        assert_eq!(tm.start_play_now(now), Err(TMErr::NoNextGameOnCourt));
        // Nothing moved: no phantom game 10, still between games.
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_number(), "9");
    }

    #[test]
    fn between_games_expiry_starts_the_next_game_normally() {
        initialize();
        // Guard on the unchanged path: with a next game known, expiry starts it.
        let config = GameConfig {
            minimum_break: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_game_number("9");
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });

        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(1));
        tm.start_clock(start);
        tm.update(start + Duration::from_secs(2)).unwrap();

        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.game_number(), "11");
    }

    #[test]
    fn a_break_expiring_while_linked_with_no_game_starts_nothing() {
        // `update()`'s between-games expiry guard, reached the one way production
        // still can. Its sibling below no longer arrives here: `set_no_next_game`
        // parks the break outright, so the countdown never expires. This path keeps
        // the guard covered — `commit_source` links the engine, from an APPLY that
        // named no game, while an ordinary break is already counting down. The engine
        // then holds no next game with the schedule linked, and the countdown runs
        // out with nothing to start.
        initialize();
        let config = GameConfig {
            minimum_break: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_game_number("9");

        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(1));
        tm.start_clock(start);
        assert!(
            tm.clock_is_running(),
            "fixture check: the break is counting down"
        );
        tm.set_schedule_linked(true);
        assert!(
            tm.clock_is_running(),
            "fixture check: linking must not park the clock, or this path is not reached"
        );

        tm.update(start + Duration::from_secs(2)).unwrap();

        assert_eq!(
            tm.current_period(),
            GamePeriod::BetweenGames,
            "no phantom game 10 may be started"
        );
        assert_eq!(tm.game_number(), "9");
        assert!(!tm.clock_is_running());
    }

    #[test]
    fn between_games_expiry_starts_nothing_when_the_court_is_finished() {
        initialize();
        let config = GameConfig {
            minimum_break: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_game_number("9");

        // The ordering that makes this path reachable: an ordinary break is ALREADY
        // counting down, and only then does a schedule refresh report the court
        // finished. (The other ordering — finished before the game ends — never starts
        // a countdown at all, because `end_game` parks the clock.) Setting the flag
        // first and then calling `start_clock` is not reachable: the engine refuses to
        // start a countdown toward a game that is not coming.
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(1));
        tm.start_clock(start);
        tm.set_no_next_game();
        // Since 2026-09-04 the refresh parks the break at once, so everything below
        // proves the parking rather than `update()`'s expiry guard, which this test
        // no longer reaches. That guard is covered by
        // `a_break_expiring_while_linked_with_no_game_starts_nothing`.
        assert!(
            !tm.clock_is_running(),
            "fixture check: reporting the court finished parks the break immediately"
        );
        tm.update(start + Duration::from_secs(2)).unwrap();

        // Still between games, holding at 0:00, still game 9 — no phantom game 10.
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_number(), "9");
        assert_eq!(
            tm.game_clock_time(start + Duration::from_secs(2)),
            Some(Duration::ZERO)
        );
        assert!(!tm.clock_is_running());
    }

    #[test]
    fn applying_a_game_restarts_the_held_clock() {
        initialize();
        let config = GameConfig {
            minimum_break: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_game_number("9");
        tm.set_no_next_game();

        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(1));
        tm.start_clock(start);
        let now = start + Duration::from_secs(2);
        tm.update(now).unwrap();
        assert!(!tm.clock_is_running());

        // The operator picks a game that was added to this court after all.
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });
        tm.apply_next_game_start(now).unwrap();

        // The clock runs again AND the updater is told, or the display would sit frozen.
        assert!(tm.clock_is_running());
        assert!(rx.has_changed().unwrap());
        assert!(*rx.borrow_and_update());
    }

    #[test]
    fn a_site_switch_leaves_the_engine_linked_and_starts_nothing() {
        // Finding 1 of the 2026-09-04 re-review, and the worst thing found on this
        // branch. `switch_to_source` reset the clock with `reset_to_manual_break`,
        // which drops the schedule link. On a remote-to-remote switch that left the
        // engine unlinked while the app was still remote, so it resumed arithmetic
        // numbering: the break counted down unattended and auto-started a phantom
        // game 1 on the site just switched to, then posted a 0-0 against it.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_schedule_linked(true);
        tm.set_game_number("9");
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });

        tm.reset_for_site_switch(true, start);

        assert_eq!(
            tm.next_game_number(),
            "",
            "a linked engine must not name a game the new site never gave it"
        );
        assert!(
            !tm.clock_is_running(),
            "nothing is next on the new site, so nothing may count down toward it"
        );
        // And it stays put: no phantom game can auto-start however long it runs.
        tm.update(start + Duration::from_secs(3600)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_number(), "0");
    }

    #[test]
    fn a_court_finishing_mid_break_parks_the_clock_at_once() {
        // Eric's ruling, 2026-09-04. A break is counting down toward game 11 when a
        // refresh reports it has moved off this court. The banner already reads
        // END --:-- off the blank number; the clock must agree rather than run on for
        // its remaining minutes.
        initialize();
        let config = GameConfig {
            minimum_break: Duration::from_secs(600),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.set_game_number("9");
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(150));
        tm.start_clock(start);
        assert!(
            tm.clock_is_running(),
            "fixture check: the break is counting down"
        );

        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.set_no_next_game();

        assert!(
            !tm.clock_is_running(),
            "the break must not run toward no game"
        );
        assert_eq!(tm.game_clock_time(start), Some(Duration::ZERO));
        // The updater has to be told, or it keeps waking for a clock it thinks runs.
        assert!(rx.has_changed().unwrap());
        assert!(!*rx.borrow_and_update());
    }

    #[test]
    fn a_court_flagged_finished_at_kickoff_keeps_its_game_clock() {
        // Criterion 8, and the thing the parking above could most easily break: the
        // court is recorded as finished from the moment its LAST game starts, so this
        // runs with a game in progress. Stopping the clock there would freeze the game.
        initialize();
        let mut tm = TournamentManager::new(GameConfig {
            half_play_duration: Duration::from_secs(900),
            ..Default::default()
        });
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(900));
        tm.start_clock(start);

        tm.set_no_next_game();

        assert!(
            tm.clock_is_running(),
            "a game in progress must keep its clock when the court is flagged finished"
        );
        assert_eq!(tm.game_clock_time(start), Some(Duration::from_secs(900)));
    }

    #[test]
    fn an_ordinary_mid_break_game_change_leaves_the_reset_point_alone() {
        // Finding 7 of the 2026-09-04 re-review. The operator picks a different game
        // part-way through a normal break, where the reset point already belongs to
        // the countdown being replaced.
        initialize();
        let config = GameConfig {
            minimum_break: Duration::from_secs(60),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        let armed_by_the_break = tm.reset_game_time;

        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });
        tm.apply_next_game_start(start).unwrap();

        assert_eq!(
            tm.reset_game_time, armed_by_the_break,
            "a running break's reset point must survive a game change"
        );
    }

    #[test]
    fn a_revived_court_clears_the_old_score_early_again() {
        // Finding 9 of the 2026-09-04 review. Ending the last game on a court parks the
        // clock and drops `reset_game_time` to zero, because there is no countdown for a
        // mid-break reset to sit inside. When a game is added and adopted,
        // `apply_next_game_start` restarts the countdown — but used to leave
        // `reset_game_time` at zero, so the reset only came due at 0:00 and the finished
        // game's score and penalties stayed on the display right up to the next kickoff
        // instead of clearing `post_game_duration` early as configured.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(600),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.add_score(Color::Black, 5, start);
        // Game 9 is the last on this court.
        tm.set_no_next_game();
        tm.end_game(start);
        assert_eq!(
            tm.reset_game_time,
            Duration::ZERO,
            "fixture check: a finished court parks with no reset point"
        );

        // A game is added to the court and adopted on the next REFRESH.
        tm.set_next_game(NextGameInfo {
            number: "13".to_string(),
            timing: None,
            start_time: None,
        });
        tm.apply_next_game_start(start).unwrap();

        let time_remaining = tm
            .game_clock_time(start)
            .expect("the break clock runs again after a game is adopted");
        assert_eq!(
            tm.reset_game_time,
            time_remaining.saturating_sub(Duration::from_secs(120)),
            "the old score should clear post_game_duration before kickoff, not at 0:00"
        );
    }

    /// A break counting down `break_secs` toward game `number`, which starts
    /// `start_mins` minutes from now. The config the re-time tests share.
    fn retime_fixture(
        number: &str,
        start_mins: i64,
        break_secs: u64,
        now: Instant,
    ) -> TournamentManager {
        let config = GameConfig {
            minimum_break: Duration::from_secs(60),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        tm.set_next_game(NextGameInfo {
            number: number.to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::minutes(start_mins)),
        });
        tm.set_period_and_game_clock_time(
            GamePeriod::BetweenGames,
            Duration::from_secs(break_secs),
        );
        tm.start_clock(now);
        tm
    }

    fn next_game_at(number: &str, start_mins: i64) -> NextGameInfo {
        NextGameInfo {
            number: number.to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::minutes(start_mins)),
        }
    }

    /// `actual` within 2 s of `expected_secs`: `calc_time_to_next_game` reads the
    /// wall clock itself, so a test can only pin the result to the nearest second or so.
    fn assert_about(actual: Option<Duration>, expected_secs: u64) {
        let actual = actual.expect("the break clock should be running");
        let expected = Duration::from_secs(expected_secs);
        let diff = actual.abs_diff(expected);
        assert!(
            diff <= Duration::from_secs(2),
            "expected about {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn retime_moves_an_earlier_start_into_the_running_break() {
        // The Milwaukee case: the next game was brought forward on the portal, and a
        // REFRESH picked it up — but the break kept counting down to the old start.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);

        assert!(tm.set_next_game_and_retime(next_game_at("2", 5), now));
        assert_about(tm.game_clock_time(now), 300);
    }

    #[test]
    fn retime_moves_a_later_start_into_the_running_break() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 5, 300, now);

        assert!(tm.set_next_game_and_retime(next_game_at("2", 20), now));
        assert_about(tm.game_clock_time(now), 1200);
    }

    #[test]
    fn retime_leaves_an_unchanged_start_alone() {
        // 1000 s stands in for an operator's TIME EDIT: it disagrees with the start, and
        // a refresh that does not move the game must not undo it (PO ruling 2026-10-31).
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 1000, now);
        let same = tm
            .next_game_info()
            .clone()
            .expect("fixture sets a next game");

        assert!(!tm.set_next_game_and_retime(same, now));
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(1000)));
    }

    #[test]
    fn retime_floors_a_past_start_at_minimum_break() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);

        assert!(tm.set_next_game_and_retime(next_game_at("2", -10), now));
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(60)));
    }

    #[test]
    fn retime_follows_a_different_next_game() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);

        assert!(tm.set_next_game_and_retime(next_game_at("3", 10), now));
        assert_about(tm.game_clock_time(now), 600);
        assert_eq!(tm.next_game_number(), "3");
    }

    #[test]
    fn retime_keeps_the_score_clear_moment() {
        // The old score was due to clear 90 s from the re-time (570 s showing, reset
        // at 480 s). It must still clear 90 s from then, not `post_game_duration`
        // before the new kickoff — re-arming would move it.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 600, now);
        // `new` sets the reset point to the nominal break and `start_clock` does not
        // arm it, so put the fixture in the state `end_game` leaves.
        tm.reset_game_time = Duration::from_secs(480);
        tm.has_reset = false;
        let later = now + Duration::from_secs(30);

        assert!(tm.set_next_game_and_retime(next_game_at("2", 6), later));
        let remaining = tm
            .game_clock_time(later)
            .expect("the break clock should be running");
        // Six minutes from the real clock, measured from `later`, 30 s past it.
        assert_about(Some(remaining), 330);
        assert_eq!(
            tm.reset_game_time,
            remaining - Duration::from_secs(90),
            "the score must clear at the same moment it was due to before the re-time"
        );
    }

    #[test]
    fn retime_shorter_than_the_score_display_clears_by_kickoff() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 600, now);
        tm.reset_game_time = Duration::from_secs(480);
        tm.has_reset = false;
        let later = now + Duration::from_secs(30);

        assert!(tm.set_next_game_and_retime(next_game_at("2", -10), later));
        assert_eq!(tm.game_clock_time(later), Some(Duration::from_secs(60)));
        assert_eq!(tm.reset_game_time, Duration::ZERO);
    }

    #[test]
    fn retime_leaves_the_reset_point_alone_once_the_score_has_cleared() {
        // The old score has already cleared, so there is no reset point left to
        // shift: the break is re-timed, the spent reset point is not touched.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.has_reset = true;
        tm.reset_game_time = Duration::from_secs(480);

        assert!(tm.set_next_game_and_retime(next_game_at("2", 5), now));
        assert_about(tm.game_clock_time(now), 300);
        assert_eq!(tm.reset_game_time, Duration::from_secs(480));
    }

    #[test]
    fn retime_does_nothing_during_a_between_games_timeout() {
        // `game_clock_time` reads `clock_state`, the break countdown, not the
        // timeout's own clock, so it shows whether the break was re-timed.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.start_ref_timeout(now).unwrap();
        let before = tm.game_clock_time(now);
        let new_info = next_game_at("2", 5);

        assert!(!tm.set_next_game_and_retime(new_info.clone(), now));
        assert_eq!(tm.game_clock_time(now), before);
        assert_eq!(tm.next_game_info(), &Some(new_info));
    }

    #[test]
    fn retime_leaves_a_stopped_break_clock_stopped() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 900, now);
        tm.stop_clock(now).unwrap();
        let new_info = next_game_at("2", 5);

        assert!(!tm.set_next_game_and_retime(new_info.clone(), now));
        assert!(!tm.clock_is_running());
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(900)));
        assert_eq!(tm.next_game_info(), &Some(new_info));
    }

    #[test]
    fn retime_owed_from_a_ref_timeout_applies_after_it_ends() {
        // A start moved during a REF TIMEOUT between games is held over, not lost:
        // once the timeout ends, the next refresh re-times the break even though it
        // carries the same start the timeout already saw.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.start_ref_timeout(now).unwrap();
        let before = tm.game_clock_time(now);
        let moved = next_game_at("2", 5);

        assert!(!tm.set_next_game_and_retime(moved.clone(), now));
        assert_eq!(tm.game_clock_time(now), before);

        tm.end_timeout(now).unwrap();
        assert!(tm.set_next_game_and_retime(moved, now));
        assert_about(tm.game_clock_time(now), 300);
    }

    #[test]
    fn retime_owed_from_a_stopped_clock_applies_once_it_runs() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.stop_clock(now).unwrap();
        let moved = next_game_at("2", 5);

        assert!(!tm.set_next_game_and_retime(moved.clone(), now));

        tm.start_clock(now);
        assert!(tm.set_next_game_and_retime(moved, now));
        assert_about(tm.game_clock_time(now), 300);
    }

    #[test]
    fn retime_owed_is_paid_once() {
        // After the owed re-time has run, the same start is unchanged again, so an
        // operator's later TIME EDIT survives further refreshes as usual.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.stop_clock(now).unwrap();
        let moved = next_game_at("2", 5);
        assert!(!tm.set_next_game_and_retime(moved.clone(), now));
        tm.start_clock(now);
        assert!(tm.set_next_game_and_retime(moved.clone(), now));

        assert!(!tm.set_next_game_and_retime(moved, now));
    }

    #[test]
    fn retime_owed_is_cancelled_by_time_edit() {
        // The operator set the break by hand after the move arrived: their time
        // stands, as it does for any refresh that does not move the game.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.stop_clock(now).unwrap();
        let moved = next_game_at("2", 5);
        assert!(!tm.set_next_game_and_retime(moved.clone(), now));

        tm.set_game_clock_time(Duration::from_secs(900)).unwrap();
        tm.start_clock(now);
        assert!(!tm.set_next_game_and_retime(moved, now));
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(900)));
    }

    #[test]
    fn retime_owed_survives_a_time_edit_that_keeps_the_break_time() {
        // DONE on TIME EDIT re-sends the break time even when only the timeout clock
        // was edited, or nothing was. That is not the operator choosing a break time.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.stop_clock(now).unwrap();
        let moved = next_game_at("2", 5);
        assert!(!tm.set_next_game_and_retime(moved.clone(), now));

        let unchanged = tm.game_clock_time(now).unwrap();
        tm.set_game_clock_time(unchanged).unwrap();
        tm.start_clock(now);
        assert!(tm.set_next_game_and_retime(moved, now));
        assert_about(tm.game_clock_time(now), 300);
    }

    #[test]
    fn retime_owed_is_cancelled_by_a_fresh_break() {
        // Applying the next game's start sets the break from the new start already,
        // so nothing is left owing.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        tm.stop_clock(now).unwrap();
        let moved = next_game_at("2", 5);
        assert!(!tm.set_next_game_and_retime(moved.clone(), now));

        tm.apply_next_game_start(now).unwrap();
        assert!(!tm.set_next_game_and_retime(moved, now));
    }

    #[test]
    fn retime_wakes_the_clock_updater() {
        // The updater sleeps until the next whole second of the countdown it last
        // saw. A re-time moves that countdown, so the updater must be told.
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        assert!(tm.set_next_game_and_retime(next_game_at("2", 5), now));
        assert!(matches!(rx.has_changed(), Ok(true)));
    }

    #[test]
    fn retime_does_nothing_during_a_game() {
        initialize();
        let now = Instant::now();
        let mut tm = TournamentManager::new(GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(60),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        });
        tm.set_next_game(next_game_at("2", 60));
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(900));
        tm.start_clock(now);
        let new_info = next_game_at("2", 5);

        assert!(!tm.set_next_game_and_retime(new_info.clone(), now));
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(900)));
        assert_eq!(tm.next_game_info(), &Some(new_info));
    }

    #[test]
    fn retime_ignores_a_schedule_with_no_start() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 3600, now);

        let no_start = NextGameInfo {
            number: "2".to_string(),
            timing: None,
            start_time: None,
        };
        assert!(!tm.set_next_game_and_retime(no_start, now));
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(3600)));
    }

    #[test]
    fn retime_treats_the_same_instant_in_another_offset_as_unchanged() {
        initialize();
        let now = Instant::now();
        let mut tm = retime_fixture("2", 60, 1000, now);
        let mut same = tm
            .next_game_info()
            .clone()
            .expect("fixture sets a next game");
        let start = same.start_time.expect("fixture sets a start");
        same.start_time =
            Some(start.to_offset(time::UtcOffset::from_hms(-5, 0, 0).expect("a valid offset")));

        assert!(!tm.set_next_game_and_retime(same, now));
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(1000)));
    }

    #[test]
    fn a_manual_break_after_a_finished_court_clears_the_old_score_early() {
        // Same class as `a_revived_court_clears_the_old_score_early_again`, reached by the
        // other revive path: the operator switches the source off the portal on a court that
        // has played out its schedule. `reset_to_manual_break` starts a fresh nominal break
        // but left `reset_game_time` at the zero the finished court parked with, so the
        // finished game's score and penalties stayed on screen for the whole break instead
        // of clearing `post_game_duration` before the next kickoff.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            nominal_break: Duration::from_secs(600),
            minimum_break: Duration::from_secs(300),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.add_score(Color::Black, 5, start);
        tm.set_no_next_game();
        tm.end_game(start);
        assert_eq!(
            tm.reset_game_time,
            Duration::ZERO,
            "fixture check: a finished court parks with no reset point"
        );

        tm.reset_to_manual_break(start);

        let time_remaining = tm
            .game_clock_time(start)
            .expect("the break clock runs again after switching to manual");
        assert_eq!(
            tm.reset_game_time,
            time_remaining.saturating_sub(Duration::from_secs(120)),
            "the old score should clear post_game_duration before kickoff, not at 0:00"
        );
    }

    #[test]
    fn a_site_switch_off_a_finished_court_clears_the_old_score_early() {
        // The third member of the same class. `reset_for_site_switch` parks the clock when
        // the new site names nothing startable, but when it does start a nominal break it
        // left `reset_game_time` at the finished court's zero, exactly as
        // `reset_to_manual_break` did.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            nominal_break: Duration::from_secs(600),
            minimum_break: Duration::from_secs(300),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.add_score(Color::Black, 5, start);
        tm.set_no_next_game();
        tm.end_game(start);
        assert_eq!(
            tm.reset_game_time,
            Duration::ZERO,
            "fixture check: a finished court parks with no reset point"
        );

        // Switching to an unlinked site, which can name a next game by arithmetic, so the
        // break starts rather than staying parked.
        tm.reset_for_site_switch(false, start);

        let time_remaining = tm
            .game_clock_time(start)
            .expect("the break clock runs again after switching site");
        assert_eq!(
            tm.reset_game_time,
            time_remaining.saturating_sub(Duration::from_secs(120)),
            "the old score should clear post_game_duration before kickoff, not at 0:00"
        );
    }

    #[test]
    fn a_finished_court_does_not_show_a_growing_delay() {
        // Parking a court as finished left `next_scheduled_start` pointing at the Game Block
        // slot the next game would have used. With the break clock parked at 0:00 the
        // projected start is simply `now`, so DELAY read `now - that phantom slot` and grew
        // for as long as the refbox stayed open on a court whose day was over.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            game_block: Duration::from_secs(1800),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.set_no_next_game();
        tm.end_game(start);

        let well_past_the_phantom_slot = start + Duration::from_secs(1800 + 600);
        assert_eq!(
            tm.behind_schedule(well_past_the_phantom_slot),
            None,
            "a finished court cannot be behind a game that is never coming"
        );
    }

    #[test]
    fn a_break_that_expires_with_nothing_to_start_forgets_the_slot_it_would_have_used() {
        // The third site of the pattern `a_finished_court_does_not_show_a_growing_delay`
        // fixed at the other two. A schedule-linked engine whose portal has not named a
        // next game is not `no_next_game` -- nothing parked its clock -- so the break
        // counts down and expires, and the expiry guard holds it at 0:00 while leaving
        // `next_scheduled_start` pointing at the Game Block slot the game would have used.
        //
        // When written, this had no reproducible symptom: `behind_schedule` short-circuited
        // to zero after the mid-break reset. The 2026-11-30 DELAY rules removed that
        // short-circuit, so the cleared slot is now what keeps DELAY blank on this parked
        // court. This pins the state: three parking sites, one answer, no stale slot.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(30),
            game_block: Duration::from_secs(60),
            post_game_duration: Duration::from_secs(120),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        // Ends normally, so a break runs and a next slot is projected -- nothing here
        // knows yet that nothing is coming.
        tm.end_game(start);
        assert!(
            tm.clock_is_running(),
            "fixture check: the break must be counting down for its expiry to be reached"
        );
        assert!(
            tm.next_game_scheduled_start(start).is_some(),
            "fixture check: a slot must be projected, or there is nothing to leave stale"
        );
        // Linked to a schedule that has not named the next game: the state the expiry
        // guard exists for, reached by the break running out rather than by parking.
        tm.set_schedule_linked(true);

        let after_expiry = start + Duration::from_secs(120);
        tm.update(after_expiry).unwrap();
        assert_eq!(
            tm.current_period(),
            GamePeriod::BetweenGames,
            "fixture check: the guard must have held, not started a game"
        );
        assert!(
            !tm.clock_is_running(),
            "fixture check: the guard parks the clock at 0:00"
        );

        assert!(
            tm.next_game_scheduled_start(after_expiry).is_none(),
            "a game that is never coming has no scheduled start to be measured against"
        );
        // The visible consequence since the 2026-11-30 DELAY rules: blank, not a figure
        // that grows against the stale slot while the court sits parked.
        assert_eq!(
            tm.behind_schedule(after_expiry + Duration::from_secs(60)),
            None,
            "a parked court must show no DELAY"
        );
    }

    #[test]
    fn a_reset_on_a_finished_court_tells_the_updater_the_clock_stopped() {
        // `reset_game` puts the engine in `BetweenGames` and then restarts the clock only if it
        // was running. On a court whose schedule is finished that restart is refused, so the clock
        // is left parked — but the updater still has it cached as running, and a stopped clock it
        // believes is running gives a next-wake instant of `now`, i.e. a hot loop. Every other
        // park site in this area sends the notification explicitly for exactly this reason.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(600),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        assert!(
            *tm.start_stop_tx.borrow(),
            "fixture check: the game clock is running"
        );

        // A refresh part-way through the game reports this court's schedule finished.
        tm.set_no_next_game();

        tm.reset_game(start);

        assert!(
            !tm.clock_is_running(),
            "fixture check: the restart is refused, so the clock is parked"
        );
        assert!(
            !*tm.start_stop_tx.borrow(),
            "the updater must be told the clock stopped, or it wakes continuously on a stopped clock"
        );
    }

    #[test]
    fn the_last_game_on_a_court_ends_with_the_clock_stopped() {
        // There is no next game, so there is nothing to count down TO. The clock stops
        // when the last game on the court ends, rather than running a break to zero.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(10),
            game_block: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.add_score(Color::Black, 5, start);
        // Game 9 is the last on this court — in the app this is recorded when it STARTS.
        tm.set_no_next_game();

        tm.end_game(start);

        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert!(
            !tm.clock_is_running(),
            "the clock must not run after the last game on a court"
        );
        assert_eq!(tm.game_clock_time(start), Some(Duration::ZERO));

        // And it stays put: with no countdown there is nothing to expire, so no game can
        // auto-start however long the refbox is left running.
        tm.update(start + Duration::from_secs(3600)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert!(!tm.clock_is_running());
        assert_eq!(
            tm.game_clock_time(start + Duration::from_secs(3600)),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn an_ordinary_game_end_still_starts_the_break_countdown() {
        // Guard against over-reach: mid-day, the break still counts down as always.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(10),
            game_block: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.add_score(Color::Black, 5, start);

        tm.end_game(start);

        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert!(tm.clock_is_running(), "the break counts down as usual");
        assert!(tm.game_clock_time(start).unwrap() > Duration::ZERO);
    }

    #[test]
    fn the_finished_games_score_survives_until_the_next_game_starts() {
        // The operator must still be able to read the final score off the screen after the
        // day ends. The mid-break reset lives inside the counting-down branch of `update`,
        // so a stopped clock never reaches it. When a game IS applied later, the reset
        // still happens at start_game, so the new game begins 0-0.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(10),
            game_block: Duration::from_secs(60),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "9".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(start).unwrap();
        tm.stop_clock(start).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        // NOTE: the second argument is the scoring player's CAP NUMBER, not an amount.
        // One call is one goal, so black's score below is 1.
        tm.add_score(Color::Black, 5, start);
        tm.set_no_next_game();
        tm.end_game(start);

        // An hour later the score is still on screen.
        let later = start + Duration::from_secs(3600);
        tm.update(later).unwrap();
        assert_eq!(tm.get_scores().black, 1);

        // A game added to the court afterwards clears it at kickoff, not before.
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });
        tm.apply_next_game_start(later).unwrap();
        assert_eq!(tm.get_scores().black, 1, "still showing during the break");
        tm.start_play_now(later).unwrap();
        assert_eq!(
            tm.get_scores().black,
            0,
            "cleared when the next game starts"
        );
    }

    #[test]
    fn the_confirm_pause_path_leaves_the_clock_stopped_when_a_court_is_finished() {
        // The app never reaches `end_game` directly for a normal game end. Its clock
        // updater is `could_end_game -> pause_for_confirm`, then `pause_has_ended ->
        // end_confirm_pause` (see the loop in `refbox/src/app/mod.rs`, hand-mirrored by
        // the golden harness's `tick`). The other tests here call `end_game` directly,
        // which is a door the operator cannot open — this one drives the real sequence.
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(600),
            minimum_break: Duration::from_secs(180),
            game_block: Duration::from_secs(1800),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);

        let start = Instant::now();
        let game_end = start + Duration::from_secs(600);
        tm.set_game_number("9");
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(600));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        // One goal, so the scores are unequal and the game ends rather than going to
        // overtime. The second argument is the scorer's cap number, not an amount.
        tm.add_score(Color::Black, 5, start);
        // Game 9 is the last on this court — the app records this when it STARTS.
        tm.set_no_next_game();

        assert_eq!(Ok(true), tm.could_end_game(game_end));
        tm.pause_for_confirm(game_end).unwrap();
        let pause_dur = tm
            .time_pause_confirmation
            .as_ref()
            .unwrap()
            .duration_of_pause;
        let after = game_end + pause_dur;
        tm.end_confirm_pause(after).unwrap();

        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert!(
            !tm.clock_is_running(),
            "the clock must not count down toward a game that is not coming"
        );
        assert_eq!(tm.game_clock_time(after), Some(Duration::ZERO));

        // Nothing can expire into a phantom game, and the final score stays readable
        // however long the refbox is left running.
        let later = after + Duration::from_secs(3600);
        tm.update(later).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.game_number(), "9");
        assert_eq!(tm.get_scores().black, 1, "the final score stays on screen");
    }

    #[test]
    fn a_schedule_linked_engine_reports_no_next_number_rather_than_guessing() {
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_game_number("6");
        tm.set_schedule_linked(true);
        // No schedule has named a next game. The old arithmetic answered "7" —
        // on a two-court event that is the other court's game.
        assert_eq!(tm.next_game_number(), "");
    }

    #[test]
    fn manual_mode_still_numbers_sequentially() {
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_game_number("6");
        tm.set_schedule_linked(false);
        assert_eq!(tm.next_game_number(), "7");
    }

    #[test]
    fn a_schedule_supplied_game_still_wins_when_linked() {
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_game_number("6");
        tm.set_schedule_linked(true);
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });
        assert_eq!(tm.next_game_number(), "11");
    }

    #[test]
    fn an_unparseable_manual_number_carries_on_from_one() {
        // Ruled by Eric, 2026-09-05, reversing the earlier "start nothing" answer.
        //
        // The old comment here claimed this state was unreachable because manual numbers
        // come from a numeric keypad. It is reachable: switching to manual mid-game with
        // KEEP GAME (`ConfirmationOption::KeepGameAndApply`) drops the schedule link but
        // deliberately leaves the running game's portal number — "G27" — in place, since
        // that is still the name of the game on the clock. When it ends, manual numbering
        // has nothing to count on from.
        //
        // Unlinked there is no schedule to restart and no portal game to misfile a result
        // against, so numbering resumes at 1 and the operator keeps running games. The
        // dangerous case is the linked one, answered separately above: there a guess names
        // another court's game, so the number stays blank.
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_game_number("G27");
        tm.set_schedule_linked(false);
        assert_eq!(tm.next_game_number(), "1");
    }

    #[test]
    fn an_unparseable_manual_number_can_still_start_play_now() {
        // The companion to the test above: the engine must act on the number it reports,
        // and both halves moved together when Eric reversed the ruling. While the
        // unparseable case parked, this gate refused — correct then, wrong now that
        // numbering carries on. The gate reads `next_game_number()` rather than the flags
        // behind it, so it followed the getter without a second edit; that is the point of
        // asking one question in one place.
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_game_number("G27");
        tm.set_schedule_linked(false);
        assert_eq!(
            tm.next_game_number(),
            "1",
            "fixture check: an unparseable manual number resumes numbering at 1"
        );
        assert!(tm.start_play_now(Instant::now()).is_ok());
    }

    #[test]
    fn a_schedule_linked_engine_with_no_next_game_refuses_start_play_now() {
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_schedule_linked(true);
        assert_eq!(
            tm.start_play_now(Instant::now()),
            Err(TMErr::NoNextGameOnCourt)
        );
    }

    #[test]
    fn half_time_of_the_last_game_still_starts_the_second_half() {
        // Criterion 8, and the easiest thing here to break. The court is flagged
        // finished from the moment the last game STARTS, so every gate must test the
        // period as well: "finished" describes the schedule AFTER this game, and the
        // last game is often a final.
        initialize();
        let mut tm = TournamentManager::new(Default::default());
        tm.set_schedule_linked(true);
        tm.set_no_next_game();
        tm.set_period_and_game_clock_time(GamePeriod::HalfTime, Duration::from_secs(15));
        assert!(tm.start_play_now(Instant::now()).is_ok());
    }

    // Live Updates v3: the read of what the snapshot does not carry.

    #[test]
    fn live_details_lists_every_penalty_with_kind_and_time() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(500));
        tm.start_game_clock(start);
        let inf = Infraction::Unknown;
        tm.start_penalty(Color::Black, 4, PenaltyKind::TwoMinute, start, inf)
            .unwrap();
        tm.start_penalty(Color::Black, 5, PenaltyKind::TotalDismissal, start, inf)
            .unwrap();
        tm.start_penalty(Color::White, 11, PenaltyKind::ThirtySecond, start, inf)
            .unwrap();

        let later = start + Duration::from_secs(40);
        let given = (GamePeriod::FirstHalf, Duration::from_secs(500));
        let details = tm.live_details(later).unwrap();
        assert_eq!(
            details.penalties,
            vec![
                EnginePenalty {
                    team: Color::Black,
                    cap: 4,
                    kind: PenaltyKind::TwoMinute,
                    time: PenaltyTime::Seconds(80),
                    given,
                },
                EnginePenalty {
                    team: Color::Black,
                    cap: 5,
                    kind: PenaltyKind::TotalDismissal,
                    time: PenaltyTime::TotalDismissal,
                    given,
                },
                EnginePenalty {
                    team: Color::White,
                    cap: 11,
                    kind: PenaltyKind::ThirtySecond,
                    time: PenaltyTime::Seconds(0),
                    given,
                },
            ]
        );
    }

    #[test]
    fn live_details_goal_carries_clock_and_expires_with_the_stream() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(480));
        tm.start_game_clock(start);
        let goal_at = start + Duration::from_secs(10); // clock 470
        tm.add_score(Color::White, 7, goal_at);

        assert_eq!(
            tm.live_details(goal_at).unwrap().recent_goal,
            Some((Color::White, 7, 470))
        );

        for (secs_later, showing) in [(14, true), (16, false)] {
            let t = goal_at + Duration::from_secs(secs_later);
            // Read before `generate_snapshot`, which clears the stored goal on expiry: the
            // live read must not depend on that having run.
            let live = tm.live_details(t).unwrap().recent_goal;
            assert_eq!(live.is_some(), showing, "live_details at +{secs_later} s");
            if showing {
                assert_eq!(live, Some((Color::White, 7, 470)));
            }
            assert_eq!(
                tm.generate_snapshot(t).unwrap().recent_goal.is_some(),
                live.is_some(),
                "generate_snapshot disagrees with live_details at +{secs_later} s"
            );
            assert_eq!(tm.live_details(t).unwrap().recent_goal, live);
        }
    }

    #[test]
    fn live_details_goal_survives_a_stopped_clock() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(480));
        tm.start_game_clock(start);
        let goal_at = start + Duration::from_secs(10);
        tm.add_score(Color::White, 7, goal_at);
        tm.stop_clock(goal_at).unwrap();

        let later = goal_at + Duration::from_secs(60);
        assert_eq!(
            tm.live_details(later).unwrap().recent_goal,
            Some((Color::White, 7, 470))
        );
    }

    #[test]
    fn live_details_goal_cleared_by_next_period() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(5));
        tm.start_game_clock(start);
        let goal_at = start + Duration::from_secs(1); // clock 4
        tm.add_score(Color::Black, 3, goal_at);
        assert!(tm.live_details(goal_at).unwrap().recent_goal.is_some());

        let later = start + Duration::from_secs(6);
        tm.update(later).unwrap();
        assert_eq!(tm.current_period, GamePeriod::HalfTime);
        assert_eq!(tm.live_details(later).unwrap().recent_goal, None);
    }

    #[test]
    fn live_details_team_timeout_running_reports_team_clock() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(500));
        tm.start_game_clock(start);
        assert_eq!(tm.live_details(start).unwrap().team_timeout, None);

        let to_at = start + Duration::from_secs(5);
        tm.start_team_timeout(Color::White, to_at).unwrap();
        let length: u16 = tm
            .config
            .team_timeout_duration
            .as_secs()
            .try_into()
            .unwrap();
        assert_eq!(
            tm.live_details(to_at).unwrap().team_timeout,
            Some(TeamTimeout {
                running: true,
                seconds_left: length,
            })
        );

        let stopped_at = to_at + Duration::from_secs(5);
        tm.stop_clock(stopped_at).unwrap();
        assert_eq!(
            tm.live_details(stopped_at).unwrap().team_timeout,
            Some(TeamTimeout {
                running: false,
                seconds_left: length - 5,
            })
        );

        let ended_at = stopped_at + Duration::from_secs(1);
        tm.end_timeout(ended_at).unwrap();
        let ref_at = ended_at + Duration::from_secs(1);
        tm.start_ref_timeout(ref_at).unwrap();
        assert_eq!(tm.live_details(ref_at).unwrap().team_timeout, None);
    }

    #[test]
    fn live_details_team_timeout_past_zero_reports_zero() {
        // A countdown past zero has no clock time, and the timeout ends only at the next
        // update. The snapshot and the live read must both say 0.
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(500));
        tm.start_game_clock(start);
        tm.start_team_timeout(Color::White, start).unwrap();

        let past = start + tm.config.team_timeout_duration + Duration::from_secs(2);
        assert_eq!(
            tm.live_details(past).unwrap().team_timeout,
            Some(TeamTimeout {
                running: true,
                seconds_left: 0,
            })
        );
        // The case is real: no update has ended the timeout, and the snapshot still shows it.
        assert_eq!(
            tm.generate_snapshot(past).unwrap().timeout,
            Some(TimeoutSnapshot::White(0))
        );
    }

    /// Tick one second at a time until `period` is reached, returning the time it was.
    fn tick_until(tm: &mut TournamentManager, mut now: Instant, period: GamePeriod) -> Instant {
        for _ in 0..10_000 {
            now += Duration::from_secs(1);
            tm.updater_tick(now).unwrap();
            if tm.current_period() == period {
                return now;
            }
        }
        panic!("never reached {period:?}");
    }

    fn round_robin_game_with_next(timing: Option<TimingRule>) -> (TournamentManager, Instant) {
        let mut tm = TournamentManager::new(GameConfig {
            half_play_duration: Duration::from_secs(420),
            half_time_duration: Duration::from_secs(120),
            ..Default::default()
        });
        let t0 = Instant::now();
        tm.start_play_now(t0).unwrap();
        // A decided game ends after the second half; a tie would go on to overtime.
        tm.set_scores(BlackWhiteBundle { black: 1, white: 0 }, t0);
        tm.set_next_game(NextGameInfo {
            number: "2".to_string(),
            timing,
            start_time: None,
        });
        (tm, t0)
    }

    #[test]
    fn the_feed_describes_the_upcoming_game_between_games() {
        initialize();
        let playoff = TimingRule {
            half_play_duration: Duration::from_secs(900),
            // Differs from the round robin's 120s, so a figure read from the wrong
            // game cannot pass the in-game checks below by coincidence.
            half_time_duration: Duration::from_secs(180),
            ..finals_timing_rule()
        };
        let (mut tm, t0) = round_robin_game_with_next(Some(playoff));

        // During a game the feed describes that game's own next period: unchanged.
        let now = t0 + Duration::from_secs(1);
        tm.updater_tick(now).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(
            tm.generate_snapshot(now).unwrap().next_period_len_secs,
            Some(120)
        );
        // Half-time is where the LED panel's hide-time swap shows this figure.
        let now = tick_until(&mut tm, now, GamePeriod::HalfTime);
        assert_eq!(
            tm.generate_snapshot(now).unwrap().next_period_len_secs,
            Some(420)
        );

        // Between games the feed describes the upcoming game.
        let now = tick_until(&mut tm, now, GamePeriod::BetweenGames);
        assert_eq!(
            tm.generate_snapshot(now).unwrap().next_period_len_secs,
            Some(900)
        );
        // The engine's own config is still the finished game's until kickoff.
        assert_eq!(tm.config().half_play_duration, Duration::from_secs(420));

        // At kickoff the engine adopts the upcoming game's timing.
        tick_until(&mut tm, now, GamePeriod::FirstHalf);
        assert_eq!(tm.config().half_play_duration, Duration::from_secs(900));
    }

    #[test]
    fn the_feed_describes_the_finished_game_once_the_court_is_finished() {
        // A refresh during the break finds no further game on this court: the
        // upcoming game's figure must go with it, back to the committed config.
        initialize();
        let playoff = TimingRule {
            half_play_duration: Duration::from_secs(900),
            ..finals_timing_rule()
        };
        let (mut tm, t0) = round_robin_game_with_next(Some(playoff));
        let now = tick_until(&mut tm, t0, GamePeriod::BetweenGames);
        assert_eq!(
            tm.generate_snapshot(now).unwrap().next_period_len_secs,
            Some(900)
        );

        tm.set_no_next_game();
        assert_eq!(
            tm.generate_snapshot(now).unwrap().next_period_len_secs,
            Some(420)
        );
    }

    #[test]
    fn the_feed_describes_the_upcoming_game_without_a_timing_rule() {
        // A court finished, or manual mode: the committed config is the answer, as before.
        initialize();
        let (mut tm, t0) = round_robin_game_with_next(None);
        let now = tick_until(&mut tm, t0, GamePeriod::BetweenGames);
        assert_eq!(
            tm.generate_snapshot(now).unwrap().next_period_len_secs,
            Some(420)
        );
    }

    // ---- restart_game: the mid-game RESTART button ----

    /// Game 6 played and ended (so a result is on record), then game 7 kicked off at
    /// the returned instant with a goal each side, a foul, a warning and a penalty.
    /// Game 7 had no published start, so the fixture's slot for it ends up one Game
    /// Block (3600 s) after kickoff (`g + 3600 s`).
    fn restart_fixture() -> (TournamentManager, Instant) {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(120),
            game_block: Duration::from_secs(3600),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();

        tm.set_next_game(NextGameInfo {
            number: "6".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(g).unwrap();
        tm.add_score(Color::White, 3, g);
        tm.stop_clock(g).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g);
        assert_eq!(tm.last_game_info().unwrap().game_number, "6");

        tm.set_next_game(NextGameInfo {
            number: "7".to_string(),
            timing: None,
            start_time: None,
        });
        tm.start_play_now(g).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.game_number(), "7");

        tm.add_score(Color::Black, 4, g);
        tm.add_score(Color::White, 9, g);
        tm.add_foul(Some(Color::Black), Some(2), Infraction::Obstruction, g)
            .unwrap();
        tm.add_warning(Color::White, Some(5), Infraction::Obstruction, g)
            .unwrap();
        tm.start_penalty(
            Color::Black,
            8,
            PenaltyKind::TwoMinute,
            g,
            Infraction::Unknown,
        )
        .unwrap();
        (tm, g)
    }

    fn game_7(start_mins: Option<i64>) -> NextGameInfo {
        NextGameInfo {
            number: "7".to_string(),
            timing: None,
            start_time: start_mins
                .map(|mins| OffsetDateTime::now_utc() + time::Duration::minutes(mins)),
        }
    }

    #[test]
    fn restart_from_first_half_counts_to_scheduled_start() {
        let (mut tm, _) = restart_fixture();
        let before = tm.last_game_info().cloned();
        let now = Instant::now();

        tm.restart_game(game_7(Some(10)), now).unwrap();

        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.get_scores(), BlackWhiteBundle { black: 0, white: 0 });
        assert!(tm.get_penalties().iter().all(|(_, p)| p.is_empty()));
        assert!(tm.get_fouls().iter().all(|(_, f)| f.is_empty()));
        assert!(tm.get_warnings().iter().all(|(_, w)| w.is_empty()));
        let clock = tm.game_clock_time(now).unwrap();
        assert!(
            clock.abs_diff(Duration::from_secs(600)) <= Duration::from_secs(1),
            "expected about 600 s, got {clock:?}"
        );
        assert_eq!(tm.game_number(), "7");
        assert_eq!(tm.next_game_number(), "7");
        assert_eq!(
            tm.last_game_info().cloned(),
            before,
            "a restart must not record a result"
        );
    }

    #[test]
    fn restart_with_start_in_past_uses_minimum_break() {
        let (mut tm, _) = restart_fixture();
        let now = Instant::now();
        tm.restart_game(game_7(Some(-5)), now).unwrap();
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(120)));
    }

    #[test]
    fn restart_refused_between_games() {
        let (mut tm, g) = restart_fixture();
        tm.stop_clock(g).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(0));
        tm.end_game(g);
        tm.set_next_game(NextGameInfo {
            number: "8".to_string(),
            timing: None,
            start_time: None,
        });
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);

        let now = Instant::now();
        let clock_before = tm.game_clock_time(now);
        let running_before = tm.clock_is_running();
        let next_before = tm.next_game_info().clone();
        let scores_before = tm.get_scores();

        assert_eq!(
            tm.restart_game(game_7(Some(10)), now),
            Err(TMErr::NotInGame)
        );

        assert_eq!(tm.game_clock_time(now), clock_before);
        assert_eq!(tm.clock_is_running(), running_before);
        assert_eq!(tm.next_game_info(), &next_before);
        assert_eq!(tm.get_scores(), scores_before);
    }

    #[test]
    fn restart_last_game_on_court() {
        let (mut tm, _) = restart_fixture();
        tm.set_no_next_game();
        let now = Instant::now();

        tm.restart_game(game_7(Some(10)), now).unwrap();

        assert!(tm.clock_is_running());
        assert!(matches!(tm.clock_state, ClockState::CountingDown { .. }));
        assert_eq!(tm.next_game_number(), "7");
        assert_eq!(tm.current_game_stats, GameStats::new("7"));
    }

    #[test]
    fn restart_without_start_time_uses_minimum_break() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(120),
            game_block: Duration::from_secs(3600),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        // Game 7 has no published start, only its Game Block slot, `g`, and kicks off
        // on it. Kickoff moves the projection one Game Block (an hour) on, to game 8's
        // slot — the start a restart would wrongly count down to.
        tm.next_scheduled_start = Some(g);
        tm.set_next_game(game_7(None));
        tm.start_play_now(g).unwrap();
        assert_eq!(tm.current_scheduled_start, Some(g));
        assert_eq!(tm.next_scheduled_start, Some(g + Duration::from_secs(3600)));
        let now = Instant::now();

        tm.restart_game(game_7(None), now).unwrap();

        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(120)));
    }

    #[test]
    fn restart_rebases_the_time_jump_detector() {
        let (mut tm, g) = restart_fixture();
        tm.stop_clock(g).unwrap();
        let wall = OffsetDateTime::UNIX_EPOCH + time::Duration::hours(1);
        // The last tick before the hold. No tick runs while the clock is stopped.
        assert_eq!(tm.jump_detector.observe(g, wall), None);

        tm.restart_game(game_7(Some(30)), g).unwrap();

        // The machine slept 20 minutes during the stoppage. The first tick after the
        // restart must not report that as lost time.
        assert_eq!(
            tm.jump_detector
                .observe(g, wall + time::Duration::minutes(20)),
            None
        );
    }

    #[test]
    fn restart_restores_the_grid_slot_not_the_printed_start() {
        initialize();
        let config = GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(120),
            game_block: Duration::from_secs(3600),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let g = Instant::now();
        // Game 7's Game Block slot is `g`, but its published start is five minutes
        // later. A restart must put the grid back to `g`, not to the printed start.
        tm.next_scheduled_start = Some(g);
        tm.set_next_game(game_7(Some(5)));
        assert_eq!(tm.next_scheduled_start, Some(g));
        tm.start_play_now(g).unwrap();
        assert_eq!(tm.next_scheduled_start, Some(g + Duration::from_secs(3600)));

        tm.restart_game(game_7(Some(5)), g).unwrap();

        assert_eq!(tm.next_scheduled_start, Some(g));
    }

    #[test]
    fn restart_during_ref_timeout() {
        let (mut tm, g) = restart_fixture();
        tm.start_ref_timeout(g).unwrap();
        assert!(!tm.game_clock_running());
        assert!(tm.timeout_state.is_some());
        let now = Instant::now();

        tm.restart_game(game_7(Some(10)), now).unwrap();

        assert!(tm.timeout_state.is_none());
        assert!(matches!(tm.clock_state, ClockState::CountingDown { .. }));
        let later = now + Duration::from_secs(5);
        assert!(tm.game_clock_time(later) < tm.game_clock_time(now));
    }

    #[test]
    fn restart_applies_the_timing_rule() {
        let (mut tm, _) = restart_fixture();
        assert_eq!(tm.config().minimum_break, Duration::from_secs(120));
        let now = Instant::now();
        let info = NextGameInfo {
            timing: Some(finals_timing_rule()),
            ..game_7(Some(-5))
        };

        tm.restart_game(info, now).unwrap();

        assert_eq!(tm.config().minimum_break, Duration::from_secs(180));
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(180)));
    }

    #[test]
    fn restarted_game_kicks_off_as_the_same_game() {
        let (mut tm, _) = restart_fixture();
        tm.timeouts_used.black = 1;
        let now = Instant::now();

        tm.restart_game(game_7(Some(-5)), now).unwrap();
        tm.update(now + Duration::from_secs(121)).unwrap();

        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.game_number(), "7");
        assert_eq!(tm.timeouts_used.black, 0);
        assert_eq!(tm.timeouts_used.white, 0);
    }

    #[test]
    fn restart_wakes_the_updater() {
        let (mut tm, _) = restart_fixture();
        let mut rx = tm.get_start_stop_rx();
        assert!(tm.game_clock_running());
        assert!(*rx.borrow_and_update());

        tm.restart_game(game_7(Some(10)), Instant::now()).unwrap();

        assert!(rx.has_changed().unwrap());
        assert!(*rx.borrow_and_update());
    }

    #[test]
    fn restart_during_score_confirm_pause() {
        // End of regulation: the period is still SecondHalf while the score
        // confirmation is pending, so the restart is accepted and must drop the pause.
        let (mut tm, g) = restart_fixture();
        tm.stop_clock(g).unwrap();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(30));
        tm.start_clock(g);
        tm.pause_for_confirm(g).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.current_period(), GamePeriod::SecondHalf);

        tm.restart_game(game_7(Some(10)), Instant::now()).unwrap();

        assert!(!tm.in_score_confirm_pause());
        assert!(matches!(tm.clock_state, ClockState::CountingDown { .. }));
        assert!(tm.game_clock_running());
    }

    // ---- A court revived under a timeout (PO ruling 2026-11-02) ----

    /// The config the revived-court tests share: a 60 s minimum break, so a
    /// revive with no scheduled start always counts down exactly 60 s.
    fn revived_court_config() -> GameConfig {
        GameConfig {
            half_play_duration: Duration::from_secs(900),
            minimum_break: Duration::from_secs(60),
            nominal_break: Duration::from_secs(60),
            post_game_duration: Duration::from_secs(20),
            ..Default::default()
        }
    }

    /// A court whose schedule is finished: the break clock parked at 0:00, the
    /// updater told it stopped, no reset point. Built the way a REFRESH leaves it
    /// (`set_no_next_game` on a running break), as
    /// `a_revived_court_clears_the_old_score_early_again` does through `end_game`.
    fn parked_court(start: Instant) -> TournamentManager {
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(NextGameInfo {
            number: "12".to_string(),
            timing: None,
            start_time: None,
        });
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.set_no_next_game();
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "fixture check: the court is parked at 0:00"
        );
        assert!(tm.court_is_parked(), "fixture check: the court is parked");
        tm
    }

    /// Order A of the 2026-11-02 probe: a break counting down, a REF TIMEOUT
    /// (counting up), a REFRESH that finishes the court, so the court is parked
    /// under a running timeout clock.
    fn parked_under_a_running_ref_timeout(start: Instant) -> TournamentManager {
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(NextGameInfo {
            number: "12".to_string(),
            timing: None,
            start_time: None,
        });
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        assert!(matches!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::CountingUp { .. }))
        ));
        tm.set_no_next_game();
        tm
    }

    fn revived_game(number: &str) -> NextGameInfo {
        NextGameInfo {
            number: number.to_string(),
            timing: None,
            start_time: None,
        }
    }

    fn assert_counting_down(tm: &TournamentManager, secs: u64) {
        match tm.clock_state {
            ClockState::CountingDown {
                time_remaining_at_start,
                ..
            } => assert_eq!(time_remaining_at_start, Duration::from_secs(secs)),
            ref other => panic!("expected the break counting down {secs} s, got {other:?}"),
        }
    }

    /// Order B's parked court with a deferred revive of game 13 owed to it.
    fn owed_break(start: Instant) -> TournamentManager {
        let mut tm = parked_court(start);
        tm.start_ref_timeout(start).unwrap();
        assert_eq!(tm.revive_court(revived_game("13"), start), Ok(false));
        tm
    }

    #[test]
    fn a_court_revived_under_a_running_ref_timeout_waits_for_the_timeout() {
        // Order A. Before the fix the app only marked a re-time owed, and ending the
        // timeout restarted the parked 0:00 clock, so the game kicked off on the next tick.
        initialize();
        let start = Instant::now();
        let mut tm = parked_under_a_running_ref_timeout(start);
        assert!(tm.court_is_parked());

        assert_eq!(
            tm.revive_court(revived_game("13"), start + Duration::from_secs(30)),
            Ok(false)
        );
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "no countdown starts while the timeout is on screen"
        );
        assert_eq!(tm.next_game_number(), "13", "the game is recorded at once");

        tm.end_timeout(start + Duration::from_secs(40)).unwrap();
        assert_counting_down(&tm, 60);
        assert_eq!(tm.timeout_state, None);

        tm.update(start + Duration::from_secs(41)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);

        tm.update(start + Duration::from_secs(100)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.timeout_state, None);
    }

    #[test]
    fn a_court_revived_under_a_stopped_ref_timeout_does_not_kick_off_under_it() {
        // Order B. Before the fix the break started under the timeout, and the first
        // half kicked off with REF TIMEOUT still on screen.
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        tm.start_ref_timeout(start).unwrap();
        assert!(matches!(
            tm.timeout_state,
            Some(TimeoutState::Ref(ClockState::Stopped { .. }))
        ));

        assert_eq!(
            tm.revive_court(revived_game("13"), start + Duration::from_secs(5)),
            Ok(false)
        );

        tm.update(start + Duration::from_secs(70)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            }
        );
        assert!(tm.timeout_state.is_some(), "the timeout is still on screen");

        tm.end_timeout(start + Duration::from_secs(100)).unwrap();
        assert_counting_down(&tm, 60);

        tm.update(start + Duration::from_secs(161)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.timeout_state, None);
    }

    #[test]
    fn a_court_revived_with_no_timeout_counts_down_at_once() {
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);

        assert_eq!(tm.revive_court(revived_game("13"), start), Ok(true));
        assert_counting_down(&tm, 60);
    }

    // ---- The order TIME EDIT uses when a schedule reply was held while it was open ----

    #[test]
    fn time_edit_cancel_then_held_revive_counts_to_the_start() {
        // TIME EDIT opened on a parked court (EditTime stops the clock), CANCEL, then
        // the held reply revives the court: the break counts down as normal.
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        assert_eq!(tm.stop_clock(start), Ok(()));
        assert_eq!(
            tm.revive_court(revived_game("13"), start + Duration::from_secs(2)),
            Ok(true)
        );
        assert_counting_down(&tm, 60);
    }

    #[test]
    fn time_edit_apply_after_held_revive_keeps_the_operator_time() {
        // The held reply revives the court first; then the operator's changed time is
        // set with the clock stopped around it, and the break counts from that time.
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        assert_eq!(tm.revive_court(revived_game("13"), start), Ok(true));
        assert_eq!(tm.stop_clock(start + Duration::from_secs(2)), Ok(()));
        assert_eq!(tm.set_game_clock_time(Duration::from_secs(600)), Ok(()));
        tm.start_clock(start + Duration::from_secs(2));
        assert_counting_down(&tm, 600);
    }

    #[test]
    fn apply_before_revive_is_what_crashed() {
        // The old app order: the revive starts the break, and setting the clock on a
        // running clock is refused. The app unwrapped this error and crashed.
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        assert_eq!(tm.revive_court(revived_game("13"), start), Ok(true));
        assert_eq!(
            tm.set_game_clock_time(Duration::ZERO),
            Err(TournamentManagerError::ClockIsRunning)
        );
    }

    #[test]
    fn a_deferred_break_counts_to_the_scheduled_start() {
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        tm.start_ref_timeout(start).unwrap();
        let info = NextGameInfo {
            number: "13".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() + time::Duration::minutes(20)),
        };
        assert_eq!(tm.revive_court(info, start), Ok(false));

        let now = Instant::now();
        tm.end_timeout(now).unwrap();
        let remaining = tm
            .game_clock_time(now)
            .expect("the break counts down once the timeout ends");
        // The upper bound allows the same 2 s `assert_about` does: the engine reads the
        // wall clock and `Instant` separately, and the skew between them can put the
        // result a few microseconds past 20:00.
        assert!(
            remaining > Duration::from_secs(19 * 60)
                && remaining <= Duration::from_secs(20 * 60 + 2),
            "expected 19 to 20 minutes to the scheduled start, got {remaining:?}"
        );
    }

    #[test]
    fn a_deferred_break_past_its_start_is_the_minimum_break() {
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        tm.start_ref_timeout(start).unwrap();
        let info = NextGameInfo {
            number: "13".to_string(),
            timing: None,
            start_time: Some(OffsetDateTime::now_utc() - time::Duration::minutes(5)),
        };
        assert_eq!(tm.revive_court(info, start), Ok(false));

        tm.end_timeout(Instant::now()).unwrap();
        assert_counting_down(&tm, 60);
    }

    #[test]
    fn a_time_edit_during_an_owed_break_survives_the_timeout_end() {
        // Review Focus 1: the operator's TIME EDIT cancels the owed break, so ending
        // the timeout afterwards must not replace the edited time with a fresh countdown.
        initialize();
        let start = Instant::now();
        let mut tm = owed_break(start);

        tm.set_game_clock_time(Duration::from_secs(200)).unwrap();
        tm.end_timeout(start + Duration::from_secs(10)).unwrap();

        assert_eq!(
            tm.game_clock_time(start + Duration::from_secs(10)),
            Some(Duration::from_secs(200)),
            "the operator's edit wins over the owed break"
        );
    }

    #[test]
    fn a_court_finished_again_during_an_owed_break_stays_parked() {
        // Review Focus 1: a REFRESH that finishes the court again cancels the owed break.
        // Built on order A, so ending the timeout also goes through the counting-up path.
        initialize();
        let start = Instant::now();
        let mut tm = parked_under_a_running_ref_timeout(start);
        assert_eq!(
            tm.revive_court(revived_game("13"), start + Duration::from_secs(20)),
            Ok(false)
        );

        tm.set_no_next_game();
        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert!(tm.court_is_parked());
        tm.update(start + Duration::from_secs(120)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
    }

    #[test]
    fn ending_the_timeout_on_an_owed_break_wakes_the_updater() {
        // Review Focus 2: the time updater only wakes on this notification, so without
        // it the deferred countdown would sit frozen on 0:00.
        initialize();
        let start = Instant::now();
        let mut tm = owed_break(start);
        let rx = tm.get_start_stop_rx();
        assert!(
            !*rx.borrow(),
            "fixture check: the updater believes the clock stopped"
        );

        tm.end_timeout(start + Duration::from_secs(10)).unwrap();

        assert!(
            *rx.borrow(),
            "the updater must be told the break clock now runs"
        );
    }

    #[test]
    fn an_owed_break_arms_the_mid_break_reset() {
        // Review Focus 3: the parked court has no reset point, and the deferred
        // countdown must arm one, or the old score stays on screen until kickoff.
        initialize();
        let start = Instant::now();
        let mut tm = owed_break(start);
        assert_eq!(tm.reset_game_time, Duration::ZERO, "fixture check");

        let now = start + Duration::from_secs(10);
        tm.end_timeout(now).unwrap();
        let remaining = tm.game_clock_time(now).expect("the break counts down");
        assert_eq!(
            tm.reset_game_time,
            remaining.saturating_sub(Duration::from_secs(20))
        );
    }

    /// Order A's parked court (under a REF TIMEOUT counting up) with a deferred revive
    /// of game 13 owed to it. Unlike order B, `clock_is_running` is TRUE here while the
    /// timeout is set, so these fixtures catch the payoff clearing the timeout too late.
    fn owed_break_under_a_running_ref_timeout(start: Instant) -> TournamentManager {
        let mut tm = parked_under_a_running_ref_timeout(start);
        assert_eq!(
            tm.revive_court(revived_game("13"), start + Duration::from_secs(20)),
            Ok(false)
        );
        tm
    }

    #[test]
    fn ending_a_running_timeout_on_an_owed_break_keeps_the_updater_running() {
        // Review Focus 2, order A. Parking the court used to tell the updater the clock
        // stopped while the ref timeout clock still counted up, freezing it on screen
        // (problem 4, fixed 2026-11-03). The updater must agree with the engine
        // throughout: running under the timeout, and still running once the owed break
        // takes over.
        initialize();
        let start = Instant::now();
        let mut tm = owed_break_under_a_running_ref_timeout(start);
        let rx = tm.get_start_stop_rx();
        assert!(
            tm.clock_is_running(),
            "fixture check: the timeout clock runs"
        );
        assert!(
            *rx.borrow(),
            "parking the court must not tell the updater the timeout clock stopped"
        );

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert!(tm.clock_is_running(), "the owed break counts down");
        assert_ne!(
            tm.reset_game_time,
            Duration::ZERO,
            "the owed break arms the mid-break reset"
        );
        // The latch is already `true` here, so this cannot see the `running` send
        // itself; that send is pinned by
        // `ending_the_timeout_on_an_owed_break_wakes_the_updater` (stopped timeout).
        assert!(
            *rx.borrow(),
            "the updater must believe the break clock runs"
        );
    }

    #[test]
    fn an_owed_break_under_a_running_timeout_arms_the_mid_break_reset() {
        // Review Focus 3, order A. Parking the court zeroed the reset point; the deferred
        // countdown must arm it, which happens only if the timeout is cleared first.
        initialize();
        let start = Instant::now();
        let mut tm = owed_break_under_a_running_ref_timeout(start);
        assert_eq!(tm.reset_game_time, Duration::ZERO, "fixture check");

        let now = start + Duration::from_secs(30);
        tm.end_timeout(now).unwrap();
        let remaining = tm.game_clock_time(now).expect("the break counts down");
        assert_eq!(
            tm.reset_game_time,
            remaining.saturating_sub(Duration::from_secs(20))
        );
        assert!(
            tm.reset_game_time > Duration::ZERO,
            "the reset point is armed, not left at zero"
        );
    }

    /// The app's TIME EDIT -> END REF TIMEOUT -> APPLY sequence on an owed break: TIME EDIT
    /// stops the clocks, ending the timeout starts the break, and APPLY sets the game
    /// clock. The app's END TIMEOUT handler stops the break again while TIME EDIT is
    /// open; without that second stop, setting the clock is refused (and the app panics).
    fn assert_time_edit_can_apply_after_ending_the_timeout(
        mut tm: TournamentManager,
        now: Instant,
    ) {
        tm.stop_clock(now).unwrap();
        tm.end_timeout(now).unwrap();
        assert!(
            tm.game_clock_running(),
            "ending the timeout starts the break"
        );

        tm.stop_clock(now).unwrap();
        assert_eq!(tm.set_game_clock_time(Duration::from_secs(45)), Ok(()));
    }

    #[test]
    fn time_edit_can_apply_after_ending_a_stopped_timeout_on_an_owed_break() {
        // Final review C1, order B.
        initialize();
        let start = Instant::now();
        assert_time_edit_can_apply_after_ending_the_timeout(
            owed_break(start),
            start + Duration::from_secs(30),
        );
    }

    #[test]
    fn time_edit_can_apply_after_ending_a_running_timeout_on_an_owed_break() {
        // Final review C1, order A.
        initialize();
        let start = Instant::now();
        assert_time_edit_can_apply_after_ending_the_timeout(
            owed_break_under_a_running_ref_timeout(start),
            start + Duration::from_secs(30),
        );
    }

    #[test]
    fn a_deferred_revive_applies_the_games_timing_at_once() {
        // Review Focus 4: the app copies the engine's config only in the schedule
        // handler, so the next game's timing must be in place at the refresh itself.
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        tm.start_ref_timeout(start).unwrap();
        let rule = finals_timing_rule();
        let info = NextGameInfo {
            number: "13".to_string(),
            timing: Some(rule.clone()),
            start_time: None,
        };

        assert_eq!(tm.revive_court(info, start), Ok(false));

        let expected: GameConfig = rule.into();
        assert_eq!(tm.config(), &expected);
    }

    #[test]
    fn court_is_parked_reads_the_game_clock_not_the_timeout_clock() {
        initialize();
        let start = Instant::now();

        let mut tm = parked_court(start);
        assert!(tm.court_is_parked(), "parked, no timeout");
        tm.start_ref_timeout(start).unwrap();
        assert!(
            matches!(
                tm.timeout_state,
                Some(TimeoutState::Ref(ClockState::Stopped { .. }))
            ),
            "fixture check"
        );
        assert!(tm.court_is_parked(), "parked, under a stopped ref timeout");

        let tm = parked_under_a_running_ref_timeout(start);
        assert!(
            tm.court_is_parked(),
            "parked, under a ref timeout whose clock counts up"
        );

        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        assert!(!tm.court_is_parked(), "a running break is not parked");

        tm.start_play_now(start).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf, "fixture check");
        assert!(!tm.court_is_parked(), "a game in play is not parked");
    }

    // ---- A court finished under a running ref timeout (PO ruling 2026-11-03) ----

    /// A break counting down, a REF TIMEOUT counting up, then a REFRESH that finishes
    /// the court -- with the time updater's latch read just before the refresh.
    fn finished_under_a_running_ref_timeout(
        start: Instant,
    ) -> (TournamentManager, watch::Receiver<bool>) {
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        assert!(
            matches!(
                tm.timeout_state,
                Some(TimeoutState::Ref(ClockState::CountingUp { .. }))
            ),
            "fixture check: the ref timeout clock counts up"
        );
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.set_no_next_game();
        (tm, rx)
    }

    #[test]
    fn a_finishing_refresh_under_a_running_ref_timeout_keeps_the_timeout_clock_running() {
        // Problem 4. `set_no_next_game` told the updater "stopped" whenever
        // `clock_is_running` was true, which under a ref timeout is the TIMEOUT clock:
        // the updater stopped redrawing a clock that was still counting up, and the
        // REF TIMEOUT clock froze on screen.
        initialize();
        let start = Instant::now();
        let (tm, mut rx) = finished_under_a_running_ref_timeout(start);

        assert!(
            tm.clock_is_running(),
            "the ref timeout clock still counts up"
        );
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the break is still parked at 0:00"
        );
        assert!(
            !rx.has_changed().unwrap() || *rx.borrow_and_update(),
            "the updater must not be told the clock stopped while the timeout clock runs"
        );
    }

    #[test]
    fn ending_that_timeout_on_a_finished_court_parks_and_tells_the_updater() {
        // With nothing to count down to, ending the timeout restarts nothing. The
        // updater still believes a clock runs, and a stopped clock it believes is
        // running wakes it at once, forever -- the hot loop `set_no_next_game` names.
        initialize();
        let start = Instant::now();
        let (mut tm, mut rx) = finished_under_a_running_ref_timeout(start);
        rx.borrow_and_update();

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert_eq!(tm.current_period(), GamePeriod::BetweenGames);
        assert_eq!(tm.timeout_state, None);
        assert!(!tm.clock_is_running(), "nothing runs on a finished court");
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the break stays parked at 0:00"
        );
        assert!(rx.has_changed().unwrap(), "the updater must be told");
        assert!(!*rx.borrow_and_update(), "...that the clock stopped");
    }

    #[test]
    fn a_site_switch_under_a_running_ref_timeout_keeps_the_timeout_clock_running() {
        // The same freeze in the other park site (code review of this branch,
        // PO ruling 2026-11-03: fold it in). Between games a site switch is refused
        // only while results are queued, so it can happen under a REF TIMEOUT.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_schedule_linked(true);
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.reset_for_site_switch(true, start + Duration::from_secs(20));

        assert!(
            tm.clock_is_running(),
            "the ref timeout clock still counts up"
        );
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the new site names no game, so the break is parked at 0:00"
        );
        assert!(
            !rx.has_changed().unwrap() || *rx.borrow_and_update(),
            "the updater must not be told the clock stopped while the timeout clock runs"
        );

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();
        assert!(!tm.clock_is_running(), "nothing to restart on the new site");
        assert!(rx.has_changed().unwrap(), "the updater must be told");
        assert!(!*rx.borrow_and_update(), "...that the clock stopped");
    }

    // ---- A game picked in Settings under a timeout (problem C, PO 2026-11-03) ----

    #[test]
    fn a_game_picked_on_a_court_parked_under_a_running_ref_timeout_waits_for_the_timeout() {
        // The 11-02 rule a reviving REFRESH follows: the game is recorded at once, the
        // countdown waits for the timeout to end. Counting down under the timeout kicked
        // off with REF TIMEOUT on screen and left the old score up.
        initialize();
        let start = Instant::now();
        let mut tm = parked_under_a_running_ref_timeout(start);

        tm.apply_picked_game(revived_game("13"), start + Duration::from_secs(20))
            .unwrap();

        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the break must not count down under the timeout"
        );
        assert_eq!(
            tm.next_game_info().as_ref().map(|i| i.number.as_str()),
            Some("13"),
            "the picked game shows at once"
        );
        assert!(
            tm.clock_is_running(),
            "the ref timeout clock still counts up"
        );

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert_eq!(tm.timeout_state, None);
        assert!(
            tm.clock_state.is_running(),
            "the break counts down once the timeout ends"
        );
        assert_ne!(
            tm.reset_game_time,
            Duration::ZERO,
            "the mid-break reset is armed"
        );
        // The updater latch is already `true` here (the timeout clock ran), so a check of
        // it cannot fail; the `running` send itself is pinned by
        // `ending_the_timeout_on_an_owed_break_wakes_the_updater` (stopped timeout).
    }

    #[test]
    fn a_game_picked_on_a_parked_court_with_no_timeout_counts_down_at_once() {
        initialize();
        let start = Instant::now();
        let mut tm = parked_court(start);
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.apply_picked_game(revived_game("13"), start).unwrap();

        assert!(tm.clock_state.is_running(), "the break counts down at once");
        assert!(rx.has_changed().unwrap(), "the updater must be told");
        assert!(*rx.borrow(), "...that the clock runs");
    }

    #[test]
    fn a_game_picked_during_a_break_under_a_running_ref_timeout_waits_for_the_timeout() {
        // Not only a parked court (PO ruling 2026-11-03): any Settings pick under a
        // timeout records the game at once and holds the break until the timeout ends.
        // Before, the pick restarted the break under the timeout.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();

        tm.apply_picked_game(revived_game("13"), start + Duration::from_secs(20))
            .unwrap();

        assert!(
            !tm.clock_state.is_running(),
            "the break must not count down under the timeout"
        );
        assert_eq!(
            tm.next_game_info().as_ref().map(|i| i.number.as_str()),
            Some("13"),
            "the picked game shows at once"
        );
        assert!(
            tm.break_owed_after_timeout,
            "the break is owed to the timeout's end"
        );

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert_eq!(tm.timeout_state, None);
        assert!(
            tm.clock_state.is_running(),
            "the break counts down once the timeout ends"
        );
        assert_ne!(
            tm.reset_game_time,
            Duration::ZERO,
            "the mid-break reset is armed"
        );
    }

    #[test]
    fn a_game_picked_under_a_stopped_ref_timeout_does_not_start_the_break() {
        // Problem 1, folded into C (2026-11-03). A pick under a STOPPED ref timeout used
        // to start the break counting down beneath it. TIME EDIT then froze that break,
        // because `EditTime` reads `clock_is_running`, which reports the stopped timeout
        // clock. With the pick held until the timeout ends, that state cannot arise.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        tm.stop_clock(start + Duration::from_secs(15)).unwrap();
        assert!(
            matches!(
                tm.timeout_state,
                Some(TimeoutState::Ref(ClockState::Stopped { .. }))
            ),
            "fixture check: the ref timeout clock is stopped"
        );

        tm.apply_picked_game(revived_game("13"), start + Duration::from_secs(20))
            .unwrap();

        assert!(
            !tm.clock_state.is_running(),
            "the break must not count down under the stopped timeout"
        );
        assert!(!tm.clock_is_running(), "nothing runs on screen");
    }

    #[test]
    fn ending_a_stopped_ref_timeout_after_a_pick_starts_the_owed_break() {
        // The 11-02 rule: the break counts down once the timeout ends, as for a court
        // revived under a stopped timeout (#4144).
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        tm.stop_clock(start + Duration::from_secs(15)).unwrap();
        tm.apply_picked_game(revived_game("13"), start + Duration::from_secs(20))
            .unwrap();
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert!(
            tm.clock_state.is_running(),
            "the break counts down once the timeout ends"
        );
        assert!(rx.has_changed().unwrap(), "the updater must be told");
        assert!(*rx.borrow(), "...that the clock runs");
    }

    // ---- One rule for every break countdown under a timeout (PO ruling 2026-11-03) ----

    #[test]
    fn a_break_restored_under_a_running_ref_timeout_waits_for_the_timeout() {
        // Review F2: the app's restore-after-relaunch path calls `set_next_game` and
        // `apply_next_game_start` directly, so the hold must live in the latter.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();

        tm.set_next_game(revived_game("13"));
        tm.apply_next_game_start(start + Duration::from_secs(20))
            .unwrap();

        assert!(
            !tm.clock_state.is_running(),
            "the break must not count down under the timeout"
        );
        assert!(
            tm.break_owed_after_timeout,
            "the break is owed to the timeout's end"
        );

        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert_eq!(tm.timeout_state, None);
        assert!(
            tm.clock_state.is_running(),
            "the break counts down once the timeout ends"
        );
    }

    #[test]
    fn a_pick_under_a_timeout_keeps_the_breaks_own_reset_point() {
        // Review F1. Same as an ordinary mid-break pick, which keeps the reset point (see
        // `apply_next_game_start`'s arming comment). Re-arming it against the 60 s
        // minimum break gave 60 - 120 = 0, holding the old score on screen until kickoff.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(GameConfig {
            post_game_duration: Duration::from_secs(120),
            ..revived_court_config()
        });
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        // An armed reset point the break has not reached yet.
        tm.reset_game_time = Duration::from_secs(180);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();

        tm.apply_picked_game(revived_game("13"), start + Duration::from_secs(20))
            .unwrap();
        tm.end_timeout(start + Duration::from_secs(30)).unwrap();

        assert_eq!(
            tm.reset_game_time,
            Duration::from_secs(180),
            "the break keeps its own reset point"
        );
    }

    // ---- Code review round 4 ----

    #[test]
    fn a_break_expiring_under_a_running_ref_timeout_keeps_the_timeout_clock() {
        // Review G2: the third park site, `update()`'s between-games expiry.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(60));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        // No known path reaches this state; the guard keeps the three park sites giving
        // one answer.
        tm.clock_state = ClockState::CountingDown {
            start_time: start,
            time_remaining_at_start: Duration::from_secs(60),
        };
        tm.next_game = None;
        tm.no_next_game = true;
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.update(start + Duration::from_secs(61)).unwrap();

        assert!(
            tm.clock_is_running(),
            "the ref timeout clock still counts up"
        );
        assert!(
            !rx.has_changed().unwrap() || *rx.borrow_and_update(),
            "the updater must not be told the clock stopped while the timeout clock runs"
        );
    }

    #[test]
    fn forgetting_the_next_game_also_forgets_the_owed_break() {
        // Review G4. With the game forgotten nothing is owed; left set, ending the
        // timeout ran the owed branch with no next game and failed.
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        tm.start_ref_timeout(start + Duration::from_secs(10))
            .unwrap();
        tm.apply_picked_game(revived_game("13"), start + Duration::from_secs(20))
            .unwrap();
        assert!(
            tm.break_owed_after_timeout,
            "fixture check: the break is owed"
        );

        tm.clear_portal_next_game();

        assert!(!tm.break_owed_after_timeout, "no game, nothing owed");
        assert_eq!(tm.end_timeout(start + Duration::from_secs(30)), Ok(()));
    }

    #[test]
    fn a_site_switch_from_a_running_break_with_no_timeout_tells_the_updater_stopped() {
        initialize();
        let start = Instant::now();
        let mut tm = TournamentManager::new(revived_court_config());
        tm.set_schedule_linked(true);
        tm.set_next_game(revived_game("12"));
        tm.set_period_and_game_clock_time(GamePeriod::BetweenGames, Duration::from_secs(300));
        tm.start_clock(start);
        let mut rx = tm.get_start_stop_rx();
        rx.borrow_and_update();

        tm.reset_for_site_switch(true, start + Duration::from_secs(20));

        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            },
            "the new site names no game, so the break is parked at 0:00"
        );
        assert!(rx.has_changed().unwrap(), "the updater must be told");
        assert!(!*rx.borrow(), "...that the clock stopped");
    }

    fn sd_max_config() -> GameConfig {
        GameConfig {
            sudden_death_max: Some(Duration::from_secs(300)),
            ..Default::default()
        }
    }

    /// Puts `tm` in `PreSuddenDeath` with 10 s left, running from `start`, then ticks the
    /// shipping updater at the break's expiry so the engine itself enters sudden death.
    /// Returns the instant sudden death began.
    fn tick_into_sudden_death(tm: &mut TournamentManager, start: Instant) -> Instant {
        tm.set_period_and_game_clock_time(GamePeriod::PreSuddenDeath, Duration::from_secs(10));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        let sd_start = start + Duration::from_secs(10);
        let (kind, _) = tm.updater_tick(sd_start).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        sd_start
    }

    #[test]
    fn sd_with_max_enters_counting_down() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        let sd_start = tick_into_sudden_death(&mut tm, start);

        assert_eq!(tm.game_clock_time(sd_start), Some(Duration::from_secs(300)));
        let later = sd_start + Duration::from_secs(10);
        tm.updater_tick(later).unwrap();
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(later), Some(Duration::from_secs(290)));
    }

    #[test]
    fn sd_with_max_after_overtime_counts_down() {
        initialize();
        let config = GameConfig {
            overtime_allowed: true,
            ..sd_max_config()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::OvertimeFirstHalf, Duration::from_secs(10));
        tm.set_game_start(start);
        tm.start_game_clock(start);

        // Level all the way: overtime first half, overtime half time, overtime second half,
        // the confirm window, then the break before sudden death.
        let mut now = start;
        let mut seen = vec![tm.current_period];
        while tm.current_period != GamePeriod::SuddenDeath {
            now += Duration::from_secs(1);
            assert!(
                now < start + Duration::from_secs(3600),
                "never reached sudden death; periods seen: {seen:?}"
            );
            tm.updater_tick(now).unwrap();
            if seen.last() != Some(&tm.current_period) {
                seen.push(tm.current_period);
            }
        }
        assert_eq!(
            seen,
            vec![
                GamePeriod::OvertimeFirstHalf,
                GamePeriod::OvertimeHalfTime,
                GamePeriod::OvertimeSecondHalf,
                GamePeriod::PreSuddenDeath,
                GamePeriod::SuddenDeath,
            ]
        );
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(300)));
        let later = now + Duration::from_secs(10);
        tm.updater_tick(later).unwrap();
        assert_eq!(tm.game_clock_time(later), Some(Duration::from_secs(290)));
    }

    #[test]
    fn sd_start_play_now_counts_down() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let now = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::PreSuddenDeath, Duration::from_secs(15));
        assert_eq!(tm.start_play_now(now), Ok(()));
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(300)));
        let later = now + Duration::from_secs(10);
        tm.updater_tick(later).unwrap();
        assert_eq!(tm.game_clock_time(later), Some(Duration::from_secs(290)));
    }

    #[test]
    fn ref_timeout_resumes_sd_countdown() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        let sd_start = tick_into_sudden_death(&mut tm, start);

        let to_start = sd_start + Duration::from_secs(60);
        tm.updater_tick(to_start).unwrap();
        assert_eq!(tm.game_clock_time(to_start), Some(Duration::from_secs(240)));
        tm.start_ref_timeout(to_start).unwrap();

        let mid = to_start + Duration::from_secs(15);
        tm.updater_tick(mid).unwrap();
        assert_eq!(tm.game_clock_time(mid), Some(Duration::from_secs(240)));

        let to_end = to_start + Duration::from_secs(30);
        tm.end_timeout(to_end).unwrap();
        assert_eq!(tm.game_clock_time(to_end), Some(Duration::from_secs(240)));

        let later = to_end + Duration::from_secs(10);
        tm.updater_tick(later).unwrap();
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(later), Some(Duration::from_secs(230)));
    }

    #[test]
    fn sd_with_max_next_update_time_on_the_countdown_second() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let now = Instant::now();
        // 4:59.75 left: the display next changes when 4:59 is reached, 0.75 s from now. A
        // fractional clock is what tells the two roundings apart: from a whole-second start
        // both give the same instant.
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, Duration::from_millis(299_750));
        tm.start_game_clock(now);
        assert_eq!(
            tm.next_update_time(now),
            Some(now + Duration::from_millis(750))
        );
        let later = now + Duration::from_secs(1);
        assert_eq!(
            tm.game_clock_time(later),
            Some(Duration::from_millis(298_750))
        );
    }

    #[test]
    fn sd_zero_max_plays_unlimited() {
        initialize();
        let config = GameConfig {
            sudden_death_max: Some(Duration::ZERO),
            ..Default::default()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        let sd_start = tick_into_sudden_death(&mut tm, start);

        assert_eq!(tm.game_clock_time(sd_start), Some(Duration::ZERO));
        let later = sd_start + Duration::from_secs(10);
        tm.updater_tick(later).unwrap();
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(later), Some(Duration::from_secs(10)));
    }

    #[test]
    fn sd_without_max_unchanged() {
        initialize();
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        let sd_start = tick_into_sudden_death(&mut tm, start);

        assert_eq!(tm.game_clock_time(sd_start), Some(Duration::ZERO));
        // Far past any maximum an event could set: still sudden death, still counting up.
        let later = sd_start + Duration::from_secs(3 * 3600);
        let (kind, _) = tm.updater_tick(later).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(
            tm.game_clock_time(later),
            Some(Duration::from_secs(3 * 3600))
        );
        // `next_update_time` keeps counting-up rounding.
        let now = later + Duration::from_millis(250);
        assert_eq!(
            tm.next_update_time(now),
            Some(now + Duration::from_millis(750))
        );
    }

    /// Puts `tm` in a limited sudden death with `left` on a running clock started at `start`.
    fn running_sd_with(tm: &mut TournamentManager, start: Instant, left: Duration) {
        tm.set_period_and_game_clock_time(GamePeriod::SuddenDeath, left);
        tm.set_game_start(start);
        tm.start_game_clock(start);
        assert_eq!(tm.game_clock_time(start), Some(left));
    }

    /// The instant the open score-confirmation window closes on its own.
    fn window_closes_at(tm: &TournamentManager) -> Instant {
        let pause = tm
            .time_pause_confirmation
            .as_ref()
            .expect("the confirmation window should be open");
        pause.pause_began + pause.duration_of_pause
    }

    const LEVEL: BlackWhiteBundle<u8> = BlackWhiteBundle { black: 0, white: 0 };
    const BLACK_AHEAD: BlackWhiteBundle<u8> = BlackWhiteBundle { black: 1, white: 0 };

    #[test]
    fn sd_expiry_ends_level_via_window() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(2));

        let (kind, _) = tm.updater_tick(start + Duration::from_secs(1)).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);

        let (kind, _) = tm.updater_tick(start + Duration::from_secs(3)).unwrap();
        assert_eq!(kind, TickKind::ConfirmScores, "0:00 opens the window");
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);

        let after = window_closes_at(&tm) + Duration::from_secs(1);
        let (kind, _) = tm.updater_tick(after).unwrap();
        assert_eq!(kind, TickKind::AutoConfirmScores);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.scores, LEVEL);
        assert_eq!(tm.last_game_info().unwrap().scores, LEVEL);
    }

    #[test]
    fn expiry_window_score_edit_ends_with_winner() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(2));

        let at_expiry = start + Duration::from_secs(3);
        let (kind, _) = tm.updater_tick(at_expiry).unwrap();
        assert_eq!(kind, TickKind::ConfirmScores);

        let edit = at_expiry + Duration::from_secs(2);
        tm.set_scores(BLACK_AHEAD, edit);
        tm.end_confirm_pause(edit).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.scores, BLACK_AHEAD);
        assert_eq!(tm.last_game_info().unwrap().scores, BLACK_AHEAD);
    }

    #[test]
    fn disallowed_goal_resumes_remaining_countdown() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(10));

        let goal_at = start + Duration::from_secs(7);
        let (kind, _) = tm.updater_tick(goal_at).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.game_clock_time(goal_at), Some(Duration::from_secs(3)));
        tm.add_deciding_goal(Color::Black, 4, goal_at).unwrap();
        assert!(tm.in_score_confirm_pause());

        let resume = goal_at + Duration::from_secs(5);
        tm.set_scores(LEVEL, resume);
        tm.end_confirm_pause(resume).unwrap();
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(resume), Some(Duration::from_secs(3)));

        let later = resume + Duration::from_secs(1);
        let (kind, _) = tm.updater_tick(later).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(
            tm.game_clock_time(later),
            Some(Duration::from_secs(2)),
            "the remaining time counts down"
        );
    }

    #[test]
    fn rugby_shot_at_sd_expiry_waits_then_confirms() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(10),
            ..sd_max_config()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(4));
        tm.start_rugby_penalty_shot(start + Duration::from_secs(2))
            .unwrap();

        // The game clock reaches 0:00 at +4 s; the shot runs until +12 s.
        for secs in [4, 5, 8, 11] {
            let t = start + Duration::from_secs(secs);
            let (kind, _) = tm.updater_tick(t).unwrap();
            assert_eq!(kind, TickKind::NewSnapshot, "at +{secs} s");
            assert_eq!(tm.current_period, GamePeriod::SuddenDeath, "at +{secs} s");
            assert_eq!(tm.game_clock_time(t), Some(Duration::ZERO), "at +{secs} s");
        }

        let shot_over = start + Duration::from_secs(12);
        let (kind, _) = tm.updater_tick(shot_over).unwrap();
        assert_eq!(kind, TickKind::ConfirmScores);

        let after = window_closes_at(&tm) + Duration::from_secs(1);
        let (kind, _) = tm.updater_tick(after).unwrap();
        assert_eq!(kind, TickKind::AutoConfirmScores);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.last_game_info().unwrap().scores, LEVEL);
    }

    #[test]
    fn sd_expiry_sleep_parks_then_ends() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(2));

        // Pins `absorb_lost_time`'s own handling only: in the app it is not reached in
        // sudden death today (`observe_time_jump` returns early, as `models_period` excludes
        // it). Called directly, more time lost than is left parks sudden death at 0:00.
        let wake = start + Duration::from_secs(1);
        tm.absorb_lost_time(wake, Duration::from_secs(10));
        assert_eq!(
            tm.clock_state,
            ClockState::Stopped {
                clock_time: Duration::ZERO
            }
        );
        let (kind, _) = tm.updater_tick(wake).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(wake), Some(Duration::ZERO));

        let restart = wake + Duration::from_secs(20);
        tm.start_clock(restart);
        let (kind, _) = tm.updater_tick(restart).unwrap();
        assert_eq!(kind, TickKind::ConfirmScores);

        let after = window_closes_at(&tm) + Duration::from_secs(1);
        let (kind, _) = tm.updater_tick(after).unwrap();
        assert_eq!(kind, TickKind::AutoConfirmScores);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.last_game_info().unwrap().scores, LEVEL);
    }

    #[test]
    fn sudden_death_resumes_after_confirm_rules() {
        let s = Duration::from_secs;
        // (scores, counts_down, clock_at_pause, resumes)
        let table = [
            (LEVEL, true, s(0), false),
            (LEVEL, true, s(3), true),
            (LEVEL, false, s(0), true),
            (BLACK_AHEAD, true, s(3), false),
            (BLACK_AHEAD, false, s(30), false),
        ];
        for (scores, counts_down, clock_at_pause, resumes) in table {
            assert_eq!(
                sudden_death_resumes_after_confirm(scores, counts_down, clock_at_pause),
                resumes,
                "scores {scores:?}, counts_down {counts_down}, clock at pause {clock_at_pause:?}"
            );
        }
    }

    const WHITE_AHEAD: BlackWhiteBundle<u8> = BlackWhiteBundle { black: 1, white: 2 };

    /// A two-half game, or a one-period game when `period` is the first half, with both kinds
    /// of break `brk` long.
    fn confirm_config(period: GamePeriod, brk: Duration, minimum_break: Duration) -> GameConfig {
        GameConfig {
            single_half: period == GamePeriod::FirstHalf,
            overtime_allowed: true,
            sudden_death_allowed: true,
            pre_overtime_break: brk,
            pre_sudden_death_duration: brk,
            minimum_break,
            ..Default::default()
        }
    }

    /// Opens the score-confirmation window by hand, because `pause_for_confirm` does not
    /// accept every period these tables cover.
    fn open_window_at(
        config: GameConfig,
        period: GamePeriod,
        scores: BlackWhiteBundle<u8>,
        clock_at_pause: Duration,
        now: Instant,
    ) -> TournamentManager {
        let mut tm = TournamentManager::new(config);
        tm.set_period_and_game_clock_time(period, clock_at_pause);
        tm.set_game_start(now);
        tm.scores = scores;
        tm.time_pause_confirmation = Some(ConfirmPause {
            pause_began: now,
            duration_of_pause: tm.confirm_pause_duration(),
            clock_time: clock_at_pause,
        });
        tm
    }

    fn window_length(tm: &TournamentManager) -> Duration {
        tm.time_pause_confirmation
            .as_ref()
            .expect("the confirmation window should be open")
            .duration_of_pause
    }

    const LAST_SCHEDULED_PERIODS: [GamePeriod; 3] = [
        GamePeriod::FirstHalf,
        GamePeriod::SecondHalf,
        GamePeriod::OvertimeSecondHalf,
    ];

    #[test]
    fn confirm_countdown_lengths() {
        initialize();
        let s = Duration::from_secs;
        let now = Instant::now();
        // (break to come, minimum break, level, length of the window)
        let table = [
            (s(180), s(600), true, s(145)),
            (s(180), s(600), false, s(90)),
            (s(60), s(600), true, s(25)),
            (s(60), s(600), false, s(25)),
            (s(45), s(600), true, Duration::from_millis(22_500)),
            (s(45), s(600), false, Duration::from_millis(22_500)),
            (s(180), s(90), true, s(55)),
            (s(180), s(90), false, s(45)),
        ];
        for period in LAST_SCHEDULED_PERIODS {
            for (brk, minimum_break, level, expected) in table {
                let scores = if level { LEVEL } else { BLACK_AHEAD };
                // The other break gets a length no row expects, so reading it would fail.
                let mut config = confirm_config(period, brk, minimum_break);
                if period == GamePeriod::OvertimeSecondHalf {
                    config.pre_overtime_break = s(20);
                } else {
                    config.pre_sudden_death_duration = s(20);
                }
                let tm = open_window_at(config, period, scores, Duration::ZERO, now);
                assert_eq!(
                    window_length(&tm),
                    expected,
                    "{period}, break {brk:?}, minimum break {minimum_break:?}, level {level}"
                );
            }

            // No break to leave time for: half the minimum break, whatever the score.
            for scores in [LEVEL, BLACK_AHEAD] {
                let config = GameConfig {
                    overtime_allowed: false,
                    sudden_death_allowed: false,
                    ..confirm_config(period, s(180), s(600))
                };
                let tm = open_window_at(config, period, scores, Duration::ZERO, now);
                assert_eq!(window_length(&tm), s(300), "{period}, no extra time");
            }
        }

        // With no overtime, a scheduled period leads to the break before sudden death.
        for period in [GamePeriod::FirstHalf, GamePeriod::SecondHalf] {
            let config = GameConfig {
                overtime_allowed: false,
                pre_overtime_break: s(20),
                ..confirm_config(period, s(180), s(600))
            };
            let tm = open_window_at(config, period, LEVEL, Duration::ZERO, now);
            assert_eq!(window_length(&tm), s(145), "{period}, sudden death only");
        }

        for scores in [LEVEL, BLACK_AHEAD] {
            let period = GamePeriod::SuddenDeath;
            let config = confirm_config(period, s(180), s(600));
            let tm = open_window_at(config, period, scores, s(30), now);
            assert_eq!(window_length(&tm), s(300), "sudden death");
        }
    }

    /// A second half with a 3:00 break to come, whose window has just opened the way the clock
    /// updater opens it. Returns the instant it opened.
    fn confirm_window_after_second_half(
        scores: BlackWhiteBundle<u8>,
    ) -> (TournamentManager, Instant) {
        initialize();
        let s = Duration::from_secs;
        let mut tm = TournamentManager::new(confirm_config(GamePeriod::SecondHalf, s(180), s(600)));
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, s(5));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        tm.set_scores(scores, start);
        let opened = start + s(5);
        let (kind, _) = tm.updater_tick(opened).unwrap();
        assert_eq!(kind, TickKind::ConfirmScores);
        (tm, opened)
    }

    #[test]
    fn an_edit_to_a_tie_lengthens_the_countdown() {
        let s = Duration::from_secs;
        let (mut tm, opened) =
            confirm_window_after_second_half(BlackWhiteBundle { black: 2, white: 1 });
        assert_eq!(window_length(&tm), s(90));

        tm.set_scores(BlackWhiteBundle { black: 2, white: 2 }, opened + s(10));
        assert_eq!(window_length(&tm), s(145));
        assert_eq!(
            tm.time_pause_confirmation.as_ref().unwrap().pause_began,
            opened,
            "the window still counts from the final buzzer"
        );
        assert_eq!(tm.confirm_outcome(), Some(ConfirmOutcome::ExtraTime));

        // 35 seconds of the 3:00 break are left when the longer window closes.
        assert!(!tm.pause_has_ended(opened + s(144)));
        let closes = opened + s(145);
        let (kind, snap) = tm.updater_tick(closes).unwrap();
        assert_eq!(kind, TickKind::AutoConfirmScores);
        assert_eq!(snap.current_period, GamePeriod::PreOvertime);
        assert_eq!(snap.secs_in_period, 35);
    }

    #[test]
    fn an_edit_never_shortens_the_countdown() {
        let s = Duration::from_secs;
        let (mut tm, opened) =
            confirm_window_after_second_half(BlackWhiteBundle { black: 2, white: 2 });
        assert_eq!(window_length(&tm), s(145));

        tm.set_scores(BlackWhiteBundle { black: 3, white: 2 }, opened + s(10));
        assert_eq!(window_length(&tm), s(145));
        assert_eq!(tm.confirm_outcome(), Some(ConfirmOutcome::GameEnds));
    }

    /// What confirming does, and that closing the window then does it.
    #[test]
    fn confirm_outcome_table() {
        initialize();
        let s = Duration::from_secs;
        let now = Instant::now();
        let check = |config: GameConfig, period, scores, clock_at_pause, outcome, next| {
            let label = format!(
                "{period}, {scores}, overtime {}, sudden death {}, clock at pause {clock_at_pause:?}",
                config.overtime_allowed, config.sudden_death_allowed
            );
            let mut tm = open_window_at(config, period, scores, clock_at_pause, now);
            assert_eq!(tm.confirm_outcome(), Some(outcome), "{label}");
            tm.end_confirm_pause(now + s(1)).unwrap();
            assert_eq!(tm.current_period, next, "{label}");
            assert_eq!(tm.confirm_outcome(), None, "window closed: {label}");
        };

        use ConfirmOutcome::{EndsTied, ExtraTime, GameEnds};
        use GamePeriod::{BetweenGames, PreOvertime, PreSuddenDeath, SuddenDeath};
        for period in LAST_SCHEDULED_PERIODS {
            for overtime_allowed in [true, false] {
                for sudden_death_allowed in [true, false] {
                    let config = GameConfig {
                        overtime_allowed,
                        sudden_death_allowed,
                        ..confirm_config(period, s(180), s(600))
                    };
                    for decided in [BLACK_AHEAD, WHITE_AHEAD] {
                        check(
                            config.clone(),
                            period,
                            decided,
                            Duration::ZERO,
                            GameEnds,
                            BetweenGames,
                        );
                    }
                    let (outcome, next) =
                        if overtime_allowed && period != GamePeriod::OvertimeSecondHalf {
                            (ExtraTime, PreOvertime)
                        } else if sudden_death_allowed {
                            (ExtraTime, PreSuddenDeath)
                        } else {
                            (EndsTied, BetweenGames)
                        };
                    check(config, period, LEVEL, Duration::ZERO, outcome, next);
                }
            }
        }

        // Sudden death: the same one carries on if there is time left to play.
        let timed = sd_max_config();
        let sd = SuddenDeath;
        check(timed.clone(), sd, LEVEL, s(3), ExtraTime, SuddenDeath);
        check(timed.clone(), sd, LEVEL, s(0), EndsTied, BetweenGames);
        check(timed, sd, BLACK_AHEAD, s(3), GameEnds, BetweenGames);
        let untimed = confirm_config(sd, s(180), s(600));
        check(untimed.clone(), sd, LEVEL, s(30), ExtraTime, SuddenDeath);
        check(untimed, sd, BLACK_AHEAD, s(30), GameEnds, BetweenGames);

        // No window open.
        let config = confirm_config(GamePeriod::SecondHalf, s(180), s(600));
        let mut tm = TournamentManager::new(config.clone());
        tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::ZERO);
        assert_eq!(tm.confirm_outcome(), None);

        // A window left open in a period that never ends a game, such as the first half of a
        // two-half game, has no outcome: closing it only clears it.
        let mut tm = open_window_at(config, GamePeriod::FirstHalf, LEVEL, s(30), now);
        assert_eq!(tm.confirm_outcome(), None);
        tm.end_confirm_pause(now + s(1)).unwrap();
        assert_eq!(tm.current_period, GamePeriod::FirstHalf);
        assert!(!tm.in_score_confirm_pause());
    }

    /// A one-period game (or a two-half one, if `single_half` is off) with 5 s left of its first
    /// half, running from the returned instant, and a 1:00 break before overtime.
    fn first_half_about_to_end(
        single_half: bool,
        scores: BlackWhiteBundle<u8>,
    ) -> (TournamentManager, Instant) {
        initialize();
        let s = Duration::from_secs;
        let config = GameConfig {
            single_half,
            ..confirm_config(GamePeriod::FirstHalf, s(60), s(600))
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, s(5));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        tm.set_scores(scores, start);
        (tm, start)
    }

    #[test]
    fn one_period_game_opens_the_window_at_zero() {
        for (scores, next) in [
            (BLACK_AHEAD, GamePeriod::BetweenGames),
            (LEVEL, GamePeriod::PreOvertime),
        ] {
            let (mut tm, start) = first_half_about_to_end(true, scores);
            let zero = start + Duration::from_secs(5);

            let (kind, snap) = tm.updater_tick(zero).unwrap();
            assert_eq!(kind, TickKind::ConfirmScores, "{scores}");
            assert_eq!(snap.current_period, GamePeriod::FirstHalf, "{scores}");
            assert_eq!(snap.secs_in_period, 0, "{scores}");
            assert_eq!(window_closes_at(&tm), zero + Duration::from_secs(25));

            let (kind, _) = tm.updater_tick(window_closes_at(&tm)).unwrap();
            assert_eq!(kind, TickKind::AutoConfirmScores, "{scores}");
            assert_eq!(tm.current_period, next, "{scores}");
        }
    }

    #[test]
    fn first_half_of_a_two_half_game_opens_no_window() {
        for scores in [BLACK_AHEAD, LEVEL] {
            let (mut tm, start) = first_half_about_to_end(false, scores);
            let (kind, snap) = tm.updater_tick(start + Duration::from_secs(5)).unwrap();
            assert_eq!(kind, TickKind::NewSnapshot, "{scores}");
            assert_eq!(snap.current_period, GamePeriod::HalfTime, "{scores}");
            assert!(!tm.in_score_confirm_pause(), "{scores}");
        }
    }

    /// The app sounds the end-of-period buzzer on the change of `secs_in_period` to 0 in a
    /// playing period, so that change must come exactly once.
    #[test]
    fn one_period_game_reaches_zero_once() {
        for scores in [BLACK_AHEAD, LEVEL] {
            let (mut tm, start) = first_half_about_to_end(true, scores);
            let mut now = start + Duration::from_secs(2);
            let mut shown = tm.updater_tick(now).unwrap().1.secs_in_period;
            let mut zeros = 0;
            let mut break_began = None;
            while break_began.is_none_or(|at| now < at + Duration::from_secs(2)) {
                now += Duration::from_millis(100);
                assert!(
                    now < start + Duration::from_secs(60),
                    "the break never came"
                );
                let (_, snap) = tm.updater_tick(now).unwrap();
                if snap.current_period == GamePeriod::FirstHalf {
                    if snap.secs_in_period == 0 && shown != 0 {
                        zeros += 1;
                    }
                } else if break_began.is_none() {
                    break_began = Some(now);
                }
                shown = snap.secs_in_period;
            }
            assert_eq!(zeros, 1, "{scores}");
        }
    }

    #[test]
    fn a_goal_in_a_one_period_window_then_confirm_ends_the_game() {
        let (mut tm, start) = first_half_about_to_end(true, LEVEL);
        let zero = start + Duration::from_secs(5);
        assert_eq!(tm.updater_tick(zero).unwrap().0, TickKind::ConfirmScores);

        let goal_at = zero + Duration::from_secs(3);
        tm.add_score(Color::Black, 7, goal_at);
        assert_eq!(tm.current_period, GamePeriod::FirstHalf);
        assert_eq!(tm.confirm_outcome(), Some(ConfirmOutcome::GameEnds));

        tm.end_confirm_pause(goal_at + Duration::from_secs(1))
            .unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.last_game_info().unwrap().scores, BLACK_AHEAD);
    }

    /// Adds a goal by White's number 7 from the confirm page and checks all three places it
    /// lands: the score, the goal list (stamped `stamp` seconds) and the recent scorer.
    fn check_confirm_goal(tm: &mut TournamentManager, now: Instant, stamp: f32) {
        let period = tm.current_period;
        let mut scores = tm.get_scores();
        scores.white += 1;

        assert!(tm.add_goal_in_confirm(Color::White, 7, now), "{period}");
        assert_eq!(tm.get_scores(), scores, "{period}");
        assert_eq!(
            tm.current_game_stats.goals().last(),
            Some(&(7, "light".to_string(), period, stamp)),
            "{period}"
        );
        assert_eq!(
            tm.recent_goal,
            Some((Color::White, 7, period, Duration::from_secs_f32(stamp))),
            "{period}"
        );
        assert!(
            tm.in_score_confirm_pause(),
            "{period}: the window stays open"
        );
        assert_eq!(tm.current_period, period);
    }

    #[test]
    fn confirm_goal_is_stamped_one_second_before_the_end() {
        let s = Duration::from_secs;
        let (mut tm, opened) = confirm_window_after_second_half(BLACK_AHEAD);
        check_confirm_goal(&mut tm, opened + s(3), 1.0);
        let snap = tm.generate_snapshot(opened + s(4)).unwrap();
        assert_eq!(snap.recent_goal, Some((Color::White, 7)), "on the stream");

        let (mut tm, start) = first_half_about_to_end(true, BLACK_AHEAD);
        let zero = start + s(5);
        assert_eq!(tm.updater_tick(zero).unwrap().0, TickKind::ConfirmScores);
        check_confirm_goal(&mut tm, zero + s(3), 1.0);

        let period = GamePeriod::OvertimeSecondHalf;
        let config = confirm_config(period, s(180), s(600));
        let mut tm = TournamentManager::new(config);
        tm.set_period_and_game_clock_time(period, s(5));
        tm.set_game_start(start);
        tm.start_game_clock(start);
        assert_eq!(tm.updater_tick(zero).unwrap().0, TickKind::ConfirmScores);
        check_confirm_goal(&mut tm, zero + s(3), 1.0);
    }

    #[test]
    fn confirm_goal_in_sudden_death_takes_the_stopped_time() {
        initialize();
        let s = Duration::from_secs;
        let start = Instant::now();
        let untimed = confirm_config(GamePeriod::SuddenDeath, s(180), s(600));
        // (config, clock at the start, clock 20 s later, when the first goal stops it)
        for (config, at_start, stopped_at) in
            [(sd_max_config(), s(150), 130.0), (untimed, s(30), 50.0)]
        {
            let mut tm = TournamentManager::new(config);
            running_sd_with(&mut tm, start, at_start);
            let goal_at = start + s(20);
            tm.add_deciding_goal(Color::Black, 4, goal_at).unwrap();
            check_confirm_goal(&mut tm, goal_at + s(3), stopped_at);
            assert_eq!(tm.current_game_stats.goals().len(), 2);
        }
    }

    #[test]
    fn confirm_goal_after_a_maximum_ran_out_is_stamped_one_second() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(2));
        let ran_out = start + Duration::from_secs(3);
        assert_eq!(tm.updater_tick(ran_out).unwrap().0, TickKind::ConfirmScores);
        check_confirm_goal(&mut tm, ran_out + Duration::from_secs(3), 1.0);
    }

    #[test]
    fn confirm_goal_after_the_window_closed_changes_nothing() {
        let (mut tm, opened) = confirm_window_after_second_half(BLACK_AHEAD);
        check_confirm_goal(&mut tm, opened + Duration::from_secs(3), 1.0);
        tm.add_score(Color::Black, 2, opened + Duration::from_secs(4));

        let closed = window_closes_at(&tm);
        assert_eq!(
            tm.updater_tick(closed).unwrap().0,
            TickKind::AutoConfirmScores
        );
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        let scores = tm.get_scores();
        let last_game = tm.last_game_info().unwrap().clone();
        assert_eq!(last_game.stats.goals().len(), 2);
        let this_game = tm.current_game_stats.goals();

        assert!(!tm.add_goal_in_confirm(Color::White, 7, closed));
        assert_eq!(tm.get_scores(), scores);
        let after = tm.last_game_info().unwrap();
        assert_eq!(after.scores, last_game.scores);
        assert_eq!(after.stats.goals(), last_game.stats.goals());
        assert_eq!(tm.current_game_stats.goals(), this_game);
    }

    #[test]
    fn lowering_the_total_keeps_the_goal_record() {
        let (mut tm, opened) = confirm_window_after_second_half(LEVEL);
        let now = opened + Duration::from_secs(3);
        check_confirm_goal(&mut tm, now, 1.0);
        let goals = tm.current_game_stats.goals();

        tm.set_scores(LEVEL, now);
        assert_eq!(tm.get_scores(), LEVEL);
        assert_eq!(tm.current_game_stats.goals(), goals);
        assert_eq!(goals.len(), 1);
    }

    #[test]
    fn confirm_score_change_moves_the_total_by_one_and_stops_at_zero() {
        let (mut tm, opened) = confirm_window_after_second_half(LEVEL);
        let now = opened + Duration::from_secs(3);
        check_confirm_goal(&mut tm, now, 1.0);
        let goals = tm.current_game_stats.goals();

        // (colour, up, black, white)
        for (color, increase, black, white) in [
            (Color::Black, true, 1, 1),
            (Color::Black, true, 2, 1),
            (Color::White, false, 2, 0),
            (Color::White, false, 2, 0),
            (Color::Black, false, 1, 0),
        ] {
            assert!(tm.change_score_in_confirm(color, increase, now));
            assert_eq!(tm.get_scores(), BlackWhiteBundle { black, white });
        }
        assert_eq!(tm.current_game_stats.goals(), goals, "the goal list stays");
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.current_period, GamePeriod::SecondHalf);

        tm.set_scores(
            BlackWhiteBundle {
                black: 255,
                white: 0,
            },
            now,
        );
        assert!(tm.change_score_in_confirm(Color::Black, true, now));
        assert_eq!(tm.get_scores().black, 255);
    }

    #[test]
    fn confirm_score_change_does_not_end_sudden_death() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(150));
        let goal_at = start + Duration::from_secs(20);
        tm.add_deciding_goal(Color::Black, 4, goal_at).unwrap();

        let now = goal_at + Duration::from_secs(1);
        assert!(tm.change_score_in_confirm(Color::Black, false, now));
        assert_eq!(tm.confirm_outcome(), Some(ConfirmOutcome::ExtraTime));
        assert!(tm.change_score_in_confirm(Color::White, true, now));
        assert_eq!(tm.confirm_outcome(), Some(ConfirmOutcome::GameEnds));
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.current_game_stats.goals().len(), 1);
    }

    #[test]
    fn confirm_score_change_after_the_window_closed_is_refused() {
        let (mut tm, _) = confirm_window_after_second_half(BLACK_AHEAD);
        let closed = window_closes_at(&tm);
        tm.updater_tick(closed).unwrap();
        assert!(!tm.in_score_confirm_pause());

        assert!(!tm.change_score_in_confirm(Color::White, true, closed));
        assert_eq!(tm.get_scores(), BLACK_AHEAD);
        assert_eq!(tm.last_game_info().unwrap().scores, BLACK_AHEAD);
    }

    #[test]
    fn confirm_countdown_runs_unless_the_clock_was_stopped_by_hand() {
        initialize();
        let s = Duration::from_secs;
        let start = Instant::now();
        // A game in `period` with `left` on a clock started the way the app starts it, which
        // also tells the clock updater that it runs.
        let playing = |config: GameConfig, period, left| {
            let mut tm = TournamentManager::new(config);
            tm.set_period_and_game_clock_time(period, left);
            tm.set_game_start(start);
            tm.start_clock(start);
            tm
        };

        // The last scheduled period runs out.
        for period in LAST_SCHEDULED_PERIODS {
            let mut tm = playing(confirm_config(period, s(180), s(600)), period, s(5));
            assert!(
                !tm.confirm_countdown_running(),
                "{period}: no window is open"
            );
            assert_eq!(
                tm.updater_tick(start + s(5)).unwrap().0,
                TickKind::ConfirmScores
            );
            assert!(tm.confirm_countdown_running(), "{period}");
            tm.updater_tick(window_closes_at(&tm)).unwrap();
            assert!(
                !tm.confirm_countdown_running(),
                "{period}: the window closed"
            );
        }

        // A sudden death with a maximum runs out.
        let mut tm = playing(sd_max_config(), GamePeriod::SuddenDeath, s(5));
        assert_eq!(
            tm.updater_tick(start + s(5)).unwrap().0,
            TickKind::ConfirmScores
        );
        assert!(tm.confirm_countdown_running(), "the maximum ran out");

        // A goal, then a score edit, decides sudden death.
        let mut tm = playing(sd_max_config(), GamePeriod::SuddenDeath, s(150));
        tm.add_deciding_goal(Color::Black, 4, start + s(5)).unwrap();
        assert!(tm.confirm_countdown_running(), "deciding goal");
        let mut tm = playing(sd_max_config(), GamePeriod::SuddenDeath, s(150));
        tm.set_deciding_scores(BLACK_AHEAD, start + s(5)).unwrap();
        assert!(tm.confirm_countdown_running(), "deciding edit");

        // A goal in a referee timeout: the timeout's own clock was running.
        let mut tm = playing(sd_max_config(), GamePeriod::SuddenDeath, s(150));
        tm.start_ref_timeout(start + s(5)).unwrap();
        tm.add_deciding_goal(Color::Black, 4, start + s(8)).unwrap();
        assert!(tm.confirm_countdown_running(), "goal in a referee timeout");

        // END TIMEOUT on a rugby penalty shot that kept the last period open at 0:00.
        let (mut tm, g) = rugby_shot_outlasts_half(GamePeriod::SecondHalf, true);
        tm.end_game_ending_timeout(g + s(20)).unwrap();
        assert!(tm.confirm_countdown_running(), "END TIMEOUT");

        // Stopped by hand, then the deciding goal: nothing counts down until it is confirmed.
        let mut tm = playing(sd_max_config(), GamePeriod::SuddenDeath, s(150));
        tm.stop_clock(start + s(5)).unwrap();
        tm.add_deciding_goal(Color::Black, 4, start + s(8)).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert!(!tm.confirm_countdown_running(), "stopped by hand");
    }

    #[test]
    fn confirming_the_last_game_on_a_court_leaves_the_clock_stopped() {
        let (mut tm, opened) = confirm_window_after_second_half(BLACK_AHEAD);
        // Recorded while the last game on the court is still being played.
        tm.set_no_next_game();

        let confirmed = opened + Duration::from_secs(3);
        tm.end_confirm_pause(confirmed).unwrap();
        for now in [confirmed, confirmed + Duration::from_secs(3600)] {
            tm.updater_tick(now).unwrap();
            assert_eq!(tm.current_period, GamePeriod::BetweenGames);
            assert_eq!(
                tm.clock_state,
                ClockState::Stopped {
                    clock_time: Duration::ZERO
                }
            );
            assert_eq!(tm.get_scores(), BLACK_AHEAD, "the final score stays up");
        }
        assert!(!*tm.start_stop_tx.borrow());
    }

    /// The operator ends a rugby penalty shot by hand (END TIMEOUT) after a sudden death with
    /// a maximum has reached 0:00 under it. Mirrors the app's `Message::EndTimeout`: the shot
    /// must be seen to end the game, and the window it opens must end it rather than restart
    /// sudden death.
    fn end_rugby_shot_by_hand_at_sd_expiry(final_scores: BlackWhiteBundle<u8>) {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(10),
            ..sd_max_config()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(4));
        tm.start_rugby_penalty_shot(start + Duration::from_secs(2))
            .unwrap();

        let at_zero = start + Duration::from_secs(4);
        let (kind, _) = tm.updater_tick(at_zero).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert_eq!(tm.game_clock_time(at_zero), Some(Duration::ZERO));

        let pressed = start + Duration::from_secs(6);
        assert_eq!(
            tm.timeout_end_would_end_game(pressed),
            Ok(true),
            "ending the shot at 0:00 ends a sudden death with a maximum"
        );
        tm.end_game_ending_timeout(pressed).unwrap();
        assert!(tm.in_score_confirm_pause());

        let confirm = pressed + Duration::from_secs(3);
        tm.set_scores(final_scores, confirm);
        tm.end_confirm_pause(confirm).unwrap();
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.scores, final_scores);
        assert_eq!(tm.last_game_info().unwrap().scores, final_scores);
    }

    #[test]
    fn rugby_shot_ended_by_hand_at_sd_expiry_ends_level() {
        end_rugby_shot_by_hand_at_sd_expiry(LEVEL);
    }

    #[test]
    fn rugby_shot_ended_by_hand_at_sd_expiry_score_edit_ends_with_winner() {
        end_rugby_shot_by_hand_at_sd_expiry(BLACK_AHEAD);
    }

    /// A deciding goal in a sudden death with a maximum must not look like the maximum
    /// running out. The app buzzes when a period whose end stops play publishes
    /// `secs_in_period == 0`, and a counting-down sudden death is such a period
    /// (`period_end_sounds(SuddenDeath, true) == (false, true)`, pinned in the app's
    /// `period_end_sounds_sd`). So the snapshots during the confirmation window must keep
    /// the time that was left, not drop to 0:00.
    #[test]
    fn deciding_goal_in_timed_sd_keeps_the_time_left() {
        initialize();
        let mut tm = TournamentManager::new(sd_max_config());
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(150));

        let goal_at = start + Duration::from_secs(20);
        let (_, before) = tm.updater_tick(goal_at).unwrap();
        assert_eq!(before.secs_in_period, 130);

        tm.add_deciding_goal(Color::Black, 4, goal_at).unwrap();
        assert!(tm.in_score_confirm_pause());
        assert_eq!(tm.game_clock_time(goal_at), Some(Duration::from_secs(130)));

        let snap = tm.generate_snapshot(goal_at).unwrap();
        assert_eq!(snap.current_period, GamePeriod::SuddenDeath);
        assert_eq!(
            snap.secs_in_period, 130,
            "the goal must not read as the maximum running out"
        );

        let mid_window = goal_at + Duration::from_secs(2);
        let (kind, snap) = tm.updater_tick(mid_window).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(snap.current_period, GamePeriod::SuddenDeath);
        assert_eq!(snap.secs_in_period, 130, "the clock stays stopped");

        // The window still ends the game with the goal, as before.
        let after = window_closes_at(&tm) + Duration::from_secs(1);
        let (kind, _) = tm.updater_tick(after).unwrap();
        assert_eq!(kind, TickKind::AutoConfirmScores);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.last_game_info().unwrap().scores, BLACK_AHEAD);
    }

    /// The rugby penalty shot runs out after a sudden death with a maximum reached 0:00
    /// under it, and `update` reaches the shot's end before the updater's `could_end_game`
    /// does (the app calls `update` directly, for example on closing TIME EDIT). The game
    /// must stay in sudden death for the next tick to open the confirmation window, and a
    /// snapshot must still be available.
    #[test]
    fn rugby_shot_ending_in_update_at_sd_expiry_is_left_to_the_tick() {
        initialize();
        let config = GameConfig {
            penalty_shot_duration: Duration::from_secs(10),
            ..sd_max_config()
        };
        let mut tm = TournamentManager::new(config);
        let start = Instant::now();
        running_sd_with(&mut tm, start, Duration::from_secs(4));
        tm.start_rugby_penalty_shot(start + Duration::from_secs(2))
            .unwrap();

        // The game clock reaches 0:00 at +4 s under the shot; the shot runs until +12 s.
        let at_zero = start + Duration::from_secs(5);
        let (kind, _) = tm.updater_tick(at_zero).unwrap();
        assert_eq!(kind, TickKind::NewSnapshot);
        assert_eq!(tm.game_clock_time(at_zero), Some(Duration::ZERO));

        let shot_over = start + Duration::from_secs(13);
        tm.update(shot_over).unwrap();
        assert_eq!(tm.current_period, GamePeriod::SuddenDeath);
        assert!(!tm.in_score_confirm_pause(), "only the tick opens it");
        let later = shot_over + Duration::from_secs(1);
        let snap = tm.generate_snapshot(later);
        assert!(snap.is_some(), "a snapshot must still be available");
        assert_eq!(snap.unwrap().secs_in_period, 0);

        let (kind, _) = tm.updater_tick(later).unwrap();
        assert_eq!(
            kind,
            TickKind::ConfirmScores,
            "0:00 goes through the confirmation window"
        );
        assert!(tm.timeout_state.is_none(), "the shot is over");

        let after = window_closes_at(&tm) + Duration::from_secs(1);
        let (kind, _) = tm.updater_tick(after).unwrap();
        assert_eq!(kind, TickKind::AutoConfirmScores);
        assert_eq!(tm.current_period, GamePeriod::BetweenGames);
        assert_eq!(tm.last_game_info().unwrap().scores, LEVEL);
    }
}
